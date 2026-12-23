// Pure-Rust crypto/protocol primitives for the Fanqie (com.dragon.read,
// aid=1967) signed API. No external crates: AES-128/256 (CBC + GCM decrypt),
// MD5, SHA-512, SM3, Simon, Speck, Argus/Ladon signing, gzip (stored-block
// compression) and DEFLATE inflation. Ported from the verified reference
// implementation in fanqie.js / sm3.js (themselves from Nuan FanqieCore).
#![allow(dead_code)]

extern crate alloc;
use alloc::{string::String, vec::Vec};

// ---------- small helpers ----------

pub fn hex_encode(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for b in data {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 15) as usize] as char);
    }
    out
}

pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.len() % 2 != 0 {
        return None;
    }
    let val = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((val(pair[0])? << 4) | val(pair[1])?);
    }
    Some(out)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(s.len());
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let n = ((chunk[0] as u32) << 18)
            | ((chunk[1] as u32) << 12)
            | ((*chunk.get(2).unwrap_or(&0) as u32) << 6)
            | (*chunk.get(3).unwrap_or(&0) as u32);
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// quote_plus encoding (space -> '+', unreserved kept, rest %XX uppercase).
pub fn quote_plus(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push_str(&hex_encode(&[b]).to_uppercase());
            }
        }
    }
    out
}

fn pad16(data: &[u8]) -> Vec<u8> {
    let pad = 16 - data.len() % 16;
    let mut out = Vec::with_capacity(data.len() + pad);
    out.extend_from_slice(data);
    out.resize(data.len() + pad, pad as u8);
    out
}

fn unpad16(mut data: Vec<u8>) -> Option<Vec<u8>> {
    let pad = *data.last()? as usize;
    if pad == 0 || pad > 16 || pad > data.len() {
        return None;
    }
    if data[data.len() - pad..].iter().any(|&b| b as usize != pad) {
        return None;
    }
    data.truncate(data.len() - pad);
    Some(data)
}

// ---------- AES ----------

const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0,  0x54, 0xbb, 0x16,
];
const INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];
const RCON: [u8; 15] = [
    0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36, 0x6c, 0xd8, 0xab, 0x4d, 0x9a,
];

struct Aes {
    round_keys: Vec<[u8; 16]>,
}

impl Aes {
    fn new(key: &[u8]) -> Option<Self> {
        let nk = key.len() / 4;
        if !matches!(nk, 4 | 6 | 8) {
            return None;
        }
        let nr = nk + 6;
        let mut w: Vec<[u8; 4]> = Vec::with_capacity(4 * (nr + 1));
        for i in 0..nk {
            w.push([key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]]);
        }
        for i in nk..4 * (nr + 1) {
            let mut t = w[i - 1];
            if i % nk == 0 {
                t = [
                    SBOX[t[1] as usize] ^ RCON[i / nk - 1],
                    SBOX[t[2] as usize],
                    SBOX[t[3] as usize],
                    SBOX[t[0] as usize],
                ];
            } else if nk > 6 && i % nk == 4 {
                t = [
                    SBOX[t[0] as usize],
                    SBOX[t[1] as usize],
                    SBOX[t[2] as usize],
                    SBOX[t[3] as usize],
                ];
            }
            let prev = w[i - nk];
            w.push([
                prev[0] ^ t[0],
                prev[1] ^ t[1],
                prev[2] ^ t[2],
                prev[3] ^ t[3],
            ]);
        }
        let round_keys = (0..=nr)
            .map(|r| {
                let mut rk = [0u8; 16];
                for c in 0..4 {
                    rk[4 * c..4 * c + 4].copy_from_slice(&w[4 * r + c]);
                }
                rk
            })
            .collect();
        Some(Self { round_keys })
    }

    fn encrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let nr = self.round_keys.len() - 1;
        let mut s = *input;
        add_rk(&mut s, &self.round_keys[0]);
        for round in 1..nr {
            sub_bytes(&mut s, &SBOX);
            shift_rows(&mut s);
            mix_columns(&mut s);
            add_rk(&mut s, &self.round_keys[round]);
        }
        sub_bytes(&mut s, &SBOX);
        shift_rows(&mut s);
        add_rk(&mut s, &self.round_keys[nr]);
        s
    }

    fn decrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let nr = self.round_keys.len() - 1;
        let mut s = *input;
        add_rk(&mut s, &self.round_keys[nr]);
        for round in (1..nr).rev() {
            inv_shift_rows(&mut s);
            sub_bytes(&mut s, &INV_SBOX);
            add_rk(&mut s, &self.round_keys[round]);
            inv_mix_columns(&mut s);
        }
        inv_shift_rows(&mut s);
        sub_bytes(&mut s, &INV_SBOX);
        add_rk(&mut s, &self.round_keys[0]);
        s
    }
}

fn add_rk(s: &mut [u8; 16], rk: &[u8; 16]) {
    for i in 0..16 {
        s[i] ^= rk[i];
    }
}
fn sub_bytes(s: &mut [u8; 16], table: &[u8; 256]) {
    for b in s.iter_mut() {
        *b = table[*b as usize];
    }
}
fn shift_rows(s: &mut [u8; 16]) {
    let t = *s;
    for r in 0..4 {
        for c in 0..4 {
            s[4 * c + r] = t[4 * ((c + r) % 4) + r];
        }
    }
}
fn inv_shift_rows(s: &mut [u8; 16]) {
    let t = *s;
    for r in 0..4 {
        for c in 0..4 {
            s[4 * c + r] = t[4 * ((c + 4 - r) % 4) + r];
        }
    }
}
fn xtime(x: u8) -> u8 {
    (x << 1) ^ if x & 0x80 != 0 { 0x1b } else { 0 }
}
fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut r = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            r ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    r
}
fn mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let a = [s[4 * c], s[4 * c + 1], s[4 * c + 2], s[4 * c + 3]];
        s[4 * c] = gmul(a[0], 2) ^ gmul(a[1], 3) ^ a[2] ^ a[3];
        s[4 * c + 1] = a[0] ^ gmul(a[1], 2) ^ gmul(a[2], 3) ^ a[3];
        s[4 * c + 2] = a[0] ^ a[1] ^ gmul(a[2], 2) ^ gmul(a[3], 3);
        s[4 * c + 3] = gmul(a[0], 3) ^ a[1] ^ a[2] ^ gmul(a[3], 2);
    }
}
fn inv_mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let a = [s[4 * c], s[4 * c + 1], s[4 * c + 2], s[4 * c + 3]];
        s[4 * c] = gmul(a[0], 14) ^ gmul(a[1], 11) ^ gmul(a[2], 13) ^ gmul(a[3], 9);
        s[4 * c + 1] = gmul(a[0], 9) ^ gmul(a[1], 14) ^ gmul(a[2], 11) ^ gmul(a[3], 13);
        s[4 * c + 2] = gmul(a[0], 13) ^ gmul(a[1], 9) ^ gmul(a[2], 14) ^ gmul(a[3], 11);
        s[4 * c + 3] = gmul(a[0], 11) ^ gmul(a[1], 13) ^ gmul(a[2], 9) ^ gmul(a[3], 14);
    }
}

pub fn aes_cbc_encrypt(key: &[u8], iv: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
    if iv.len() != 16 {
        return None;
    }
    let aes = Aes::new(key)?;
    let padded = pad16(plain);
    let mut out = Vec::with_capacity(padded.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    for chunk in padded.chunks_exact(16) {
        let mut block = [0u8; 16];
        for i in 0..16 {
            block[i] = chunk[i] ^ prev[i];
        }
        prev = aes.encrypt_block(&block);
        out.extend_from_slice(&prev);
    }
    Some(out)
}

pub fn aes_cbc_decrypt(key: &[u8], iv: &[u8], cipher: &[u8]) -> Option<Vec<u8>> {
    if iv.len() != 16 || cipher.is_empty() || cipher.len() % 16 != 0 {
        return None;
    }
    let aes = Aes::new(key)?;
    let mut out = Vec::with_capacity(cipher.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    for chunk in cipher.chunks_exact(16) {
        let mut block = [0u8; 16];
        block.copy_from_slice(chunk);
        let dec = aes.decrypt_block(&block);
        for i in 0..16 {
            out.push(dec[i] ^ prev[i]);
        }
        prev = block;
    }
    unpad16(out)
}

/// AES-GCM decrypt; layout handled by caller (key 16/24/32, iv 12, tag 16).
pub fn aes_gcm_decrypt(key: &[u8], iv: &[u8], cipher: &[u8], tag: &[u8]) -> Option<Vec<u8>> {
    if iv.len() != 12 || tag.len() != 16 {
        return None;
    }
    let aes = Aes::new(key)?;
    let h = u128::from_be_bytes(aes.encrypt_block(&[0u8; 16]));
    let mut j0 = [0u8; 16];
    j0[..12].copy_from_slice(iv);
    j0[15] = 1;
    // GHASH over ciphertext + length block (no AAD)
    let mut s: u128 = 0;
    for chunk in cipher.chunks(16) {
        let mut block = [0u8; 16];
        block[..chunk.len()].copy_from_slice(chunk);
        s = ghash_mul(s ^ u128::from_be_bytes(block), h);
    }
    let len_block = ((cipher.len() as u128) * 8) as u128; // AAD len 0 in high half
    s = ghash_mul(s ^ len_block, h);
    let tag_mask = aes.encrypt_block(&j0);
    let mut expected = [0u8; 16];
    let s_bytes = s.to_be_bytes();
    for i in 0..16 {
        expected[i] = s_bytes[i] ^ tag_mask[i];
    }
    if expected != tag {
        return None;
    }
    let mut out = Vec::with_capacity(cipher.len());
    let mut counter = u32::from_be_bytes([j0[12], j0[13], j0[14], j0[15]]);
    for chunk in cipher.chunks(16) {
        counter = counter.wrapping_add(1);
        let mut ctr_block = j0;
        ctr_block[12..].copy_from_slice(&counter.to_be_bytes());
        let keystream = aes.encrypt_block(&ctr_block);
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ keystream[i]);
        }
    }
    Some(out)
}

fn ghash_mul(x: u128, y: u128) -> u128 {
    // GF(2^128) with GCM polynomial, bit-reflected convention
    let mut z: u128 = 0;
    let mut v = y;
    for i in 0..128 {
        if (x >> (127 - i)) & 1 == 1 {
            z ^= v;
        }
        if v & 1 == 0 {
            v >>= 1;
        } else {
            v = (v >> 1) ^ 0xe1000000000000000000000000000000u128;
        }
    }
    z
}

// ---------- MD5 ----------

pub fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6,
        10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut data = Vec::with_capacity(input.len() + 72);
    data.extend_from_slice(input);
    let bit_len = (input.len() as u64).wrapping_mul(8);
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for chunk in data.chunks_exact(64) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let tmp = f
                .wrapping_add(a)
                .wrapping_add(K[i])
                .wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(tmp.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

// ---------- SHA-512 ----------

pub fn sha512(input: &[u8]) -> [u8; 64] {
    const K: [u64; 80] = [
        0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
        0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
        0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
        0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
        0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
        0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
        0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
        0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
        0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
        0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
        0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
        0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
        0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
        0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
        0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
        0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
        0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
        0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
        0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
        0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
    ];
    let mut h: [u64; 8] = [
        0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
        0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
    ];
    let mut data = Vec::with_capacity(input.len() + 144);
    data.extend_from_slice(input);
    let bit_len = (input.len() as u128) * 8;
    data.push(0x80);
    while data.len() % 128 != 112 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks_exact(128) {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes(chunk[8 * i..8 * i + 8].try_into().unwrap());
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (i, v) in [a, b, c, d, e, f, g, hh].iter().enumerate() {
            h[i] = h[i].wrapping_add(*v);
        }
    }
    let mut out = [0u8; 64];
    for i in 0..8 {
        out[8 * i..8 * i + 8].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

// ---------- SM3 ----------

pub fn sm3(input: &[u8]) -> [u8; 32] {
    let mut data = Vec::with_capacity(input.len() + 72);
    data.extend_from_slice(input);
    let bit_len = (input.len() as u64).wrapping_mul(8);
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    let mut state: [u32; 8] = [
        0x7380166f, 0x4914b2b9, 0x172442d7, 0xda8a0600, 0xa96f30bc, 0x163138aa, 0xe38dee4d,
        0xb0fb0e4e,
    ];
    for chunk in data.chunks_exact(64) {
        let mut words = [0u32; 68];
        for i in 0..16 {
            words[i] = u32::from_be_bytes(chunk[4 * i..4 * i + 4].try_into().unwrap());
        }
        for i in 16..68 {
            let x = words[i - 16] ^ words[i - 9] ^ words[i - 3].rotate_left(15);
            words[i] = x
                ^ x.rotate_left(15)
                ^ x.rotate_left(23)
                ^ words[i - 13].rotate_left(7)
                ^ words[i - 6];
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            state[0], state[1], state[2], state[3], state[4], state[5], state[6], state[7],
        );
        for i in 0..64 {
            let a12 = a.rotate_left(12);
            let t: u32 = if i < 16 { 0x79cc4519 } else { 0x7a879d8a };
            let s1 = a12
                .wrapping_add(e)
                .wrapping_add(t.rotate_left((i % 32) as u32))
                .rotate_left(7);
            let s2 = s1 ^ a12;
            let ff = if i < 16 {
                a ^ b ^ c
            } else {
                (a & b) | (a & c) | (b & c)
            };
            let gg = if i < 16 {
                e ^ f ^ g
            } else {
                (e & f) | (!e & g)
            };
            let t1 = ff
                .wrapping_add(d)
                .wrapping_add(s2)
                .wrapping_add(words[i] ^ words[i + 4]);
            let t2 = gg.wrapping_add(h).wrapping_add(s1).wrapping_add(words[i]);
            d = c;
            c = b.rotate_left(9);
            b = a;
            a = t1;
            h = g;
            g = f.rotate_left(19);
            f = e;
            e = t2 ^ t2.rotate_left(9) ^ t2.rotate_left(17);
        }
        for (i, v) in [a, b, c, d, e, f, g, h].iter().enumerate() {
            state[i] ^= v;
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[4 * i..4 * i + 4].copy_from_slice(&state[i].to_be_bytes());
    }
    out
}

// ---------- gzip / inflate ----------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { 0xedb88320 } else { 0 };
        }
    }
    !crc
}

/// gzip with stored (uncompressed) DEFLATE blocks; valid gzip, no compression.
pub fn gzip_store(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 64);
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3]);
    if data.is_empty() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    let mut chunks = data.chunks(65535).peekable();
    while let Some(chunk) = chunks.next() {
        let last = chunks.peek().is_none();
        out.push(if last { 1 } else { 0 });
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize, // bit position
}
impl<'a> BitReader<'a> {
    fn bits(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for i in 0..n {
            let byte = *self.data.get(self.pos / 8)?;
            let bit = (byte >> (self.pos % 8)) & 1;
            v |= (bit as u32) << i;
            self.pos += 1;
        }
        Some(v)
    }
    fn align_byte(&mut self) {
        self.pos = self.pos.div_ceil(8) * 8;
    }
}

struct Huffman {
    // (code, len, symbol) sorted by (len, code); decode by walking bits
    entries: Vec<(u32, u8, u16)>,
    max_len: u8,
}
impl Huffman {
    fn new(lengths: &[u8]) -> Option<Self> {
        let max_len = *lengths.iter().max().unwrap_or(&0);
        if max_len == 0 {
            return None;
        }
        let mut bl_count = [0u32; 16];
        for &l in lengths {
            if l > 0 {
                bl_count[l as usize] += 1;
            }
        }
        let mut next_code = [0u32; 16];
        let mut code = 0u32;
        for bits in 1..16 {
            code = (code + bl_count[bits - 1]) << 1;
            next_code[bits] = code;
        }
        let mut entries = Vec::new();
        for (sym, &l) in lengths.iter().enumerate() {
            if l > 0 {
                entries.push((next_code[l as usize], l, sym as u16));
                next_code[l as usize] += 1;
            }
        }
        Some(Self { entries, max_len })
    }
    fn decode(&self, br: &mut BitReader) -> Option<u16> {
        let mut code = 0u32;
        for len in 1..=self.max_len {
            code = (code << 1) | br.bits(1)?;
            for &(c, l, sym) in &self.entries {
                if l == len && c == code {
                    return Some(sym);
                }
            }
        }
        None
    }
}

const LENGTH_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
    131, 163, 195, 227, 258,
];
const LENGTH_EXTRA: [usize; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [usize; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
    13, 13,
];

fn inflate_block(
    br: &mut BitReader,
    lit: &Huffman,
    dist: &Huffman,
    out: &mut Vec<u8>,
) -> Option<()> {
    loop {
        let sym = lit.decode(br)?;
        match sym {
            0..=255 => out.push(sym as u8),
            256 => return Some(()),
            257..=285 => {
                let idx = (sym - 257) as usize;
                if idx >= 29 {
                    return None;
                }
                let length = LENGTH_BASE[idx] + br.bits(LENGTH_EXTRA[idx])? as usize;
                let dsym = dist.decode(br)? as usize;
                if dsym >= 30 {
                    return None;
                }
                let distance = DIST_BASE[dsym] + br.bits(DIST_EXTRA[dsym])? as usize;
                if distance > out.len() {
                    return None;
                }
                let start = out.len() - distance;
                for i in 0..length {
                    let b = out[start + i];
                    out.push(b);
                }
            }
            _ => return None,
        }
    }
}

pub fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut br = BitReader { data, pos: 0 };
    let mut out = Vec::new();
    loop {
        let bfinal = br.bits(1)?;
        let btype = br.bits(2)?;
        match btype {
            0 => {
                br.align_byte();
                let start = br.pos / 8;
                let len = u16::from_le_bytes([*data.get(start)?, *data.get(start + 1)?]) as usize;
                let nlen =
                    u16::from_le_bytes([*data.get(start + 2)?, *data.get(start + 3)?]);
                if nlen != !(len as u16) {
                    return None;
                }
                out.extend_from_slice(data.get(start + 4..start + 4 + len)?);
                br.pos = (start + 4 + len) * 8;
            }
            1 => {
                let mut lit_lengths = [0u8; 288];
                for (i, l) in lit_lengths.iter_mut().enumerate() {
                    *l = match i {
                        0..=143 => 8,
                        144..=255 => 9,
                        256..=279 => 7,
                        _ => 8,
                    };
                }
                let lit = Huffman::new(&lit_lengths)?;
                let dist = Huffman::new(&[5u8; 30])?;
                inflate_block(&mut br, &lit, &dist, &mut out)?;
            }
            2 => {
                let hlit = br.bits(5)? as usize + 257;
                let hdist = br.bits(5)? as usize + 1;
                let hclen = br.bits(4)? as usize + 4;
                const ORDER: [usize; 19] = [
                    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                ];
                let mut code_lengths = [0u8; 19];
                for &idx in ORDER.iter().take(hclen) {
                    code_lengths[idx] = br.bits(3)? as u8;
                }
                let code_huff = Huffman::new(&code_lengths)?;
                let total = hlit + hdist;
                let mut lengths = Vec::with_capacity(total);
                while lengths.len() < total {
                    let sym = code_huff.decode(&mut br)?;
                    match sym {
                        0..=15 => lengths.push(sym as u8),
                        16 => {
                            let prev = *lengths.last()?;
                            let repeat = 3 + br.bits(2)? as usize;
                            for _ in 0..repeat {
                                lengths.push(prev);
                            }
                        }
                        17 => {
                            let repeat = 3 + br.bits(3)? as usize;
                            lengths.resize(lengths.len() + repeat, 0);
                        }
                        18 => {
                            let repeat = 11 + br.bits(7)? as usize;
                            lengths.resize(lengths.len() + repeat, 0);
                        }
                        _ => return None,
                    }
                }
                if lengths.len() != total {
                    return None;
                }
                let lit = Huffman::new(&lengths[..hlit])?;
                let dist = Huffman::new(&lengths[hlit..])?;
                inflate_block(&mut br, &lit, &dist, &mut out)?;
            }
            _ => return None,
        }
        if bfinal == 1 {
            break;
        }
    }
    Some(out)
}

pub fn gunzip(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 18 || data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        return None;
    }
    let flg = data[3];
    let mut pos = 10;
    if flg & 0x04 != 0 {
        let xlen = u16::from_le_bytes([*data.get(pos)?, *data.get(pos + 1)?]) as usize;
        pos += 2 + xlen;
    }
    if flg & 0x08 != 0 {
        while *data.get(pos)? != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x10 != 0 {
        while *data.get(pos)? != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x02 != 0 {
        pos += 2;
    }
    inflate(data.get(pos..data.len() - 8)?)
}

// ---------- Simon / Speck / Argus / Ladon ----------

fn simon_encrypt(mut x: u64, mut y: u64, key: [u64; 4]) -> (u64, u64) {
    const Z4: u64 = 0x3dc94c3a046d678b;
    let mut k: Vec<u64> = key.to_vec();
    for i in 4..72 {
        let mut tmp = k[i - 1].rotate_right(3) ^ k[i - 3];
        tmp ^= tmp.rotate_right(1);
        k.push(!k[i - 4] ^ tmp ^ ((Z4 >> ((i - 4) % 62)) & 1) ^ 3);
    }
    for &ki in k.iter().take(72) {
        let tmp = y;
        y = x ^ ((y.rotate_left(1) & y.rotate_left(8)) ^ y.rotate_left(2) ^ ki);
        x = tmp;
    }
    (x, y)
}

fn speck_encrypt(key: &[u8; 32], plaintext: &[u8]) -> Vec<u8> {
    let le = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
    let mut ks = alloc::vec![le(&key[0..8])];
    let mut ls = alloc::vec![le(&key[8..16]), le(&key[16..24]), le(&key[24..32])];
    for x in 0..33u64 {
        let new_x = x ^ (ls[x as usize].rotate_right(8).wrapping_add(ks[x as usize]));
        ls.push(new_x);
        ks.push(new_x ^ ks[x as usize].rotate_left(3));
    }
    let padded = pad16(plaintext);
    let mut out = Vec::with_capacity(padded.len());
    for chunk in padded.chunks_exact(16) {
        let mut y = le(&chunk[0..8]);
        let mut x = le(&chunk[8..16]);
        for &k in &ks {
            x = k ^ (x.rotate_right(8).wrapping_add(y));
            y = x ^ y.rotate_left(3);
        }
        out.extend_from_slice(&y.to_le_bytes());
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

struct Pb {
    parts: Vec<u8>,
}
impl Pb {
    fn new() -> Self {
        Self { parts: Vec::new() }
    }
    fn varint_raw(&mut self, v: u64) {
        let mut n = (v & 0xffff_ffff) as u32;
        loop {
            if n >= 0x80 {
                self.parts.push(((n & 0x7f) | 0x80) as u8);
                n >>= 7;
            } else {
                self.parts.push(n as u8);
                break;
            }
        }
    }
    fn varint(&mut self, field: u64, v: u64) {
        self.varint_raw(field << 3);
        self.varint_raw(v);
    }
    fn bytes(&mut self, field: u64, b: &[u8]) {
        self.varint_raw((field << 3) | 2);
        self.varint_raw(b.len() as u64);
        self.parts.extend_from_slice(b);
    }
    fn string(&mut self, field: u64, s: &str) {
        self.bytes(field, s.as_bytes());
    }
}

pub const AID: &str = "1967";
const LICENSE_ID: &str = "1611921764";
const SIGN_KEY: [u8; 32] = [
    0xac, 0x1a, 0xda, 0xae, 0x95, 0xa7, 0xaf, 0x94, 0xa5, 0x11, 0x4a, 0xb3, 0xb3, 0xa9, 0x7d,
    0xd8, 0x00, 0x50, 0xaa, 0x0a, 0x39, 0x31, 0x4c, 0x40, 0x52, 0x8c, 0xae, 0xc9, 0x52, 0x56,
    0xc2, 0x8c,
];

fn query_param<'a>(query: &'a str, name: &str) -> &'a str {
    for part in query.split('&') {
        if let Some((k, v)) = part.split_once('=') {
            if k == name {
                return v;
            }
        }
    }
    ""
}

/// Percent-decode a quote_plus value (for device_type in Argus field 23).
fn quote_plus_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Some(v) = hex_decode(&s[i + 1..i + 3]) {
                    out.push(v[0]);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Argus header (new 0.0.8 shape). `stub_hex` is md5(body) hex or empty.
pub fn argus(query: &str, stub_hex: &str, ts: i64, rand: u32) -> String {
    let body_hash_input: Vec<u8> = if stub_hex.is_empty() {
        alloc::vec![0u8; 16]
    } else {
        hex_decode(stub_hex).unwrap_or_else(|| alloc::vec![0u8; 16])
    };
    let body_hash = sm3(&body_hash_input);
    let query_hash = if query.is_empty() {
        sm3(&[0u8; 16])
    } else {
        sm3(query.as_bytes())
    };
    let device_type_raw = query_param(query, "device_type");
    let device_type = if device_type_raw.is_empty() {
        String::from("P30")
    } else {
        quote_plus_decode(device_type_raw)
    };
    let os_version = {
        let v = query_param(query, "os_version");
        if v.is_empty() { "10" } else { v }
    };
    let mut w = Pb::new();
    w.varint(1, 0x20200929u64 * 2);
    w.varint(2, 2);
    w.varint(3, rand as u64);
    w.string(4, AID);
    w.string(5, query_param(query, "device_id"));
    w.string(6, LICENSE_ID);
    w.string(7, query_param(query, "version_name"));
    w.string(8, "v04.04.05-ov-android");
    w.varint(9, 134744640);
    w.bytes(10, &[0u8; 8]);
    w.varint(11, 0);
    w.varint(12, (ts as u64).wrapping_mul(2));
    w.bytes(13, &body_hash[..6]);
    w.bytes(14, &query_hash[..6]);
    w.varint(20, 738);
    let mut sub = Pb::new();
    sub.string(1, &device_type);
    sub.string(2, os_version);
    sub.string(3, "googleplay");
    sub.varint(4, 1342177280);
    w.bytes(23, &sub.parts);

    let protobuf = pad16(&w.parts);
    let mut sm3_input = Vec::with_capacity(68);
    sm3_input.extend_from_slice(&SIGN_KEY);
    sm3_input.extend_from_slice(&[0xf2, 0x81, 0x61, 0x6f]);
    sm3_input.extend_from_slice(&SIGN_KEY);
    let sm3_out = sm3(&sm3_input);
    let mut simon_key = [0u64; 4];
    for i in 0..4 {
        simon_key[i] = u64::from_le_bytes(sm3_out[8 * i..8 * i + 8].try_into().unwrap());
    }
    let mut data: Vec<u8> = alloc::vec![0xf2, 0xf7, 0xfc, 0xff, 0xf2, 0xf7, 0xfc, 0xff];
    for chunk in protobuf.chunks_exact(16) {
        let lo = u64::from_le_bytes(chunk[0..8].try_into().unwrap());
        let hi = u64::from_le_bytes(chunk[8..16].try_into().unwrap());
        let (el, eh) = simon_encrypt(lo, hi, simon_key);
        data.extend_from_slice(&el.to_le_bytes());
        data.extend_from_slice(&eh.to_le_bytes());
    }
    for i in 8..data.len() {
        let prefix = data[i % 8];
        data[i] ^= prefix;
    }
    data.reverse();
    let mut plain: Vec<u8> = alloc::vec![0xa6, 0x6e, 0xad, 0x9f, 0x77, 0x01, 0xd0, 0x0c, 0x18];
    plain.extend_from_slice(&data);
    plain.extend_from_slice(&[0x61, 0x6f]);
    let ct = aes_cbc_encrypt(&md5(&SIGN_KEY[..16]), &md5(&SIGN_KEY[16..32]), &plain)
        .unwrap_or_default();
    let mut out: Vec<u8> = alloc::vec![0xf2, 0x81];
    out.extend_from_slice(&ct);
    base64_encode(&out)
}

pub fn ladon(ts: i64, random4: [u8; 4]) -> String {
    let mut md5_input = Vec::with_capacity(8);
    md5_input.extend_from_slice(&random4);
    md5_input.extend_from_slice(AID.as_bytes());
    let key_hex = hex_encode(&md5(&md5_input));
    let mut key = [0u8; 32];
    key.copy_from_slice(key_hex.as_bytes());
    let plain = alloc::format!("{ts}-{LICENSE_ID}-{AID}");
    let enc = speck_encrypt(&key, plain.as_bytes());
    let mut out = Vec::with_capacity(4 + enc.len());
    out.extend_from_slice(&random4);
    out.extend_from_slice(&enc);
    base64_encode(&out)
}

// ---------- chapter / image keys ----------

pub const SHARED_KEY: [u8; 16] = [
    172, 37, 198, 125, 221, 143, 56, 193, 179, 122, 35, 72, 130, 142, 34, 46,
];

/// registerkey request content: base64(iv16 || AES-128-CBC(SHARED_KEY, iv, device_id LE64))
pub fn register_key_content(device_id: u64, iv: &[u8; 16]) -> String {
    let ct = aes_cbc_encrypt(&SHARED_KEY, iv, &device_id.to_le_bytes()).unwrap_or_default();
    let mut buf = Vec::with_capacity(16 + ct.len());
    buf.extend_from_slice(iv);
    buf.extend_from_slice(&ct);
    base64_encode(&buf)
}

pub fn parse_register_key(b64: &str) -> Option<Vec<u8>> {
    let buf = base64_decode(b64)?;
    if buf.len() <= 16 {
        return None;
    }
    aes_cbc_decrypt(&SHARED_KEY, &buf[..16], &buf[16..])
}

pub fn decrypt_chapter(b64: &str, key: &[u8], compress_status: i64) -> Option<Vec<u8>> {
    let buf = base64_decode(b64)?;
    if buf.len() <= 16 {
        return None;
    }
    let plain = aes_cbc_decrypt(key, &buf[..16], &buf[16..])?;
    if compress_status == 1 {
        gunzip(&plain)
    } else {
        Some(plain)
    }
}

/// Manga page image: AES-256-GCM, layout IV(12) + ciphertext + tag(16).
pub fn decrypt_image(data: &[u8], encrypt_key_hex: &str) -> Option<Vec<u8>> {
    let key = hex_decode(encrypt_key_hex)?;
    if data.len() < 12 + 16 {
        return None;
    }
    let (iv, rest) = data.split_at(12);
    let (cipher, tag) = rest.split_at(rest.len() - 16);
    aes_gcm_decrypt(&key, iv, cipher, tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn hashes() {
        assert_eq!(hex_encode(&md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex_encode(&sha512(b"abc")),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(
            hex_encode(&sm3(b"abc")),
            "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
        );
    }

    #[test]
    fn aes_cbc_vector() {
        let ct = aes_cbc_encrypt(
            b"0123456789abcdef",
            b"fedcba9876543210",
            b"0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        assert_eq!(
            hex_encode(&ct),
            "6575cf6b37479d9215337ff9767fe786376f15b3f39f4482ed22873642c78314fd2bcba1242b1eee1888011569d38d0a"
        );
        let pt = aes_cbc_decrypt(b"0123456789abcdef", b"fedcba9876543210", &ct).unwrap();
        assert_eq!(pt, b"0123456789abcdef0123456789abcdef".to_vec());
    }

    #[test]
    fn gcm_vector() {
        let key = [7u8; 32];
        let iv = [3u8; 12];
        let ct = hex_decode("4d9bcf6f3508392117603433993b9b2c85598c83dbb5f31342fef0de91892499")
            .unwrap();
        let tag = hex_decode("a124cdd95951b7454c0b25fd3dcc039b").unwrap();
        let pt = aes_gcm_decrypt(&key, &iv, &ct, &tag).unwrap();
        assert_eq!(pt, b"hello gcm world hello gcm world!".to_vec());
        // wrong tag must fail
        assert!(aes_gcm_decrypt(&key, &iv, &ct, &[0u8; 16]).is_none());
    }

    #[test]
    fn gzip_roundtrip_and_inflate() {
        let plain = "{\"a\":\"一人之下\"}".repeat(40);
        let gz = gzip_store(plain.as_bytes());
        assert_eq!(gunzip(&gz).unwrap(), plain.as_bytes().to_vec());
        // node zlib gzipSync output (dynamic Huffman)
        let node_gz = hex_decode("1f8b0800000000000003ab564a54b2527ab2a3e1c9ae5d4f76763fd9d13dca1e65538bada4a394a464156da863a4631c5b0b00d6919c3a6c020000").unwrap();
        let out = gunzip(&node_gz).unwrap();
        assert_eq!(out.len(), 620);
        assert_eq!(hex_encode(&md5(&out)), "b958d9bd2549ad927bc4cc05e731b8b4");
    }

    #[test]
    fn signing_vectors() {
        let q = "iid=1234567890123456&device_id=1234567890123457&ac=wifi&channel=43536163a&aid=1967&app_name=novelapp&version_code=70132&version_name=7.0.1.32&device_platform=android&os=android&ssmix=a&os_version=10&device_type=Redmi+Note+7&device_brand=Xiaomi&update_version_code=70132&manifest_version_code=70132&pv_player=70132&query=%E4%B8%80%E4%BA%BA%E4%B9%8B%E4%B8%8B&offset=0&passback=&count=20&tab_type=8";
        assert_eq!(
            argus(q, "", 1700000000, 0x12345678),
            "8oFw4ESzxfODSWBhWjnXEj9mthoPcapAyOdF2HLCrw1vm8ML3TgAhxq+32agWxTvV5CbQ2h1UAMdLDL/ySWFqxJ878r9fW726DUeO7wbPh8fWJeWuqtqpHndgvBrSc6cfcrAdlieAG6PM09v9o/uMDYpM23qns5uyt+96Jh3rWSQ+kdHdE5v0aV1LZSGHgLm5RTWwhxdfgSlEEUK2PjJdBvLy5ZniysMhsLmc3jkQGJRi28sjuYhNOWnoQfue1wfvbKtv8IjHA6uBNu7EizczBQr"
        );
        let stub = hex_encode(&md5(b"hello"));
        assert_eq!(
            argus(q, &stub, 1700000000, 0x12345678),
            "8oFw4ESzxfODSWBhWjnXEj9mthoPcapAyOdF2HLCrw1vm8ML3TgAhxq+32agWxTvV5BwkgMoOghjA76Z9Bfuowqy3P9qToxfDD9x8uOTbWnEs18SnoR8h2cRlqq/OjqkFZ2EX7OUyTVYHY58bQZWIDr2gJ574pDQkXbC9eJvSB9YCc+DPElwtSv7CV/yGksLzsGOnyGXng06rP7gpu+51FI553Mqov/qqnQl5uwyCVTmtewy/vMMIZbpO8lo5tufL8h4jn6DN4tagpXTeltEnwpm"
        );
        assert_eq!(
            ladon(1700000000, [1, 2, 3, 4]),
            "AQIDBKM7Y7bWnOIUXmTybD6/MpGbuge4sBwUJsyHVivhtMsH"
        );
        assert_eq!(quote_plus("一人之下"), "%E4%B8%80%E4%BA%BA%E4%B9%8B%E4%B8%8B");
        assert_eq!(quote_plus("Redmi Note 7"), "Redmi+Note+7");
        let _ = "".to_string();
    }
}

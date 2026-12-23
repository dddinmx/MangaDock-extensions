#![recursion_limit = "256"]
#![no_std]

// 番茄漫画 Aidoku source v2.
//
// Rewritten against the verified 2026-12-23 recipe: a real ttEncrypt device
// registration (aid=1967) instead of the burned fixed identity, Argus (new
// 0.0.8 shape) + Ladon signing on every request, search via
// bookapi/search/tab/v tab_type=8 with passback pagination, directory via
// bookapi/directory/all_items/v, chapter content via crypt/registerkey +
// reader/batch_full/v, and page images decrypted with AES-256-GCM
// (IV12 + ciphertext + tag16) in process_page_image, with the per-chapter
// encrypt_key carried in the PageContext.
//
// Identity (device_id/iid/model/brand + chapter key) is persisted in
// UserDefaults. An empty HTTP 200 body means the identity is throttled or
// unregistered: retry on the backup host, then rotate to a freshly
// registered identity and try again.

mod crypto;

use aidoku::{
    Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, HashMap,
    ImageRequestProvider, ImageResponse, Listing, ListingProvider, Manga, MangaPageResult,
    MangaStatus, Page, PageContent, PageContext, PageImageProcessor, Source, Viewer,
    alloc::{
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    },
    imports::{
        canvas::ImageRef,
        defaults::{DefaultValue, defaults_get, defaults_set},
        error::Result,
        net::Request,
        std::{current_date, sleep},
    },
    prelude::*,
};
use serde_json::{Value, json};

const HOSTS: [&str; 2] = [
    "https://reading.snssdk.com/reading",
    "https://api5-normal-sinfonlinec.fqnovel.com/reading",
];
const REGISTER_URL: &str = "https://i.snssdk.com/service/2/device_register/?tt_data=a";
const SITE: &str = "https://fanqienovel.com";
const DEVICE_DEFAULTS_KEY: &str = "fanqie.device.v2";
const COUNTER_DEFAULTS_KEY: &str = "fanqie.counter.v2";
const PAGE_SIZE: i32 = 20;

struct Fanqie;

register_source!(
    Fanqie,
    ListingProvider,
    DeepLinkHandler,
    ImageRequestProvider,
    PageImageProcessor
);

// ---------- randomness (no RNG import in the host; seed from time + a
// persisted counter so successive calls in the same second still differ) ---

struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let counter = defaults_get::<i32>(COUNTER_DEFAULTS_KEY).unwrap_or(0);
        defaults_set(
            COUNTER_DEFAULTS_KEY,
            DefaultValue::Int(counter.wrapping_add(1)),
        );
        let seed = (current_date() as u64)
            ^ (counter as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ 0xa076_1d64_78bd_642f;
        Self(if seed == 0 { 0x2545_f491_4f6c_dd1d } else { seed })
    }
    fn next_u64(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            out.extend_from_slice(&self.next_u64().to_le_bytes());
        }
        out.truncate(n);
        out
    }
    fn hex(&mut self, n: usize) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        (0..n)
            .map(|_| HEX[self.below(16)] as char)
            .collect()
    }
    fn uuid(&mut self) -> String {
        let mut b = self.bytes(16);
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let h = crypto::hex_encode(&b);
        format!(
            "{}-{}-{}-{}-{}",
            &h[0..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..32]
        )
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

fn now_ms() -> i64 {
    current_date().saturating_mul(1000)
}

// ---------- device identity ----------

#[derive(Clone)]
struct Device {
    device_id: String,
    iid: String,
    device_type: String,
    device_brand: String,
    chapter_key_hex: Option<String>,
    chapter_keyver: Option<String>,
}

impl Device {
    fn load() -> Option<Self> {
        let raw: String = defaults_get(DEVICE_DEFAULTS_KEY)?;
        let v: Value = serde_json::from_str(&raw).ok()?;
        let device_id = v.get("device_id")?.as_str()?.to_string();
        let iid = v.get("iid")?.as_str()?.to_string();
        if device_id.is_empty() || iid.is_empty() {
            return None;
        }
        Some(Self {
            device_id,
            iid,
            device_type: str_field(&v, "device_type").unwrap_or_else(|| "P30".into()),
            device_brand: str_field(&v, "device_brand").unwrap_or_else(|| "realme".into()),
            chapter_key_hex: str_field(&v, "chapter_key_hex"),
            chapter_keyver: str_field(&v, "chapter_keyver"),
        })
    }
    fn save(&self) {
        let v = json!({
            "device_id": self.device_id,
            "iid": self.iid,
            "device_type": self.device_type,
            "device_brand": self.device_brand,
            "chapter_key_hex": self.chapter_key_hex,
            "chapter_keyver": self.chapter_keyver,
        });
        defaults_set(
            DEVICE_DEFAULTS_KEY,
            DefaultValue::String(v.to_string()),
        );
    }
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// ttEncrypt device registration. Returns a fresh identity.
fn register_device() -> Result<Device> {
    const MODELS: [&str; 21] = [
        "RMX1931", "MI8", "Honor10", "P30", "V1921A", "Redmi Note 7", "Redmi K20 Pro", "MI 9",
        "Mi 10 Pro", "SM-G9750", "Pixel 6", "HD1910", "M2011K2C", "LIO-AN00", "VOG-TL00",
        "PCLM10", "GM1900", "Pixel 7 Pro", "Pixel 6a", "SM-N9760", "POCO F1",
    ];
    const BRANDS: [&str; 12] = [
        "realme", "Xiaomi", "Huawei", "OPPO", "vivo", "samsung", "OnePlus", "google", "Redmi",
        "HONOR", "motorola", "POCO",
    ];
    const OS_VERS: [(&str, i64); 6] = [
        ("9", 29),
        ("10", 30),
        ("11", 31),
        ("12", 32),
        ("13", 33),
        ("14", 34),
    ];
    // base64 "TdTC5rgxYgkOUrPHpnM7pByyRiuCmrWKGWs521cXdST0m69/COjWjSanLjfBqVovHwWlGJKu8pSXMrYqOKrdWA=="
    const REG_FIXED_B64: &str =
        "TdTC5rgxYgkOUrPHpnM7pByyRiuCmrWKGWs521cXdST0m69/COjWjSanLjfBqVovHwWlGJKu8pSXMrYqOKrdWA==";

    let mut rng = Rng::new();
    let model = (*rng.pick(&MODELS)).to_string();
    let brand = (*rng.pick(&BRANDS)).to_string();
    let (os_v, os_api) = *rng.pick(&OS_VERS);
    let now = now_ms();
    let header = json!({
        "display_name": "番茄免费小说",
        "aid": 1967,
        "channel": "43536163a",
        "package": "com.dragon.read",
        "sdk_version": "3.7.0-rc.25-fanqie-xiaoshuo",
        "sdk_target_version": 29,
        "git_hash": "711d1a7",
        "density_dpi": 240,
        "display_density": "hdpi",
        "resolution": "720x1280",
        "language": "zh",
        "timezone": 8,
        "access": "wifi",
        "not_request_sender": 0,
        "carrier": "CHINA MOBILE",
        "mcc_mnc": "46000",
        "region": "CN",
        "tz_name": "Asia/Shanghai",
        "tz_offset": 28800,
        "sim_region": "cn",
        "sim_serial_number": [],
        "oaid_may_support": false,
        "device_platform": "android",
        "custom": {"host_bit": 32, "dragon_device_type": 0},
        "pre_installed_channel": "",
        "is_system_app": 0,
        "sdk_flavor": "china",
        "guest_mode": 0,
        "os": "Android",
        "os_version": os_v,
        "os_api": os_api,
        "device_model": model,
        "device_brand": brand,
        "device_manufacturer": brand,
        "cpu_abi": "arm64-v8a",
        "release_build": rng.hex(7),
        "cdid": rng.uuid(),
        "sig_hash": "a4a27c2633195374c15651ffc3c4a497",
        "openudid": rng.hex(20),
        "clientudid": rng.uuid(),
        "req_id": rng.uuid(),
        "rom": rng.hex(14).to_uppercase(),
        "rom_version": format!(
            "coloros__{}.{:06}.{:08} release-keys",
            rng.hex(4).to_uppercase(),
            rng.below(1_000_000),
            rng.below(100_000_000)
        ),
        "apk_first_install_time": now - (rng.below(365) as i64) * 86_400_000,
        "ipv6_list": [{"type": "client_anpi", "value": "::1"}],
    });
    let payload = json!({
        "magic_tag": "ss_app_log",
        "header": header,
        "_gen_time": now,
    });
    let compressed = crypto::gzip_store(payload.to_string().as_bytes());
    let random = rng.bytes(32);
    let fixed = crypto::base64_decode(REG_FIXED_B64)
        .ok_or_else(|| error!("番茄漫画注册参数无效"))?;
    let mut derived_input = Vec::with_capacity(64 + fixed.len());
    derived_input.extend_from_slice(&crypto::sha512(&random));
    derived_input.extend_from_slice(&fixed);
    let derived = crypto::sha512(&derived_input);
    let mut plain = Vec::with_capacity(64 + compressed.len());
    plain.extend_from_slice(&crypto::sha512(&compressed));
    plain.extend_from_slice(&compressed);
    let ct = crypto::aes_cbc_encrypt(&derived[..16], &derived[16..32], &plain)
        .ok_or_else(|| error!("番茄漫画注册加密失败"))?;
    let mut body: Vec<u8> = vec![116, 99, 5, 16, 0, 0];
    body.extend_from_slice(&random);
    body.extend_from_slice(&ct);

    let response = Request::post(REGISTER_URL)?
        .header("User-Agent", "okhttp/4.10.0")
        .header("Content-Type", "application/octet-stream; tt-data=a")
        .body(body)
        .send()?;
    let text = response.get_string()?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|_| error!("番茄漫画设备注册失败（响应无法解析）"))?;
    let device_id = str_field(&v, "device_id_str")
        .or_else(|| str_field(&v, "device_id"))
        .ok_or_else(|| error!("番茄漫画设备注册失败（未返回 device_id）"))?;
    let iid = str_field(&v, "install_id_str")
        .or_else(|| str_field(&v, "install_id"))
        .ok_or_else(|| error!("番茄漫画设备注册失败（未返回 install_id）"))?;
    Ok(Device {
        device_id,
        iid,
        device_type: model,
        device_brand: brand,
        chapter_key_hex: None,
        chapter_keyver: None,
    })
}

// ---------- signed API ----------

fn build_query(device: &Device, extra: &[(&str, &str)]) -> String {
    let base: [(&str, &str); 17] = [
        ("iid", &device.iid),
        ("device_id", &device.device_id),
        ("ac", "wifi"),
        ("channel", "43536163a"),
        ("aid", crypto::AID),
        ("app_name", "novelapp"),
        ("version_code", "70132"),
        ("version_name", "7.0.1.32"),
        ("device_platform", "android"),
        ("os", "android"),
        ("ssmix", "a"),
        ("os_version", "10"),
        ("device_type", &device.device_type),
        ("device_brand", &device.device_brand),
        ("update_version_code", "70132"),
        ("manifest_version_code", "70132"),
        ("pv_player", "70132"),
    ];
    base.iter()
        .chain(extra.iter())
        .map(|(k, v)| format!("{}={}", crypto::quote_plus(k), crypto::quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// One signed request attempt. Ok(None) = empty body (throttled identity),
/// which the caller treats as retryable rather than "no results".
fn signed_attempt(
    device: &Device,
    host: &str,
    path: &str,
    extra: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Option<Value>> {
    let query = build_query(device, extra);
    let url = format!("{host}{path}?{query}");
    let stub = body
        .filter(|b| !b.is_empty())
        .map(|b| crypto::hex_encode(&crypto::md5(b)))
        .unwrap_or_default();
    let ts = current_date();
    let mut rng = Rng::new();
    let rand = (rng.next_u64() as u32) & 0x7fff_fffe;
    let ladon_random: [u8; 4] = rng.bytes(4).try_into().unwrap();
    let mut request = if body.is_some() {
        Request::post(&url)?
    } else {
        Request::get(&url)?
    }
    .header("x-argus", &crypto::argus(&query, &stub, ts, rand))
    .header("x-ladon", &crypto::ladon(ts, ladon_random))
    .header("x-khronos", &ts.to_string())
    .header("x-ss-req-ticket", &now_ms().to_string())
    .header("User-Agent", "com.dragon.read");
    if !stub.is_empty() {
        request = request
            .header("X-SS-STUB", &stub)
            .header("Content-Type", "application/json; charset=utf-8");
    }
    if let Some(body) = body {
        request = request.body(body);
    }
    let response = request.send()?;
    let data = response.get_data()?;
    if data.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(None);
    }
    match serde_json::from_slice::<Value>(&data) {
        Ok(v) => Ok(Some(v)),
        Err(_) => Ok(None),
    }
}

/// Activate the free-read privilege for a fresh identity (best effort).
/// privilege_id exceeds 2^53, so the body is hand-assembled with the exact
/// integer literal.
fn activate_privilege(device: &Device) {
    let body = format!(
        "{{\"add_count_daily\":0,\"amount\":2592000,\"privilege_id\":7210376203117531962,\"from\":8,\"unique_key\":\"{}\"}}",
        now_ms()
    );
    let _ = signed_attempt(device, HOSTS[0], "/user/privilege/add/v", &[], Some(body.as_bytes()));
}

fn fresh_identity() -> Result<Device> {
    let device = register_device()?;
    device.save();
    activate_privilege(&device);
    Ok(device)
}

/// Signed API call with the empty-200 strategy: alternate hosts, then rotate
/// to a newly registered identity and try again.
fn api_call(path: &str, extra: &[(&str, &str)], body: Option<&[u8]>) -> Result<Value> {
    let mut device = match Device::load() {
        Some(d) => d,
        None => fresh_identity()?,
    };
    for phase in 0..2 {
        for attempt in 0..3 {
            let host = HOSTS[attempt % HOSTS.len()];
            match signed_attempt(&device, host, path, extra, body) {
                Ok(Some(v)) => return Ok(v),
                Ok(None) => {
                    if attempt < 2 {
                        sleep(1);
                    }
                }
                Err(_) => {
                    if attempt < 2 {
                        sleep(1);
                    }
                }
            }
        }
        if phase == 0 {
            device = fresh_identity()?;
        }
    }
    bail!("番茄漫画请求无响应（身份可能被限流，请稍后重试）")
}

fn check_code(v: &Value) -> Result<()> {
    match v.get("code").and_then(Value::as_i64) {
        Some(0) | None => Ok(()),
        Some(code) => {
            let message = str_field(v, "message").unwrap_or_default();
            bail!("番茄漫画接口错误（code {code} {message}）")
        }
    }
}

// ---------- keys ----------

fn manga_key(book_id: &str) -> String {
    format!("{SITE}/reader/{book_id}")
}

fn chapter_key(book_id: &str, item_id: &str) -> String {
    format!("{book_id}:{item_id}")
}

/// Longest run of digits in a key (tolerates v1 URL-shaped keys).
fn extract_id(key: &str) -> Option<String> {
    let mut best: Option<&str> = None;
    let mut start: Option<usize> = None;
    for (i, c) in key.char_indices() {
        if c.is_ascii_digit() {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            let run = &key[s..i];
            if best.is_none_or(|b| run.len() > b.len()) {
                best = Some(run);
            }
        }
    }
    if let Some(s) = start {
        let run = &key[s..];
        if best.is_none_or(|b| run.len() > b.len()) {
            best = Some(run);
        }
    }
    best.filter(|b| b.len() >= 10).map(ToString::to_string)
}

fn parse_chapter_key(key: &str, manga: &Manga) -> Option<(String, String)> {
    if let Some((book, item)) = key.split_once(':') {
        if !book.is_empty() && !item.is_empty() {
            return Some((book.to_string(), item.to_string()));
        }
    }
    let item_id = extract_id(key)?;
    let book_id = extract_id(&manga.key)?;
    Some((book_id, item_id))
}

// ---------- mapping ----------

fn status_of(v: &Value) -> MangaStatus {
    match str_field(v, "creation_status").as_deref() {
        Some("1") => MangaStatus::Ongoing,
        Some("0") => MangaStatus::Completed,
        _ => MangaStatus::Unknown,
    }
}

fn manga_from_book(book: &Value) -> Option<Manga> {
    let book_id = str_field(book, "book_id")?;
    let title = str_field(book, "book_name")?;
    let authors = str_field(book, "author").map(|a| {
        a.split(['、', ',', '，'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    });
    let tags = str_field(book, "tags")
        .or_else(|| str_field(book, "category"))
        .map(|t| {
            t.split(['、', ',', '，', ' '])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|t: &Vec<String>| !t.is_empty());
    Some(Manga {
        key: manga_key(&book_id),
        title,
        cover: str_field(book, "thumb_url"),
        authors,
        description: str_field(book, "abstract")
            .or_else(|| str_field(book, "book_abstract_v2")),
        url: Some(manga_key(&book_id)),
        tags,
        status: status_of(book),
        content_rating: ContentRating::Safe,
        viewer: Viewer::Webtoon,
        ..Default::default()
    })
}

fn search_manga(query: &str, page: i32) -> Result<MangaPageResult> {
    let page = page.max(1);
    let offset = (page - 1) * PAGE_SIZE;
    let offset_s = offset.to_string();
    let passback = if page <= 1 {
        String::new()
    } else {
        offset_s.clone()
    };
    let count_s = PAGE_SIZE.to_string();
    let v = api_call(
        "/bookapi/search/tab/v/",
        &[
            ("query", query),
            ("offset", &offset_s),
            ("passback", &passback),
            ("count", &count_s),
            ("tab_type", "8"),
        ],
        None,
    )?;
    check_code(&v)?;
    let tabs = v
        .get("search_tabs")
        .and_then(Value::as_array)
        .ok_or_else(|| error!("番茄漫画搜索响应格式已变更"))?;
    let tab = tabs
        .iter()
        .find(|t| t.get("tab_type").and_then(Value::as_i64) == Some(8))
        .ok_or_else(|| error!("番茄漫画搜索未返回漫画结果"))?;
    let mut entries = Vec::new();
    if let Some(data) = tab.get("data").and_then(Value::as_array) {
        for item in data {
            let book = item
                .get("book_data")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .unwrap_or(item);
            if let Some(manga) = manga_from_book(book) {
                entries.push(manga);
            }
        }
    }
    let has_next_page = tab
        .get("has_more")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && !entries.is_empty();
    Ok(MangaPageResult {
        entries,
        has_next_page,
    })
}

fn directory(book_id: &str) -> Result<Value> {
    let v = api_call(
        "/bookapi/directory/all_items/v",
        &[("book_id", book_id)],
        None,
    )?;
    check_code(&v)?;
    Ok(v)
}

fn chapters_from_directory(v: &Value, book_id: &str) -> Vec<Chapter> {
    let mut chapters = Vec::new();
    if let Some(items) = v
        .get("data")
        .and_then(|d| d.get("item_data_list"))
        .and_then(Value::as_array)
    {
        for (index, item) in items.iter().enumerate() {
            let Some(item_id) = str_field(item, "item_id") else {
                continue;
            };
            chapters.push(Chapter {
                key: chapter_key(book_id, &item_id),
                title: str_field(item, "title"),
                chapter_number: Some((index + 1) as f32),
                date_uploaded: item
                    .get("first_pass_time")
                    .and_then(Value::as_i64),
                url: Some(format!("{SITE}/reader/{item_id}")),
                language: Some("zh".into()),
                ..Default::default()
            });
        }
    }
    // Aidoku expects newest first.
    chapters.reverse();
    chapters
}

/// Ensure a chapter decryption key for the current identity, registering one
/// (and persisting it) when missing or stale.
fn chapter_key_bytes(force_refresh: bool) -> Result<(Vec<u8>, Option<String>)> {
    let mut device = match Device::load() {
        Some(d) => d,
        None => fresh_identity()?,
    };
    if !force_refresh {
        if let Some(hex) = &device.chapter_key_hex {
            if let Some(key) = crypto::hex_decode(hex) {
                if key.len() == 16 {
                    return Ok((key, device.chapter_keyver.clone()));
                }
            }
        }
    }
    let device_id: u64 = device
        .device_id
        .parse()
        .map_err(|_| error!("番茄漫画设备身份无效"))?;
    let mut rng = Rng::new();
    const ALNUM: &[u8; 62] =
        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut iv = [0u8; 16];
    for b in iv.iter_mut() {
        *b = ALNUM[rng.below(62)];
    }
    let content = crypto::register_key_content(device_id, &iv);
    let body = json!({ "content": content }).to_string();
    let v = api_call("/crypt/registerkey", &[], Some(body.as_bytes()))?;
    check_code(&v)?;
    let data = v
        .get("data")
        .ok_or_else(|| error!("番茄漫画章节密钥响应格式已变更"))?;
    let key_b64 = str_field(data, "key")
        .ok_or_else(|| error!("番茄漫画未返回章节密钥"))?;
    let key = crypto::parse_register_key(&key_b64)
        .ok_or_else(|| error!("番茄漫画章节密钥解密失败"))?;
    let keyver = str_field(data, "keyver");
    // The identity may have rotated inside api_call; reload before saving so
    // the key is stored against the identity that actually registered it.
    if let Some(current) = Device::load() {
        device = current;
    }
    device.chapter_key_hex = Some(crypto::hex_encode(&key));
    device.chapter_keyver = keyver.clone();
    device.save();
    Ok((key, keyver))
}

fn fetch_chapter_content(book_id: &str, item_id: &str) -> Result<Value> {
    // Two rounds: the second re-registers the chapter key if the first
    // round's key_version does not match or decryption fails.
    for round in 0..2 {
        let (key, keyver) = chapter_key_bytes(round > 0)?;
        let v = api_call(
            "/reader/batch_full/v",
            &[
                ("item_ids", item_id),
                ("book_id", book_id),
                ("novel_text_type", "1"),
                ("req_type", "1"),
            ],
            None,
        )?;
        check_code(&v)?;
        let data = v
            .get("data")
            .ok_or_else(|| error!("番茄漫画章节响应格式已变更"))?;
        let entry = match data {
            Value::Array(items) => items.first(),
            Value::Object(map) => map
                .get(item_id)
                .or_else(|| map.values().next()),
            _ => None,
        }
        .ok_or_else(|| error!("番茄漫画未返回章节内容"))?;
        if let Some(entry_code) = entry.get("code").and_then(Value::as_i64) {
            if entry_code != 0 && round == 0 {
                continue;
            }
        }
        let entry_keyver = str_field(entry, "key_version");
        if let (Some(expected), Some(actual)) = (&keyver, &entry_keyver) {
            if expected != actual && round == 0 {
                continue;
            }
        }
        let content = str_field(entry, "content")
            .ok_or_else(|| error!("番茄漫画章节内容为空"))?;
        if content == "Invalid" && round == 0 {
            continue;
        }
        let compress_status = entry
            .get("compress_status")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        match crypto::decrypt_chapter(&content, &key, compress_status) {
            Some(plain) => {
                return serde_json::from_slice::<Value>(&plain)
                    .map_err(|_| error!("番茄漫画章节内容解析失败"));
            }
            None if round == 0 => continue,
            None => bail!("番茄漫画章节内容解密失败"),
        }
    }
    bail!("番茄漫画章节内容获取失败")
}

// ---------- Source ----------

impl Source for Fanqie {
    fn new() -> Self {
        Self
    }

    fn get_search_manga_list(
        &self,
        query: Option<String>,
        page: i32,
        _filters: Vec<FilterValue>,
    ) -> Result<MangaPageResult> {
        let Some(query) = query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
        else {
            return self.get_manga_list(Listing::default(), page);
        };
        if let Some(book_id) = extract_id(query).filter(|_| {
            query
                .chars()
                .all(|c| c.is_ascii_digit() || "/:?=&._-".contains(c))
                && query.contains("fanqienovel")
        }) {
            if page > 1 {
                return Ok(MangaPageResult::default());
            }
            let manga = Manga {
                key: manga_key(&book_id),
                ..Default::default()
            };
            return Ok(MangaPageResult {
                entries: vec![self.get_manga_update(manga, true, false)?],
                has_next_page: false,
            });
        }
        search_manga(query, page)
    }

    fn get_manga_update(&self, mut manga: Manga, details: bool, chapters: bool) -> Result<Manga> {
        if !details && !chapters {
            return Ok(manga);
        }
        let book_id = extract_id(&manga.key)
            .ok_or_else(|| error!("番茄漫画作品链接无效"))?;
        manga.key = manga_key(&book_id);
        manga.url = Some(manga_key(&book_id));
        let v = directory(&book_id)?;
        if details {
            let book = v
                .get("data")
                .and_then(|d| d.get("book_info"))
                .ok_or_else(|| error!("番茄漫画未返回作品详情"))?;
            if let Some(full) = manga_from_book(book) {
                if !full.title.is_empty() {
                    manga.title = full.title;
                }
                manga.cover = full.cover.or(manga.cover.take());
                manga.authors = full.authors.or(manga.authors.take());
                manga.description = full.description.or(manga.description.take());
                manga.tags = full.tags.or(manga.tags.take());
                manga.status = full.status;
            }
            if manga.title.is_empty() {
                bail!("番茄漫画未返回作品标题");
            }
            manga.content_rating = ContentRating::Safe;
            manga.viewer = Viewer::Webtoon;
        }
        if chapters {
            let list = chapters_from_directory(&v, &book_id);
            if list.is_empty() {
                bail!("番茄漫画未返回章节列表");
            }
            manga.chapters = Some(list);
        }
        Ok(manga)
    }

    fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
        let (book_id, item_id) = parse_chapter_key(&chapter.key, &manga)
            .ok_or_else(|| error!("番茄漫画章节链接无效"))?;
        let content = fetch_chapter_content(&book_id, &item_id)?;
        let encrypt = content
            .get("encrypt")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let encrypt_key = if encrypt {
            str_field(&content, "encrypt_key")
                .ok_or_else(|| error!("番茄漫画未返回图片解密密钥"))?
        } else {
            String::new()
        };
        let pics = content
            .get("picInfos")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .or_else(|| content.get("lowPicInfos").and_then(Value::as_array))
            .ok_or_else(|| error!("番茄漫画未返回正文图片"))?;
        let mut pages = Vec::with_capacity(pics.len());
        for pic in pics {
            let Some(url) = str_field(pic, "picUrl") else {
                continue;
            };
            let mut context: PageContext = HashMap::new();
            if !encrypt_key.is_empty() {
                context.insert("encrypt_key".into(), encrypt_key.clone());
            }
            pages.push(Page {
                content: PageContent::url_context(url, context),
                ..Default::default()
            });
        }
        if pages.is_empty() {
            bail!("番茄漫画未返回正文图片");
        }
        Ok(pages)
    }
}

impl ListingProvider for Fanqie {
    fn get_manga_list(&self, _listing: Listing, page: i32) -> Result<MangaPageResult> {
        // No verified listing endpoint in the recipe; the manga search tab
        // with an empty query is the closest available surface.
        search_manga("", page)
    }
}

impl DeepLinkHandler for Fanqie {
    fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
        Ok(extract_id(&url).map(|book_id| DeepLinkResult::Manga {
            key: manga_key(&book_id),
        }))
    }
}

impl ImageRequestProvider for Fanqie {
    fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            bail!("番茄漫画图片地址无效");
        }
        Ok(Request::get(&url)?.header("User-Agent", "com.dragon.read"))
    }
}

impl PageImageProcessor for Fanqie {
    fn process_page_image(
        &self,
        response: ImageResponse,
        context: Option<PageContext>,
    ) -> Result<ImageRef> {
        let Some(encrypt_key) = context
            .as_ref()
            .and_then(|c| c.get("encrypt_key"))
            .filter(|k| !k.is_empty())
        else {
            return Ok(response.image);
        };
        let data = response.image.data();
        if data.is_empty() {
            bail!("番茄漫画图片下载失败");
        }
        // Already-decoded images (e.g. cached plaintext) pass through.
        if data.starts_with(&[0xff, 0xd8]) || data.starts_with(b"\x89PNG") {
            return Ok(response.image);
        }
        let decrypted = crypto::decrypt_image(&data, encrypt_key)
            .ok_or_else(|| error!("番茄漫画图片解密失败"))?;
        Ok(ImageRef::new(&decrypted))
    }
}

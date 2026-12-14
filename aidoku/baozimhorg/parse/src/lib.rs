#![cfg_attr(not(test), no_std)]
extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde_json::Value;

pub const BASE: &str = "https://baozimh.org";
const IMAGE_PREFIX: &str = "J7r";
const IMAGE_INNER: &str = "kD";
const IMAGE_SPLIT: &str = "W4s";
const IMAGE_SUFFIX: &str = "nQ";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedManga {
    pub slug: String,
    pub title: String,
    pub cover: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<ListedManga>,
    pub has_next_page: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishStatus {
    Unknown,
    Ongoing,
    Completed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MangaDetails {
    pub title: String,
    pub cover: Option<String>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub status: PublishStatus,
    pub mid: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedChapter {
    pub url: String,
    pub title: String,
    pub number: Option<f32>,
}

pub fn manga_slug(url: &str) -> Option<&str> {
    let path = site_path(url)?;
    let rest = path.strip_prefix("/manga/")?;
    let slug = rest.split('/').next()?;
    (!slug.is_empty()).then_some(slug)
}

pub fn chapter_params(url: &str) -> Option<(&str, &str)> {
    let query = url.split_once('?')?.1.split('#').next()?;
    let mut mid = None;
    let mut chapter = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if value.is_empty() {
            continue;
        }
        if key == "m" {
            mid = Some(value);
        } else if key == "c" {
            chapter = Some(value);
        }
    }
    Some((mid?, chapter?))
}

pub fn parse_listing(html: &str, page: i32) -> Listing {
    let page = page.max(1);
    let mut entries = Vec::new();
    let mut has_next_page = false;
    for anchor in anchors(html) {
        if let Some(number) = page_number(&anchor.href) {
            if number > page && !anchor.disabled {
                has_next_page = true;
            }
        }
        let Some(slug) = manga_path_slug(&anchor.href) else {
            continue;
        };
        if entries.iter().any(|item: &ListedManga| item.slug == slug) {
            continue;
        }
        let Some(title) = anchor_title(&anchor.opening, &anchor.inner, &slug) else {
            continue;
        };
        entries.push(ListedManga {
            slug,
            title,
            cover: anchor_cover(&anchor.inner),
        });
    }
    Listing {
        entries,
        has_next_page,
    }
}

pub fn parse_details(html: &str) -> MangaDetails {
    let h1 = first_element(html, "h1");
    let title = h1.as_deref().map(direct_text).unwrap_or_default();
    let status = h1
        .as_deref()
        .and_then(|inner| element_with_name(inner, "span"))
        .map(|inner| publish_status(&text_content(&inner)))
        .unwrap_or(PublishStatus::Unknown);
    let description = element_with_class(html, "p", "line-clamp-4")
        .map(|inner| text_content(&inner))
        .filter(|text| !text.is_empty())
        .or_else(|| meta_content(html, "name", "description"));
    MangaDetails {
        title,
        // `og:image` is not a CSS type selector: the colon starts a pseudo-class,
        // so the previous Aidoku build matched nothing and left the detail cover blank.
        cover: meta_content(html, "property", "og:image")
            .filter(|url| usable_cover(url))
            .or_else(|| eager_cover(html)),
        authors: link_texts(html, "/manga-author/", |_| true),
        description,
        tags: link_texts(html, "/manga-genre/", genre_href_ok),
        status,
        mid: parse_mid(html),
    }
}

pub fn parse_chapters(json: &str) -> Option<Vec<ParsedChapter>> {
    let value: Value = serde_json::from_str(json).ok()?;
    if json_str(value.get("code")) != "200" {
        return None;
    }
    let data = value.get("data")?;
    let slug = json_str(data.get("slug"));
    let id = {
        let id = json_str(data.get("id"));
        if id.is_empty() {
            json_str(data.get("mid"))
        } else {
            id
        }
    };
    if slug.is_empty() || id.is_empty() {
        return None;
    }
    let chapters = data.get("chapters")?.as_array()?;
    let mut parsed = Vec::new();
    for chapter in chapters {
        let attributes = chapter.get("attributes");
        let chapter_id = json_str(chapter.get("id"));
        if chapter_id.is_empty() {
            continue;
        }
        let chapter_slug = json_str(attributes.and_then(|item| item.get("slug")));
        let chapter_slug = if chapter_slug.is_empty() {
            chapter_id.clone()
        } else {
            chapter_slug
        };
        let title = json_str(attributes.and_then(|item| item.get("title")));
        let number = attributes
            .and_then(|item| item.get("order"))
            .and_then(json_f32);
        parsed.push(ParsedChapter {
            url: format!(
                "{BASE}/manga/{}/{}?m={}&c={}",
                path_segment(&slug),
                path_segment(&chapter_slug),
                path_segment(&id),
                path_segment(&chapter_id)
            ),
            title,
            number,
        });
    }
    if parsed.is_empty() {
        return None;
    }
    parsed.sort_by(|left, right| {
        right
            .number
            .unwrap_or(f32::NEG_INFINITY)
            .total_cmp(&left.number.unwrap_or(f32::NEG_INFINITY))
    });
    Some(parsed)
}

pub fn cover_from_manga_json(json: &str) -> Option<String> {
    let value: Value = serde_json::from_str(json).ok()?;
    if json_str(value.get("code")) != "200" {
        return None;
    }
    let cover = json_str(value.get("data")?.get("cover"));
    usable_cover(&cover).then_some(cover)
}

pub fn parse_pages(json: &str) -> Option<Vec<String>> {
    let value: Value = serde_json::from_str(json).ok()?;
    if json_str(value.get("code")) != "200" {
        return None;
    }
    let images = value.get("data")?.get("info")?.get("images")?;
    let line = json_str(images.get("line"));
    let host = if line == "2" {
        "https://c-nd2-1.6wm.top/"
    } else {
        "https://c-nd3-1.6wm.top/"
    };
    let list = match images.get("images")? {
        Value::Array(items) => items.clone(),
        Value::String(encoded) => decode_image_payload(encoded)?,
        _ => return None,
    };
    let mut pages = Vec::new();
    for (index, item) in list.iter().enumerate() {
        let order = item.get("order").and_then(json_i32).unwrap_or(index as i32 + 1);
        let url = match item {
            Value::String(url) => url.clone(),
            _ => json_str(item.get("url")),
        };
        if url.trim().is_empty() {
            continue;
        }
        pages.push((order, index, resolve(host, url.trim())));
    }
    if pages.is_empty() {
        return None;
    }
    pages.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    Some(pages.into_iter().map(|(_, _, url)| url).collect())
}

fn decode_image_payload(encoded: &str) -> Option<Vec<Value>> {
    if !encoded.is_ascii()
        || !encoded.starts_with(IMAGE_PREFIX)
        || !encoded.ends_with(IMAGE_SUFFIX)
    {
        return None;
    }
    let body = &encoded[IMAGE_PREFIX.len()..encoded.len() - IMAGE_SUFFIX.len()];
    let length = body.len().checked_sub(IMAGE_INNER.len() + IMAGE_SPLIT.len())?;
    if length == 0 {
        return None;
    }
    let tail = length / 3;
    let rest = length - tail;
    let head = rest / 2;
    let middle = rest - head;
    if &body[head..head + IMAGE_INNER.len()] != IMAGE_INNER {
        return None;
    }
    let split_at = IMAGE_INNER.len() + head + middle;
    if &body[split_at..split_at + IMAGE_SPLIT.len()] != IMAGE_SPLIT {
        return None;
    }
    let mut shuffled = String::new();
    shuffled.push_str(&body[body.len() - tail..]);
    shuffled.push_str(&body[..head]);
    shuffled.push_str(&body[IMAGE_INNER.len() + head..IMAGE_INNER.len() + head + middle]);
    let bytes = shuffled.into_bytes();
    let mut joined = String::new();
    let mut offset = 0;
    let mut index = 0;
    while offset < bytes.len() {
        let end = (offset + 7).min(bytes.len());
        let chunk = &bytes[offset..end];
        if index % 2 == 1 {
            for byte in chunk.iter().rev() {
                joined.push(*byte as char);
            }
        } else {
            joined.push_str(core::str::from_utf8(chunk).ok()?);
        }
        index += 1;
        offset = end;
    }
    let decoded = base64_decode(&translate_alphabet(&joined))?;
    let text = core::str::from_utf8(&decoded).ok()?;
    serde_json::from_str::<Value>(text).ok()?.as_array().cloned()
}

fn translate_alphabet(input: &str) -> String {
    const SRC: &[u8] = b"_-9876543210abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const DST: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if let Some(index) = SRC.iter().position(|item| *item == byte) {
            out.push(DST[index] as char);
        } else {
            out.push(byte as char);
        }
    }
    out
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let filtered: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace() && *byte != b'=')
        .collect();
    if filtered.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::new();
    let mut index = 0;
    while index < filtered.len() {
        let width = (filtered.len() - index).min(4);
        if width < 2 {
            return None;
        }
        let mut values = [0u8; 4];
        for slot in 0..width {
            values[slot] = value(filtered[index + slot])?;
        }
        out.push((values[0] << 2) | (values[1] >> 4));
        if width > 2 {
            out.push((values[1] << 4) | (values[2] >> 2));
        }
        if width > 3 {
            out.push((values[2] << 6) | values[3]);
        }
        index += width;
    }
    Some(out)
}

fn json_str(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

fn json_f32(value: &Value) -> Option<f32> {
    match value {
        Value::Number(number) => number.as_f64().map(|number| number as f32),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

fn json_i32(value: &Value) -> Option<i32> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .and_then(|number| i32::try_from(number).ok())
            .or_else(|| number.as_f64().map(|number| number as i32)),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

fn site_path(url: &str) -> Option<&str> {
    let url = url.trim();
    if url.starts_with('/') {
        return Some(url.split(['?', '#']).next()?);
    }
    let rest = url.split_once("://")?.1;
    let slash = rest.find('/').unwrap_or(rest.len());
    let host = rest[..slash].rsplit('@').next()?.split(':').next()?;
    if host != "baozimh.org" && host != "www.baozimh.org" {
        return None;
    }
    if slash == rest.len() {
        return None;
    }
    Some(rest[slash..].split(['?', '#']).next()?)
}

fn manga_path_slug(href: &str) -> Option<String> {
    let path = site_path(href).or_else(|| href.trim().split(['?', '#']).next())?;
    let path = if path.starts_with('/') {
        path
    } else if let Some(slug) = manga_slug(href) {
        return Some(slug.to_string());
    } else {
        return None;
    };
    let rest = path.strip_prefix("/manga/")?;
    let slug = rest.split('/').next()?;
    if slug.is_empty() || rest.trim_end_matches('/') != slug {
        return None;
    }
    Some(slug.to_string())
}

struct Anchor {
    href: String,
    opening: String,
    inner: String,
    disabled: bool,
}

fn anchors(html: &str) -> Vec<Anchor> {
    let mut found = Vec::new();
    let mut index = 0;
    let bytes = html.as_bytes();
    while index < bytes.len() {
        if !html.is_char_boundary(index) {
            index += 1;
            continue;
        }
        if html[index..].starts_with("<!--") {
            index = html[index + 4..]
                .find("-->")
                .map(|end| index + 4 + end + 3)
                .unwrap_or(html.len());
            continue;
        }
        if !html[index..].starts_with('<') {
            index += 1;
            continue;
        }
        let Some(tag) = opening_tag(&html[index..]) else {
            index += 1;
            continue;
        };
        let name = tag_name(tag);
        if name == "script" || name == "style" {
            let close = format!("</{name}");
            index = html[index + tag.len()..]
                .find(&close)
                .map(|end| index + tag.len() + end)
                .unwrap_or(html.len());
            continue;
        }
        if name == "a" {
            if let Some(href) = attr(tag, "href") {
                let opening = tag.to_string();
                let inner = element_inner(&html[index..], "a").unwrap_or_default();
                found.push(Anchor {
                    href: unescape(href),
                    opening,
                    inner: inner.to_string(),
                    disabled: anchor_disabled(tag),
                });
            }
        }
        index += tag.len().max(1);
    }
    found
}

fn anchor_disabled(tag: &str) -> bool {
    class_tokens(tag).iter().any(|token| token == "disabled")
        || attr(tag, "aria-disabled") == Some("true")
}

fn anchor_title(opening: &str, inner: &str, slug: &str) -> Option<String> {
    if let Some(title) = element_with_class(inner, "", "cardtitle")
        .or_else(|| element_with_class(inner, "", "slicardtitle"))
    {
        let title = text_content(&title);
        if !title.is_empty() {
            return Some(title);
        }
    }
    for name in ["h2", "h3", "h4"] {
        if let Some(title) = element_with_name(inner, name) {
            let title = text_content(&title);
            if !title.is_empty() {
                return Some(title);
            }
        }
    }
    if let Some(title) = attr(opening, "title") {
        let title = text_content(&unescape(title));
        if !title.is_empty() {
            return Some(title);
        }
    }
    for tag in tags_named(inner, "img") {
        if let Some(alt) = attr(tag, "alt") {
            let alt = text_content(&unescape(alt));
            if !alt.is_empty() && alt != slug {
                return Some(alt);
            }
        }
    }
    None
}

fn anchor_cover(inner: &str) -> Option<String> {
    for tag in tags_named(inner, "img") {
        if let Some(url) = image_from_tag(tag) {
            return Some(url);
        }
    }
    None
}

fn image_from_tag(tag: &str) -> Option<String> {
    for name in ["data-original", "data-src", "data-lazy-src", "src"] {
        if let Some(value) = attr(tag, name) {
            let value = unescape(value);
            if value.starts_with("http://") || value.starts_with("https://") {
                if usable_cover(&value) {
                    return Some(value);
                }
            } else if value.starts_with('/') && usable_cover(&value) {
                return Some(resolve(&format!("{BASE}/"), &value));
            }
        }
    }
    let style = attr(tag, "style")?;
    let start = style.find("url(")? + 4;
    let rest = style[start..].trim_start().trim_start_matches(['\'', '"']);
    let end = rest.find(|ch: char| matches!(ch, ')' | '\'' | '"' | ' '))?;
    let url = unescape(rest[..end].trim());
    usable_cover(&url).then(|| resolve(&format!("{BASE}/"), &url))
}

fn eager_cover(html: &str) -> Option<String> {
    for tag in tags_named(html, "img") {
        if attr(tag, "loading") != Some("eager") {
            continue;
        }
        if !class_tokens(tag).iter().any(|token| token == "object-cover") {
            continue;
        }
        if let Some(url) = image_from_tag(tag) {
            return Some(url);
        }
    }
    None
}

fn usable_cover(url: &str) -> bool {
    let url = url.trim();
    if url.is_empty() {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    if ["default_cover", "apple-touch", "apple-icon", "/logo", "social_home", "/pwa-", "favicon"]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return false;
    }
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with('/')
}

fn page_number(href: &str) -> Option<i32> {
    let path = href.split(['?', '#']).next()?;
    if let Some(tail) = path.rsplit_once("/page/") {
        let number = tail.1.trim_end_matches('/');
        if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) {
            return number.parse().ok();
        }
    }
    let query = href.split_once('?')?.1.split('#').next()?;
    for pair in query.split('&') {
        let Some(value) = pair.strip_prefix("page=") else {
            continue;
        };
        if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
            return value.parse().ok();
        }
    }
    None
}

fn link_texts(html: &str, marker: &str, keep: impl Fn(&str) -> bool) -> Vec<String> {
    let mut texts = Vec::new();
    for anchor in anchors(html) {
        if !anchor.href.contains(marker) || !keep(&anchor.href) {
            continue;
        }
        let text = text_content(&anchor.inner)
            .trim_matches(|ch: char| ch == ',' || ch.is_whitespace())
            .to_string();
        if text.is_empty() || texts.iter().any(|item: &String| item == &text) {
            continue;
        }
        texts.push(text);
    }
    texts
}

fn genre_href_ok(href: &str) -> bool {
    let path = href.split(['?', '#']).next().unwrap_or(href);
    !path.trim_end_matches('/').ends_with("/hots")
}

pub fn parse_mid(html: &str) -> Option<String> {
    let mut index = 0;
    while index < html.len() {
        let Some(start) = html[index..].find('<') else {
            break;
        };
        let at = index + start;
        let Some(tag) = opening_tag(&html[at..]) else {
            index = at + 1;
            continue;
        };
        if let Some(mid) = attr(tag, "data-mid") {
            let mid = unescape(mid).trim().to_string();
            if !mid.is_empty() {
                return Some(mid);
            }
        }
        index = at + tag.len().max(1);
    }
    None
}

fn meta_content(html: &str, key: &str, expected: &str) -> Option<String> {
    for tag in tags_named(html, "meta") {
        if attr(tag, key) == Some(expected) {
            let content = unescape(attr(tag, "content")?).trim().to_string();
            if !content.is_empty() {
                return Some(content);
            }
        }
    }
    None
}

fn publish_status(text: &str) -> PublishStatus {
    if text.contains("完结") || text.contains("完結") {
        PublishStatus::Completed
    } else if text.contains("连载") || text.contains("連載") {
        PublishStatus::Ongoing
    } else {
        PublishStatus::Unknown
    }
}

fn first_element(html: &str, name: &str) -> Option<String> {
    element_with_name(html, name)
}

fn element_with_name(html: &str, name: &str) -> Option<String> {
    let mut index = 0;
    while index < html.len() {
        let Some(start) = html[index..].find('<') else {
            break;
        };
        let at = index + start;
        let Some(tag) = opening_tag(&html[at..]) else {
            index = at + 1;
            continue;
        };
        if tag_name(tag) == name {
            return element_inner(&html[at..], name).map(str::to_string);
        }
        index = at + tag.len().max(1);
    }
    None
}

fn element_with_class(html: &str, name: &str, class_name: &str) -> Option<String> {
    let mut index = 0;
    while index < html.len() {
        let Some(start) = html[index..].find('<') else {
            break;
        };
        let at = index + start;
        let Some(tag) = opening_tag(&html[at..]) else {
            index = at + 1;
            continue;
        };
        let tag_name = tag_name(tag);
        if (name.is_empty() || tag_name == name)
            && class_tokens(tag).iter().any(|token| token == class_name)
        {
            return element_inner(&html[at..], tag_name).map(str::to_string);
        }
        index = at + tag.len().max(1);
    }
    None
}

fn tags_named<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    let mut tags = Vec::new();
    let mut index = 0;
    while index < html.len() {
        let Some(start) = html[index..].find('<') else {
            break;
        };
        let at = index + start;
        let Some(tag) = opening_tag(&html[at..]) else {
            index = at + 1;
            continue;
        };
        if tag_name(tag) == name {
            tags.push(tag);
        }
        index = at + tag.len().max(1);
    }
    tags
}

fn opening_tag(html: &str) -> Option<&str> {
    if !html.starts_with('<') || html.starts_with("</") || html.starts_with("<!") {
        return None;
    }
    let bytes = html.as_bytes();
    let mut index = 1;
    let mut quote = 0u8;
    while index < bytes.len() {
        let byte = bytes[index];
        if quote != 0 {
            if byte == quote {
                quote = 0;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = byte;
        } else if byte == b'>' {
            return Some(&html[..=index]);
        }
        index += 1;
    }
    None
}

fn tag_name(tag: &str) -> &str {
    let rest = tag.trim_start_matches('<').trim_start();
    let end = rest
        .find(|ch: char| ch.is_ascii_whitespace() || ch == '>' || ch == '/')
        .unwrap_or(rest.len());
    &rest[..end]
}

fn element_inner<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let tag = opening_tag(html)?;
    if tag.ends_with("/>") {
        return Some("");
    }
    let mut depth = 1usize;
    let mut index = tag.len();
    let open = format!("<{name}");
    let close = format!("</{name}");
    while index < html.len() {
        if !html.is_char_boundary(index) {
            index += 1;
            continue;
        }
        if html[index..].starts_with(&open) {
            let next = html.as_bytes().get(index + open.len()).copied();
            if next.is_some_and(|byte| byte.is_ascii_whitespace() || byte == b'>' || byte == b'/') {
                depth += 1;
                index += open.len();
                continue;
            }
        }
        if html[index..].starts_with(&close) {
            depth -= 1;
            if depth == 0 {
                return Some(&html[tag.len()..index]);
            }
        }
        index += 1;
    }
    None
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || matches!(bytes[index], b'<' | b'>' | b'/') {
            if index < bytes.len() && bytes[index] == b'<' {
                index += 1;
                continue;
            }
            break;
        }
        let start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'>' | b'/')
        {
            index += 1;
        }
        let key = &tag[start..index];
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index >= bytes.len() {
                break;
            }
            let value = if bytes[index] == b'"' || bytes[index] == b'\'' {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                let value = &tag[value_start..index];
                if index < bytes.len() {
                    index += 1;
                }
                value
            } else {
                let value_start = index;
                while index < bytes.len() && !bytes[index].is_ascii_whitespace() && bytes[index] != b'>'
                {
                    index += 1;
                }
                &tag[value_start..index]
            };
            if key.eq_ignore_ascii_case(name) {
                return Some(value);
            }
        } else if key.eq_ignore_ascii_case(name) {
            return Some("");
        }
    }
    None
}

fn class_tokens(tag: &str) -> Vec<String> {
    attr(tag, "class")
        .map(|class| {
            class
                .split_whitespace()
                .map(|token| token.to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn direct_text(inner: &str) -> String {
    let mut text = String::new();
    let mut rest = inner;
    loop {
        let Some(at) = rest.find('<') else {
            text.push_str(rest);
            break;
        };
        text.push_str(&rest[..at]);
        if rest[at..].starts_with("</") {
            break;
        }
        let Some(tag) = opening_tag(&rest[at..]) else {
            break;
        };
        let name = tag_name(tag);
        if tag.ends_with("/>") {
            rest = &rest[at + tag.len()..];
            continue;
        }
        let Some(inner_html) = element_inner(&rest[at..], name) else {
            break;
        };
        let after = &rest[at + tag.len() + inner_html.len()..];
        let close = format!("</{name}");
        let Some(tail) = after.strip_prefix(&close) else {
            break;
        };
        let Some(end) = tail.find('>') else {
            break;
        };
        rest = &tail[end + 1..];
    }
    text_content(&text)
}

fn text_content(inner: &str) -> String {
    let mut raw = String::new();
    let mut in_tag = false;
    for ch in inner.chars() {
        if ch == '<' {
            in_tag = true;
            continue;
        }
        if ch == '>' && in_tag {
            in_tag = false;
            continue;
        }
        if !in_tag {
            raw.push(ch);
        }
    }
    let decoded = unescape(&raw);
    let mut result = String::new();
    let mut pending_space = false;
    for ch in decoded.chars() {
        if ch.is_whitespace() {
            if !result.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                result.push(' ');
                pending_space = false;
            }
            result.push(ch);
        }
    }
    result
}

fn unescape(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let mapped = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some('\u{00a0}'),
            _ => None,
        };
        if let Some(ch) = mapped {
            out.push(ch);
            rest = &rest[end + 1..];
            continue;
        }
        let code = if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            entity.strip_prefix('#').and_then(|digits| digits.parse().ok())
        };
        if let Some(ch) = code.and_then(char::from_u32) {
            out.push(ch);
            rest = &rest[end + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn resolve(base: &str, value: &str) -> String {
    let value = value.trim().replace(' ', "%20");
    if value.starts_with("https://") || value.starts_with("http://") {
        return value;
    }
    if let Some(rest) = value.strip_prefix("//") {
        return format!("https://{rest}");
    }
    if value.starts_with('/') {
        if let Some(scheme) = base.find("://") {
            if let Some(slash) = base[scheme + 3..].find('/') {
                return format!("{}{value}", &base[..scheme + 3 + slash]);
            }
        }
        return format!("{}{value}", base.trim_end_matches('/'));
    }
    format!("{base}{}", value.trim_start_matches("./"))
}

fn path_segment(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAIL: &str = r#"
        <meta property="og:image:width" content="800">
        <meta content="https://c-nc-1.6wm.top/manga/demo/cover.webp" property="og:image">
        <meta name="description" content="meta desc">
        <div data-mid="42"></div>
        <h1> 演示漫画 <span class="badge">连载</span></h1>
        <p class="text-sm line-clamp-4 my-4">简介正文</p>
        <a href="/manga-author/a"> 作者A , </a>
        <a href="/manga-author/b">作者A</a>
        <a href="/manga-genre/kr">韩漫</a>
        <a href="/manga-genre/kr"> 韩漫 , </a>
        <a href="/manga-genre/hots">热门漫画</a>
        <img loading="lazy" class="object-cover" src="https://c-nc-1.6wm.top/other.webp">
    "#;

    #[test]
    fn detail_reads_quoted_og_image_and_distinct_tags() {
        let details = parse_details(DETAIL);
        assert_eq!(details.title, "演示漫画");
        assert_eq!(
            details.cover.as_deref(),
            Some("https://c-nc-1.6wm.top/manga/demo/cover.webp")
        );
        assert_eq!(details.authors, vec!["作者A".to_string()]);
        assert_eq!(details.tags, vec!["韩漫".to_string()]);
        assert_eq!(details.description.as_deref(), Some("简介正文"));
        assert_eq!(details.status, PublishStatus::Ongoing);
        assert_eq!(details.mid.as_deref(), Some("42"));
    }

    #[test]
    fn detail_skips_logo_and_uses_the_eager_cover() {
        let html = r#"
            <meta property="og:image" content="https://baozimh.org/pwa-192x192.png">
            <h1>只有图</h1>
            <img loading="eager" class="object-cover rounded-md" src="https://c-nc-1.6wm.top/real.webp">
            <img loading="lazy" class="object-cover" src="https://c-nc-1.6wm.top/recommend.webp">
        "#;
        let details = parse_details(html);
        assert_eq!(details.cover.as_deref(), Some("https://c-nc-1.6wm.top/real.webp"));
    }

    #[test]
    fn listing_uses_card_title_and_next_page() {
        let html = r#"
            <a href="/manga/demo-1"><img class="card" alt="demo-1" src="https://c-nc-1.6wm.top/a.webp"><h3 class="cardtitle">作品一</h3></a>
            <a href="/manga/demo-1"><h3 class="cardtitle">重复</h3></a>
            <a href="/manga/demo-2" title="属性标题"><img alt="demo-2" src="/covers/b.webp"></a>
            <a class="disabled" href="/hots/page/9">末页</a>
            <a href="/hots/page/2">下一页</a>
        "#;
        let listing = parse_listing(html, 1);
        assert!(listing.has_next_page);
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(listing.entries[0].title, "作品一");
        assert_eq!(
            listing.entries[0].cover.as_deref(),
            Some("https://c-nc-1.6wm.top/a.webp")
        );
        assert_eq!(listing.entries[1].title, "属性标题");
        assert_eq!(
            listing.entries[1].cover.as_deref(),
            Some("https://baozimh.org/covers/b.webp")
        );
        assert!(!parse_listing(html, 9).has_next_page);
    }

    #[test]
    fn paths_and_chapter_query() {
        assert_eq!(
            manga_slug("https://baozimh.org/manga/woduzishengji-duburedicestudio-a04"),
            Some("woduzishengji-duburedicestudio-a04")
        );
        assert_eq!(
            manga_slug("https://baozimh.org/manga/abc/ch?m=6&c=1"),
            Some("abc")
        );
        assert_eq!(
            chapter_params("https://baozimh.org/manga/abc/ch?c=9&m=6"),
            Some(("6", "9"))
        );
        assert!(manga_slug("https://example.com/manga/abc").is_none());
    }

    #[test]
    fn pages_decode_encrypted_images_and_pick_the_line_host() {
        let encoded = "J7rU390BrzmB_A3VLgtwXMn5jM3PkD290MCxqAKwcw3knRTwmJ2K3BPrW4skRGwpR2xcw3lny7G3BjMpvXw3nQ";
        let json = format!(
            r#"{{"code":200,"data":{{"info":{{"images":{{"images":"{encoded}","line":2}}}}}}}}"#
        );
        assert_eq!(
            parse_pages(&json),
            Some(vec![
                "https://c-nd2-1.6wm.top/a.webp".to_string(),
                "https://c-nd2-1.6wm.top/b.webp".to_string()
            ])
        );
        let plain = r#"{"code":200,"data":{"info":{"images":{"images":[{"order":2,"url":"/z.webp"},{"order":1,"url":"/a.webp"}],"line":3}}}}"#;
        assert_eq!(
            parse_pages(plain),
            Some(vec![
                "https://c-nd3-1.6wm.top/a.webp".to_string(),
                "https://c-nd3-1.6wm.top/z.webp".to_string()
            ])
        );
        assert!(parse_pages(r#"{"code":400}"#).is_none());
    }

    #[test]
    fn live_detail_cover_matches_the_blank_page() {
        let path = "/tmp/baozi-org-detail.html";
        if !std::path::Path::new(path).exists() {
            return;
        }
        let html = std::fs::read_to_string(path).unwrap();
        let details = parse_details(&html);
        assert_eq!(details.title, "我独自升级");
        assert_eq!(
            details.cover.as_deref(),
            Some("https://c-nc-1.6wm.top/manga/woduzishengji-duburedicestudio-a04/edEjPcrEp.webp")
        );
        assert_eq!(details.tags, vec!["韩漫".to_string()]);
        assert!(details.authors.iter().any(|author| author.contains("DUBU")));
        assert_eq!(details.authors.len(), 3);
        assert_eq!(details.mid.as_deref(), Some("6"));
        assert!(details.description.unwrap().starts_with("10年前"));
        assert_eq!(details.status, PublishStatus::Unknown);
    }

    #[test]
    fn live_listing_and_chapters() {
        let listing_path = "/tmp/baozi-org-hots.html";
        if std::path::Path::new(listing_path).exists() {
            let html = std::fs::read_to_string(listing_path).unwrap();
            let listing = parse_listing(&html, 1);
            assert!(listing.has_next_page);
            let first = listing
                .entries
                .iter()
                .find(|item| item.title == "武炼巅峰")
                .expect("hots card");
            assert_eq!(first.slug, "wuliandianfeng-pikapi");
            assert!(first.cover.as_deref().unwrap().starts_with("https://c-nc-1.6wm.top/"));
            assert!(listing.entries.iter().any(|item| item.slug == "woduzishengji-duburedicestudio-a04"));
        }
        let manga_path = "/tmp/baozi-org-manga.json";
        if std::path::Path::new(manga_path).exists() {
            let json = std::fs::read_to_string(manga_path).unwrap();
            let chapters = parse_chapters(&json).unwrap();
            assert_eq!(chapters.len(), 210);
            assert_eq!(chapters[0].number, Some(210.0));
            assert_eq!(chapters[0].title, "我独自升级5+6预售开始！");
            assert_eq!(
                chapters[0].url,
                "https://baozimh.org/manga/woduzishengji-duburedicestudio-a04/6-844222-210?m=6&c=1809232"
            );
            assert_eq!(
                cover_from_manga_json(&json).as_deref(),
                Some("https://c-nc-1.6wm.top/manga/woduzishengji-duburedicestudio-a04/edEjPcrEp.webp")
            );
        }
        let pages_path = "/tmp/baozi-org-getinfo.json";
        if std::path::Path::new(pages_path).exists() {
            let json = std::fs::read_to_string(pages_path).unwrap();
            let pages = parse_pages(&json).unwrap();
            assert_eq!(pages.len(), 120);
            assert_eq!(
                pages[0],
                "https://c-nd3-1.6wm.top/kk/woduzishengji-4319/1/NzdiY2M2MWJfMV8x_1.webp"
            );
        }
    }
}

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::collections::BTreeSet;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Publishing state read from the detail page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishStatus {
    Unknown,
    Ongoing,
    Completed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedManga {
    pub slug: String,
    pub title: String,
    pub cover: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MangaDetails {
    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub cover: Option<String>,
    pub tags: Vec<String>,
    pub status: PublishStatus,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedChapter {
    pub comic_id: String,
    pub section: u32,
    pub slot: u32,
    pub title: String,
    pub number: f32,
}

pub fn manga_path(slug: &str) -> String {
    alloc::format!("/comic/{slug}")
}

pub fn chapter_path(comic_id: &str, section: u32, slot: u32) -> String {
    alloc::format!("/comic/chapter/{comic_id}/{section}_{slot}.html")
}

pub fn comic_slug(url: &str) -> Option<&str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let rest = path.split("/comic/").nth(1)?;
    if rest.is_empty() || rest.starts_with("chapter/") {
        return None;
    }
    let slug = rest.split(['/', '.']).next().unwrap_or("");
    (!slug.is_empty()).then_some(slug)
}

pub fn chapter_parts(url: &str) -> Option<(String, u32, u32)> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let rest = path.split("/comic/chapter/").nth(1)?;
    let rest = rest.strip_suffix(".html").unwrap_or(rest);
    let (id, tail) = rest.split_once('/')?;
    let (section, slot) = tail.split_once('_')?;
    if id.is_empty() {
        return None;
    }
    Some((id.to_string(), section.parse().ok()?, slot.parse().ok()?))
}

pub fn parse_manga_list(html: &str) -> Vec<ListedManga> {
    let legacy = parse_legacy_manga_list(html);
    if !legacy.is_empty() {
        return legacy;
    }
    let mut cards = Vec::new();
    let mut seen = BTreeSet::new();
    let mut from = 0;
    while let Some(start) = find_tag(html, from, "a") {
        let Some(end) = tag_end(html, start) else {
            break;
        };
        let tag = &html[start..=end];
        from = end + 1;
        let Some(href) = attr(tag, "href") else {
            continue;
        };
        let path = unescape(href);
        let Some(slug) = comic_slug(&path).map(str::to_string) else {
            continue;
        };
        if !seen.insert(slug.clone()) {
            continue;
        }
        let mut title = attr(tag, "title").map(unescape).unwrap_or_default();
        if title.is_empty() {
            title = slug.clone();
        }
        let window = chars_after(html, from, 1200);
        let cover = first_usable_src(&window, true).or_else(|| first_media_src(&window));
        cards.push(ListedManga { slug, title, cover });
    }
    cards
}

pub fn parse_details(html: &str) -> MangaDetails {
    let title = first_non_blank([
        strip_tags(&h1_title(html)),
        strip_tags(&class_inner(html, "comics-detail__title")),
        meta_content(html, "property", "og:novel:book_name"),
    ]);
    let author = non_empty(strip_tags(&class_inner(html, "comics-detail__author")));
    let description = non_empty(first_non_blank([
        strip_tags(&class_block(html, "comics-detail__desc", "</p>")),
        meta_content(html, "name", "description"),
    ]));
    MangaDetails {
        title,
        author,
        description,
        cover: cover_url(html),
        tags: genres(html),
        status: publish_status(html),
    }
}

pub fn parse_chapters(html: &str) -> Vec<ParsedChapter> {
    let legacy = parse_legacy_chapters(html);
    if !legacy.is_empty() {
        return legacy;
    }
    parse_anchor_chapters(html)
}

pub fn parse_pages(html: &str) -> Vec<String> {
    page_images(html)
}

fn parse_legacy_manga_list(html: &str) -> Vec<ListedManga> {
    let mut mangas = Vec::new();
    let mut seen = BTreeSet::new();
    let mut from = 0;
    while let Some(rel) = html[from..].find("['comic'") {
        let at = from + rel;
        let Some((slug, next)) = quoted_call_arg(html, at + "['comic'".len()) else {
            from = at + "['comic'".len();
            continue;
        };
        from = next;
        if slug.is_empty() || !seen.insert(slug.clone()) {
            continue;
        }
        let window = chars_after(html, next, 900);
        let mut title = attr_in(&window, "title").map(unescape).unwrap_or_default();
        if title.is_empty() {
            title = slug.clone();
        }
        let cover = first_data_src(&window);
        mangas.push(ListedManga { slug, title, cover });
    }
    mangas
}

fn parse_legacy_chapters(html: &str) -> Vec<ParsedChapter> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    let mut from = 0;
    while let Some(rel) = html[from..].find("['chapter'") {
        let at = from + rel;
        let Some((comic_id, section, slot, next)) = chapter_call(html, at) else {
            from = at + "['chapter'".len();
            continue;
        };
        from = next;
        let limit = html[next..]
            .find("['chapter'")
            .map(|index| index.min(600))
            .unwrap_or(600);
        let window = chars_after(html, next, limit);
        let Some(mut label) = span_text_opt(&window) else {
            continue;
        };
        let key = alloc::format!("{section}_{slot}");
        if !seen.insert(key) {
            continue;
        }
        if label.is_empty() {
            label = alloc::format!("第{slot}话");
        }
        found.push(RawChapter {
            comic_id,
            section,
            slot,
            label,
            number: 0.0,
        });
    }
    if found.is_empty() {
        return Vec::new();
    }
    found.sort_by(|left, right| {
        left.section
            .cmp(&right.section)
            .then(left.slot.cmp(&right.slot))
    });
    number_legacy(&mut found);
    found.sort_by(|left, right| {
        right
            .number
            .partial_cmp(&left.number)
            .unwrap_or(core::cmp::Ordering::Equal)
            .then(right.section.cmp(&left.section))
            .then(left.slot.cmp(&right.slot))
    });
    found
        .into_iter()
        .map(|chapter| ParsedChapter {
            comic_id: chapter.comic_id,
            section: chapter.section,
            slot: chapter.slot,
            title: chapter.label,
            number: chapter.number,
        })
        .collect()
}

fn number_legacy(chapters: &mut [RawChapter]) {
    let mut max: f32 = 0.0;
    let mut use_global = false;
    for (index, chapter) in chapters.iter_mut().enumerate() {
        let global = (index + 1) as f32;
        chapter.label = normalize_chapter_label(&chapter.label);
        let extracted = extract_number(&chapter.label);
        if extracted < 0.0 || (extracted <= 1.5 && max >= 5.0) {
            use_global = true;
        } else {
            max = max.max(extracted);
        }
        if use_global {
            chapter.label = alloc::format!("第{global}话 {}", chapter.label);
            chapter.number = global;
        } else {
            chapter.number = extracted;
        }
    }
}

struct RawChapter {
    comic_id: String,
    section: u32,
    slot: u32,
    label: String,
    number: f32,
}

fn parse_anchor_chapters(html: &str) -> Vec<ParsedChapter> {
    let mut chapters = Vec::new();
    let mut seen = BTreeSet::new();
    let mut from = 0;
    while let Some(rel) = html[from..].find("comic_id=") {
        let at = from + rel + "comic_id=".len();
        let Some(anchor) = read_anchor(html, at) else {
            from = at;
            continue;
        };
        from = anchor.resume;
        let Some(mut label) = anchor.label else {
            continue;
        };
        let key = alloc::format!(
            "{}/{}_{}",
            anchor.comic_id, anchor.section, anchor.slot
        );
        if anchor.comic_id.is_empty() || !seen.insert(key) {
            continue;
        }
        if label.is_empty() {
            label = alloc::format!("第{}话", anchor.slot + 1);
        }
        chapters.push(ParsedChapter {
            comic_id: anchor.comic_id,
            section: anchor.section,
            slot: anchor.slot,
            title: label,
            number: (anchor.slot + 1) as f32,
        });
    }
    chapters.sort_by(|left, right| {
        right
            .number
            .partial_cmp(&left.number)
            .unwrap_or(core::cmp::Ordering::Equal)
            .then(right.section.cmp(&left.section))
            .then(right.slot.cmp(&left.slot))
    });
    chapters
}

struct Anchor {
    comic_id: String,
    section: u32,
    slot: u32,
    label: Option<String>,
    resume: usize,
}

fn read_anchor(html: &str, at: usize) -> Option<Anchor> {
    let (comic_id, after_id) = read_until(html, at, |byte| matches!(byte, b'&' | b'"' | b'\''))?;
    let rest = strip_amp(&html[after_id..])?;
    let rest = rest.strip_prefix("section_slot=")?;
    let (section, rest) = take_u32(rest)?;
    let rest = strip_amp(rest)?;
    let rest = rest.strip_prefix("chapter_slot=")?;
    let (slot, rest) = take_u32(rest)?;
    if !rest.starts_with(['"', '\'']) {
        return None;
    }
    let quote_at = html.len() - rest.len();
    let tag_end = html[quote_at..].find('>')? + quote_at;
    let window = chars_after(html, tag_end + 1, 400);
    Some(Anchor {
        comic_id: unescape(&comic_id),
        section,
        slot,
        label: span_text_opt(&window),
        resume: tag_end + 1,
    })
}

fn page_images(html: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut seen = BTreeSet::new();
    let mut from = 0;
    while from < html.len() {
        let img = find_tag(html, from, "img");
        let amp = find_tag(html, from, "amp-img");
        let start = match (img, amp) {
            (Some(img), Some(amp)) => img.min(amp),
            (Some(img), None) => img,
            (None, Some(amp)) => amp,
            (None, None) => break,
        };
        let Some(end) = tag_end(html, start) else {
            break;
        };
        let tag = &html[start..=end];
        from = end + 1;
        let url = attr(tag, "data-src")
            .or_else(|| attr(tag, "src"))
            .map(unescape)
            .unwrap_or_default();
        if !is_page_image(tag, &url) || !seen.insert(url.clone()) {
            continue;
        }
        pages.push(url);
    }
    pages
}

fn is_page_image(tag: &str, url: &str) -> bool {
    if url.is_empty() || url.contains("default_cover") || url.contains("apple-icon") {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    tag.contains("comic-contain__item")
        || lower.contains("/scomic/")
        || lower.contains("bzcdn")
        || lower.contains("baozicdn")
}

fn cover_url(html: &str) -> Option<String> {
    let start = html
        .find("class=\"comics-detail\"")
        .or_else(|| html.find("class=\"de-info"));
    if let Some(start) = start {
        if let Some(url) = first_media_src(&html[start..]) {
            return Some(url);
        }
    }
    background_cover(html).or_else(|| og_image(html))
}

fn first_media_src(html: &str) -> Option<String> {
    for name in ["amp-img", "img"] {
        let mut from = 0;
        while let Some(start) = find_tag(html, from, name) {
            let Some(end) = tag_end(html, start) else {
                break;
            };
            let tag = &html[start..=end];
            from = end + 1;
            if let Some(url) = attr(tag, "src").map(unescape).filter(|url| is_cover(url)) {
                return Some(url);
            }
        }
    }
    None
}

fn first_usable_src(html: &str, data_src_only: bool) -> Option<String> {
    let mut from = 0;
    while let Some(start) = html[from..].find(if data_src_only {
        "data-src=\""
    } else {
        "src=\""
    }) {
        let at = from + start;
        let value_at = at
            + if data_src_only {
                "data-src=\"".len()
            } else {
                "src=\"".len()
            };
        let end = html[value_at..].find('"')? + value_at;
        let url = unescape(&html[value_at..end]);
        if is_cover(&url) {
            return Some(url);
        }
        from = end + 1;
    }
    None
}

fn first_data_src(html: &str) -> Option<String> {
    first_usable_src(html, true)
}

fn background_cover(html: &str) -> Option<String> {
    let at = html.find("de-info__bg\"")?;
    let window = chars_after(html, at, 400);
    let marker = "url('";
    let start = window.find(marker)? + marker.len();
    let end = window[start..].find('\'')? + start;
    let url = unescape(&window[start..end]);
    is_cover(&url).then_some(url)
}

fn og_image(html: &str) -> Option<String> {
    let mut from = 0;
    while let Some(start) = find_tag(html, from, "meta") {
        let Some(end) = tag_end(html, start) else {
            break;
        };
        let tag = &html[start..=end];
        from = end + 1;
        let key = attr(tag, "property").or_else(|| attr(tag, "name"));
        if key.is_some_and(|key| key == "og:image") {
            if let Some(url) = attr(tag, "content").map(unescape).filter(|url| is_cover(url)) {
                return Some(url);
            }
        }
    }
    None
}

fn is_cover(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !lower.contains("default_cover")
        && !lower.contains("apple-icon")
        && !lower.contains("/logo")
        && !lower.contains("social_home")
        && !lower.contains("/pwa-")
}

fn genres(html: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut from = 0;
    while let Some(start) = find_tag(html, from, "span") {
        let Some(end) = tag_end(html, start) else {
            break;
        };
        let tag = &html[start..=end];
        from = end + 1;
        let class = attr(tag, "class").unwrap_or("");
        if !class.split_whitespace().any(|part| part == "tag") {
            continue;
        }
        let close = html[from..].find('<').map(|index| from + index).unwrap_or(html.len());
        let text = unescape(html[from..close].trim());
        if text.is_empty() || is_status_text(&text) || tags.iter().any(|item| item == &text) {
            continue;
        }
        tags.push(text);
    }
    tags
}

fn publish_status(html: &str) -> PublishStatus {
    let mut blob = meta_content(html, "property", "og:novel:status");
    let mut from = 0;
    while let Some(start) = find_tag(html, from, "span") {
        let Some(end) = tag_end(html, start) else {
            break;
        };
        let tag = &html[start..=end];
        from = end + 1;
        if !attr(tag, "class").unwrap_or("").split_whitespace().any(|part| part == "tag") {
            continue;
        }
        let close = html[from..].find('<').map(|index| from + index).unwrap_or(html.len());
        blob.push(' ');
        blob.push_str(html[from..close].trim());
    }
    if blob.contains("完结") || blob.contains("完結") || blob.contains("已完") {
        PublishStatus::Completed
    } else if blob.contains("连载") || blob.contains("連載") {
        PublishStatus::Ongoing
    } else {
        PublishStatus::Unknown
    }
}

fn is_status_text(text: &str) -> bool {
    text.contains("连载")
        || text.contains("連載")
        || text.contains("完结")
        || text.contains("完結")
        || text.contains("已完")
}

fn h1_title(html: &str) -> String {
    let mut from = 0;
    while let Some(start) = find_tag(html, from, "h1") {
        let Some(end) = tag_end(html, start) else {
            break;
        };
        let tag = &html[start..=end];
        from = end + 1;
        if !tag.contains("comics-detail__title") {
            continue;
        }
        let close = html[from..].find("</h1>").map(|index| from + index).unwrap_or(html.len());
        return html[from..close].to_string();
    }
    String::new()
}

fn class_inner(html: &str, class_name: &str) -> String {
    class_block(html, class_name, "<")
}

fn class_block(html: &str, class_name: &str, closer: &str) -> String {
    let mut from = 0;
    while let Some(rel) = html[from..].find("class=\"") {
        let at = from + rel;
        let value_at = at + "class=\"".len();
        let Some(value_end) = html[value_at..].find('"').map(|index| value_at + index) else {
            break;
        };
        let class = &html[value_at..value_end];
        from = value_end + 1;
        if !class.split_whitespace().any(|part| part == class_name)
            && !class.split_whitespace().any(|part| part.starts_with(class_name))
        {
            continue;
        }
        let Some(tag_end) = html[at..].find('>').map(|index| at + index) else {
            continue;
        };
        let content_at = tag_end + 1;
        let close = html[content_at..]
            .find(closer)
            .map(|index| content_at + index)
            .unwrap_or(html.len());
        return html[content_at..close].to_string();
    }
    String::new()
}

fn meta_content(html: &str, attr_name: &str, attr_value: &str) -> String {
    let mut from = 0;
    while let Some(start) = find_tag(html, from, "meta") {
        let Some(end) = tag_end(html, start) else {
            break;
        };
        let tag = &html[start..=end];
        from = end + 1;
        if attr(tag, attr_name).is_some_and(|value| value == attr_value) {
            return attr(tag, "content").map(unescape).unwrap_or_default();
        }
    }
    String::new()
}

fn span_text_opt(html: &str) -> Option<String> {
    let start = find_tag(html, 0, "span")?;
    let end = tag_end(html, start)?;
    let from = end + 1;
    let close = html[from..].find('<').map(|index| from + index).unwrap_or(html.len());
    Some(unescape(html[from..close].trim()))
}

fn attr_in<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let key = alloc::format!("{name}=\"");
    let start = html.find(&key)? + key.len();
    let end = html[start..].find('"')? + start;
    Some(&html[start..end])
}

fn quoted_call_arg(html: &str, at: usize) -> Option<(String, usize)> {
    let rest = html[at..].trim_start_matches([' ', '\t', '\n', '\r', ',']);
    let skipped = html.len() - rest.len();
    let rest = rest.strip_prefix('\'')?;
    let end = rest.find('\'')?;
    Some((unescape(&rest[..end]), skipped + 1 + end + 1))
}

fn chapter_call(html: &str, at: usize) -> Option<(String, u32, u32, usize)> {
    if !html[at..].starts_with("['chapter'") {
        return None;
    }
    let (comic_id, next) = quoted_call_arg(html, at + "['chapter'".len())?;
    let rest = html[next..].trim_start_matches([' ', '\t', '\n', '\r', ',']);
    let (section, rest) = take_u32(rest)?;
    let rest = rest.trim_start_matches([' ', '\t', '\n', '\r', ',']);
    let (slot, rest) = take_u32(rest)?;
    let consumed = html.len() - rest.len();
    Some((comic_id, section, slot, consumed))
}

fn find_tag(html: &str, from: usize, name: &str) -> Option<usize> {
    let bytes = html.as_bytes();
    let name_bytes = name.as_bytes();
    let mut index = from;
    while index + name_bytes.len() + 1 < bytes.len() {
        if bytes[index] == b'<' {
            let mut cursor = index + 1;
            if bytes.get(cursor) == Some(&b'/') {
                index += 1;
                continue;
            }
            if starts_with_ci(&bytes[cursor..], name_bytes) {
                cursor += name_bytes.len();
                let boundary = bytes.get(cursor).copied().unwrap_or(0);
                if matches!(boundary, b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/') {
                    return Some(index);
                }
            }
        }
        index += 1;
    }
    None
}

fn tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut index = start;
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
            return Some(index);
        }
        index += 1;
    }
    None
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let name_bytes = name.as_bytes();
    let mut index = 0;
    while index + name_bytes.len() + 2 < bytes.len() {
        if starts_with_ci(&bytes[index..], name_bytes) {
            let before = if index == 0 { b' ' } else { bytes[index - 1] };
            let after = index + name_bytes.len();
            let boundary = !before.is_ascii_alphanumeric() && before != b'-' && before != b'_';
            if boundary && bytes.get(after) == Some(&b'=') {
                let quote = *bytes.get(after + 1)?;
                if quote == b'"' || quote == b'\'' {
                    let value_at = after + 2;
                    let value_end = tag[value_at..].find(quote as char)? + value_at;
                    return Some(&tag[value_at..value_end]);
                }
            }
        }
        index += 1;
    }
    None
}

fn starts_with_ci(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.len() >= prefix.len()
        && bytes[..prefix.len()]
            .iter()
            .zip(prefix)
            .all(|(left, right)| left.to_ascii_lowercase() == right.to_ascii_lowercase())
}

fn chars_after(html: &str, at: usize, count: usize) -> String {
    html.get(at..)
        .unwrap_or("")
        .chars()
        .take(count)
        .collect()
}

fn read_until(html: &str, at: usize, stop: impl Fn(u8) -> bool) -> Option<(String, usize)> {
    let bytes = html.as_bytes();
    let mut index = at;
    while index < bytes.len() && !stop(bytes[index]) {
        index += 1;
    }
    (index > at).then(|| (html[at..index].to_string(), index))
}

fn strip_amp(text: &str) -> Option<&str> {
    text.strip_prefix("&amp;").or_else(|| text.strip_prefix('&'))
}

fn take_u32(text: &str) -> Option<(u32, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    Some((text[..digits].parse().ok()?, &text[digits..]))
}

fn unescape(text: &str) -> String {
    let text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    text.trim().to_string()
}

fn strip_tags(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for character in text.chars() {
        if character == '<' {
            inside = true;
            out.push(' ');
        } else if character == '>' {
            inside = false;
        } else if !inside {
            out.push(character);
        }
    }
    unescape(&collapse_ws(&out))
}

fn collapse_ws(text: &str) -> String {
    let mut out = String::new();
    let mut pending = false;
    for character in text.chars() {
        if character.is_whitespace() {
            pending = !out.is_empty();
        } else {
            if pending {
                out.push(' ');
            }
            pending = false;
            out.push(character);
        }
    }
    out
}

fn first_non_blank<const N: usize>(values: [String; N]) -> String {
    values
        .into_iter()
        .map(|value| unescape(&value))
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn extract_number(text: &str) -> f32 {
    if let Some(number) = between_chapter_marker(text) {
        return number;
    }
    let trimmed = text.trim_start();
    let digits = trimmed.bytes().take_while(|byte| byte.is_ascii_digit() || *byte == b'.').count();
    if digits == 0 || trimmed.as_bytes()[digits - 1] == b'.' && digits == 1 {
        return -1.0;
    }
    // Only a leading integer or decimal, matching the Java pattern.
    let token = &trimmed[..digits];
    if token.bytes().filter(|byte| *byte == b'.').count() > 1 {
        return -1.0;
    }
    token.parse().unwrap_or(-1.0)
}

fn between_chapter_marker(text: &str) -> Option<f32> {
    let start = text.find('第')?;
    let rest = &text[start + '第'.len_utf8()..];
    let end = rest.find(['话', '話'])?;
    let number = rest[..end].trim();
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.') {
        return None;
    }
    number.parse().ok()
}

fn normalize_chapter_label(text: &str) -> String {
    if text.bytes().any(|byte| byte.is_ascii_digit()) {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('第') {
        out.push_str(&rest[..start]);
        let after = &rest[start + '第'.len_utf8()..];
        let Some(end) = after.find(['话', '話']) else {
            out.push_str(&rest[start..]);
            return out;
        };
        let numeral = &after[..end];
        if (1..=6).contains(&numeral.chars().count()) && numeral.chars().all(is_chinese_number) {
            out.push('第');
            out.push_str(&chinese_to_number(numeral).to_string());
            out.push('话');
            rest = &after[end + after[end..].chars().next().map(char::len_utf8).unwrap_or(0)..];
        } else {
            out.push_str(&rest[start..start + '第'.len_utf8()]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn is_chinese_number(character: char) -> bool {
    matches!(
        character,
        '零' | '〇'
            | '一'
            | '二'
            | '两'
            | '兩'
            | '三'
            | '四'
            | '五'
            | '六'
            | '七'
            | '八'
            | '九'
            | '十'
            | '百'
    )
}

fn chinese_to_number(text: &str) -> i32 {
    let mut total = 0;
    let mut current = 0;
    for character in text.chars() {
        if let Some(digit) = digit(character) {
            current = digit;
            continue;
        }
        let unit = match character {
            '百' => 100,
            '十' => 10,
            _ => 0,
        };
        if unit == 0 {
            continue;
        }
        if current == 0 {
            current = 1;
        }
        total += current * unit;
        current = 0;
    }
    total + current
}

fn digit(character: char) -> Option<i32> {
    Some(match character {
        '零' | '〇' => 0,
        '一' => 1,
        '二' | '两' | '兩' => 2,
        '三' => 3,
        '四' => 4,
        '五' => 5,
        '六' => 6,
        '七' => 7,
        '八' => 8,
        '九' => 9,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW_DETAIL: &str = r#"
        <meta name="og:image" content="https://static-tw.baozimh.com/static/bzmh/img/apple-icon-57x57.png">
        <meta property="og:image" content="https://static-tw.baozimh.com/cover/yirenzhixia-dongmantang.jpg?w=285&amp;h=375&amp;q=100">
        <div class="comics-detail">
          <div class="de-info__bg" style="background-image:url('https://static-tw.baozimh.com/cover/yirenzhixia-dongmantang.jpg?w=285&amp;h=375&amp;q=100');"></div>
          <amp-img src="https://static-tw.baozimh.com/cover/yirenzhixia-dongmantang.jpg?w=285&amp;h=375&amp;q=100">
            <amp-img src="https://static-tw.baozimh.com/cover/default_cover.png"></amp-img>
          </amp-img>
          <h1 class="comics-detail__title">一人之下</h1>
          <div class="comics-detail__author">動漫堂</div>
          <span class="tag">連載中</span>
          <span class="tag">國漫</span>
          <span class="tag">冒險</span>
          <span class="tag">熱血</span>
          <a href="/user/page_direct?comic_id=yirenzhixia-dongmantang&amp;section_slot=0&amp;chapter_slot=827" class="comics-chapters__item"><div><span>787 匯合</span></div></a>
          <a href="/user/page_direct?comic_id=yirenzhixia-dongmantang&amp;section_slot=0&amp;chapter_slot=0" class="comics-chapters__item"><div><span>1.姐姐1</span></div></a>
        </div>
    "#;

    const LEGACY: &str = r##"
        <meta name="og:image" content="https://cdn.example/cover/demo.jpg">
        <h1 class="comics-detail__title">旧页面</h1>
        <h2 class="comics-detail__author">作者甲</h2>
        send_app_msg(['comic', 'demo-slug']);
        <a title="演示作品" href="/comic/demo-slug"><img data-src="https://cdn.example/cover/demo.jpg"></a>
        ['chapter', 'demo-slug', 0, 3]<span>第3话 汇合</span>
        ['chapter', 'demo-slug', 0, 2]<span>第2话</span>
    "##;

    #[test]
    fn new_detail_keeps_title_and_real_cover() {
        let details = parse_details(NEW_DETAIL);
        assert_eq!(details.title, "一人之下");
        assert_eq!(details.author.as_deref(), Some("動漫堂"));
        let cover = details.cover.expect("cover");
        assert!(cover.contains("yirenzhixia-dongmantang.jpg"));
        assert!(cover.contains("w=285&h=375"));
        assert!(!cover.contains("apple-icon"));
        assert!(!cover.contains("default_cover"));
        assert_eq!(details.tags, ["國漫", "冒險", "熱血"]);
        assert_eq!(details.status, PublishStatus::Ongoing);
        let chapters = parse_chapters(NEW_DETAIL);
        assert_eq!(chapters[0].title, "787 匯合");
        assert_eq!(chapters[0].slot, 827);
        assert_eq!(chapters[0].number, 828.0);
        assert!(chapter_path(&chapters[0].comic_id, chapters[0].section, chapters[0].slot).ends_with("/0_827.html"));
        assert_eq!(chapters.last().unwrap().title, "1.姐姐1");
    }

    #[test]
    fn legacy_name_og_image_still_parses() {
        let details = parse_details(LEGACY);
        assert_eq!(details.title, "旧页面");
        assert_eq!(
            details.cover.as_deref(),
            Some("https://cdn.example/cover/demo.jpg")
        );
        let list = parse_manga_list(LEGACY);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].slug, "demo-slug");
        assert_eq!(list[0].title, "演示作品");
        assert!(list[0].cover.as_ref().unwrap().contains("demo.jpg"));
        let chapters = parse_chapters(LEGACY);
        assert_eq!(chapters[0].title, "第3话 汇合");
        assert_eq!(chapters[0].number, 3.0);
    }

    #[test]
    fn cards_skip_placeholder_covers() {
        let html = r#"<a href="/comic/yirenzhixia-dongmantang" title="一人之下" class="comics-card__poster"><amp-img src="https://static-tw.baozimh.com/cover/yirenzhixia-dongmantang.jpg?w=285&amp;h=375"><amp-img src="https://static-tw.baozimh.com/cover/default_cover.png"></amp-img></amp-img></a>"#;
        let list = parse_manga_list(html);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "一人之下");
        assert!(list[0].cover.as_ref().unwrap().contains("yirenzhixia-dongmantang.jpg"));
        assert!(!list[0].cover.as_ref().unwrap().contains("default_cover"));
    }

    #[test]
    fn chapter_pages_use_scomic_images_once() {
        let html = r#"<amp-img class="comic-contain__item" src="https://s2.bzcdn.net/scomic/demo/1.jpg" data-src="https://s2.bzcdn.net/scomic/demo/1.jpg"><img src="https://s2.bzcdn.net/scomic/demo/1.jpg"></amp-img><amp-img class="comic-contain__item" src="https://s2.bzcdn.net/scomic/demo/2.jpg" data-src="https://s2.bzcdn.net/scomic/demo/2.jpg"></amp-img>"#;
        let pages = parse_pages(html);
        assert_eq!(
            pages,
            [
                "https://s2.bzcdn.net/scomic/demo/1.jpg",
                "https://s2.bzcdn.net/scomic/demo/2.jpg"
            ]
        );
    }

    #[test]
    fn slug_accepts_stored_library_key() {
        assert_eq!(
            comic_slug("https://appcn.baozimh.com/baozimhapp/comic/yirenzhixia-dongmantang"),
            Some("yirenzhixia-dongmantang")
        );
        assert_eq!(
            chapter_parts("https://appcn.baozimh.com/baozimhapp/comic/chapter/yirenzhixia-dongmantang/0_827.html").as_ref().map(|(id, section, slot)| (id.as_str(), *section, *slot)),
            Some(("yirenzhixia-dongmantang", 0, 827))
        );
    }

    #[test]
    fn live_webmota_fixture_when_present() {
        let Ok(detail) = std::fs::read_to_string("/tmp/baozi-html/wm-detail.html") else {
            return;
        };
        let details = parse_details(&detail);
        assert_eq!(details.title, "一人之下");
        let cover = details.cover.expect("live cover");
        assert!(cover.contains("yirenzhixia-dongmantang"));
        assert!(!cover.contains("apple-icon"));
        assert!(!cover.contains("default_cover"));
        assert!(details.tags.iter().any(|tag| tag.contains("熱血") || tag.contains("热血")));
        let chapters = parse_chapters(&detail);
        assert!(chapters.len() > 100, "chapters {}", chapters.len());
        assert!(chapters[0].title.contains("匯合") || chapters[0].title.contains("汇合"));
        assert!(chapter_path(&chapters[0].comic_id, chapters[0].section, chapters[0].slot).ends_with("/0_827.html"));
        let chapter = std::fs::read_to_string("/tmp/baozi-html/ch.html").expect("chapter html");
        let pages = parse_pages(&chapter);
        assert!(pages.len() > 5, "pages {}", pages.len());
        assert!(pages[0].contains("/scomic/"));
        let search = std::fs::read_to_string("/tmp/baozi-html/wm-search.html").expect("search");
        let list = parse_manga_list(&search);
        assert!(list.len() > 1);
        assert_eq!(list[0].title, "一人之下");
        assert!(list[0].cover.as_ref().unwrap().starts_with("https://"));
        assert!(!list[0].cover.as_ref().unwrap().contains("default_cover"));
    }
}

#![no_std]

use aidoku::{
    Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, ImageRequestProvider,
    Listing, ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, PageContext,
    Source, Viewer,
    alloc::{
        string::String,
        vec,
        vec::Vec,
    },
    helpers::uri::encode_uri_component,
    imports::{error::Result, net::Request},
    prelude::*,
};
use baozimhorg_parse::{
    PublishStatus, chapter_params, cover_from_manga_json, manga_slug, parse_chapters, parse_details,
    parse_listing, parse_mid, parse_pages,
};

const BASE: &str = "https://baozimh.org";
const API: &str = "https://v2.apikk.top";
const REFERER: &str = "https://baozimh.org/";
const UA: &str = "Mozilla/5.0 (Linux; Android 13) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";

struct BaozimhOrg;

register_source!(
    BaozimhOrg,
    ListingProvider,
    DeepLinkHandler,
    ImageRequestProvider
);

fn request(url: &str) -> Result<Request> {
    Ok(Request::get(url)?
        .header("User-Agent", UA)
        .header("Referer", REFERER)
        .header("Accept-Language", "zh-CN,zh;q=0.9"))
}

fn fetch(url: &str) -> Result<String> {
    let response = request(url)?.send()?;
    let status = response.status_code();
    if status == 403 {
        bail!("包子漫画.org 要求网页访问验证，请用浏览器打开源站后重试");
    }
    if !(200..300).contains(&status) {
        bail!("包子漫画.org 请求失败（HTTP {status}）");
    }
    Ok(response.get_string()?)
}

fn apply_details(manga: &mut Manga, html: &str) -> Result<()> {
    let details = parse_details(html);
    if !details.title.is_empty() {
        manga.title = details.title;
    }
    if manga.title.is_empty() {
        bail!("包子漫画.org 未返回作品标题");
    }
    if let Some(cover) = details.cover {
        manga.cover = Some(cover);
    }
    if !details.authors.is_empty() {
        manga.authors = Some(details.authors);
    }
    if let Some(description) = details.description {
        manga.description = Some(description);
    }
    if !details.tags.is_empty() {
        manga.tags = Some(details.tags);
    }
    manga.status = match details.status {
        PublishStatus::Ongoing => MangaStatus::Ongoing,
        PublishStatus::Completed => MangaStatus::Completed,
        PublishStatus::Unknown => manga.status,
    };
    manga.content_rating = ContentRating::Safe;
    manga.viewer = Viewer::Webtoon;
    Ok(())
}

fn chapters_from(json: &str) -> Result<Vec<Chapter>> {
    let parsed = parse_chapters(json).ok_or_else(|| error!("包子漫画.org 未返回章节列表"))?;
    Ok(parsed
        .into_iter()
        .map(|chapter| Chapter {
            key: chapter.url.clone(),
            title: Some(chapter.title),
            chapter_number: chapter.number,
            url: Some(chapter.url),
            language: Some("zh".into()),
            ..Default::default()
        })
        .collect())
}

fn fill_cover_from_api(manga: &mut Manga, json: &str) {
    if manga.cover.as_deref().is_some_and(|cover| !cover.is_empty()) {
        return;
    }
    if let Some(cover) = cover_from_manga_json(json) {
        manga.cover = Some(cover);
    }
}

fn manga_page(html: &str, page: i32) -> MangaPageResult {
    let parsed = parse_listing(html, page);
    let entries = parsed
        .entries
        .into_iter()
        .map(|item| {
            let url = format!("{BASE}/manga/{}", item.slug);
            Manga {
                key: url.clone(),
                url: Some(url),
                title: item.title,
                cover: item.cover,
                content_rating: ContentRating::Safe,
                viewer: Viewer::Webtoon,
                ..Default::default()
            }
        })
        .collect();
    MangaPageResult {
        entries,
        has_next_page: parsed.has_next_page,
    }
}

impl Source for BaozimhOrg {
    fn new() -> Self {
        Self
    }

    fn get_search_manga_list(
        &self,
        query: Option<String>,
        page: i32,
        _filters: Vec<FilterValue>,
    ) -> Result<MangaPageResult> {
        let Some(query) = query.as_deref().map(str::trim).filter(|query| !query.is_empty()) else {
            return self.get_manga_list(Listing::default(), page);
        };
        if let Some(slug) = manga_slug(query) {
            if page > 1 {
                return Ok(MangaPageResult::default());
            }
            let manga = Manga {
                key: format!("{BASE}/manga/{slug}"),
                ..Default::default()
            };
            return Ok(MangaPageResult {
                entries: vec![self.get_manga_update(manga, true, false)?],
                has_next_page: false,
            });
        }
        let url = format!(
            "{BASE}/s/{}?page={}",
            encode_uri_component(query),
            page.max(1)
        );
        Ok(manga_page(&fetch(&url)?, page.max(1)))
    }

    fn get_manga_update(&self, mut manga: Manga, details: bool, chapters: bool) -> Result<Manga> {
        if !details && !chapters {
            return Ok(manga);
        }
        let slug = manga_slug(&manga.key)
            .or_else(|| manga.url.as_deref().and_then(manga_slug))
            .ok_or_else(|| error!("包子漫画.org 作品链接无效"))?;
        let url = format!("{BASE}/manga/{slug}");
        if manga.key.is_empty() {
            manga.key = url.clone();
        }
        manga.url = Some(url.clone());
        let html = fetch(&url)?;
        if details {
            apply_details(&mut manga, &html)?;
        }
        if chapters || manga.cover.as_deref().is_none_or(|cover| cover.is_empty()) {
            let Some(mid) = parse_mid(&html).filter(|mid| mid.bytes().all(|byte| byte.is_ascii_digit()))
            else {
                if chapters {
                    bail!("作品页未找到漫画 ID");
                }
                return Ok(manga);
            };
            let api = fetch(&format!("{API}/api/manga/get?mid={mid}&mode=all"))?;
            if chapters {
                manga.chapters = Some(chapters_from(&api)?);
            }
            fill_cover_from_api(&mut manga, &api);
        }
        Ok(manga)
    }

    fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
        let (mid, chapter_id) =
            chapter_params(&chapter.key).ok_or_else(|| error!("包子漫画.org 章节链接无效"))?;
        let url = format!(
            "{API}/api/v2/chapter/getinfo?m={}&c={}",
            encode_uri_component(mid),
            encode_uri_component(chapter_id)
        );
        let pages = parse_pages(&fetch(&url)?).ok_or_else(|| error!("包子漫画.org 未返回正文图片"))?;
        Ok(pages
            .into_iter()
            .map(|url| Page {
                content: PageContent::url(url),
                ..Default::default()
            })
            .collect())
    }
}

impl ListingProvider for BaozimhOrg {
    fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
        let page = page.max(1);
        let kind = if listing.id == "latest" { "dayup" } else { "hots" };
        Ok(manga_page(
            &fetch(&format!("{BASE}/{kind}/page/{page}"))?,
            page,
        ))
    }
}

impl DeepLinkHandler for BaozimhOrg {
    fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
        let Some(slug) = manga_slug(&url) else {
            return Ok(None);
        };
        let manga_key = format!("{BASE}/manga/{slug}");
        if chapter_params(&url).is_some() {
            return Ok(Some(DeepLinkResult::Chapter {
                manga_key,
                key: url,
            }));
        }
        Ok(Some(DeepLinkResult::Manga { key: manga_key }))
    }
}

impl ImageRequestProvider for BaozimhOrg {
    fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            bail!("包子漫画.org 图片地址无效");
        }
        request(&url)
    }
}

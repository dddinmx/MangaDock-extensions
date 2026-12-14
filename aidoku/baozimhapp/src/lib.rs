#![no_std]

use aidoku::{
    Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, ImageRequestProvider,
    Listing, ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, PageContext,
    Source, Viewer,
    alloc::{
        string::{String, ToString},
        vec,
        vec::Vec,
    },
    helpers::uri::encode_uri_component,
    imports::{
        error::Result,
        net::Request,
    },
    prelude::*,
};
use baozimh_html::{PublishStatus, chapter_parts, comic_slug, parse_chapters, parse_details, parse_manga_list, parse_pages};

const BASE: &str = "https://appcn.baozimh.com/baozimhapp";
const REFERER: &str = "https://appcn.baozimh.com/";
const UA: &str = "baozimh_android/1.0.31/cn/adset";

struct Baozimh;

register_source!(
    Baozimh,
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
        bail!("包子漫画要求网页访问验证，请用浏览器打开源站后重试");
    }
    if !(200..300).contains(&status) {
        bail!("包子漫画请求失败（HTTP {status}）");
    }
    Ok(response.get_string()?)
}

fn absolute(path: &str) -> String {
    if path.starts_with("https://") || path.starts_with("http://") {
        path.to_string()
    } else if path.starts_with('/') {
        format!("{BASE}{path}")
    } else {
        format!("{BASE}/{path}")
    }
}

fn apply_details(manga: &mut Manga, html: &str) -> Result<()> {
    let details = parse_details(html);
    if !details.title.is_empty() {
        manga.title = details.title;
    }
    if manga.title.is_empty() {
        bail!("包子漫画未返回作品标题");
    }
    manga.cover = details.cover.or(manga.cover.take());
    if let Some(author) = details.author {
        manga.authors = Some(vec![author]);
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

fn chapters_from(html: &str) -> Result<Vec<Chapter>> {
    let parsed = parse_chapters(html);
    if parsed.is_empty() {
        bail!("包子漫画未返回章节列表");
    }
    Ok(parsed
        .into_iter()
        .map(|chapter| {
            let path = baozimh_html::chapter_path(&chapter.comic_id, chapter.section, chapter.slot);
            let url = absolute(&path);
            Chapter {
                key: url.clone(),
                title: Some(chapter.title),
                chapter_number: Some(chapter.number),
                url: Some(url),
                language: Some("zh".into()),
                ..Default::default()
            }
        })
        .collect())
}

impl Source for Baozimh {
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
        if page > 1 {
            return Ok(MangaPageResult::default());
        }
        if let Some(slug) = comic_slug(query) {
            let manga = Manga {
                key: absolute(&baozimh_html::manga_path(slug)),
                ..Default::default()
            };
            return Ok(MangaPageResult {
                entries: vec![self.get_manga_update(manga, true, false)?],
                has_next_page: false,
            });
        }
        let url = format!("{BASE}/search?q={}", encode_uri_component(query));
        Ok(manga_page(&fetch(&url)?))
    }

    fn get_manga_update(&self, mut manga: Manga, details: bool, chapters: bool) -> Result<Manga> {
        if !details && !chapters {
            return Ok(manga);
        }
        let slug = comic_slug(&manga.key).ok_or_else(|| error!("包子漫画作品链接无效"))?;
        let url = absolute(&baozimh_html::manga_path(slug));
        if manga.key.is_empty() {
            manga.key = url.clone();
        }
        manga.url = Some(url.clone());
        let html = fetch(&url)?;
        if details {
            apply_details(&mut manga, &html)?;
        }
        if chapters {
            manga.chapters = Some(chapters_from(&html)?);
        }
        Ok(manga)
    }

    fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
        let (id, section, slot) = chapter_parts(&chapter.key).ok_or_else(|| error!("包子漫画章节链接无效"))?;
        let url = absolute(&baozimh_html::chapter_path(&id, section, slot));
        let pages = parse_pages(&fetch(&url)?);
        if pages.is_empty() {
            bail!("包子漫画未返回正文图片");
        }
        Ok(pages
            .into_iter()
            .map(|url| Page {
                content: PageContent::url(url),
                ..Default::default()
            })
            .collect())
    }
}

impl ListingProvider for Baozimh {
    fn get_manga_list(&self, _listing: Listing, page: i32) -> Result<MangaPageResult> {
        if page > 1 {
            return Ok(MangaPageResult::default());
        }
        Ok(manga_page(&fetch(&format!("{BASE}/homepage"))?))
    }
}

impl DeepLinkHandler for Baozimh {
    fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
        if let Some((id, section, slot)) = chapter_parts(&url) {
            let key = absolute(&baozimh_html::chapter_path(&id, section, slot));
            return Ok(Some(DeepLinkResult::Chapter {
                manga_key: absolute(&baozimh_html::manga_path(&id)),
                key,
            }));
        }
        Ok(comic_slug(&url).map(|slug| DeepLinkResult::Manga {
            key: absolute(&baozimh_html::manga_path(slug)),
        }))
    }
}

impl ImageRequestProvider for Baozimh {
    fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            bail!("包子漫画图片地址无效");
        }
        request(&url)
    }
}

fn manga_page(html: &str) -> MangaPageResult {
    let entries = parse_manga_list(html)
        .into_iter()
        .map(|item| {
            let url = absolute(&baozimh_html::manga_path(&item.slug));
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
        has_next_page: false,
    }
}

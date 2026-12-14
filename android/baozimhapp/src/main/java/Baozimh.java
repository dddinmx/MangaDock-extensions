package eu.kanade.tachiyomi.extension.zh.mangadockbaozimhapp;

import android.net.Uri;
import eu.kanade.tachiyomi.source.model.FilterList;
import eu.kanade.tachiyomi.source.model.MangasPage;
import eu.kanade.tachiyomi.source.model.Page;
import eu.kanade.tachiyomi.source.model.SChapter;
import eu.kanade.tachiyomi.source.model.SManga;
import eu.kanade.tachiyomi.source.online.HttpSource;
import java.net.URLEncoder;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import okhttp3.Headers;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;

/**
 * 包子漫画 App 页（appcn.baozimh.com/baozimhapp，镜像站同一套详情 HTML）。
 *
 * 详情页封面在 amp-img / property=og:image 上。旧解析只认 name=og:image，
 * 匹配失败后把空字符串写回 thumbnail，列表里已经有的封面和书名会被清掉。
 */
public class Baozimh extends HttpSource {
    static final long SOURCE_ID = 8960219712623152374L;
    private static final String BASE = "https://appcn.baozimh.com/baozimhapp";
    private static final String REFERER = "https://appcn.baozimh.com/";
    private static final String UA = "baozimh_android/1.0.31/cn/adset";

    private static final Pattern COMIC_MSG = Pattern.compile("\\['comic',\\s*'([^']+)'\\]");
    private static final Pattern CHAPTER_MSG = Pattern.compile(
            "\\['chapter',\\s*'([^']+)',\\s*(\\d+),\\s*(\\d+)\\]");
    private static final Pattern TITLE_ATTR = Pattern.compile("title=\"([^\"]*)\"");
    private static final Pattern DATA_SRC = Pattern.compile("data-src=\"([^\"]+)\"");
    private static final Pattern CARD = Pattern.compile(
            "<a\\b(?=[^>]*\\bhref=\"(/comic/(?!chapter/)[^\"]+)\")(?=[^>]*\\btitle=\"([^\"]*)\")[^>]*>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern H1_TITLE = Pattern.compile(
            "<h1[^>]*comics-detail__title[^>]*>(.*?)</h1>",
            Pattern.DOTALL | Pattern.CASE_INSENSITIVE);
    private static final Pattern TITLE_CLASS = Pattern.compile(
            "class=\"[^\"]*comics-detail__title[^\"]*\"[^>]*>(.*?)</",
            Pattern.DOTALL | Pattern.CASE_INSENSITIVE);
    private static final Pattern BOOK_NAME = Pattern.compile(
            "<meta[^>]+property=\"og:novel:book_name\"[^>]+content=\"([^\"]*)\"",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern AUTHOR = Pattern.compile(
            "class=\"[^\"]*comics-detail__author[^\"]*\"[^>]*>(.*?)</",
            Pattern.DOTALL | Pattern.CASE_INSENSITIVE);
    private static final Pattern DESC = Pattern.compile(
            "class=\"[^\"]*comics-detail__desc[^\"]*\"[^>]*>(.*?)</p>",
            Pattern.DOTALL | Pattern.CASE_INSENSITIVE);
    private static final Pattern META_DESC = Pattern.compile(
            "<meta[^>]+name=\"description\"[^>]+content=\"([^\"]*)\"",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern OG_STATUS = Pattern.compile(
            "<meta[^>]+property=\"og:novel:status\"[^>]+content=\"([^\"]*)\"",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern OG_IMAGE = Pattern.compile(
            "<meta[^>]+(?:property|name)=\"og:image\"[^>]+content=\"([^\"]*)\"",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern TAG = Pattern.compile(
            "<span[^>]*class=\"[^\"]*\\btag\\b[^\"]*\"[^>]*>(.*?)</span>",
            Pattern.DOTALL | Pattern.CASE_INSENSITIVE);
    private static final Pattern MEDIA = Pattern.compile(
            "<(?:amp-img|img)\\b[^>]*\\bsrc=\"([^\"]+)\"[^>]*>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern BG_COVER = Pattern.compile(
            "de-info__bg\"[^>]*style=\"[^\"]*url\\('([^']+)'\\)",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern CHAPTER_LINK = Pattern.compile(
            "comic_id=([^&\"']+)&(?:amp;)?section_slot=(\\d+)&(?:amp;)?chapter_slot=(\\d+)\"[^>]*>"
                    + "[\\s\\S]{0,400}?<span[^>]*>([^<]*)</span>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern SPAN_TEXT = Pattern.compile("<span[^>]*>([^<]{1,80})</span>");
    private static final Pattern IMG_TAG = Pattern.compile("<img\\b[^>]*>", Pattern.CASE_INSENSITIVE);
    private static final Pattern DIGITS = Pattern.compile("(\\d+(?:\\.\\d+)?)");
    private static final Pattern CHINESE_CHAPTER = Pattern.compile("第([零〇一二三四五六七八九十百两兩]{1,6})[话話]");
    private static final Pattern CHAPTER_NUM = Pattern.compile("第\\s*(\\d+(?:\\.\\d+)?)\\s*[话話]");
    private static final Pattern LEADING_NUM = Pattern.compile("^\\s*(\\d+(?:\\.\\d+)?)");

    @Override public String getBaseUrl() { return BASE; }
    @Override public long getId() { return SOURCE_ID; }
    @Override public String getName() { return "包子漫画.app"; }
    @Override public String getLang() { return "zh"; }
    @Override public boolean getSupportsLatest() { return true; }

    @Override
    public OkHttpClient getClient() {
        return getNetwork().getCloudflareClient();
    }

    @Override
    protected Headers.Builder headersBuilder() {
        return new Headers.Builder()
                .add("User-Agent", UA)
                .add("Referer", REFERER)
                .add("Accept-Language", "zh-CN,zh;q=0.9");
    }

    @Override
    protected Request popularMangaRequest(int page) {
        return request(BASE + "/homepage");
    }

    @Override
    protected MangasPage popularMangaParse(Response response) {
        return new MangasPage(parseMangaList(body(response)), false);
    }

    @Override
    protected Request latestUpdatesRequest(int page) {
        return popularMangaRequest(page);
    }

    @Override
    protected MangasPage latestUpdatesParse(Response response) {
        return popularMangaParse(response);
    }

    @Override
    protected Request searchMangaRequest(int page, String query, FilterList filters) {
        return request(BASE + "/search?q=" + encode(query));
    }

    @Override
    protected MangasPage searchMangaParse(Response response) {
        return popularMangaParse(response);
    }

    @Override
    public Request mangaDetailsRequest(SManga manga) {
        return request(absolute(manga.getUrl()));
    }

    @Override
    protected SManga mangaDetailsParse(Response response) {
        return parseDetails(body(response));
    }

    @Override
    protected Request chapterListRequest(SManga manga) {
        return mangaDetailsRequest(manga);
    }

    @Override
    protected List<SChapter> chapterListParse(Response response) {
        return parseChapters(body(response));
    }

    @Override
    protected Request pageListRequest(SChapter chapter) {
        return request(absolute(chapter.getUrl()));
    }

    @Override
    protected List<Page> pageListParse(Response response) {
        return parsePages(body(response));
    }

    @Override
    protected Request imageRequest(Page page) {
        return new Request.Builder().url(page.getImageUrl()).headers(getHeaders()).build();
    }

    @Override
    protected String imageUrlParse(Response response) {
        throw new UnsupportedOperationException("图片直链已在章节页中解析");
    }

    private Request request(String url) {
        return new Request.Builder().url(url).headers(getHeaders()).build();
    }

    private static String body(Response response) {
        try {
            if (response.body() == null) {
                throw new IllegalStateException("响应是空的");
            }
            return response.body().string();
        } catch (Exception error) {
            throw new IllegalStateException(error);
        }
    }

    static SManga parseDetails(String html) {
        SManga manga = SManga.Companion.create();
        String title = firstNonBlank(
                stripTags(first(H1_TITLE, html)),
                stripTags(first(TITLE_CLASS, html)),
                first(BOOK_NAME, html));
        if (!title.isEmpty()) {
            manga.setTitle(title);
        }
        String author = stripTags(first(AUTHOR, html));
        if (!author.isEmpty()) {
            manga.setAuthor(author);
        }
        String description = firstNonBlank(stripTags(first(DESC, html)), first(META_DESC, html));
        if (!description.isEmpty()) {
            manga.setDescription(description);
        }
        String cover = coverUrl(html);
        if (!cover.isEmpty()) {
            manga.setThumbnail_url(cover);
        }
        String genres = genres(html);
        if (!genres.isEmpty()) {
            manga.setGenre(genres);
        }
        manga.setStatus(status(first(OG_STATUS, html) + " " + genres));
        manga.setInitialized(true);
        return manga;
    }

    static List<SChapter> parseChapters(String html) {
        List<SChapter> legacy = parseLegacyChapters(html);
        if (!legacy.isEmpty()) {
            return legacy;
        }
        return parseAnchorChapters(html);
    }

    static List<SManga> parseMangaList(String html) {
        List<SManga> legacy = parseLegacyMangaList(html);
        if (!legacy.isEmpty()) {
            return legacy;
        }
        List<SManga> cards = new ArrayList<>();
        Map<String, Boolean> seen = new LinkedHashMap<>();
        Matcher matcher = CARD.matcher(html);
        while (matcher.find()) {
            String path = unescape(matcher.group(1));
            if (path.isEmpty() || seen.containsKey(path)) {
                continue;
            }
            seen.put(path, Boolean.TRUE);
            String title = unescape(matcher.group(2));
            if (title.isEmpty()) {
                title = path.substring(path.lastIndexOf('/') + 1);
            }
            int end = Math.min(html.length(), matcher.end() + 1200);
            String window = html.substring(matcher.end(), end);
            String cover = firstUsable(DATA_SRC, window);
            if (cover.isEmpty()) {
                cover = firstUsable(MEDIA, window);
            }
            SManga manga = SManga.Companion.create();
            manga.setTitle(title);
            manga.setUrl(path);
            if (!cover.isEmpty()) {
                manga.setThumbnail_url(cover);
            }
            cards.add(manga);
        }
        return cards;
    }

    private static List<SManga> parseLegacyMangaList(String html) {
        List<SManga> mangas = new ArrayList<>();
        Map<String, Boolean> seen = new LinkedHashMap<>();
        Matcher matcher = COMIC_MSG.matcher(html);
        while (matcher.find()) {
            String slug = matcher.group(1);
            if (slug == null || slug.isEmpty() || seen.containsKey(slug)) {
                continue;
            }
            seen.put(slug, Boolean.TRUE);
            String window = html.substring(matcher.end(), Math.min(html.length(), matcher.end() + 900));
            String title = unescape(first(TITLE_ATTR, window));
            String cover = firstUsable(DATA_SRC, window);
            if (title.isEmpty()) {
                title = slug;
            }
            SManga manga = SManga.Companion.create();
            manga.setTitle(title);
            manga.setUrl("/comic/" + slug);
            if (!cover.isEmpty()) {
                manga.setThumbnail_url(cover);
            }
            mangas.add(manga);
        }
        return mangas;
    }

    private static List<SChapter> parseLegacyChapters(String html) {
        Map<String, ChapterRef> chapters = new LinkedHashMap<>();
        Matcher matcher = CHAPTER_MSG.matcher(html);
        while (matcher.find()) {
            String comicId = matcher.group(1);
            int section = Integer.parseInt(matcher.group(2));
            int chapter = Integer.parseInt(matcher.group(3));
            String key = section + "_" + chapter;
            if (chapters.containsKey(key)) {
                continue;
            }
            int next = html.indexOf("['chapter'", matcher.end());
            int end = Math.min(html.length(), matcher.end() + 600);
            if (next > 0 && next < end) {
                end = next;
            }
            String label = unescape(stripTags(first(SPAN_TEXT, html.substring(matcher.end(), end)))).trim();
            if (label.isEmpty()) {
                label = "第" + chapter + "话";
            }
            chapters.put(key, new ChapterRef(comicId, section, chapter, label));
        }
        List<ChapterRef> ordered = new ArrayList<>(chapters.values());
        Collections.sort(ordered, new Comparator<ChapterRef>() {
            @Override public int compare(ChapterRef left, ChapterRef right) {
                if (left.section != right.section) {
                    return Integer.compare(left.section, right.section);
                }
                return Integer.compare(left.chapter, right.chapter);
            }
        });
        numberLegacyChapters(ordered);
        Collections.sort(ordered, new Comparator<ChapterRef>() {
            @Override public int compare(ChapterRef left, ChapterRef right) {
                int byNumber = Double.compare(right.number, left.number);
                if (byNumber != 0) {
                    return byNumber;
                }
                if (left.section != right.section) {
                    return Integer.compare(right.section, left.section);
                }
                return Integer.compare(left.chapter, right.chapter);
            }
        });
        return toChapters(ordered, false);
    }

    private static void numberLegacyChapters(List<ChapterRef> chapters) {
        double max = 0;
        boolean useGlobal = false;
        for (int i = 0; i < chapters.size(); i++) {
            ChapterRef chapter = chapters.get(i);
            chapter.global = i + 1;
            chapter.label = normalizeChapterLabel(chapter.label);
            double extracted = extractNumber(chapter.label);
            if (extracted < 0) {
                useGlobal = true;
            } else if (extracted <= 1.5d && max >= 5) {
                useGlobal = true;
            } else {
                max = Math.max(max, extracted);
            }
            if (useGlobal) {
                chapter.label = "第" + chapter.global + "话 " + chapter.label;
                chapter.number = chapter.global;
            } else {
                chapter.number = extracted;
            }
        }
    }

    private static List<SChapter> parseAnchorChapters(String html) {
        Map<String, ChapterRef> chapters = new LinkedHashMap<>();
        Matcher matcher = CHAPTER_LINK.matcher(html);
        while (matcher.find()) {
            String comicId = unescape(matcher.group(1));
            int section = Integer.parseInt(matcher.group(2));
            int slot = Integer.parseInt(matcher.group(3));
            String key = comicId + "/" + section + "_" + slot;
            if (chapters.containsKey(key)) {
                continue;
            }
            String label = unescape(matcher.group(4)).trim();
            if (label.isEmpty()) {
                label = "第" + (slot + 1) + "话";
            }
            ChapterRef ref = new ChapterRef(comicId, section, slot, label);
            double extracted = extractNumber(label);
            ref.number = extracted >= 0 ? extracted : slot + 1;
            chapters.put(key, ref);
        }
        List<ChapterRef> ordered = new ArrayList<>(chapters.values());
        Collections.sort(ordered, new Comparator<ChapterRef>() {
            @Override public int compare(ChapterRef left, ChapterRef right) {
                if (left.section != right.section) {
                    return Integer.compare(right.section, left.section);
                }
                return Integer.compare(right.chapter, left.chapter);
            }
        });
        return toChapters(ordered, true);
    }

    private static List<SChapter> toChapters(List<ChapterRef> chapters, boolean slotInUrl) {
        List<SChapter> result = new ArrayList<>(chapters.size());
        for (ChapterRef chapter : chapters) {
            SChapter model = SChapter.Companion.create();
            model.setName(chapter.label);
            model.setUrl("/comic/chapter/" + chapter.comicId + "/" + chapter.section + "_"
                    + chapter.chapter + ".html");
            model.setChapter_number((float) (slotInUrl ? chapter.chapter + 1 : chapter.number));
            result.add(model);
        }
        if (slotInUrl) {
            Collections.sort(result, new Comparator<SChapter>() {
                @Override public int compare(SChapter left, SChapter right) {
                    return Float.compare(right.getChapter_number(), left.getChapter_number());
                }
            });
        }
        return result;
    }

    static List<Page> parsePages(String html) {
        List<Page> pages = new ArrayList<>();
        Matcher images = IMG_TAG.matcher(html);
        while (images.find()) {
            String tag = images.group();
            String url = unescape(attr(tag, "data-src"));
            if (url.isEmpty()) {
                url = unescape(attr(tag, "src"));
            }
            if (!isPageImage(tag, url)) {
                continue;
            }
            pages.add(new Page(pages.size(), url, url, (Uri) null));
        }
        if (!pages.isEmpty()) {
            return pages;
        }
        Matcher media = MEDIA.matcher(html);
        while (media.find()) {
            String url = unescape(media.group(1));
            if (isPageImage(media.group(), url)) {
                pages.add(new Page(pages.size(), url, url, (Uri) null));
            }
        }
        return pages;
    }

    private static boolean isPageImage(String tag, String url) {
        if (url.isEmpty() || url.contains("default_cover") || url.contains("apple-icon")) {
            return false;
        }
        String lower = url.toLowerCase(Locale.US);
        if (tag.contains("comic-contain__item")) {
            return lower.startsWith("http");
        }
        return lower.contains("/scomic/") || lower.contains("bzcdn") || lower.contains("baozicdn");
    }

    private static String coverUrl(String html) {
        int start = html.indexOf("class=\"comics-detail\"");
        if (start < 0) {
            start = html.indexOf("class=\"de-info");
        }
        String fromDetail = start < 0 ? "" : firstUsable(MEDIA, html.substring(start));
        if (!fromDetail.isEmpty()) {
            return fromDetail;
        }
        String fromBackground = firstUsable(BG_COVER, html);
        if (!fromBackground.isEmpty()) {
            return fromBackground;
        }
        return firstUsable(OG_IMAGE, html);
    }

    private static String firstUsable(Pattern pattern, String html) {
        Matcher matcher = pattern.matcher(html);
        while (matcher.find()) {
            String url = unescape(matcher.group(1));
            if (isCover(url)) {
                return url;
            }
        }
        return "";
    }

    private static boolean isCover(String url) {
        if (url.isEmpty()) {
            return false;
        }
        String lower = url.toLowerCase(Locale.US);
        if (!(lower.startsWith("http://") || lower.startsWith("https://"))) {
            return false;
        }
        return !lower.contains("default_cover")
                && !lower.contains("apple-icon")
                && !lower.contains("/logo")
                && !lower.contains("social_home")
                && !lower.contains("/pwa-");
    }

    private static String genres(String html) {
        List<String> genres = new ArrayList<>();
        Matcher matcher = TAG.matcher(html);
        while (matcher.find()) {
            String text = unescape(stripTags(matcher.group(1)));
            if (text.isEmpty() || isStatus(text) || genres.contains(text)) {
                continue;
            }
            genres.add(text);
        }
        StringBuilder builder = new StringBuilder();
        for (String genre : genres) {
            if (builder.length() > 0) {
                builder.append(", ");
            }
            builder.append(genre);
        }
        return builder.toString();
    }

    private static boolean isStatus(String text) {
        return text.contains("连载") || text.contains("連載")
                || text.contains("完结") || text.contains("完結") || text.contains("已完");
    }

    private static int status(String text) {
        if (text.contains("完结") || text.contains("完結") || text.contains("已完")) {
            return 2;
        }
        if (text.contains("连载") || text.contains("連載")) {
            return 1;
        }
        return 0;
    }

    private static String absolute(String url) {
        if (url == null || url.isEmpty()) {
            return BASE;
        }
        if (url.startsWith("http://") || url.startsWith("https://")) {
            return url;
        }
        if (url.startsWith("/")) {
            return BASE + url;
        }
        return BASE + "/" + url;
    }

    private static double extractNumber(String text) {
        if (text == null || text.isEmpty()) {
            return -1;
        }
        Matcher chapter = CHAPTER_NUM.matcher(text);
        if (chapter.find()) {
            return Double.parseDouble(chapter.group(1));
        }
        Matcher leading = LEADING_NUM.matcher(text);
        if (leading.find()) {
            return Double.parseDouble(leading.group(1));
        }
        return -1;
    }

    private static String normalizeChapterLabel(String text) {
        if (text == null || text.isEmpty() || DIGITS.matcher(text).find()) {
            return text;
        }
        Matcher matcher = CHINESE_CHAPTER.matcher(text);
        StringBuffer buffer = new StringBuffer();
        while (matcher.find()) {
            matcher.appendReplacement(buffer, Matcher.quoteReplacement(
                    "第" + chineseToNumber(matcher.group(1)) + "话"));
        }
        matcher.appendTail(buffer);
        return buffer.toString();
    }

    private static String chineseToNumber(String text) {
        int total = 0;
        int current = 0;
        for (int i = 0; i < text.length(); i++) {
            int digit = digit(text.charAt(i));
            if (digit >= 0) {
                current = digit;
                continue;
            }
            int unit = text.charAt(i) == '百' ? 100 : text.charAt(i) == '十' ? 10 : 0;
            if (unit == 0) {
                continue;
            }
            if (current == 0) {
                current = 1;
            }
            total += current * unit;
            current = 0;
        }
        return String.valueOf(total + current);
    }

    private static int digit(char c) {
        switch (c) {
            case '零':
            case '〇':
                return 0;
            case '一':
                return 1;
            case '二':
            case '两':
            case '兩':
                return 2;
            case '三':
                return 3;
            case '四':
                return 4;
            case '五':
                return 5;
            case '六':
                return 6;
            case '七':
                return 7;
            case '八':
                return 8;
            case '九':
                return 9;
            default:
                return -1;
        }
    }

    private static String firstNonBlank(String... values) {
        for (String value : values) {
            String text = unescape(value);
            if (!text.isEmpty()) {
                return text;
            }
        }
        return "";
    }

    private static String first(Pattern pattern, String text) {
        Matcher matcher = pattern.matcher(text);
        return matcher.find() ? matcher.group(1) : "";
    }

    private static String attr(String tag, String name) {
        Matcher matcher = Pattern.compile(name + "=\"([^\"]*)\"").matcher(tag);
        return matcher.find() ? matcher.group(1) : "";
    }

    private static String stripTags(String text) {
        if (text == null) {
            return "";
        }
        return unescape(text.replaceAll("<[^>]+>", " ").replaceAll("\\s+", " ").trim());
    }

    private static String unescape(String text) {
        if (text == null || text.isEmpty()) {
            return "";
        }
        return text.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&nbsp;", " ")
                .replace("&amp;", "&")
                .trim();
    }

    private static String encode(String text) {
        try {
            return URLEncoder.encode(text == null ? "" : text, "UTF-8");
        } catch (Exception ignored) {
            return text;
        }
    }

    private static final class ChapterRef {
        final String comicId;
        final int section;
        final int chapter;
        String label;
        int global;
        double number;

        ChapterRef(String comicId, int section, int chapter, String label) {
            this.comicId = comicId;
            this.section = section;
            this.chapter = chapter;
            this.label = label;
        }
    }
}

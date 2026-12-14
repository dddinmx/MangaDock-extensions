package eu.kanade.tachiyomi.extension.zh.mangadockbaozimhapp;

import eu.kanade.tachiyomi.source.model.Page;
import eu.kanade.tachiyomi.source.model.SChapter;
import eu.kanade.tachiyomi.source.model.SManga;
import java.util.List;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;

public final class LiveCheck {
    private static final OkHttpClient CLIENT = new OkHttpClient();
    private static final String UA = "Mozilla/5.0 (Linux; Android 13) AppleWebKit/537.36 "
            + "(KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";

    public static void main(String[] args) throws Exception {
        require(new Baozimh().getId() == Baozimh.SOURCE_ID, "Source ID changed");
        checkLegacyHtml();
        String detail = get("https://www.webmota.com/comic/yirenzhixia-dongmantang");
        SManga manga = Baozimh.parseDetails(detail);
        require("一人之下".equals(manga.getTitle()), "Detail title missing: " + manga.getTitle());
        require(manga.getThumbnail_url() != null
                && manga.getThumbnail_url().contains("yirenzhixia-dongmantang")
                && !manga.getThumbnail_url().contains("apple-icon")
                && !manga.getThumbnail_url().contains("default_cover"),
                "Detail cover missing: " + manga.getThumbnail_url());
        require(manga.getAuthor() != null && manga.getAuthor().contains("動漫堂"),
                "Author missing: " + manga.getAuthor());
        require(manga.getGenre() != null && manga.getGenre().contains("熱血") && manga.getGenre().contains("國漫"),
                "Genres missing: " + manga.getGenre());
        require(manga.getInitialized(), "Details not initialized");
        System.out.printf("Detail passed: %s | %s | %s%n",
                manga.getTitle(), manga.getGenre(), manga.getThumbnail_url());

        List<SChapter> chapters = Baozimh.parseChapters(detail);
        require(chapters.size() > 100, "Too few chapters: " + chapters.size());
        SChapter latest = null;
        for (SChapter chapter : chapters) {
            if (chapter.getName().contains("匯合")) {
                latest = chapter;
                break;
            }
        }
        require(latest != null && latest.getUrl().endsWith("/0_827.html"),
                "Latest chapter not found: " + (latest == null ? "none" : latest.getUrl()));
        System.out.printf("Chapters passed: %d, latest %s%n", chapters.size(), latest.getName());

        String pagesHtml = get("https://www.webmota.com" + latest.getUrl());
        List<Page> pages = Baozimh.parsePages(pagesHtml);
        require(pages.size() > 5, "Too few pages: " + pages.size());
        require(pages.get(0).getImageUrl().contains("/scomic/"), "Page URL: " + pages.get(0).getImageUrl());
        System.out.printf("Pages passed: %d, first %s%n", pages.size(), pages.get(0).getImageUrl());

        String home = get("https://www.webmota.com/");
        List<SManga> listing = Baozimh.parseMangaList(home);
        require(listing.size() > 4, "Listing too small: " + listing.size());
        require(listing.get(0).getTitle() != null && !listing.get(0).getTitle().isEmpty(), "Listing title empty");
        require(listing.get(0).getThumbnail_url() != null && listing.get(0).getThumbnail_url().startsWith("http"),
                "Listing cover empty: " + listing.get(0).getThumbnail_url());
        System.out.printf("Listing passed: %d, first %s%n", listing.size(), listing.get(0).getTitle());
        System.exit(0);
    }

    private static void checkLegacyHtml() {
        String html = "<h1 class=\"comics-detail__title\">旧版标题</h1>"
                + "<h2 class=\"comics-detail__author\">旧作者</h2>"
                + "<meta name=\"og:image\" content=\"https://cdn.example/cover/old.jpg\">"
                + "<meta name=\"description\" content=\"旧简介\">"
                + "['chapter', 'old-slug', 0, 3]<span>3 测试</span>"
                + "['comic', 'old-slug'] title=\"旧列表\" data-src=\"https://cdn.example/list.jpg\"";
        SManga details = Baozimh.parseDetails(html);
        require("旧版标题".equals(details.getTitle()), "Legacy title");
        require("https://cdn.example/cover/old.jpg".equals(details.getThumbnail_url()), "Legacy cover");
        List<SChapter> chapters = Baozimh.parseChapters(html);
        require(chapters.size() == 1 && chapters.get(0).getUrl().endsWith("/0_3.html"), "Legacy chapter");
        List<SManga> listing = Baozimh.parseMangaList(html);
        require(listing.size() == 1 && "旧列表".equals(listing.get(0).getTitle())
                && "https://cdn.example/list.jpg".equals(listing.get(0).getThumbnail_url()), "Legacy listing");

        String propertyOnly = "<div class=\"comics-detail\"><h1 class=\"comics-detail__title\">一人之下</h1>"
                + "<meta property=\"og:image\" content=\"https://static-tw.baozimh.com/cover/yirenzhixia-dongmantang.jpg?w=285&amp;h=375\">"
                + "<meta property=\"og:image\" content=\"https://static-tw.baozimh.com/static/bzmh/img/apple-icon-180x180.png\">"
                + "</div>";
        SManga current = Baozimh.parseDetails(propertyOnly);
        require("一人之下".equals(current.getTitle()), "Property title");
        require(current.getThumbnail_url() != null && current.getThumbnail_url().contains("yirenzhixia-dongmantang.jpg"),
                "Property cover was dropped: " + current.getThumbnail_url());
        System.out.println("Legacy HTML passed");
    }

    private static String get(String url) throws Exception {
        Request request = new Request.Builder().url(url).header("User-Agent", UA).build();
        try (Response response = CLIENT.newCall(request).execute()) {
            require(response.isSuccessful() && response.body() != null, "HTTP " + response.code() + " " + url);
            return response.body().string();
        }
    }

    private static void require(boolean condition, String error) {
        if (!condition) {
            throw new AssertionError(error);
        }
    }
}

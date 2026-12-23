package eu.kanade.tachiyomi.extension.zh.mangadockfanqie;

import eu.kanade.tachiyomi.source.model.FilterList;
import eu.kanade.tachiyomi.source.model.MangasPage;
import eu.kanade.tachiyomi.source.model.Page;
import eu.kanade.tachiyomi.source.model.SChapter;
import eu.kanade.tachiyomi.source.model.SManga;
import java.util.List;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;

/**
 * JVM 全链路实测：注册身份 → 搜索（两页）→ 详情 → 目录 → 章节图片
 * → 图片 GCM 解密。用 -Dfanqie.state.file=<path> 持久化身份跨运行复用。
 * 需要真实 org.json jar 放在 android.jar 之前（见 README）。
 */
public final class LiveCheck {
    public static void main(String[] args) {
        try {
            run(args);
        } catch (Throwable error) {
            error.printStackTrace();
            System.exit(1);
        }
    }

    private static void run(String[] args) throws Exception {
        String query = args.length > 0 ? args[0] : "一人之下";
        Fanqie source = new Fanqie();
        require(source.getId() == Fanqie.SOURCE_ID, "Source ID changed");
        require("https://fanqienovel.com".equals(source.getBaseUrl()), "Base URL changed");
        OkHttpClient client = source.getClient();

        MangasPage page1;
        try (Response response = client.newCall(
                source.searchMangaRequest(1, query, new FilterList())).execute()) {
            page1 = source.searchMangaParse(response);
        }
        require(!page1.getMangas().isEmpty(), "Search page 1 empty");
        SManga first = page1.getMangas().get(0);
        System.out.printf("Search p1: %d results, hasNext=%s, first=%s %s%n",
                page1.getMangas().size(), page1.getHasNextPage(),
                first.getTitle(), first.getUrl());
        require(first.getThumbnail_url() != null
                && first.getThumbnail_url().startsWith("http"), "Cover missing");

        if (page1.getHasNextPage()) {
            MangasPage page2;
            try (Response response = client.newCall(
                    source.searchMangaRequest(2, query, new FilterList())).execute()) {
                page2 = source.searchMangaParse(response);
            }
            require(!page2.getMangas().isEmpty(), "Search page 2 empty");
            require(!page2.getMangas().get(0).getUrl().equals(first.getUrl()),
                    "Search page 2 repeats page 1 (passback broken)");
            System.out.printf("Search p2: %d results, first=%s%n",
                    page2.getMangas().size(), page2.getMangas().get(0).getTitle());
        }

        SManga details;
        try (Response response = client.newCall(source.mangaDetailsRequest(first)).execute()) {
            details = source.mangaDetailsParse(response);
        }
        require(details.getTitle() != null && !details.getTitle().isEmpty(), "Detail title");
        require(details.getInitialized(), "Details not initialized");
        System.out.printf("Detail: %s | author=%s | genre=%s | status=%d%n",
                details.getTitle(), details.getAuthor(), details.getGenre(),
                details.getStatus());

        List<SChapter> chapters;
        try (Response response = client.newCall(source.chapterListRequest(first)).execute()) {
            chapters = source.chapterListParse(response);
        }
        require(chapters.size() > 5, "Too few chapters: " + chapters.size());
        SChapter firstChapter = chapters.get(chapters.size() - 1);
        System.out.printf("Chapters: %d, latest=%s, first=%s%n",
                chapters.size(), chapters.get(0).getName(), firstChapter.getName());

        List<Page> pages;
        try (Response response = client.newCall(source.pageListRequest(firstChapter)).execute()) {
            pages = source.pageListParse(response);
        }
        require(pages.size() > 3, "Too few pages: " + pages.size());
        System.out.printf("Pages: %d, first imageUrl host ok=%s%n",
                pages.size(), pages.get(0).getImageUrl().startsWith("http"));

        Request imageRequest = source.imageRequest(pages.get(0));
        try (Response response = client.newCall(imageRequest).execute()) {
            require(response.isSuccessful() && response.body() != null,
                    "Image HTTP " + response.code());
            byte[] image = response.body().bytes();
            require(image.length > 10000, "Image too small: " + image.length);
            boolean jpeg = (image[0] & 0xff) == 0xff && (image[1] & 0xff) == 0xd8;
            boolean png = (image[0] & 0xff) == 0x89 && image[1] == 'P';
            boolean webp = image[0] == 'R' && image[8] == 'W';
            require(jpeg || png || webp, "Decrypted image magic unknown");
            System.out.printf("Image: %d bytes, jpeg=%s png=%s webp=%s, ct=%s%n",
                    image.length, jpeg, png, webp, response.header("Content-Type"));
        }

        MangasPage popular;
        try (Response response = client.newCall(source.popularMangaRequest(1)).execute()) {
            popular = source.popularMangaParse(response);
        }
        require(!popular.getMangas().isEmpty(), "Popular empty");
        System.out.printf("Popular: %d results, first=%s%n",
                popular.getMangas().size(), popular.getMangas().get(0).getTitle());

        System.out.println("ALL OK");
        System.exit(0);
    }

    private static void require(boolean condition, String error) {
        if (!condition) throw new AssertionError(error);
    }
}

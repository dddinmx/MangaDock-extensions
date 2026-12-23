package eu.kanade.tachiyomi.extension.zh.mangadockfanqie;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.Uri;
import eu.kanade.tachiyomi.source.model.FilterList;
import eu.kanade.tachiyomi.source.model.MangasPage;
import eu.kanade.tachiyomi.source.model.Page;
import eu.kanade.tachiyomi.source.model.SChapter;
import eu.kanade.tachiyomi.source.model.SManga;
import eu.kanade.tachiyomi.source.online.HttpSource;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.net.URLDecoder;
import java.nio.charset.Charset;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.zip.GZIPInputStream;
import java.util.zip.GZIPOutputStream;
import javax.crypto.Cipher;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.IvParameterSpec;
import javax.crypto.spec.SecretKeySpec;
import okhttp3.Cache;
import okhttp3.Headers;
import okhttp3.HttpUrl;
import okhttp3.Interceptor;
import okhttp3.MediaType;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.RequestBody;
import okhttp3.Response;
import okhttp3.ResponseBody;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * 番茄漫画（com.dragon.read，aid=1967）签名协议源，1.4.3 重写。
 *
 * 旧版固定设备身份的搜索已被服务端限流（HTTP 200 空 body）。本版按
 * 2026-12-23 实测配方实现：真注册设备身份（ttEncrypt）并持久化，
 * Argus 新形状 + Ladon 每请求现签；空 200 时先换备 host 重试，
 * 仍空则轮换新身份（注册 + privilege 激活 + 重新 registerkey）。
 *
 * 宿主 HttpSource 是 request/parse 两段式，而签名接口需要注册/重试/
 * 轮换，无法塞进单个 Request。因此 request 方法只构造指向假 host
 * 的 URL，真正的签名调用在 getClient() 的拦截器里完成并合成 JSON
 * 响应，parse 方法只解析 JSON。章节图片为 AES-256-GCM 加密
 * （IV12 + 密文 + tag16），encrypt_key 放在图片 URL 的 fragment 里，
 * imageRequest 转成请求头，拦截器下载后解密再交给宿主解码器；
 * 签名图片 URL 过期时按 fragment 里的 book/item/页码重新取流。
 */
public class Fanqie extends HttpSource {
    static final long SOURCE_ID = 7793459122584111744L;
    private static final String BASE_URL = "https://fanqienovel.com";
    private static final String FAKE_HOST = "fanqie.mangadock.invalid";
    private static final String[] HOSTS = {
        "https://reading.snssdk.com/reading",
        "https://api5-normal-sinfonlinec.fqnovel.com/reading",
    };
    private static final String UA = "com.dragon.read";
    private static final Charset UTF8 = Charset.forName("UTF-8");
    private static final SecureRandom RANDOM = new SecureRandom();

    // ---- Tachiyomi 宿主接口 ----

    @Override public String getBaseUrl() { return BASE_URL; }
    @Override public long getId() { return SOURCE_ID; }
    @Override public String getName() { return "番茄漫画"; }
    @Override public String getLang() { return "zh"; }
    @Override public boolean getSupportsLatest() { return false; }

    private volatile OkHttpClient client;

    @Override
    public OkHttpClient getClient() {
        OkHttpClient local = client;
        if (local == null) {
            synchronized (this) {
                local = client;
                if (local == null) {
                    local = getNetwork().getCloudflareClient().newBuilder()
                            .addInterceptor(new FanqieInterceptor())
                            .build();
                    client = local;
                }
            }
        }
        return local;
    }

    /** 内部签名调用走宿主原始 client，避免拦截器递归。 */
    private OkHttpClient baseClient() {
        return getNetwork().getCloudflareClient();
    }

    @Override
    protected Headers.Builder headersBuilder() {
        return new Headers.Builder()
                .add("User-Agent", UA)
                .add("Accept-Language", "zh-CN,zh;q=0.9");
    }

    private Request fakeRequest(String pathAndQuery) {
        return new Request.Builder()
                .url("https://" + FAKE_HOST + pathAndQuery)
                .headers(getHeaders())
                .build();
    }

    @Override
    protected Request popularMangaRequest(int page) {
        // 无已验证的榜单接口，热门页用漫画 tab 搜索兜底（可分页）。
        return fakeRequest("/popular?page=" + page);
    }

    @Override
    protected MangasPage popularMangaParse(Response response) {
        return parseSearch(bodyString(response));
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
        return fakeRequest("/search?page=" + page + "&q=" + quotePlus(query == null ? "" : query));
    }

    @Override
    protected MangasPage searchMangaParse(Response response) {
        return parseSearch(bodyString(response));
    }

    @Override
    public Request mangaDetailsRequest(SManga manga) {
        return fakeRequest("/detail?book_id=" + bookIdOf(manga.getUrl()));
    }

    @Override
    protected SManga mangaDetailsParse(Response response) {
        try {
            JSONObject info = new JSONObject(bodyString(response));
            return mangaFromBookData(info, true);
        } catch (Exception e) {
            throw new IllegalStateException("详情解析失败: " + e.getMessage(), e);
        }
    }

    @Override
    protected Request chapterListRequest(SManga manga) {
        return fakeRequest("/chapters?book_id=" + bookIdOf(manga.getUrl()));
    }

    @Override
    protected List<SChapter> chapterListParse(Response response) {
        try {
            JSONObject data = new JSONObject(bodyString(response));
            String bookId = str(data.optJSONObject("book_info"), "book_id");
            JSONArray items = data.optJSONArray("item_data_list");
            List<SChapter> chapters = new ArrayList<>();
            if (items != null) {
                for (int i = 0; i < items.length(); i++) {
                    JSONObject item = items.optJSONObject(i);
                    if (item == null) continue;
                    String itemId = str(item, "item_id");
                    if (itemId.isEmpty()) continue;
                    SChapter chapter = SChapter.Companion.create();
                    chapter.setUrl("/book/" + bookId + "/chapter/" + itemId);
                    String title = str(item, "title");
                    chapter.setName(title.isEmpty() ? ("第" + (i + 1) + "话") : title);
                    chapter.setChapter_number(i + 1);
                    chapters.add(chapter);
                }
            }
            // 目录接口为正序，宿主要求倒序（最新章节在前）。
            Collections.reverse(chapters);
            return chapters;
        } catch (Exception e) {
            throw new IllegalStateException("目录解析失败: " + e.getMessage(), e);
        }
    }

    @Override
    protected Request pageListRequest(SChapter chapter) {
        String[] ids = bookAndItemOf(chapter.getUrl());
        return fakeRequest("/pages?book_id=" + ids[0] + "&item_id=" + ids[1]);
    }

    @Override
    protected List<Page> pageListParse(Response response) {
        try {
            JSONObject chapter = new JSONObject(bodyString(response));
            String bookId = str(chapter, "_book_id");
            String itemId = str(chapter, "_item_id");
            String encryptKey = str(chapter, "encrypt_key");
            boolean encrypt = chapter.optBoolean("encrypt", !encryptKey.isEmpty());
            JSONArray pics = chapter.optJSONArray("picInfos");
            if (pics == null || pics.length() == 0) {
                pics = chapter.optJSONArray("lowPicInfos");
            }
            List<Page> pages = new ArrayList<>();
            if (pics != null) {
                for (int i = 0; i < pics.length(); i++) {
                    JSONObject pic = pics.optJSONObject(i);
                    if (pic == null) continue;
                    String url = str(pic, "picUrl");
                    if (url.isEmpty()) continue;
                    if (encrypt && !encryptKey.isEmpty()) {
                        url = url + "#k=" + encryptKey + "&b=" + bookId
                                + "&i=" + itemId + "&p=" + i;
                    }
                    pages.add(new Page(i, url, url, (Uri) null));
                }
            }
            return pages;
        } catch (Exception e) {
            throw new IllegalStateException("章节图片解析失败: " + e.getMessage(), e);
        }
    }

    @Override
    protected Request imageRequest(Page page) {
        String imageUrl = page.getImageUrl();
        String fragment = "";
        int hash = imageUrl.indexOf('#');
        if (hash >= 0) {
            fragment = imageUrl.substring(hash + 1);
            imageUrl = imageUrl.substring(0, hash);
        }
        Request.Builder builder = new Request.Builder().url(imageUrl).headers(getHeaders());
        Map<String, String> params = parseParams(fragment);
        if (params.containsKey("k")) {
            builder.header("X-Fanqie-Key", params.get("k"));
            if (params.containsKey("b")) builder.header("X-Fanqie-Book", params.get("b"));
            if (params.containsKey("i")) builder.header("X-Fanqie-Item", params.get("i"));
            if (params.containsKey("p")) builder.header("X-Fanqie-Page", params.get("p"));
        }
        return builder.build();
    }

    @Override
    protected String imageUrlParse(Response response) {
        throw new UnsupportedOperationException("图片直链已在章节页中解析");
    }

    // ---- 解析辅助 ----

    private static String bodyString(Response response) {
        try {
            if (response.body() == null) throw new IllegalStateException("响应是空的");
            return response.body().string();
        } catch (IOException e) {
            throw new IllegalStateException(e);
        }
    }

    private MangasPage parseSearch(String json) {
        try {
            JSONObject root = new JSONObject(json);
            int code = root.optInt("code", 0);
            if (code != 0) {
                String message = str(root, "message");
                throw new IllegalStateException(message.isEmpty()
                        ? ("搜索失败（code=" + code + "）") : message);
            }
            JSONArray tabs = root.optJSONArray("search_tabs");
            JSONObject tab = null;
            if (tabs != null) {
                for (int i = 0; i < tabs.length(); i++) {
                    JSONObject candidate = tabs.optJSONObject(i);
                    if (candidate != null && candidate.optInt("tab_type", -1) == 8) {
                        tab = candidate;
                        break;
                    }
                }
            }
            List<SManga> mangas = new ArrayList<>();
            boolean hasNext = false;
            if (tab != null) {
                hasNext = tab.optBoolean("has_more", false)
                        || "true".equals(str(tab, "has_more"))
                        || "1".equals(str(tab, "has_more"));
                JSONArray data = tab.optJSONArray("data");
                if (data != null) {
                    for (int i = 0; i < data.length(); i++) {
                        JSONObject entry = data.optJSONObject(i);
                        if (entry == null) continue;
                        JSONObject bookData = null;
                        JSONArray bookDataArray = entry.optJSONArray("book_data");
                        if (bookDataArray != null && bookDataArray.length() > 0) {
                            bookData = bookDataArray.optJSONObject(0);
                        }
                        if (bookData == null) bookData = entry.optJSONObject("book_data");
                        if (bookData == null) continue;
                        SManga manga = mangaFromBookData(bookData, false);
                        if (manga != null) mangas.add(manga);
                    }
                }
            }
            return new MangasPage(mangas, hasNext && !mangas.isEmpty());
        } catch (Exception e) {
            throw new IllegalStateException("搜索解析失败: " + e.getMessage(), e);
        }
    }

    /** book_data（搜索）与 book_info（目录）字段基本一致，共用。 */
    private SManga mangaFromBookData(JSONObject book, boolean initialized) {
        String bookId = str(book, "book_id");
        String title = str(book, "book_name");
        if (bookId.isEmpty() || title.isEmpty()) {
            if (!initialized) return null;
            throw new IllegalStateException("详情缺少 book_id/book_name");
        }
        SManga manga = SManga.Companion.create();
        manga.setUrl("/book/" + bookId);
        manga.setTitle(title);
        String author = str(book, "author");
        if (!author.isEmpty()) {
            manga.setAuthor(author);
            manga.setArtist(author);
        }
        String description = firstNonBlank(str(book, "abstract"),
                str(book, "book_abstract_v2"), str(book, "sub_abstract"));
        if (!description.isEmpty()) manga.setDescription(description);
        String genre = genreOf(book);
        if (!genre.isEmpty()) manga.setGenre(genre);
        String thumb = firstNonBlank(str(book, "thumb_url"),
                str(book, "detail_page_thumb_url"), str(book, "expand_thumb_url"));
        if (!thumb.isEmpty()) manga.setThumbnail_url(thumb);
        String creation = str(book, "creation_status");
        if ("1".equals(creation)) {
            manga.setStatus(1); // ONGOING
        } else if ("0".equals(creation)) {
            manga.setStatus(2); // COMPLETED
        } else {
            manga.setStatus(0); // UNKNOWN
        }
        manga.setInitialized(initialized);
        return manga;
    }

    private static String genreOf(JSONObject book) {
        List<String> parts = new ArrayList<>();
        String category = str(book, "category");
        if (!category.isEmpty()) parts.add(category);
        Object tags = book.opt("tags");
        if (tags instanceof JSONArray) {
            JSONArray array = (JSONArray) tags;
            for (int i = 0; i < array.length(); i++) {
                String tag = String.valueOf(array.opt(i)).trim();
                if (!tag.isEmpty() && !"null".equals(tag) && !parts.contains(tag)) {
                    parts.add(tag);
                }
            }
        } else if (tags instanceof String) {
            String tag = ((String) tags).trim();
            if (!tag.isEmpty() && !parts.contains(tag)) parts.add(tag);
        }
        StringBuilder out = new StringBuilder();
        for (String part : parts) {
            if (out.length() > 0) out.append(", ");
            out.append(part);
        }
        return out.toString();
    }

    private static String bookIdOf(String url) {
        if (url == null) return "";
        String[] parts = url.split("/");
        for (int i = 0; i + 1 < parts.length; i++) {
            if ("book".equals(parts[i])) return parts[i + 1];
        }
        return parts.length > 0 ? parts[parts.length - 1] : "";
    }

    private static String[] bookAndItemOf(String url) {
        String bookId = bookIdOf(url);
        String itemId = "";
        if (url != null) {
            String[] parts = url.split("/");
            for (int i = 0; i + 1 < parts.length; i++) {
                if ("chapter".equals(parts[i])) itemId = parts[i + 1];
            }
            if (itemId.isEmpty() && parts.length > 0) itemId = parts[parts.length - 1];
        }
        return new String[]{bookId, itemId};
    }

    private static Map<String, String> parseParams(String query) {
        Map<String, String> map = new LinkedHashMap<>();
        if (query == null || query.isEmpty()) return map;
        for (String pair : query.split("&")) {
            int eq = pair.indexOf('=');
            if (eq < 0) {
                map.put(pair, "");
            } else {
                map.put(pair.substring(0, eq), pair.substring(eq + 1));
            }
        }
        return map;
    }

    /** org.json 数字可能是 Integer/Long/Double，id 全程按字符串取。 */
    static String str(JSONObject obj, String key) {
        if (obj == null) return "";
        Object value = obj.opt(key);
        if (value == null || value == JSONObject.NULL) return "";
        if (value instanceof Double || value instanceof Float) {
            double d = ((Number) value).doubleValue();
            if (d == Math.floor(d) && !Double.isInfinite(d)) {
                return String.valueOf((long) d);
            }
        }
        String text = String.valueOf(value).trim();
        return "null".equals(text) ? "" : text;
    }

    private static String firstNonBlank(String... values) {
        for (String value : values) {
            if (value != null && !value.trim().isEmpty()) return value;
        }
        return "";
    }

    // ---- 拦截器：假 host API + 图片 GCM 解密 ----

    private final class FanqieInterceptor implements Interceptor {
        @Override
        public Response intercept(Chain chain) throws IOException {
            Request request = chain.request();
            HttpUrl url = request.url();
            if (FAKE_HOST.equals(url.host())) {
                String json = handleFakeApi(url);
                return new Response.Builder()
                        .request(request)
                        .protocol(okhttp3.Protocol.HTTP_1_1)
                        .code(200)
                        .message("OK")
                        .body(ResponseBody.create(
                                MediaType.parse("application/json; charset=utf-8"), json))
                        .build();
            }
            String encryptKey = request.header("X-Fanqie-Key");
            boolean isPicHost = url.host().contains("fqnovelpic")
                    || url.host().contains("novel-pic");
            if (encryptKey == null && !isPicHost) {
                return chain.proceed(request);
            }
            Request.Builder builder = request.newBuilder()
                    .removeHeader("X-Fanqie-Key")
                    .removeHeader("X-Fanqie-Book")
                    .removeHeader("X-Fanqie-Item")
                    .removeHeader("X-Fanqie-Page")
                    .header("User-Agent", UA);
            if (encryptKey == null) {
                return chain.proceed(builder.build());
            }
            Response response = chain.proceed(builder.build());
            byte[] decrypted = tryDecryptImage(response, encryptKey);
            if (decrypted != null) {
                return imageResponse(request, decrypted);
            }
            // 签名 URL 可能过期：按 book/item/页码重新取章节流再试一次。
            String bookId = request.header("X-Fanqie-Book");
            String itemId = request.header("X-Fanqie-Item");
            String pageIndex = request.header("X-Fanqie-Page");
            if (bookId != null && itemId != null && pageIndex != null) {
                try {
                    JSONObject chapter = chapterJson(bookId, itemId, true);
                    JSONArray pics = chapter.optJSONArray("picInfos");
                    int index = Integer.parseInt(pageIndex);
                    if (pics != null && index >= 0 && index < pics.length()) {
                        JSONObject pic = pics.optJSONObject(index);
                        String freshUrl = str(pic, "picUrl");
                        String freshKey = str(chapter, "encrypt_key");
                        if (!freshUrl.isEmpty()) {
                            Request retry = new Request.Builder()
                                    .url(freshUrl)
                                    .header("User-Agent", UA)
                                    .build();
                            Response retryResponse = baseClient().newCall(retry).execute();
                            byte[] retryDecrypted = tryDecryptImage(retryResponse,
                                    freshKey.isEmpty() ? encryptKey : freshKey);
                            if (retryDecrypted != null) {
                                return imageResponse(request, retryDecrypted);
                            }
                        }
                    }
                } catch (Exception ignored) {
                    // 落到下面的统一报错
                }
            }
            throw new IOException("番茄章节图片下载/解密失败，请重试");
        }

        private byte[] tryDecryptImage(Response response, String encryptKey) {
            try {
                if (!response.isSuccessful() || response.body() == null) return null;
                byte[] encrypted = response.body().bytes();
                if (encrypted.length <= 28) return null;
                return decryptImage(encrypted, encryptKey);
            } catch (Exception e) {
                return null;
            } finally {
                response.close();
            }
        }

        private Response imageResponse(Request request, byte[] image) {
            String contentType = "image/jpeg";
            if (image.length > 4 && (image[0] & 0xff) == 0x89 && image[1] == 'P') {
                contentType = "image/png";
            } else if (image.length > 12 && image[0] == 'R' && image[8] == 'W') {
                contentType = "image/webp";
            }
            return new Response.Builder()
                    .request(request)
                    .protocol(okhttp3.Protocol.HTTP_1_1)
                    .code(200)
                    .message("OK")
                    .body(ResponseBody.create(MediaType.parse(contentType), image))
                    .build();
        }

        private String handleFakeApi(HttpUrl url) throws IOException {
            String path = url.encodedPath();
            try {
                if ("/search".equals(path) || "/popular".equals(path)) {
                    int page = parseInt(url.queryParameter("page"), 1);
                    // 「漫画」一词会被服务端 ban（code 101144），热门用「国漫」。
                    String query = "/popular".equals(path)
                            ? "国漫" : url.queryParameter("q");
                    if (query == null || query.trim().isEmpty()) {
                        throw new IOException("请输入搜索关键词");
                    }
                    return searchJson(page, query).toString();
                }
                if ("/detail".equals(path)) {
                    JSONObject data = directoryJson(url.queryParameter("book_id"));
                    JSONObject info = data.optJSONObject("book_info");
                    if (info == null) throw new IOException("详情为空");
                    return info.toString();
                }
                if ("/chapters".equals(path)) {
                    return directoryJson(url.queryParameter("book_id")).toString();
                }
                if ("/pages".equals(path)) {
                    return chapterJson(url.queryParameter("book_id"),
                            url.queryParameter("item_id"), false).toString();
                }
                throw new IOException("未知请求: " + path);
            } catch (IOException e) {
                throw e;
            } catch (Exception e) {
                throw new IOException("番茄接口失败: " + e.getMessage(), e);
            }
        }
    }

    private static int parseInt(String text, int fallback) {
        try {
            return text == null ? fallback : Integer.parseInt(text);
        } catch (NumberFormatException e) {
            return fallback;
        }
    }

    // ---- 签名 API ----

    /** 串行化身份相关调用，避免并发轮换互相覆盖。 */
    private static final Object API_LOCK = new Object();
    private static final Map<String, CachedJson> CACHE = new HashMap<>();

    private static final class CachedJson {
        final long at;
        final JSONObject json;
        CachedJson(JSONObject json) {
            this.at = System.currentTimeMillis();
            this.json = json;
        }
    }

    private JSONObject cached(String key, long ttlMs) {
        synchronized (CACHE) {
            CachedJson hit = CACHE.get(key);
            if (hit != null && System.currentTimeMillis() - hit.at < ttlMs) {
                return hit.json;
            }
            return null;
        }
    }

    private void putCache(String key, JSONObject json) {
        synchronized (CACHE) {
            if (CACHE.size() > 32) CACHE.clear();
            CACHE.put(key, new CachedJson(json));
        }
    }

    private JSONObject searchJson(int page, String query) throws Exception {
        String cacheKey = "search:" + page + ":" + query;
        JSONObject hit = cached(cacheKey, 60_000);
        if (hit != null) return hit;
        int offset = Math.max(0, page - 1) * 20;
        // 分页靠 passback，实测其值即 next_offset（20/40/…）。
        String passback = page <= 1 ? "" : String.valueOf(offset);
        List<String[]> extra = new ArrayList<>();
        extra.add(new String[]{"query", query});
        extra.add(new String[]{"offset", String.valueOf(offset)});
        extra.add(new String[]{"passback", passback});
        extra.add(new String[]{"count", "20"});
        extra.add(new String[]{"tab_type", "8"});
        JSONObject json = callApi("/bookapi/search/tab/v/", extra, "GET", null);
        putCache(cacheKey, json);
        return json;
    }

    private JSONObject directoryJson(String bookId) throws Exception {
        if (bookId == null || bookId.isEmpty()) throw new IOException("缺少 book_id");
        String cacheKey = "directory:" + bookId;
        JSONObject hit = cached(cacheKey, 120_000);
        if (hit != null) return hit;
        List<String[]> extra = new ArrayList<>();
        extra.add(new String[]{"book_id", bookId});
        JSONObject json = callApi("/bookapi/directory/all_items/v", extra, "GET", null);
        JSONObject data = json.optJSONObject("data");
        if (data == null) {
            throw new IOException("目录为空（code=" + json.optInt("code", -1) + "）");
        }
        putCache(cacheKey, data);
        return data;
    }

    private JSONObject chapterJson(String bookId, String itemId, boolean forceFresh)
            throws Exception {
        if (bookId == null || bookId.isEmpty() || itemId == null || itemId.isEmpty()) {
            throw new IOException("缺少 book_id/item_id");
        }
        String cacheKey = "chapter:" + bookId + ":" + itemId;
        if (!forceFresh) {
            JSONObject hit = cached(cacheKey, 600_000);
            if (hit != null) return hit;
        }
        synchronized (API_LOCK) {
            Exception lastError = null;
            for (int attempt = 0; attempt < 2; attempt++) {
                ensureChapterKey(attempt > 0);
                List<String[]> extra = new ArrayList<>();
                extra.add(new String[]{"item_ids", itemId});
                extra.add(new String[]{"book_id", bookId});
                extra.add(new String[]{"novel_text_type", "1"});
                extra.add(new String[]{"req_type", "1"});
                JSONObject json = callApiLocked("/reader/batch_full/v", extra, "GET", null);
                JSONObject entry = batchEntry(json, itemId);
                if (entry == null) {
                    lastError = new IOException("章节正文为空（code="
                            + json.optInt("code", -1) + "）");
                    continue;
                }
                int entryCode = entry.optInt("code", 0);
                String content = str(entry, "content");
                int keyVersion = entry.optInt("key_version", -1);
                State state = state();
                if (entryCode != 0 || content.isEmpty() || "Invalid".equals(content)
                        || (keyVersion >= 0 && state != null
                                && state.keyver >= 0 && keyVersion != state.keyver)) {
                    lastError = new IOException("章节密钥失效，重新 registerkey");
                    continue;
                }
                try {
                    byte[] plain = decryptChapter(content, state.chapterKey,
                            entry.optInt("compress_status", 0));
                    JSONObject chapter = new JSONObject(new String(plain, UTF8));
                    chapter.put("_book_id", bookId);
                    chapter.put("_item_id", itemId);
                    putCache(cacheKey, chapter);
                    return chapter;
                } catch (Exception e) {
                    lastError = e;
                }
            }
            throw new IOException("章节解密失败: "
                    + (lastError == null ? "未知" : lastError.getMessage()), lastError);
        }
    }

    /** batch_full 的 data 形状不稳定：数组或以 item_id 为 key 的 map。 */
    private static JSONObject batchEntry(JSONObject json, String itemId) {
        Object data = json.opt("data");
        if (data instanceof JSONArray) {
            JSONArray array = (JSONArray) data;
            return array.length() > 0 ? array.optJSONObject(0) : null;
        }
        if (data instanceof JSONObject) {
            JSONObject map = (JSONObject) data;
            JSONObject direct = map.optJSONObject(itemId);
            if (direct != null) return direct;
            Iterator<String> keys = map.keys();
            while (keys.hasNext()) {
                JSONObject value = map.optJSONObject(keys.next());
                if (value != null) return value;
            }
        }
        return null;
    }

    private JSONObject callApi(String path, List<String[]> extra, String method, byte[] body)
            throws Exception {
        synchronized (API_LOCK) {
            return callApiLocked(path, extra, method, body);
        }
    }

    /**
     * 空 body HTTP 200 = 身份被限/未注册/签名不对，不是无结果。
     * 策略：换备 host 重签重试 → 仍空轮换新身份再试 → 仍空报错。
     */
    private JSONObject callApiLocked(String path, List<String[]> extra, String method,
            byte[] body) throws Exception {
        ensureIdentity();
        JSONObject result = tryHosts(path, extra, method, body, new int[]{0, 1, 0});
        if (result != null) return result;
        rotateIdentity();
        result = tryHosts(path, extra, method, body, new int[]{0, 1});
        if (result != null) return result;
        throw new IOException("番茄接口返回空响应（身份可能被限流），请稍后再试");
    }

    private JSONObject tryHosts(String path, List<String[]> extra, String method,
            byte[] body, int[] hostOrder) throws Exception {
        for (int i = 0; i < hostOrder.length; i++) {
            if (i > 0) Thread.sleep(800L * i);
            String text = signedRequest(state(), HOSTS[hostOrder[i]], path, extra, method, body);
            if (text != null && !text.trim().isEmpty()) {
                try {
                    return new JSONObject(text);
                } catch (Exception ignored) {
                    // 非 JSON 按空响应处理，继续换 host
                }
            }
        }
        return null;
    }

    private String signedRequest(State device, String host, String path,
            List<String[]> extra, String method, byte[] body) {
        String query = buildQuery(device, extra);
        String url = host + path + "?" + query;
        Headers.Builder headers = new Headers.Builder();
        Map<String, String> signed = signHeaders(query, body);
        for (Map.Entry<String, String> entry : signed.entrySet()) {
            headers.add(entry.getKey(), entry.getValue());
        }
        Request.Builder builder = new Request.Builder().url(url).headers(headers.build());
        if ("POST".equals(method)) {
            builder.post(RequestBody.create(
                    MediaType.parse("application/json; charset=utf-8"),
                    body == null ? new byte[0] : body));
        }
        try (Response response = baseClient().newCall(builder.build()).execute()) {
            if (response.body() == null) return null;
            String text = response.body().string();
            if (System.getProperty("fanqie.debug") != null) {
                System.err.println("[fanqie] " + method + " " + host + path
                        + " -> HTTP " + response.code() + " len=" + text.length());
            }
            return response.isSuccessful() ? text : null;
        } catch (Exception e) {
            if (System.getProperty("fanqie.debug") != null) {
                System.err.println("[fanqie] " + method + " " + host + path
                        + " -> " + e);
            }
            return null;
        }
    }

    // ---- 身份状态与持久化 ----

    static final class State {
        String deviceId;
        String iid;
        String deviceType;
        String deviceBrand;
        String osVersion = "10";
        byte[] chapterKey;
        int keyver = -1;
    }

    private static State state;

    private State state() {
        return state;
    }

    private void ensureIdentity() throws Exception {
        if (state == null) state = loadState();
        if (state == null || state.deviceId == null || state.deviceId.isEmpty()
                || state.iid == null || state.iid.isEmpty()) {
            rotateIdentity();
        }
    }

    private void rotateIdentity() throws Exception {
        State fresh = registerDevice();
        state = fresh;
        saveState();
        activatePrivilege(fresh);
    }

    private void ensureChapterKey(boolean force) throws Exception {
        ensureIdentity();
        if (!force && state.chapterKey != null && state.chapterKey.length == 16) return;
        String content = registerKeyContent(state.deviceId);
        byte[] body = ("{\"content\":\"" + content + "\"}").getBytes(UTF8);
        JSONObject json = callApiLocked("/crypt/registerkey",
                new ArrayList<String[]>(), "POST", body);
        JSONObject data = json.optJSONObject("data");
        String key = str(data, "key");
        if (key.isEmpty()) {
            throw new IOException("registerkey 失败（code=" + json.optInt("code", -1) + "）");
        }
        state.chapterKey = parseRegisterKey(key);
        state.keyver = data.optInt("keyver", -1);
        saveState();
    }

    private void activatePrivilege(State device) {
        // privilege_id 超 2^53，必须写精确整数字面量（手拼字符串）。
        String body = "{\"add_count_daily\":0,\"amount\":2592000,"
                + "\"privilege_id\":7210376203117531962,\"from\":8,\"unique_key\":\""
                + System.currentTimeMillis() + "\"}";
        try {
            signedRequest(device, HOSTS[0], "/user/privilege/add/v",
                    new ArrayList<String[]>(), "POST", body.getBytes(UTF8));
        } catch (Exception ignored) {
            // 激活失败不阻断
        }
    }

    private State loadState() {
        try {
            String json = readPersisted();
            if (json == null || json.isEmpty()) return null;
            JSONObject obj = new JSONObject(json);
            State loaded = new State();
            loaded.deviceId = str(obj, "device_id");
            loaded.iid = str(obj, "iid");
            loaded.deviceType = str(obj, "device_type");
            loaded.deviceBrand = str(obj, "device_brand");
            loaded.osVersion = firstNonBlank(str(obj, "os_version"), "10");
            String key = str(obj, "chapter_key");
            if (!key.isEmpty()) loaded.chapterKey = base64Decode(key);
            loaded.keyver = obj.optInt("keyver", -1);
            return loaded.deviceId.isEmpty() ? null : loaded;
        } catch (Exception e) {
            return null;
        }
    }

    private void saveState() {
        if (state == null) return;
        try {
            JSONObject obj = new JSONObject();
            obj.put("device_id", state.deviceId);
            obj.put("iid", state.iid);
            obj.put("device_type", state.deviceType);
            obj.put("device_brand", state.deviceBrand);
            obj.put("os_version", state.osVersion);
            if (state.chapterKey != null) {
                obj.put("chapter_key", base64Encode(state.chapterKey));
            }
            obj.put("keyver", state.keyver);
            writePersisted(obj.toString());
        } catch (Exception ignored) {
            // 持久化失败时退化为进程内身份，下次启动重新注册
        }
    }

    /**
     * 持久化顺序：测试文件属性 → SharedPreferences（经 Injekt/
     * ActivityThread 反射拿 Context）→ OkHttp cache 目录文件 → 仅内存。
     */
    private String readPersisted() {
        String file = System.getProperty("fanqie.state.file");
        if (file != null) return readFile(new File(file));
        SharedPreferences prefs = preferences();
        if (prefs != null) return prefs.getString("state", null);
        File cacheFile = cacheStateFile();
        if (cacheFile != null) return readFile(cacheFile);
        return null;
    }

    private void writePersisted(String json) {
        String file = System.getProperty("fanqie.state.file");
        if (file != null) {
            writeFile(new File(file), json);
            return;
        }
        SharedPreferences prefs = preferences();
        if (prefs != null) {
            prefs.edit().putString("state", json).apply();
            return;
        }
        File cacheFile = cacheStateFile();
        if (cacheFile != null) writeFile(cacheFile, json);
    }

    private SharedPreferences preferences() {
        try {
            Context context = appContext();
            if (context == null) return null;
            return context.getSharedPreferences("mangadock_fanqie", Context.MODE_PRIVATE);
        } catch (Throwable e) {
            return null;
        }
    }

    private File cacheStateFile() {
        try {
            Cache cache = baseClient().cache();
            if (cache == null || cache.directory() == null) return null;
            return new File(cache.directory(), "mangadock_fanqie_state.json");
        } catch (Throwable e) {
            return null;
        }
    }

    private static Context cachedContext;

    private static Context appContext() {
        if (cachedContext != null) return cachedContext;
        cachedContext = contextViaInjekt();
        if (cachedContext == null) cachedContext = contextViaActivityThread();
        return cachedContext;
    }

    private static Context contextViaInjekt() {
        try {
            Class<?> injektClass = Class.forName("uy.kohesive.injekt.Injekt");
            Object instance = injektClass.getField("INSTANCE").get(null);
            final Class<?> typeReferenceClass =
                    Class.forName("uy.kohesive.injekt.api.TypeReference");
            Object typeReference = Proxy.newProxyInstance(
                    typeReferenceClass.getClassLoader(),
                    new Class<?>[]{typeReferenceClass},
                    new InvocationHandler() {
                        @Override
                        public Object invoke(Object proxy, Method method, Object[] args) {
                            if ("getType".equals(method.getName())) {
                                return android.app.Application.class;
                            }
                            if ("toString".equals(method.getName())) {
                                return "TypeReference<Application>";
                            }
                            if ("hashCode".equals(method.getName())) return 0;
                            if ("equals".equals(method.getName())) return proxy == args[0];
                            throw new UnsupportedOperationException(method.getName());
                        }
                    });
            for (Method method : instance.getClass().getMethods()) {
                if ("get".equals(method.getName()) && method.getParameterTypes().length == 1
                        && method.getParameterTypes()[0].isAssignableFrom(typeReferenceClass)) {
                    Object app = method.invoke(instance, typeReference);
                    if (app instanceof Context) return (Context) app;
                }
            }
        } catch (Throwable ignored) {
            // 宿主无 Injekt 时走下一条
        }
        return null;
    }

    private static Context contextViaActivityThread() {
        try {
            Class<?> activityThread = Class.forName("android.app.ActivityThread");
            Object app = activityThread.getMethod("currentApplication").invoke(null);
            if (app instanceof Context) return (Context) app;
        } catch (Throwable ignored) {
            // 隐藏 API 被拦时退化为 cache 文件/内存
        }
        return null;
    }

    private static String readFile(File file) {
        try {
            if (!file.isFile()) return null;
            FileInputStream in = new FileInputStream(file);
            try {
                ByteArrayOutputStream out = new ByteArrayOutputStream();
                byte[] buffer = new byte[4096];
                int read;
                while ((read = in.read(buffer)) > 0) out.write(buffer, 0, read);
                return new String(out.toByteArray(), UTF8);
            } finally {
                in.close();
            }
        } catch (Exception e) {
            return null;
        }
    }

    private static void writeFile(File file, String text) {
        try {
            File parent = file.getParentFile();
            if (parent != null) parent.mkdirs();
            FileOutputStream out = new FileOutputStream(file);
            try {
                out.write(text.getBytes(UTF8));
            } finally {
                out.close();
            }
        } catch (Exception ignored) {
            // 见 saveState 注释
        }
    }

    // ---- 设备注册（ttEncrypt） ----

    private State registerDevice() throws Exception {
        String[] models = {"RMX1931", "MI8", "Honor10", "P30", "V1921A", "Redmi Note 7",
            "Redmi K20 Pro", "MI 9", "Mi 10 Pro", "SM-G9750", "Pixel 6", "HD1910",
            "M2011K2C", "LIO-AN00", "VOG-TL00", "PCLM10", "GM1900", "Pixel 7 Pro",
            "Pixel 6a", "SM-N9760", "POCO F1"};
        String[] brands = {"realme", "Xiaomi", "Huawei", "OPPO", "vivo", "samsung",
            "OnePlus", "google", "Redmi", "HONOR", "motorola", "POCO"};
        String[][] osVers = {{"9", "29"}, {"10", "30"}, {"11", "31"},
            {"12", "32"}, {"13", "33"}, {"14", "34"}};
        String model = models[RANDOM.nextInt(models.length)];
        String brand = brands[RANDOM.nextInt(brands.length)];
        String[] os = osVers[RANDOM.nextInt(osVers.length)];
        long now = System.currentTimeMillis();

        JSONObject header = new JSONObject();
        header.put("display_name", "番茄免费小说");
        header.put("aid", 1967);
        header.put("channel", "43536163a");
        header.put("package", "com.dragon.read");
        header.put("sdk_version", "3.7.0-rc.25-fanqie-xiaoshuo");
        header.put("sdk_target_version", 29);
        header.put("git_hash", "711d1a7");
        header.put("density_dpi", 240);
        header.put("display_density", "hdpi");
        header.put("resolution", "720x1280");
        header.put("language", "zh");
        header.put("timezone", 8);
        header.put("access", "wifi");
        header.put("not_request_sender", 0);
        header.put("carrier", "CHINA MOBILE");
        header.put("mcc_mnc", "46000");
        header.put("region", "CN");
        header.put("tz_name", "Asia/Shanghai");
        header.put("tz_offset", 28800);
        header.put("sim_region", "cn");
        header.put("sim_serial_number", new JSONArray());
        header.put("oaid_may_support", false);
        header.put("device_platform", "android");
        JSONObject custom = new JSONObject();
        custom.put("host_bit", 32);
        custom.put("dragon_device_type", 0);
        header.put("custom", custom);
        header.put("pre_installed_channel", "");
        header.put("is_system_app", 0);
        header.put("sdk_flavor", "china");
        header.put("guest_mode", 0);
        header.put("os", "Android");
        header.put("os_version", os[0]);
        header.put("os_api", Integer.parseInt(os[1]));
        header.put("device_model", model);
        header.put("device_brand", brand);
        header.put("device_manufacturer", brand);
        header.put("cpu_abi", "arm64-v8a");
        header.put("release_build", randHex(7));
        header.put("cdid", UUID.randomUUID().toString());
        header.put("sig_hash", "a4a27c2633195374c15651ffc3c4a497");
        header.put("openudid", randHex(20));
        header.put("clientudid", UUID.randomUUID().toString());
        header.put("req_id", UUID.randomUUID().toString());
        header.put("rom", randHex(14).toUpperCase());
        header.put("rom_version", "coloros__" + randHex(4).toUpperCase() + "."
                + padNumber(RANDOM.nextInt(1000000), 6) + "."
                + padNumber(RANDOM.nextInt(100000000), 8) + " release-keys");
        header.put("apk_first_install_time", now - (long) RANDOM.nextInt(365) * 86400000L);
        JSONObject ipv6 = new JSONObject();
        ipv6.put("type", "client_anpi");
        ipv6.put("value", "::1");
        header.put("ipv6_list", new JSONArray().put(ipv6));

        JSONObject root = new JSONObject();
        root.put("magic_tag", "ss_app_log");
        root.put("header", header);
        root.put("_gen_time", now);
        byte[] json = root.toString().getBytes(UTF8);

        byte[] random = new byte[32];
        RANDOM.nextBytes(random);
        byte[] fixed = base64Decode(
                "TdTC5rgxYgkOUrPHpnM7pByyRiuCmrWKGWs521cXdST0m69/COjWjSanLjfBqVovHwWlGJKu8pSXMrYqOKrdWA==");
        byte[] derived = sha512(concat(sha512(random), fixed));
        byte[] compressed = gzip(json);
        byte[] plain = concat(sha512(compressed), compressed);
        byte[] cipherText = aesCbc(Cipher.ENCRYPT_MODE,
                slice(derived, 0, 16), slice(derived, 16, 32), plain);
        byte[] body = concat(new byte[]{116, 99, 5, 16, 0, 0}, random, cipherText);

        Request request = new Request.Builder()
                .url("https://i.snssdk.com/service/2/device_register/?tt_data=a")
                .header("User-Agent", "okhttp/4.10.0")
                .post(RequestBody.create(
                        MediaType.parse("application/octet-stream; tt-data=a"), body))
                .build();
        String text;
        try (Response response = baseClient().newCall(request).execute()) {
            text = response.body() == null ? "" : response.body().string();
        }
        JSONObject result = new JSONObject(text);
        State device = new State();
        device.deviceId = firstNonBlank(str(result, "device_id_str"), str(result, "device_id"));
        device.iid = firstNonBlank(str(result, "install_id_str"), str(result, "install_id"));
        device.deviceType = model;
        device.deviceBrand = brand;
        device.osVersion = "10";
        if (device.deviceId.isEmpty() || device.iid.isEmpty()) {
            throw new IOException("设备注册失败，请稍后再试");
        }
        return device;
    }

    private static String padNumber(int value, int width) {
        String text = String.valueOf(value);
        StringBuilder out = new StringBuilder();
        for (int i = text.length(); i < width; i++) out.append('0');
        return out.append(text).toString();
    }

    private static String randHex(int length) {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < length; i++) {
            out.append("0123456789abcdef".charAt(RANDOM.nextInt(16)));
        }
        return out.toString();
    }

    // ---- 公共参数与签名 ----

    private static String buildQuery(State device, List<String[]> extra) {
        List<String[]> base = new ArrayList<>();
        base.add(new String[]{"iid", device.iid});
        base.add(new String[]{"device_id", device.deviceId});
        base.add(new String[]{"ac", "wifi"});
        base.add(new String[]{"channel", "43536163a"});
        base.add(new String[]{"aid", "1967"});
        base.add(new String[]{"app_name", "novelapp"});
        base.add(new String[]{"version_code", "70132"});
        base.add(new String[]{"version_name", "7.0.1.32"});
        base.add(new String[]{"device_platform", "android"});
        base.add(new String[]{"os", "android"});
        base.add(new String[]{"ssmix", "a"});
        base.add(new String[]{"os_version", device.osVersion});
        base.add(new String[]{"device_type", device.deviceType});
        base.add(new String[]{"device_brand", device.deviceBrand});
        base.add(new String[]{"update_version_code", "70132"});
        base.add(new String[]{"manifest_version_code", "70132"});
        base.add(new String[]{"pv_player", "70132"});
        base.addAll(extra);
        StringBuilder out = new StringBuilder();
        for (String[] pair : base) {
            if (out.length() > 0) out.append('&');
            out.append(quotePlus(pair[0])).append('=').append(quotePlus(pair[1]));
        }
        return out.toString();
    }

    static String quotePlus(String text) {
        StringBuilder out = new StringBuilder();
        for (byte b : text.getBytes(UTF8)) {
            int c = b & 0xff;
            if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z')
                    || (c >= '0' && c <= '9') || c == '_' || c == '.'
                    || c == '-' || c == '~') {
                out.append((char) c);
            } else if (c == 0x20) {
                out.append('+');
            } else {
                out.append('%');
                String hex = Integer.toHexString(c).toUpperCase();
                if (hex.length() < 2) out.append('0');
                out.append(hex);
            }
        }
        return out.toString();
    }

    private static Map<String, String> signHeaders(String query, byte[] body) {
        String stub = body != null && body.length > 0 ? hexEncode(md5(body)) : "";
        long nowMs = System.currentTimeMillis();
        long ts = nowMs / 1000;
        Map<String, String> headers = new LinkedHashMap<>();
        headers.put("x-argus", argus(query, stub, ts, RANDOM.nextInt() & 0x7ffffffe));
        headers.put("x-ladon", ladon(ts));
        headers.put("x-khronos", String.valueOf(ts));
        headers.put("x-ss-req-ticket", String.valueOf(nowMs));
        headers.put("User-Agent", UA);
        if (!stub.isEmpty()) headers.put("X-SS-STUB", stub);
        return headers;
    }

    private static final byte[] SIGN_KEY = hexDecode(
            "ac1adaae95a7af94a5114ab3b3a97dd80050aa0a39314c40528caec95256c28c");
    private static final byte[] LOW_RAND = {(byte) 0xf2, (byte) 0x81};
    private static final byte[] HIGH_RAND = {0x61, 0x6f};
    private static final byte[] XOR_PREFIX = {
        (byte) 0xf2, (byte) 0xf7, (byte) 0xfc, (byte) 0xff,
        (byte) 0xf2, (byte) 0xf7, (byte) 0xfc, (byte) 0xff};
    private static final byte[] ARGUS_HEADER = {
        (byte) 0xa6, 0x6e, (byte) 0xad, (byte) 0x9f, 0x77, 0x01, (byte) 0xd0, 0x0c, 0x18};

    /** Argus 新形状（0.0.8）：field20=738，field23 带机型/os/googleplay。 */
    static String argus(String query, String stubHex, long ts, int rand) {
        Map<String, String> params = parseParams(query);
        byte[] bodyHash = slice(sm3(stubHex != null && !stubHex.isEmpty()
                ? hexDecode(stubHex) : new byte[16]), 0, 6);
        byte[] queryHash = slice(sm3(query != null && !query.isEmpty()
                ? query.getBytes(UTF8) : new byte[16]), 0, 6);
        PbWriter writer = new PbWriter();
        writer.varint(1, 0x20200929L * 2).varint(2, 2).varint(3, rand & 0xffffffffL)
                .str(4, "1967")
                .str(5, valueOr(params.get("device_id"), ""))
                .str(6, "1611921764")
                .str(7, valueOr(params.get("version_name"), ""))
                .str(8, "v04.04.05-ov-android")
                .varint(9, 134744640)
                .bytes(10, new byte[8])
                .varint(11, 0)
                .varint(12, ts * 2)
                .bytes(13, bodyHash)
                .bytes(14, queryHash)
                .varint(20, 738);
        PbWriter device = new PbWriter();
        device.str(1, decodeQueryValue(valueOr(params.get("device_type"), "P30")))
                .str(2, valueOr(params.get("os_version"), "10"))
                .str(3, "googleplay")
                .varint(4, 1342177280L);
        writer.bytes(23, device.toByteArray());

        byte[] protobuf = pad16(writer.toByteArray());
        byte[] sm3Out = sm3(concat(SIGN_KEY, LOW_RAND, HIGH_RAND, SIGN_KEY));
        long[] simonKey = new long[4];
        for (int i = 0; i < 4; i++) simonKey[i] = readLe64(sm3Out, i * 8);
        byte[] encrypted = new byte[protobuf.length];
        for (int offset = 0; offset < protobuf.length; offset += 16) {
            long[] block = simonEncrypt(readLe64(protobuf, offset),
                    readLe64(protobuf, offset + 8), simonKey);
            writeLe64(encrypted, offset, block[0]);
            writeLe64(encrypted, offset + 8, block[1]);
        }
        byte[] data = concat(XOR_PREFIX, encrypted);
        for (int i = 8; i < data.length; i++) data[i] ^= data[i % 8];
        reverse(data);
        byte[] plain = concat(ARGUS_HEADER, data, HIGH_RAND);
        byte[] cipherText = aesCbc(Cipher.ENCRYPT_MODE,
                md5(slice(SIGN_KEY, 0, 16)), md5(slice(SIGN_KEY, 16, 32)), plain);
        return base64Encode(concat(LOW_RAND, cipherText));
    }

    static String ladon(long ts) {
        byte[] random = new byte[4];
        RANDOM.nextBytes(random);
        String keyHex = hexEncode(md5(concat(random, "1967".getBytes(UTF8))));
        byte[] encrypted = speckEncrypt(keyHex.getBytes(UTF8),
                (ts + "-1611921764-1967").getBytes(UTF8));
        return base64Encode(concat(random, encrypted));
    }

    private static String valueOr(String value, String fallback) {
        return value == null ? fallback : value;
    }

    private static String decodeQueryValue(String value) {
        try {
            return URLDecoder.decode(value.replace("+", " "), "UTF-8");
        } catch (Exception e) {
            return value;
        }
    }

    /** protobuf writer，varint 一律截断 32 位（参考实现行为）。 */
    private static final class PbWriter {
        private final ByteArrayOutputStream out = new ByteArrayOutputStream();

        PbWriter varintRaw(long value) {
            long n = value & 0xffffffffL;
            while (n >= 0x80) {
                out.write((int) ((n & 0x7f) | 0x80));
                n >>>= 7;
            }
            out.write((int) n);
            return this;
        }

        PbWriter varint(int field, long value) {
            varintRaw((long) field << 3);
            return varintRaw(value);
        }

        PbWriter bytes(int field, byte[] data) {
            varintRaw(((long) field << 3) | 2);
            varintRaw(data.length);
            out.write(data, 0, data.length);
            return this;
        }

        PbWriter str(int field, String text) {
            return bytes(field, text.getBytes(UTF8));
        }

        byte[] toByteArray() {
            return out.toByteArray();
        }
    }

    private static long rol64(long value, int bits) {
        return (value << bits) | (value >>> (64 - bits));
    }

    private static long ror64(long value, int bits) {
        return rol64(value, 64 - bits);
    }

    private static long[] simonEncrypt(long x, long y, long[] key) {
        long z4 = 0x3dc94c3a046d678bL;
        long[] k = new long[72];
        System.arraycopy(key, 0, k, 0, 4);
        for (int i = 4; i < 72; i++) {
            long tmp = ror64(k[i - 1], 3) ^ k[i - 3];
            tmp ^= ror64(tmp, 1);
            k[i] = (~k[i - 4]) ^ tmp ^ ((z4 >>> ((i - 4) % 62)) & 1L) ^ 3L;
        }
        for (int i = 0; i < 72; i++) {
            long tmp = y;
            y = x ^ ((rol64(y, 1) & rol64(y, 8)) ^ rol64(y, 2) ^ k[i]);
            x = tmp;
        }
        return new long[]{x, y};
    }

    private static byte[] speckEncrypt(byte[] key, byte[] plaintext) {
        long[] ks = new long[34];
        // ls 前 3 个是 key 的后三个字，生成的新字依次 append 在其后，
        // 不能覆盖 ls[1]/ls[2]（后续轮次还要用）。
        long[] ls = new long[36];
        ks[0] = readLe64(key, 0);
        ls[0] = readLe64(key, 8);
        ls[1] = readLe64(key, 16);
        ls[2] = readLe64(key, 24);
        for (int x = 0; x < 33; x++) {
            long newX = x ^ (ror64(ls[x], 8) + ks[x]);
            ls[x + 3] = newX;
            ks[x + 1] = newX ^ rol64(ks[x], 3);
        }
        byte[] padded = pad16(plaintext);
        byte[] out = new byte[padded.length];
        for (int offset = 0; offset < padded.length; offset += 16) {
            long y = readLe64(padded, offset);
            long x = readLe64(padded, offset + 8);
            for (int i = 0; i < ks.length; i++) {
                x = ks[i] ^ (ror64(x, 8) + y);
                y = x ^ rol64(y, 3);
            }
            writeLe64(out, offset, y);
            writeLe64(out, offset + 8, x);
        }
        return out;
    }

    /** SM3（GB/T 32905）纯 Java 实现。 */
    static byte[] sm3(byte[] input) {
        int paddedLength = ((input.length + 9 + 63) / 64) * 64;
        byte[] data = new byte[paddedLength];
        System.arraycopy(input, 0, data, 0, input.length);
        data[input.length] = (byte) 0x80;
        long bitLength = (long) input.length * 8L;
        for (int i = 0; i < 8; i++) {
            data[paddedLength - 1 - i] = (byte) (bitLength >>> (i * 8));
        }
        int[] state = {0x7380166f, 0x4914b2b9, 0x172442d7, 0xda8a0600,
            0xa96f30bc, 0x163138aa, 0xe38dee4d, 0xb0fb0e4e};
        int[] words = new int[68];
        for (int offset = 0; offset < data.length; offset += 64) {
            for (int i = 0; i < 16; i++) {
                words[i] = ((data[offset + i * 4] & 0xff) << 24)
                        | ((data[offset + i * 4 + 1] & 0xff) << 16)
                        | ((data[offset + i * 4 + 2] & 0xff) << 8)
                        | (data[offset + i * 4 + 3] & 0xff);
            }
            for (int i = 16; i < 68; i++) {
                int x = words[i - 16] ^ words[i - 9] ^ rotate32(words[i - 3], 15);
                words[i] = x ^ rotate32(x, 15) ^ rotate32(x, 23)
                        ^ rotate32(words[i - 13], 7) ^ words[i - 6];
            }
            int a = state[0], b = state[1], c = state[2], d = state[3];
            int e = state[4], f = state[5], g = state[6], h = state[7];
            for (int i = 0; i < 64; i++) {
                int a12 = rotate32(a, 12);
                int s1 = rotate32(a12 + e
                        + rotate32(i < 16 ? 0x79cc4519 : 0x7a879d8a, i), 7);
                int s2 = s1 ^ a12;
                int ff = i < 16 ? a ^ b ^ c : (a & b) | (a & c) | (b & c);
                int gg = i < 16 ? e ^ f ^ g : (e & f) | (~e & g);
                int t1 = ff + d + s2 + (words[i] ^ words[i + 4]);
                int t2 = gg + h + s1 + words[i];
                d = c;
                c = rotate32(b, 9);
                b = a;
                a = t1;
                h = g;
                g = rotate32(f, 19);
                f = e;
                e = t2 ^ rotate32(t2, 9) ^ rotate32(t2, 17);
            }
            int[] next = {a, b, c, d, e, f, g, h};
            for (int i = 0; i < 8; i++) state[i] ^= next[i];
        }
        byte[] digest = new byte[32];
        for (int i = 0; i < 8; i++) {
            digest[i * 4] = (byte) (state[i] >>> 24);
            digest[i * 4 + 1] = (byte) (state[i] >>> 16);
            digest[i * 4 + 2] = (byte) (state[i] >>> 8);
            digest[i * 4 + 3] = (byte) state[i];
        }
        return digest;
    }

    private static int rotate32(int value, int bits) {
        int n = bits & 31;
        return (value << n) | (value >>> ((32 - n) & 31));
    }

    // ---- 章节/图片解密 ----

    private static final byte[] SHARED_KEY = {
        (byte) 172, 37, (byte) 198, 125, (byte) 221, (byte) 143, 56, (byte) 193,
        (byte) 179, 122, 35, 72, (byte) 130, (byte) 142, 34, 46};

    static String registerKeyContent(String deviceId) {
        String alphabet = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        byte[] iv = new byte[16];
        for (int i = 0; i < 16; i++) {
            iv[i] = (byte) alphabet.charAt(RANDOM.nextInt(alphabet.length()));
        }
        byte[] data = new byte[8];
        writeLe64(data, 0, Long.parseUnsignedLong(deviceId));
        return base64Encode(concat(iv,
                aesCbc(Cipher.ENCRYPT_MODE, SHARED_KEY, iv, data)));
    }

    static byte[] parseRegisterKey(String base64) {
        byte[] buffer = base64Decode(base64);
        return aesCbc(Cipher.DECRYPT_MODE, SHARED_KEY,
                slice(buffer, 0, 16), slice(buffer, 16, buffer.length));
    }

    static byte[] decryptChapter(String base64, byte[] key, int compressStatus)
            throws Exception {
        byte[] buffer = base64Decode(base64);
        byte[] plain = aesCbc(Cipher.DECRYPT_MODE, key,
                slice(buffer, 0, 16), slice(buffer, 16, buffer.length));
        return compressStatus == 1 ? gunzip(plain) : plain;
    }

    /** 图片布局：IV(12) + 密文 + tag(16)，key 为 encrypt_key 的 hex 解码。 */
    static byte[] decryptImage(byte[] data, String encryptKeyHex) throws Exception {
        byte[] key = hexDecode(encryptKeyHex);
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, new SecretKeySpec(key, "AES"),
                new GCMParameterSpec(128, slice(data, 0, 12)));
        return cipher.doFinal(data, 12, data.length - 12);
    }

    // ---- 基础工具 ----

    private static byte[] aesCbc(int mode, byte[] key, byte[] iv, byte[] data) {
        try {
            Cipher cipher = Cipher.getInstance("AES/CBC/PKCS5Padding");
            cipher.init(mode, new SecretKeySpec(key, "AES"), new IvParameterSpec(iv));
            return cipher.doFinal(data);
        } catch (Exception e) {
            throw new IllegalStateException("AES-CBC 失败", e);
        }
    }

    private static byte[] md5(byte[] data) {
        try {
            return MessageDigest.getInstance("MD5").digest(data);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static byte[] sha512(byte[] data) {
        try {
            return MessageDigest.getInstance("SHA-512").digest(data);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static byte[] gzip(byte[] data) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        GZIPOutputStream gzip = new GZIPOutputStream(out);
        gzip.write(data);
        gzip.close();
        return out.toByteArray();
    }

    private static byte[] gunzip(byte[] data) throws IOException {
        GZIPInputStream in = new GZIPInputStream(new ByteArrayInputStream(data));
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buffer = new byte[8192];
        int read;
        while ((read = in.read(buffer)) > 0) out.write(buffer, 0, read);
        in.close();
        return out.toByteArray();
    }

    private static byte[] pad16(byte[] data) {
        int pad = 16 - data.length % 16;
        byte[] out = new byte[data.length + pad];
        System.arraycopy(data, 0, out, 0, data.length);
        for (int i = data.length; i < out.length; i++) out[i] = (byte) pad;
        return out;
    }

    private static byte[] concat(byte[]... parts) {
        int length = 0;
        for (byte[] part : parts) length += part.length;
        byte[] out = new byte[length];
        int offset = 0;
        for (byte[] part : parts) {
            System.arraycopy(part, 0, out, offset, part.length);
            offset += part.length;
        }
        return out;
    }

    private static byte[] slice(byte[] data, int from, int to) {
        byte[] out = new byte[to - from];
        System.arraycopy(data, from, out, 0, out.length);
        return out;
    }

    private static void reverse(byte[] data) {
        for (int i = 0, j = data.length - 1; i < j; i++, j--) {
            byte tmp = data[i];
            data[i] = data[j];
            data[j] = tmp;
        }
    }

    private static long readLe64(byte[] data, int offset) {
        long value = 0;
        for (int i = 7; i >= 0; i--) {
            value = (value << 8) | (data[offset + i] & 0xffL);
        }
        return value;
    }

    private static void writeLe64(byte[] data, int offset, long value) {
        for (int i = 0; i < 8; i++) {
            data[offset + i] = (byte) (value >>> (i * 8));
        }
    }

    static String hexEncode(byte[] data) {
        StringBuilder out = new StringBuilder();
        for (byte b : data) {
            String hex = Integer.toHexString(b & 0xff);
            if (hex.length() < 2) out.append('0');
            out.append(hex);
        }
        return out.toString();
    }

    static byte[] hexDecode(String hex) {
        byte[] out = new byte[hex.length() / 2];
        for (int i = 0; i < out.length; i++) {
            out[i] = (byte) Integer.parseInt(hex.substring(i * 2, i * 2 + 2), 16);
        }
        return out;
    }

    private static final String BASE64_ALPHABET =
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    static String base64Encode(byte[] data) {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < data.length; i += 3) {
            int remaining = data.length - i;
            int value = (data[i] & 0xff) << 16;
            if (remaining > 1) value |= (data[i + 1] & 0xff) << 8;
            if (remaining > 2) value |= data[i + 2] & 0xff;
            out.append(BASE64_ALPHABET.charAt((value >>> 18) & 63));
            out.append(BASE64_ALPHABET.charAt((value >>> 12) & 63));
            out.append(remaining > 1 ? BASE64_ALPHABET.charAt((value >>> 6) & 63) : '=');
            out.append(remaining > 2 ? BASE64_ALPHABET.charAt(value & 63) : '=');
        }
        return out.toString();
    }

    static byte[] base64Decode(String text) {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        int accumulator = 0;
        int bits = 0;
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '=' || Character.isWhitespace(c)) continue;
            int value = BASE64_ALPHABET.indexOf(c);
            if (value < 0) continue;
            accumulator = (accumulator << 6) | value;
            bits += 6;
            if (bits >= 8) {
                bits -= 8;
                out.write((accumulator >>> bits) & 0xff);
            }
        }
        return out.toByteArray();
    }
}

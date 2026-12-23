# 番茄漫画（Android / Tachiyomi·Mihon）

1.4.3（versionCode 3）重写。包名 `eu.kanade.tachiyomi.extension.zh.mangadockfanqie`、
source id `7793459122584111744`、baseUrl `https://fanqienovel.com` 均与旧版一致；
**签名为新 keystore，与旧版不同，用户须先卸载旧扩展再安装**（书架作品保留）。

## 实现要点

旧版固定设备身份的搜索已被服务端限流（HTTP 200 空 body）。本版：

- 真注册设备身份：`POST i.snssdk.com/service/2/device_register/?tt_data=a`
  （ttEncrypt，aid=1967 / com.dragon.read），注册后调 privilege/add 激活，
  身份与章节密钥持久化到 SharedPreferences（`mangadock_fanqie`）。
- 每请求现签 Argus（新形状 0.0.8）+ Ladon；主 host
  `reading.snssdk.com`，备 host `api5-normal-sinfonlinec.fqnovel.com`。
- 空 200 策略：换备 host 重签重试 → 仍空轮换新身份（重新注册 +
  privilege + registerkey）→ 仍空报错。
- 搜索：`bookapi/search/tab/v/` tab_type=8（漫画），分页靠 passback。
- 目录/详情：`bookapi/directory/all_items/v`（book_info 作详情）。
- 章节：`crypt/registerkey` + `reader/batch_full/v`，AES-128-CBC 解密
  （compress_status=1 时 gunzip）；图片 AES-256-GCM
  （IV12 + 密文 + tag16），在 OkHttp 拦截器里解密，签名 URL 过期时
  按页码重新取流。热门页无已验证榜单接口，用漫画 tab 搜索兜底。

源码单文件 `src/main/java/Fanqie.java`，结构与 baozimhapp/kalamanhua
一致（host-api 为宿主 ABI 桩，仅编译期使用，不打包进 APK）。

## 构建

需要 JDK 17 与 Android SDK（platform android-34、build-tools 34.0.0）：

```bash
export ANDROID_BUILD_TOOLS=$ANDROID_HOME/build-tools/34.0.0
export ANDROID_PLATFORM_JAR=$ANDROID_HOME/platforms/android-34/android.jar
export FANQIE_BUILD_DIR=/tmp/fanqie-build
./build.sh   # 产出 $FANQIE_BUILD_DIR/unsigned.apk
```

签名（keystore 不进公开仓库，密码只经环境变量传入）：

```bash
export FANQIE_KEYSTORE=/path/to/fanqie-release.keystore
export FANQIE_KS_PASS='…'
export FANQIE_KEY_ALIAS=fanqie
export FANQIE_APK_OUT=../../apk/tachiyomi-zh.mangadockfanqie-v1.4.3.apk
./build.sh
```

## 实测（JVM）

`test/LiveCheck.java` 全链路：搜索两页 → 详情 → 目录 → 章节图片 →
GCM 解密 → 热门。编译运行需要真实 org.json jar 排在 android.jar 之前，
并用 `-Dfanqie.state.file=<path>` 持久化测试身份：

```bash
curl -O https://repo.maven.apache.org/maven2/org/json/json/20240303/json-20240303.jar
javac --release 8 -encoding UTF-8 \
  -cp json-20240303.jar:$ANDROID_PLATFORM_JAR:$FANQIE_BUILD_DIR/deps/okhttp.jar:$FANQIE_BUILD_DIR/deps/okio.jar:$FANQIE_BUILD_DIR/host \
  -d /tmp/fanqie-test src/main/java/Fanqie.java test/LiveCheck.java
java -Dfanqie.state.file=/tmp/fanqie-state.json \
  -cp /tmp/fanqie-test:json-20240303.jar:$ANDROID_PLATFORM_JAR:$FANQIE_BUILD_DIR/deps/okhttp.jar:$FANQIE_BUILD_DIR/deps/okio.jar:$FANQIE_BUILD_DIR/host \
  eu.kanade.tachiyomi.extension.zh.mangadockfanqie.LiveCheck 一人之下
```

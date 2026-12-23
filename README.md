# Tachimanga ｜ Mihon ｜ Aidoku 中文漫画源扩展指南

本仓库提供面向 **Tachimanga、 Aidoku 和 Mihon** 的中文漫画源扩展插件。

## 安装扩展

### 添加仓库

**Tachimanga | Mihon 源列表地址：**

```text
https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/index.min.json
```

**Aidoku 专用源列表地址：**

```text
https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/aidoku/index.min.json
```

### 手动安装

也可从下方[漫画源列表](#漫画源列表)下载单个 APK。在 Tachimanga 的「浏览 → 扩展」页面点击右上角「+」，选择下载的文件进行导入。

## 漫画源列表

下表列出 Tachimanga 和 Mihon 的 APK 版本。

<!-- sources:start -->
| 漫画源 | 站点 | 扩展版本 | APK | 网络 |
| --- | --- | --- | --- | --- |
| 瓜子漫画 | [www.guazimanhua.com](https://www.guazimanhua.com) | 1.4.1 | [下载](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/apk/tachiyomi-zh.mangadockguazimanhua-v1.4.1.apk) | 国内网络 |
| 包子漫画.org | [baozimh.org](https://baozimh.org) | 1.4.3 | [下载](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/apk/tachiyomi-zh.mangadockbaozimhorg-v1.4.3.apk) | 国内网络 |
| 嬉皮漫画 | [m.hipmh.com](https://m.hipmh.com) | 1.4.4 | [下载](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/apk/tachiyomi-zh.mangadockhipmh-v1.4.4.apk) | 国内网络 |
| 漫小肆 | [mxs12.cc](https://mxs12.cc) | 1.4.3 | [下载](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/apk/tachiyomi-zh.mangadockmxs-v1.4.3.apk) | 国内网络 |
| 卡拉漫画 | [www.kalamhw.com](https://www.kalamhw.com) | 1.4.2 | [下载](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/apk/tachiyomi-zh.mangadockkalamanhua-v1.4.2.apk) | 国内网络 |
| 包子漫画.app | [appcn.baozimh.com](https://appcn.baozimh.com) | 1.4.6 | [下载](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/apk/tachiyomi-zh.mangadockbaozimhapp-v1.4.6.apk) | 国内网络 |
| 番茄漫画 | [fanqienovel.com](https://fanqienovel.com) | 1.4.3 | [下载](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/apk/tachiyomi-zh.mangadockfanqie-v1.4.3.apk) | 国内网络 |
<!-- sources:end -->

**番茄漫画 APK 1.4.3** 已重写签名协议（真注册设备身份 + Argus/Ladon 现签，空响应自动换 host/轮换身份），修复旧版搜不到的问题，沿用原包名和源 ID。这一版使用新签名。如果 Tachimanga 提示签名不同或无法覆盖，移除旧扩展后从仓库安装 1.4.3。Mihon／Android 需要先卸载旧扩展 APK，再安装新版。

**卡拉漫画 APK 1.4.2** 已同步修复关键词搜索、分页和章节图片，沿用原包名和源 ID。这一版使用新签名。如果 Tachimanga 提示签名不同或无法覆盖，移除旧扩展后从仓库安装 1.4.2。Mihon／Android 需要先卸载旧扩展 APK，再安装新版。

**Aidoku 卡拉漫画 v3** 已切换到 [kalamhw.com](https://www.kalamhw.com)，并修复关键词搜索、分页和章节解析。刷新 [Aidoku 源列表](aidoku/index.json)即可更新，也可[下载 v3 安装包](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/aidoku/sources/zh.mangadockkalamanhua-v3.aix)。

> 包子漫画.app 走的是官方 App 接口（`/baozimhapp/*`），与包子漫画.org 的网页解析是两个独立源，包名与数据互不相通，可以同时安装。

**包子漫画.app 1.4.6** 修复了详情页封面和书名空白。站点把封面放在 `amp-img` 和 `property="og:image"` 上，旧版只认 `name="og:image"`，匹配失败后会用空地址盖掉列表里已经有的封面和书名。

**Aidoku 包子漫画.app v3** 使用同一套解析。刷新 [Aidoku 源列表](aidoku/index.json)即可更新，也可[下载 v3 安装包](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/aidoku/sources/zh.mangadockbaozimhapp-v3.aix)。

**Aidoku 包子漫画.org v2** 修复了详情页封面空白。旧版用选择器 `og:image` 找封面，冒号会被当成伪类，匹配失败后详情页只剩灰块。作品名和章节不受影响。刷新 [Aidoku 源列表](aidoku/index.json)即可更新，也可[下载 v2 安装包](https://raw.githubusercontent.com/dddinmx/MangaDock-extensions/main/aidoku/sources/zh.mangadockbaozimhorg-v2.aix)。

## 客户端兼容

| 阅读器 | 适用范围 |
| --- | --- |
| [Aidoku](https://aidoku.app) | IOS自签客户端. |
| [Tachimanga](https://tachimanga.app/) | IOS客户端. |
| [Mihon](https://mihon.app/) | 适用于仍兼容 API 1.4 扩展的版本。要求 TachiyomiX 1.6 的版本不能使用扩展. |

## 常见问题

### 安装后仍显示旧版本

先核对已安装版本与[漫画源列表](#漫画源列表)或 [Aidoku 源列表](aidoku/index.json)是否一致。刷新仓库列表并重新打开客户端后，再检查更新。
如果版本仍未变化，可在扩展页移除旧扩展，再从仓库重新安装。书架作品保留即可。

### 简介、章节或图片加载失败

先在浏览器中检查对应源站是否可以访问，再回到作品页面下拉刷新。源站可访问情况可能随网络、地区和网站结构变化。
仍无法加载时，请提交 [Issue](https://github.com/dddinmx/MangaDock-extensions/issues/new)，并提供：

- 阅读器名称与版本。
- 漫画源名称和扩展版本。
- 漫画名称或作品链接。
- 失败的位置：搜索、简介、章节列表或图片。
- 页面显示的错误信息；没有提示时也请说明。

## 相关文档

- [Tachimanga 扩展开发指南](https://tachimanga.app/help/guides/extensions_guide.html)
- [Tachimanga 扩展仓库说明](https://tachimanga.app/help/guides/repositories.html)
- [Aidoku 官网](https://aidoku.app/)
- [aidoku-rs 源开发文档](https://aidoku.github.io/aidoku-rs/book/)
- [当前仓库索引](index.json)
- [Aidoku 源列表索引](aidoku/index.json)
- [问题反馈](https://github.com/dddinmx/MangaDock-extensions/issues)

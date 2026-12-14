# 智浏览器 5.0 · Zhi Browser

[下载 Windows x64 公开预览](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.6/Zhi-Browser-Setup-5.0.0-beta.6.exe) · [5.0 Beta 6 发布页](https://github.com/dzejy/zhi-browser/releases/tag/v5.0.0-beta.6) · [浏览器官网](https://browser.zzhi.tech/) · [4.0 稳定版](https://github.com/dzejy/zhi-browser/releases/tag/v4.0.0)

智浏览器把日常浏览、阅读和研究放在同一扇窗口里。5.0 使用 Rust、GPUI 和 CEF 重新实现，保留雪山、六组磨砂导航和飘雪清雪。所有用户使用同一安装包，默认炫，也可在外观设置里切换到雅。

[![智浏览器 5.0 炫风格原作首页实拍](zhi-web/v5/home-beta5.webp)](https://browser.zzhi.tech/#classic-home)

## 可以体验什么

- **雪山首页**　移动鼠标留下雪迹，点圆形 Z 清雪并切换专注构图。点击工具栏的闪电可在当前位置打开快查。
- **按项目切换**　工作区关联自己的环境与网络线路。点击图标或在图标区滚动即可切换。
- **就近查阅**　在发起操作的一侧临时查看工具。需要常用时再停靠，网页工具栏可自动收起。
- **阅读与整理**　按来源分组，保存动态文件夹，最多四页对照。把摘录、笔记和来源放在一起，生成 PDF、Excel、Markdown 或 HTML。
- **按需协作**　离线即可整理资料。连接模型及外部客户端前核对权限与范围。只读队列支持在指定文档间依次阅读，随时可取回。

## 下载前请了解

5.0.0-beta.6 是公开预览。4.0 的安装和资料保留在原目录。建议先使用独立档案，迁移时保留原件的备份。在线自动更新未启用。

Bitwarden 和 Meta Muse 使用独立窗口，可跟随系统或直连，普通标签不会共享登录状态。真实保险库填充、Muse 接管和个人套餐推理尚未验证。协作测试出现过额外点击和退出超时，暂不建议用于敏感网页及无人值守操作。详见[更新说明和已知限制](RELEASE-5.0.0-beta.6.md)。

| Windows x64 预览包 | 发布信息 |
| --- | --- |
| 文件 | `Zhi-Browser-Setup-5.0.0-beta.6.exe` · 212.7 MiB |
| SHA-256 | `ff5c6715bc9a2189e5505fb54df057a1e2be9da246eeae03720ddef2d91d90e9` |
| 分离签名 | [安装包签名](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.6/Zhi-Browser-Setup-5.0.0-beta.6.exe.sig) · [校验清单](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.6/SHA256SUMS.txt) · [清单签名](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.6/SHA256SUMS.txt.sig) · [公钥](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.6/zhi-browser-signing.pub) |
| Ed25519 公钥指纹 | `SHA256:8XhCtsPY5XaYrTrh0O4swF0cWh5rOVW8HTalhz7v1Vg` |
| Windows Authenticode | 未嵌入代码签名 |

## 开发与反馈

[5.0 构建说明](BUILD-5.0.md) · [原生源码](native) · [4.0 使用与开发文档](README-4.0.md) · [提交问题](https://github.com/dzejy/zhi-browser/issues)

反馈时请注明版本、使用的风格、复现步骤和预期结果。截图请遮挡账号、网页内容及敏感信息。

© 2026 @Dzejy

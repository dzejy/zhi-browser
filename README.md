# 智浏览器 5.0 · Zhi Browser

[下载 Windows x64 · Beta 7](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1-beta.7/Zhi-Browser-Setup-5.0.1-beta.7.exe)　[官网](https://browser.zzhi.tech/)　[发布说明](RELEASE-5.0.1-beta.7.md)　[4.0 稳定版](https://github.com/dzejy/zhi-browser/releases/tag/v4.0.0)

智浏览器是一款面向 Windows 的桌面浏览器。你可以为工作、学习和日常浏览各建一个工作区，在同一扇窗口里查资料、对照网页、看视频、做笔记。工具用时展开，常用的可以停靠在身边。

[![智浏览器原作雪山首页与炫风格窗口](zhi-web/v5/home-beta5.webp)](https://browser.zzhi.tech/#classic-home)

## 从一张新标签页开始

- **雪山首页**　六组导航收在磨砂卡片里。移动鼠标会留下雪迹，点击圆形 Z 可以清雪并切换构图。界面提供炫、雅两种风格。
- **工作区和标签**　按项目组织标签、固定常用页面、让闲置页面休眠。工作区可以分别选择浏览环境和网络线路，日常工作区默认跟随 Windows。
- **搜索与快查**　第一次单击未聚焦的地址栏可直接替换网址，再次单击定位光标。点闪电展开快查，回车在新标签中搜索，Shift + Enter 在小窗查看。
- **阅读与研究**　最多四页对照阅读，用动态文件夹整理内容，把摘录、来源和笔记保存在一起。研究结果可导出 PDF、Excel、Markdown 或 HTML。
- **音视频**　直接在网页播放器里看视频。H.264 和 AAC 使用 Windows 平台解码，部分格式受设备和系统组件影响。具体覆盖见[播放验证](RELEASE-5.0.1-beta.7.md#媒体播放)。
- **扩展与协作**　从工具栏打开 Bitwarden 或 Meta Muse 侧栏。核验扩展、同意授权并重启后，可在普通标签使用。也可以按需连接模型服务，限定可访问的页面并随时撤销授权。

## 安装与升级

公开预览版 **5.0.1-beta.7** 提供一个 Windows x64 安装包。已有统一版 5.0 用户可在原安装目录升级，程序和个人资料分开保存。升级后请完全退出仍在运行的旧实例，再从开始菜单打开新版。4.0 及旧版独立档案不会自动合并，迁移前建议保留备份。当前需要手动下载安装更新。

Bitwarden 实际保险库填充、Muse 登录后控制标签和个人 AI 套餐授权仍需实账号验收。请先在非敏感页面核对权限。扩展、用户脚本和广告规则的兼容范围见[预览版说明](RELEASE-5.0.1-beta.7.md)。

## 校验下载

| 项目 | 公开预览版 |
| --- | --- |
| 安装文件 | `Zhi-Browser-Setup-5.0.1-beta.7.exe` · 223.9 MiB |
| SHA-256 | `d454df83f6005e87c1442357ba924659020cb1497632581f4901c8831372c08e` |
| SSH 分离签名 | [安装包签名](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1-beta.7/Zhi-Browser-Setup-5.0.1-beta.7.exe.sig) · [校验清单](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1-beta.7/SHA256SUMS.txt) · [清单签名](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1-beta.7/SHA256SUMS.txt.sig) · [公钥](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1-beta.7/zhi-browser-signing.pub) |
| Ed25519 公钥指纹 | `SHA256:8XhCtsPY5XaYrTrh0O4swF0cWh5rOVW8HTalhz7v1Vg` |
| Windows Authenticode | 未嵌入代码签名 |

## 开发与反馈

5.0 使用 Rust、GPUI 和 Chromium Embedded Framework。内核来自 [Sol CEF 的 Windows 构建](https://github.com/sol-browser/cef/releases/tag/engine-158.1.51)。构建入口为 [Build-5.0.ps1](Build-5.0.ps1)，详见[环境、组件与构建方法](BUILD-5.0.md)和[原生源码](native)。历史 Electron 版资料见 [4.0 文档](README-4.0.md)。

[提交问题](https://github.com/dzejy/zhi-browser/issues)时请注明版本、复现步骤和预期结果。视频问题可以附公开页面地址、清晰度和显卡型号。请遮挡私人内容，不要上传账号、密码或浏览器档案。

© 2026 @Dzejy

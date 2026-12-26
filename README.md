# 智浏览器 · Zhi Browser

[下载智浏览器 5.0.1 · Windows x64](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/Zhi-Browser-Setup-5.0.1.exe)　[官网](https://browser.zzhi.tech/)　[发行说明](RELEASE-5.0.1.md)

智浏览器把网页、笔记和常用工具放在同一扇窗口里。打开几页资料并排阅读，把有用的段落连同出处收进笔记。临时离开时，可以把整组标签暂放，下次接着看。

[![雪山首页与炫风格窗口](zhi-web/v5/home-beta5.webp)](https://browser.zzhi.tech/#classic-home)

## 从首页开始

雪山首页有六组磨砂导航卡片。移动鼠标留下雪迹，点击圆形 Z 清雪并切换构图。炫与雅是应用内的两种风格。横向或纵向标签、工具停靠位置和布局预设都可以随时调整。

| 想做的事 | 可以这样用 |
| --- | --- |
| 输入网址或搜索 | 首次单击普通网页地址时全选并复制，再点一下定位，拖动可选取部分文字。Ctrl + L 聚焦地址栏。闪电按钮打开快查，Shift + Enter 用小窗查阅。 |
| 整理标签 | 按项目建工作区，分组、固定或休眠标签，用动态文件夹整理收藏。Ctrl + Shift + A 查找标签，Ctrl + Shift + T 恢复关闭的页面。 |
| 看视频 | 使用网页播放器、媒体控制或画中画。标签静音在刷新和跨站导航后保持。H.264、AAC 等格式使用 Windows 平台解码，支持情况取决于设备和系统组件。 |
| 对照资料 | 最多四页并排阅读。用摘录、截图、引文和来源回跳整理笔记，研究结果可导出 PDF、Excel、Markdown 或 HTML。 |
| 管理下载和网络 | 查看下载进度、暂停与继续传输。默认跟随 Windows 网络设置，按环境选择线路，支持订阅和本地配置导入。 |
| 使用扩展 | 从工具栏打开 Bitwarden 和 Meta Muse 侧栏。核对权限并启用后，重启浏览器，在普通标签中使用。授权可以撤销。 |
| 研究与自动化 | 配置模型服务，比较回答与引用，组合命令链，限定授权页面。也可以使用站点规则、广告过滤和用户脚本。 |

## 安装与资料

Windows x64 只有一个安装包。安装或更新后，从开始菜单打开 **智浏览器**。同一安装目录升级会沿用原资料，校验完成后清理旧程序文件。运行中或被修改的文件可能保留。其他目录的旧档案不会自动合并。当前通过安装包更新。

首次点击复制只适用于已提交的普通网页网址。无痕页、输入草稿、内置页和识别出的敏感链接不会自动复制。分享前仍请检查网址内容。

## 使用范围

- Bitwarden 和 Muse 的装载、标签内入口、撤销和重启已做隔离检查。真实保险库填充、登录后的页面控制和个人 AI 套餐仍需相应账号验证。
- 网页会议、受保护视频、部分扩展接口和用户脚本存在兼容限制，详见[功能验证与限制](RELEASE-5.0.1.md#功能验证与限制)。

## 核对下载

| 项目 | 内容 |
| --- | --- |
| 安装文件 | `Zhi-Browser-Setup-5.0.1.exe` · 224.0 MiB |
| SHA-256 | `d07211d1f26dbc2cf7d0448be9e264bfd74fb685393d16d81d4c6399e27f42f5` |
| Ed25519 分离签名 | [安装包签名](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/Zhi-Browser-Setup-5.0.1.exe.sig) · [校验清单](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/SHA256SUMS.txt) · [清单签名](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/SHA256SUMS.txt.sig) · [公钥](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/zhi-browser-signing.pub) |
| 公钥指纹 | `SHA256:8XhCtsPY5XaYrTrh0O4swF0cWh5rOVW8HTalhz7v1Vg` |
| Windows Authenticode | 未嵌入代码签名，Windows 可能提示未知发布者 |

## 开发与反馈

项目使用 Rust、GPUI 和 Chromium Embedded Framework，内核来自 [Sol CEF 的 Windows 构建](https://github.com/sol-browser/cef/releases/tag/engine-158.1.51)。参阅[构建与测试](BUILD-5.0.md)、[原生源码](native)和[构建入口](Build-5.0.ps1)。

[提交问题](https://github.com/dzejy/zhi-browser/issues)时，请附上版本、复现步骤和预期结果。截图请遮挡私人内容，不要上传账号、密码、订阅链接或完整浏览器档案。

© 2026 @Dzejy

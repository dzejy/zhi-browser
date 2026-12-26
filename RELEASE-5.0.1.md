# 智浏览器 5.0.1

[下载 Windows x64 安装包](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/Zhi-Browser-Setup-5.0.1.exe) · [了解全部功能](https://browser.zzhi.tech/)

## 浏览与交互

- 地址栏首击全选并复制普通网址，再次点击定位，拖动可局部选择。修复快速输入可能漏掉首字、网页延迟通知打断编辑的问题。无痕页、未提交草稿、带账号密码或可识别登录凭据的网址不触发自动复制。
- 标签静音在刷新和跨站打开新页面后保留。手动取消静音后继续沿用新选择。
- 支持更多订阅链接格式，修正部分链接解码和配置识别问题。窗口还原保留最大化前的尺寸。
- 雪山首页减少重复计算积雪高度，保持原有粒子轨迹、配色、清雪操作和构图切换。

## 安装

Windows x64 使用同一套程序。更新沿用原安装和资料目录。新版校验通过后，只清理安装记录与文件清单确认归属的旧程序，跳过被占用或已修改的文件。历史独立档案不自动合并。当前需要下载安装包更新。

## 功能验证与限制

- 已用空白档案检验地址栏、搜索、窗口、分屏、笔记、研究、网络、扩展入口和媒体播放等功能。输入测试使用定向窗口消息。物理输入法、系统剪贴板写入、真实托盘交互及显示器帧率未在独立真机验收。
- 外部页面抽测使用未登录环境。部分站点要求登录或安全验证。测试期间高负载下出现过进程退出超过 9 秒的情况。
- Bitwarden 真实保险库填充、Muse 登录后控制、个人套餐推理和无人值守任务未做真实账号验收。扩展、脚本和广告规则有兼容范围。
- 本机测试的 Widevine 和 PlayReady 配置未通过。无中继 WebRTC 连接未建立，屏幕共享请求会被取消。部分视频会议、付费视频和依赖 WebTransport 的网站可能受影响。

## 下载校验

安装包为 224.0 MiB。SHA-256 为 `d07211d1f26dbc2cf7d0448be9e264bfd74fb685393d16d81d4c6399e27f42f5`。

[安装包签名](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/Zhi-Browser-Setup-5.0.1.exe.sig) · [校验清单](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/SHA256SUMS.txt) · [清单签名](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/SHA256SUMS.txt.sig) · [公钥](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1/zhi-browser-signing.pub)

项目使用 Ed25519 分离签名。公钥指纹为 `SHA256:8XhCtsPY5XaYrTrh0O4swF0cWh5rOVW8HTalhz7v1Vg`。安装包没有嵌入 Windows Authenticode 代码签名。

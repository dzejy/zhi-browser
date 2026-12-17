# 智浏览器 5.0 Beta 7

[下载 Windows x64 安装包](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1-beta.7/Zhi-Browser-Setup-5.0.1-beta.7.exe) · [官网](https://browser.zzhi.tech/) · [构建说明](https://github.com/dzejy/zhi-browser/blob/v5.0.1-beta.7/BUILD-5.0.md)

本次公开预览的完整版本号是 `5.0.1-beta.7`。同一个安装包适用于首次安装和已有统一版 5.0 的原位升级。沿用原安装位置即可保留浏览资料、工作区和设置。升级后请完全退出旧实例，再从开始菜单打开新版。旧版独立档案不会自动合并。在线自动更新尚未启用。

## 媒体播放

此前部分网站在播放器初始化时检测不到 H.264 与 AAC，直接提示浏览器不支持 HTML5。现在由网页内核调用 Windows 的解码能力，普通播放和 Media Source Extensions 分段播放使用原网页播放器。

本版采用 [Sol CEF 158.1.51](https://github.com/sol-browser/cef/releases/tag/engine-158.1.51)，对应 Chromium 158.0.8127.108。安装包保留 Chromium 沙箱，使用与该构建匹配的接口和启动程序。H.264 需要兼容的硬件视频解码，AAC 依赖 Windows Media Foundation。HEVC 播放还取决于显卡、驱动和可用的系统解码组件。

| 验证范围 | 本机结果 |
| --- | --- |
| H.264、HEVC、VP8、VP9、AV1 | 直放和分段播放均解出了画面 |
| AAC、MP3、Opus、Vorbis、FLAC、WAV | 离线解码均得到音频采样 |
| H.264 与 AAC 同一 MP4 | 两种播放路径均连续播放超过 12 秒，同时核验视频帧和音频解码数据 |
| B 站、央视网、YouTube | 同内核静音诊断构建中，匿名普通视频的画面、播放时间和帧数同步推进 |

以上结果来自一台 Windows x64 电脑。没有验证扬声器输出、会员清晰度或付费内容。好看视频的测试页要求验证码，未完成播放确认。Widevine 与 PlayReady 检测未通过，依赖这些组件的受保护内容可能无法播放。

## 日常浏览

- 保留雪山首页、炫雅风格和原有视觉设置。地址栏未聚焦时首次单击全选，再次单击定位光标，拖选可以保留选区。
- 工具栏新增 Bitwarden 和 Meta Muse 侧栏入口。启用普通标签扩展前需要核验扩展包并由使用者授权。已验证侧栏、登录入口、切换与撤销。真实保险库填充和登录后的 Muse 接管仍待实账号验收。
- 修复扩展场景下读取网页辅助功能信息时的崩溃，调整关闭窗口、扩展与网络连接的顺序。删除内置站点账号后立即移除对应填充操作，保存失败时恢复原记录。

## 其他限制

- 屏幕共享请求目前会被取消。为避免网络流量绕过所选代理，浏览器限制非代理 UDP，并关闭 QUIC。实测无中继的 WebRTC 本地连接未建立。视频会议和依赖 WebTransport 的应用需要逐站确认。
- 模型服务、外部客户端及扩展依赖各自的账号、权限和服务可用性。部分用户脚本、扩展接口和广告规则仍有限制。个人套餐推理和无人值守任务未在本轮验收。

## 下载校验

安装包大小约 223.9 MiB。SHA-256 为 `d454df83f6005e87c1442357ba924659020cb1497632581f4901c8831372c08e`。

安装包及 [SHA256SUMS.txt](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1-beta.7/SHA256SUMS.txt) 使用项目原 Ed25519 密钥签署。附件包括对应的 SSH 分离签名及[公钥](https://github.com/dzejy/zhi-browser/releases/download/v5.0.1-beta.7/zhi-browser-signing.pub)，命名空间为 `file`，公钥指纹为 `SHA256:8XhCtsPY5XaYrTrh0O4swF0cWh5rOVW8HTalhz7v1Vg`。安装包未嵌入 Windows Authenticode 签名。

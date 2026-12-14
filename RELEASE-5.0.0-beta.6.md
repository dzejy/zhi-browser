# 智浏览器 5.0 Beta 6

[下载 Windows x64 安装程序](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.6/Zhi-Browser-Setup-5.0.0-beta.6.exe) · [官网](https://browser.zzhi.tech/) · [稳定版 4.0](https://github.com/dzejy/zhi-browser/releases/tag/v4.0.0)

这是 5.0 原生重构的公开预览，适合先用独立资料体验。安装包约 212.7 MiB。安装后默认使用炫，可在外观中切换到雅。5.0 与 4.0 的资料目录分开，旧版和历史测试版的资料不会自动合并。迁移前请保留独立备份，部分凭据需要重新授权。正式在线更新尚未启用。

## Windows 网络线路

- 新建的日常工作区默认跟随 Windows。启用受支持的本机 HTTP 或 SOCKS5 代理后，浏览器随之切换。关闭系统代理后使用系统网络。需要单独绕过代理时，可以明确选择直连。
- 升级会将符合旧版初始设置的日常工作区改为跟随系统，保留已指定的固定线路和暂停设置。旧版未记录选择来源，曾手动选过相同默认直连设置的用户，升级后可能需要再选一次直连。
- 当前仅支持可核对的本机固定代理。遇到 PAC 脚本、远程代理或不支持的组合时会暂停并提示，避免静默切换到直连。暂不支持自动发现代理。连接失败时可从错误页检查当前线路。

## 雪山首页与浏览体验

- 对照 [Zhi 导航](https://www.zzhi.tech/) 恢复雪山缓慢缩放、透光磨砂、六张卡片依次浮现和悬停效果。移动鼠标留下雪迹，点击局部清雪。圆形 Z 清空积雪，触发一阵急雪，在完整导航与放大搜索之间平滑切换。
- 炫风格的活动标签恢复连续彩色流光。前台动画按窗口刷新节奏绘制，保留减少动态效果、高对比度、节能和后台降频。雅风格继续使用独立排版和指示线。
- 默认使用深空黑与绯红。升级时只纠正一次旧版的默认深色天蓝组合。旧版无法区分同一组合是否曾被主动选择，升级后重新选天蓝会保留。自定义 RGB 和单独保存的布局保留。
- 修复地址栏、独立搜索框和首页搜索框边缘及收起工具时的首击失焦。点击闪电就近显示快查，回车在新标签搜索，Shift + Enter 使用小窗，Esc 收起。
- [官网](https://browser.zzhi.tech/) 恢复原版双侧栏、预览卡片、动效和清雪演示，按功能和使用场景介绍产品。

## 试用边界

- 扩展在各自窗口内工作，普通标签不会自动共享登录和密码。尚未验证真实保险库填充、Muse 实际接管或付费套餐的账号资格与推理。脚本和广告规则兼容性有限。
- 协作短测曾出现取回后页面额外点击、保留连接时退出超时。暂不建议将敏感页面或无人值守操作交给 Agent。建议先停止连接再退出。
- 已验证隔离安装、升级、回退和重装，以及合成资料与两套风格的部分场景。尚未完成长期日用、普通系统安装向导和所有硬件组合的验证。反馈请附版本、操作步骤和脱敏截图，勿上传账号、密钥或私人网页。

## 文件校验

安装程序 SHA-256 为 `ff5c6715bc9a2189e5505fb54df057a1e2be9da246eeae03720ddef2d91d90e9`。

安装程序与 [SHA256SUMS.txt](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.6/SHA256SUMS.txt) 均使用原项目 Ed25519 密钥签署，附件包含对应的 SSH 分离签名（命名空间 `file`）与[公钥](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.6/zhi-browser-signing.pub)。公钥指纹为 `SHA256:8XhCtsPY5XaYrTrh0O4swF0cWh5rOVW8HTalhz7v1Vg`。安装程序本身未嵌入 Windows Authenticode 代码签名。

源码见 [v5.0.0-beta.6](https://github.com/dzejy/zhi-browser/tree/v5.0.0-beta.6)。[构建说明与第三方组件](https://github.com/dzejy/zhi-browser/blob/v5.0.0-beta.6/BUILD-5.0.md)。

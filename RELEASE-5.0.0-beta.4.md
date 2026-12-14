# 智浏览器 5.0 Beta 4

[下载 Windows x64 安装程序](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.4/Zhi-Browser-Setup-5.0.0-beta.4.exe) · [官网](https://browser.zzhi.tech/) · [稳定版 4.0](https://github.com/dzejy/zhi-browser/releases/tag/v4.0.0)

这是 5.0 原生重构的公开预览，适合先用独立资料体验。安装包约 212.7 MiB。安装后默认使用炫，可在外观中切换到雅。5.0 与 4.0 的资料目录分开，旧版和历史测试版的资料不会自动合并。迁移前请保留独立备份，部分凭据需要重新授权。正式在线更新尚未启用。

## 这次可以体验什么

- 雪山首页保留六组磨砂导航、54 个网站、飘雪、清雪和 @Dzejy 署名。工具栏可在网页自动收起，移到边缘唤出。
- 工作区支持滚轮切换。标签可按来源分组，整理到多级文件夹或存为动态搜索，最多四页并排对照。
- 阅读时保存摘录和出处，回到原文继续。研究内容可导出 Markdown、HTML、PDF 和 Excel。未连接模型时也能在本机整理。
- Agent 支持按页授权、只读跨页队列、批量整理与主动取回。Bitwarden、Meta Muse、uBlock Origin Lite 和 Tampermonkey 可通过各自的独立直连窗口加载，首次获取需确认权限。安装包不包含第三方扩展或用户资料。

## 试用边界

- 扩展在各自窗口内工作，普通标签不会自动共享登录和密码。尚未验证真实保险库填充、Muse 实际接管或付费套餐的账号资格与推理。脚本和广告规则兼容性有限。
- 协作短测曾出现取回后页面额外点击、保留连接时退出超时。暂不建议将敏感页面或无人值守操作交给 Agent。建议先停止连接再退出。
- 已验证隔离安装、升级、回退和重装，以及合成资料与两套风格的部分场景。尚未完成长期日用、普通系统安装向导和所有硬件组合的验证。反馈请附版本、操作步骤和脱敏截图，勿上传账号、密钥或私人网页。

## 文件校验

安装程序 SHA-256 为 `8c2063ce0d705b2cb2e4699b9eaf035716bc538ad771ad6a91f557e3d1cf03d8`。

安装程序与 [SHA256SUMS.txt](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.4/SHA256SUMS.txt) 均使用原项目 Ed25519 密钥签署，附件包含对应的 SSH 分离签名（命名空间 `file`）与[公钥](https://github.com/dzejy/zhi-browser/releases/download/v5.0.0-beta.4/zhi-browser-signing.pub)。公钥指纹为 `SHA256:8XhCtsPY5XaYrTrh0O4swF0cWh5rOVW8HTalhz7v1Vg`。安装程序本身未嵌入 Windows Authenticode 代码签名。

源码见 [v5.0.0-beta.4](https://github.com/dzejy/zhi-browser/tree/v5.0.0-beta.4)。[构建说明与第三方组件](https://github.com/dzejy/zhi-browser/blob/v5.0.0-beta.4/BUILD-5.0.md)。

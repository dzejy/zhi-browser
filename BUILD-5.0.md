# 智浏览器 5.0 · Windows x64 构建

5.0 由 [Build-5.0.ps1](Build-5.0.ps1) 和 [native](native) 构建。统一发行仅使用原生构建入口和 Default 安装标识。历史 Electron 源码不参与发行。

## 5.0.1 版本依据

- 标签 `v5.0.1`。应用版本 5.0.1，适用于 Windows x64 的安装包，构建清单内通道为 `local-test`。生产自动更新关闭。
- 发布安装包 SHA-256 为 `d07211d1f26dbc2cf7d0448be9e264bfd74fb685393d16d81d4c6399e27f42f5`。本地生成的中文文件名和 GitHub 附件名对应同一份字节内容。
- 运行目录内 `build-manifest.json` 的 SHA-256 为 `e16d61e65eb94b67ad82e12b75c22b33f354141e08fd9ac3aee73cae040d13c2`。其中的 `source_sha256` 为 `d2926c7c83c32ed652ae601761fbb945859a3fdad595921fd011a050788eb56d`。
- [清单生成器](native/pack/assemble.py)按顺序对 icon.ico、Build-5.0.ps1、雪山资源和 native 源码取散列。不同的换行符会改变结果。同一目录保留原始文件字节，构建时不要改写源码。锁文件随源码提供。
- 发布附件提供安装文件与校验清单的 Ed25519 SSH 分离签名。公钥指纹见[更新说明](RELEASE-5.0.1.md)。Windows Authenticode 未签名。项目提交、标签和发行文件的签名均为独立验证项。

## 构建环境

Windows x64、PowerShell 7.2 或以上、Python 3.14、Visual Studio 的 MSVC x64 工具链、Windows SDK、CMake 和 Ninja。打包还需要 NSIS 3，参考 [安装程序构建脚本](native/installer/build.ps1) 的默认路径或使用 MakeNsis 参数指定本机可执行文件。工具链使用 Rust 1.100.1，目标为 x86_64-pc-windows-msvc。

构建入口使用 Task 选择阶段。Prepare 下载并校验项目工具链、按锁文件获取依赖，准备 Python 工具。Check 检查原生应用和各个子模块。Test 执行本地测试。Package 在新的批次目录内制作发行映像、第三方声明与安装程序。Verify 复核同一批次的安装文件与映像。输出目录为 dist 下的批次名，工作缓存保存在 tmp/v5。重复使用已有输出路径会被拒绝。

```powershell
./Build-5.0.ps1 -Task Prepare
./Build-5.0.ps1 -Task Check -Jobs 2
./Build-5.0.ps1 -Task Package -Batch zhi-5.0.1-release -Jobs 2
./Build-5.0.ps1 -Task Verify -Batch zhi-5.0.1-release
```

首次构建需要网络获取 CEF 及其他依赖。Package 生成本地未签名产物，不会自动提交、上传、安装或设置默认浏览器。本次安装包没有指定 Previous。安装保护程序会先验证当前用户已安装的版本和清单，再创建新版程序目录。登记成功后核验当前程序、卸载器和开始菜单链接，再按清单逐文件清理旧程序。遇到占用或文件变化会保留对应记录。隔离回退测试仍保留对照样本。时间戳、工具链和前版升级信息均可能影响输出。项目内部分验收工具依赖本机隔离测试样本或历史检查记录，公开源码不包含这些资料。八小时长测不属于以上流程。

## 构建与测试的磁盘占用

带 `Cases` 的 `Qa` 任务在退出时清理本次新建的运行目录，`Package` 同样回收本批次的暂存目录。单独请求的 `Assets`、未指定用例的 `Qa` 构建、发行包及升级对照样本会保留。多轮测试可以用 `suite.py` 的 `--src` 指向同一份 QA 程序，每轮仍使用新档案。

原生套件在用例结束时核对进程树和本次登记的目录身份，回收浏览器档案、缓存及其他一次性目录。测试报告的 `scratch_removed` 记录所回收的目录数。日志、故障证据和成品截图保存在档案之外。若要保留本次环境用于复现，可在本次进程设置 `ZHI_QA_KEEP_TEMP=1`。安装演练的 `KeepInstalled` 仍会保留安装目录。强制结束整个测试控制进程可能中断清理。

主构建脚本默认关闭 Cargo 增量编译。检查、测试、QA、编译和打包前会清理主项目和发行构建目录中过期的界面库，保留当前硬链接输出和最近三组可回收的编译结果。占用中的缓存、未知目录结构、链接目录均跳过。常规构建任务要求项目盘至少剩余 8 GiB，创建新的原生测试档案前至少要有 2 GiB。

## 组件与界面

- Rust 原生界面使用 GPUI 0.3.0，页面内核为 [Sol CEF 158.1.51](https://github.com/sol-browser/cef/releases/tag/engine-158.1.51)，Chromium 158.0.8127.108。内核版本、校验值与沙箱设置见[内核构建脚本](native/engine/build.ps1)。
- 独立网络组件 [Mihomo v1.19.24](https://github.com/MetaCubeX/mihomo/tree/v1.19.24) 随程序提供。[对应源码](https://github.com/MetaCubeX/mihomo/archive/refs/tags/v1.19.24.tar.gz)和 [GPL-3.0 文本](native/licenses/mihomo-v1.19.24-GPL-3.0.txt)。
- 界面依赖与第三方组件声明由 [notices.py](native/pack/notices.py) 生成，安装后见 licenses、CEF-CREDITS.html 和 CEF-LICENSE.txt。
- [官网页面](zhi-web/index.html)使用本地静态资源，首页预览来自干净档案的实际安装映像。功能示意区以 HTML 展示交互，不包含真实浏览资料。


## 媒体内核与验证

- 使用 [Sol CEF 源码版本](https://github.com/sol-browser/cef/tree/726bb2094dd03208b4d4a3bd867b59a24eba6db8) 配套的 Windows x64 SDK。该发行包使用 Windows 平台编解码器，具体配置见[上游构建记录](https://github.com/sol-browser/sol/blob/v0.15.0/cmake/cef.lock.json)。压缩包 SHA-256 为 `f788ec9417df5529feb2f5fff98ce5664c42c250e88aca41cd51c410ab86cd58`。CEF 组件声明见发行目录中的 CEF-LICENSE.txt、CEF-CREDITS.html 和 licenses/README.txt。
- Sol 的媒体会话回调位于 SDK 的非版本化接口中。客户端和封装库都必须使用这个 SDK 的完整接口。保留沙箱与启动程序校验，不可单独更换 libcef.dll 或复用其他版本的封装库。禁用上游可选的内容过滤扩展，沿用智浏览器的过滤设置。
- [离线样片测试](native/qa/media_codecs.py)使用本机 FFmpeg 生成合成素材，FFmpeg 仅供测试使用。验收机需要可用的 Windows 媒体组件、硬件解码及 HEVC 支持。报告分别记录能力检测、直接播放、分段播放、音频采样和实际帧计数。
- [网站实播测试](native/qa/media_sites.py)使用单独的静音诊断构建。构建引擎时传入 MediaQa 和独立 OutDir，再配齐同版应用组件。诊断构建仅在隔离桌面、明确指定测试资料路径和静音参数时启动。正式打包使用默认构建并拒绝携带媒体计数接口的二进制。运行测试时使用 Windows 非输入桌面与空白档案，禁止复用日常浏览资料。

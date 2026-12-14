# 智浏览器 5.0 · Windows x64 构建

5.0 由 [Build-5.0.ps1](Build-5.0.ps1) 和 [native](native) 构建。仓库根目录的 Electron 项目保留给 4.0 维护使用，两者的编译入口和资料目录各自独立。

## Beta 5 版本依据

- 标签 `v5.0.0-beta.5`。应用版本 5.0.0-beta.5，适用于 Windows x64 的公开预览，构建清单内通道为 `local-test`。生产自动更新关闭。
- 发布安装包 SHA-256 为 `48e96ea4aecb844c506c601e3eb6d27f99147e46a120ad6c138e6a0d8f6d70ab`。本地生成的中文文件名和 GitHub 附件名对应同一份字节内容。
- 运行目录内 `build-manifest.json` 的 SHA-256 为 `00f8c54d32f5119721b7868159cd24509c8b98d4217779bc45d7606d10494ff5`。其中的 `source_sha256` 为 `ac8c01ee2c1155030451996cff89d02a2c20d5893fda420ed5299924375673b5`。
- [清单生成器](native/pack/assemble.py)按顺序对 icon.ico、Build-5.0.ps1、雪山资源和 native 源码取散列。不同的换行符会改变结果。同一目录保留原始文件字节，构建时不要改写源码。锁文件随源码提供。
- 发布附件提供安装文件与校验清单的 Ed25519 SSH 分离签名。公钥指纹见[更新说明](RELEASE-5.0.0-beta.5.md)。Windows Authenticode 未签名。项目提交、标签和发行文件的签名均为独立验证项。

## 构建环境

Windows x64、PowerShell 7.2 或以上、Python 3.14、Visual Studio 的 MSVC x64 工具链、Windows SDK、CMake 和 Ninja。打包还需要 NSIS 3，参考 [安装程序构建脚本](native/installer/build.ps1) 的默认路径或使用 MakeNsis 参数指定本机可执行文件。工具链使用 Rust 1.100.1，目标为 x86_64-pc-windows-msvc。

构建入口使用 Task 选择阶段。Prepare 下载并校验项目工具链、按锁文件获取依赖，准备 Python 工具。Check 检查原生应用和各个子模块。Test 执行本地测试。Package 在新的批次目录内制作发行映像、第三方声明与安装程序。Verify 复核同一批次的安装文件与映像。输出目录为 dist 下的批次名，工作缓存保存在 tmp/v5。重复使用已有输出路径会被拒绝。

```powershell
./Build-5.0.ps1 -Task Prepare
./Build-5.0.ps1 -Task Check -Jobs 2
./Build-5.0.ps1 -Task Package -Batch native-preview-01 -Jobs 2
./Build-5.0.ps1 -Task Verify -Batch native-preview-01
```

首次构建需要网络获取 CEF 及其他依赖。Package 生成本地未签名产物，不会自动提交、上传、安装或设置默认浏览器。公开预览打包时使用了内部升级对照样本，Previous 为可选参数。时间戳、工具链和前版升级信息均可能影响输出。项目内部分验收工具依赖本机隔离测试样本或历史检查记录，公开源码不包含这些资料。八小时长测不属于以上流程。

## 组件与界面

- Rust 原生界面使用 GPUI 0.3.0，页面内核为 [CEF](https://github.com/chromiumembedded/cef) 158.0.7，Chromium 158.0.8127.108。内核版本、校验值与沙箱设置见[内核构建脚本](native/engine/build.ps1)。
- 独立网络组件 [Mihomo v1.19.24](https://github.com/MetaCubeX/mihomo/tree/v1.19.24) 随程序提供。[对应源码](https://github.com/MetaCubeX/mihomo/archive/refs/tags/v1.19.24.tar.gz)和 [GPL-3.0 文本](native/licenses/mihomo-v1.19.24-GPL-3.0.txt)。
- 界面依赖与第三方组件声明由 [notices.py](native/pack/notices.py) 生成，安装后见 licenses、CEF-CREDITS.html 和 CEF-LICENSE.txt。
- [官网页面](zhi-web/index.html)使用本地静态资源，首页预览来自干净档案的实际安装映像。功能示意区以 HTML 展示交互，不包含真实浏览资料。

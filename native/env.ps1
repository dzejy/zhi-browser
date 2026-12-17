# Dot-source for this shell only. Prefer our private toolchain and the installed MSVC tools.
$ZhiRoot = Split-Path -Parent $PSScriptRoot
$ZhiTools = Join-Path $ZhiRoot 'tmp\v5\tools'
if (Test-Path (Join-Path $ZhiTools 'cargo\bin\cargo.exe')) {
    $env:CARGO_HOME = Join-Path $ZhiTools 'cargo'
    $env:RUSTUP_HOME = Join-Path $ZhiTools 'rustup'
    $env:Path = "$env:CARGO_HOME\bin;$env:Path"
}
$env:CARGO_HTTP_MULTIPLEXING = 'false'
$env:CARGO_BUILD_JOBS = '2'
# QA builds change version and feature flags frequently. Keep reusable dependencies only.
$env:CARGO_INCREMENTAL = '0'
$env:RUSTUP_NO_UPDATE_CHECK = '1'
$vswhere = 'C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe'
if (Test-Path $vswhere) {
    $VS = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($VS) {
        $VSCmake = Join-Path $VS 'Common7\IDE\CommonExtensions\Microsoft\CMake'
        $env:Path = "$VSCmake\CMake\bin;$VSCmake\Ninja;$env:Path"
    }
}
$env:CARGO_TERM_COLOR = 'never'


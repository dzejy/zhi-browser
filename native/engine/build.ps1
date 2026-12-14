param(
    [string]$OutDir,
    [string]$Version,
    [ValidateRange(1,2)][int]$Jobs = 1,
    [switch]$OnlyWrapper,
    [switch]$OnlyInputFixture,
    [switch]$OnlyBridge
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\..\env.ps1"
$homeDir = Join-Path $ZhiRoot 'tmp\v5\cef'
$stem = 'cef_binary_158.0.7+g8900448+chromium-158.0.8127.108_windows64_minimal'
$sha256 = '023833365c59078555fc083642083dfdd047213bc91f2fbf54074089bfc3e9af'
$archive = Join-Path $homeDir 'cef158.tar.bz2'
$sdk = Join-Path $homeDir "sdk\$stem"
$cmakeBuild = Join-Path $homeDir 'build'
if (!$OutDir) { $OutDir = Join-Path $homeDir 'runtime' }
if (!$Version) {
    $package = (Get-Content -LiteralPath "$PSScriptRoot\..\Cargo.toml" -Raw -Encoding UTF8) -split '(?m)^\[' |
        Where-Object { $_ -match '^package\]' } | Select-Object -First 1
    if ($package -notmatch '(?m)^version\s*=\s*"([^"]+)"') {throw 'Missing application version'}
    $Version = $Matches[1]
}
if (Get-Command node.exe -ErrorAction SilentlyContinue) {
    foreach ($source in @('page.js','tools.js','package.js','translate.js','interactions.js','addon.js')) {
        & node.exe --check "$PSScriptRoot\src\$source"
        if ($LASTEXITCODE) { throw "Invalid page script $source" }
    }
}
New-Item -ItemType Directory -Path $homeDir -Force | Out-Null
if (!(Test-Path $archive)) {
    $uri = 'https://cef-builds.spotifycdn.com/' + $stem.Replace('+', '%2B') + '.tar.bz2'
    & curl.exe -fSL --max-time 1200 --retry 3 -o "$archive.part" $uri
    if ($LASTEXITCODE -or (Get-FileHash "$archive.part").Hash -ne $sha256) { throw "Failed CEF download or SHA256 verification" }
    Move-Item -LiteralPath "$archive.part" -Destination $archive
}
if ((Get-FileHash $archive).Hash -ne $sha256) { throw 'Unexpected CEF archive SHA256' }
if (!(Test-Path "$sdk\libcef_dll\CMakeLists.txt") -or !(Test-Path "$sdk\Resources\locales\zh-CN.pak")) {
    & python -c "import sys,tarfile;tarfile.open(sys.argv[1]).extractall(sys.argv[2],filter='data')" $archive "$homeDir\sdk"
    if ($LASTEXITCODE) { throw "Failed to extract verified CEF archive" }
}
if (!$VS) { throw 'MSVC x64 build tools required' }
# Import compiler environment only into this process, without changing PATH permanently.
$vcvars = Join-Path $VS 'VC\Auxiliary\Build\vcvars64.bat'
& $env:ComSpec /d /c "call `"$vcvars`" >nul && set" | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable($matches[1], $matches[2], 'Process') }
}
if ($LASTEXITCODE) { throw 'Failed vcvars64' }
& cmake -S $PSScriptRoot -B $cmakeBuild -G 'Ninja' "-DCEF_ROOT=$sdk" '-DCMAKE_BUILD_TYPE=Release' '-DCMAKE_TRY_COMPILE_CONFIGURATION=Release' '-DCEF_DEBUG_INFO_FLAG=/Z7'
if ($LASTEXITCODE) { throw 'CEF configuration failed' }
$target = if ($OnlyWrapper) { 'libcef_dll_wrapper' } elseif ($OnlyInputFixture) { 'zhi_fixture_input' } else { 'zhi5' }
& cmake --build $cmakeBuild --target $target --parallel $Jobs | Where-Object { $_ -notmatch '包含文件:' }
if ($LASTEXITCODE) { throw 'CEF compilation failed' }
if ($OnlyWrapper -or $OnlyInputFixture) { return }
# Fail closed if a compiler with unsupported /pathmap semantics was selected.
# Do not patch the linked image, modify the CEF SDK or alter its signatures.
& python -c "from pathlib import Path; import sys; image=Path(sys.argv[1]).read_bytes().lower(); roots={r.replace(chr(92),sep) for r in sys.argv[2:] for sep in ('/',chr(92))}; sys.exit(any(r.encode(e).lower() in image for r in roots for e in ('utf-8','utf-16-le')))" "$cmakeBuild\zhi5.dll" "$ZhiRoot" "$sdk"
if ($LASTEXITCODE) { throw 'CEF bridge contains an absolute developer source path' }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
Copy-Item -LiteralPath "$cmakeBuild\zhi5.dll" -Destination $OutDir
if ($OnlyBridge) {return}
& python "$PSScriptRoot\brand.py" --source "$sdk\Release\bootstrap.exe" --output (Join-Path $OutDir 'zhi5.exe') --version $Version
if ($LASTEXITCODE) {throw 'CEF bootstrap resource update or integrity check failed'}
Copy-Item -Path "$sdk\Release\*.dll","$sdk\Release\*.bin","$sdk\Release\*.json","$sdk\Resources\*" -Destination $OutDir -Recurse -Force
Copy-Item -LiteralPath "$sdk\LICENSE.txt" -Destination (Join-Path $OutDir 'CEF-LICENSE.txt')
Copy-Item -LiteralPath "$sdk\CREDITS.html" -Destination (Join-Path $OutDir 'CEF-CREDITS.html')

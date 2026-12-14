$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\..\env.ps1"
$homeDir = Join-Path $ZhiRoot 'tmp\v5\tools'
New-Item -ItemType Directory -Path $homeDir -Force | Out-Null
$vcvars = Join-Path $VS 'VC\Auxiliary\Build\vcvars64.bat'
& $env:ComSpec /d /c "call `"$vcvars`" >nul && set" | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable($matches[1], $matches[2], 'Process') }
}
if ($LASTEXITCODE) {throw 'Failed vcvars64'}
& cl.exe /nologo /std:c++20 /utf-8 /EHsc /MT /O1 /Zc:__cplusplus "/Fo$homeDir\frames.obj" "/Fe$homeDir\frames.exe" "$PSScriptRoot\frames.cc"
if ($LASTEXITCODE) { throw 'Window capture helper compilation failed' }

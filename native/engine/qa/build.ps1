$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\..\..\env.ps1"
$homeDir = Join-Path $ZhiRoot 'tmp\v5\cef'
New-Item -ItemType Directory -Path $homeDir -Force | Out-Null
$vcvars = Join-Path $VS 'VC\Auxiliary\Build\vcvars64.bat'
& $env:ComSpec /d /c "call `"$vcvars`" >nul && set" | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable($matches[1], $matches[2], 'Process') }
}
if ($LASTEXITCODE) {throw 'Failed vcvars64'}
$stem = Join-Path $homeDir ("capture-" + [guid]::NewGuid().ToString("N"))
$final = Join-Path $homeDir "capture.exe"
& cl.exe /nologo /std:c++20 /utf-8 /EHsc /MT /O1 /Zc:__cplusplus "/Fo$stem.obj" "/Fe$stem.exe" "$PSScriptRoot\capture.cc"
if ($LASTEXITCODE) { throw 'Window capture helper compilation failed' }
# Never give the linker the live name used by running integration tests.
for ($attempt = 1; $attempt -le 24; $attempt++) {
    try {
        [System.IO.File]::Move("$stem.exe", $final, $true)
        break
    } catch [System.IO.IOException] {
        if ($attempt -eq 24) { throw }
        Start-Sleep -Milliseconds 180
    }
}

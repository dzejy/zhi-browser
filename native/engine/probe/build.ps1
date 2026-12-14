$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\..\..\env.ps1"
$homeDir = Join-Path $ZhiRoot 'tmp\v5\cef'
$runtime = Join-Path $homeDir 'runtime'
# Always test the branded same-executable bootstrap and current CEF bridge.
& "$PSScriptRoot\..\build.ps1"
& "$PSScriptRoot\..\build.ps1" -OnlyInputFixture
if (!(Test-Path "$runtime\CEF-LICENSE.txt")) { throw 'Expected isolated CEF test runtime' }
& cargo build --manifest-path "$PSScriptRoot\Cargo.toml" --locked -j 1
if ($LASTEXITCODE) {throw 'Probe compilation failed'}
Copy-Item -LiteralPath "$PSScriptRoot\target\debug\zhi_engine_probe.dll" -Destination "$runtime\zhi_ui.dll"
& "$PSScriptRoot\..\qa\build.ps1"

# Dot-source only from a short-lived build scope. Cargo's release graph is
# isolated from QA. Hashes and paths are validated again on staged binaries.
. "$PSScriptRoot\env.ps1"
$ZhiHost = 'x86_64-pc-windows-msvc'
$ZhiShip = Join-Path $ZhiRoot 'tmp\v5\shipping'
$ZhiTarget = Join-Path $ZhiShip 'target'
$ZhiBin = Join-Path $ZhiTarget "$ZhiHost\release"
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-Ctarget-feature=+crt-static'
    '-Clink-arg=/PDBALTPATH:%_PDB%'
    "--remap-path-prefix=$ZhiRoot=/zhi"
    "--remap-path-prefix=$($ZhiRoot.Replace('\','/'))=/zhi"
) -join [char]31
function Invoke-ZhiCargoBuild {
    param([Parameter(Mandatory)][ValidateSet('Default','Bridge')][string]$Product,
          [ValidateRange(1,6)][int]$Concurrency=2)
    $manifest = if ($Product -eq 'Bridge') { 'native\intelligence\Cargo.toml' } else { 'native\Cargo.toml' }
    $options = @('build','--manifest-path',(Join-Path $ZhiRoot $manifest),'--locked','--offline','--release',
                 '--target-dir',$ZhiTarget,'--target',$ZhiHost,'--jobs',"$Concurrency",'--message-format','short')
    if ($Product -eq 'Bridge') { $options += @('--bin','zhi-bridge') } else { $options += '--lib' }
    & cargo.exe @options
    if ($LASTEXITCODE) { throw "$Product shipping compilation failed with $LASTEXITCODE" }
}

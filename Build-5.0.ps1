#requires -Version 7.2
# Independent Windows x64 build. All transient files live under tmp/v5.
# Package makes local files only. It never runs setup, registers protocols,
# touches an existing profile, changes the default browser or signs anything.
[CmdletBinding()]
param(
    [ValidateSet('Prepare','Check','Test','Tools','Qa','Assets','Compile','Package','Seal','Verify','Exercise')]
    [string]$Task = 'Check',
    [ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9._-]{0,65}$')][string]$Batch,
    [ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9._-]{0,65}$')][string]$Previous,
    [ValidateRange(1,6)][int]$Jobs=2,
    [string]$MakeNsis,
    [switch]$Trial,
    [switch]$KeepInstalled,
    [string]$Cases
)
$ErrorActionPreference='Stop'
$native=Join-Path $PSScriptRoot 'native'
$work=Join-Path $PSScriptRoot 'tmp\v5'
$utf=[Text.UTF8Encoding]::new($false)
if (!$IsWindows -or ![Environment]::Is64BitProcess) { throw 'Use Windows x64 and PowerShell 7.' }
$manifests = @('Cargo.toml','data\Cargo.toml','engine\Cargo.toml','intelligence\Cargo.toml','installer\guard\Cargo.toml')
$pkg=[IO.File]::ReadAllText((Join-Path $native 'Cargo.toml'))
if ($pkg -notmatch '(?m)^version\s*=\s*"(5\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?)"') { throw 'Invalid project version' }
$version=$Matches[1]
function Confirm-ZhiExit([string]$Step){
    if ($LASTEXITCODE -ne 0) { throw "Failed $Step ($LASTEXITCODE)" }
}
function Confirm-ZhiPath([string]$InputPath){
    $p=[IO.Path]::GetFullPath($InputPath)
    if (!$p.StartsWith($PSScriptRoot+'\',[StringComparison]::OrdinalIgnoreCase)) {throw 'Outside the project'}
    while ($p) {
        if ((Test-Path -LiteralPath $p) -and ((Get-Item -LiteralPath $p -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Do not stage via junctions or symlinks.'
        }
        $p=[IO.Path]::GetDirectoryName($p)
    }
}
function New-ZhiFolder([string]$Folder) {
    Confirm-ZhiPath $Folder
    if(Test-Path -LiteralPath $Folder){throw "Choose a new batch. Existing content stays intact at $Folder"}
    $null=New-Item -ItemType Directory -Path $Folder
}
function New-ZhiStage([string]$Folder) {
    # Neither the SDK nor a Cargo target may become a disposable batch on a clean checkout.
    $parent = [IO.Path]::GetDirectoryName($Folder)
    $leaf = [IO.Path]::GetFileName($Folder)
    if ($parent -eq $work) {
        if ($leaf -in 'cef','tools','shipping','packages','data','intelligence') { throw 'Reserved QA batch name' }
    } elseif ($parent -ne (Join-Path $work 'shipping') -or $leaf -eq 'target') {
        throw 'Invalid shipping stage'
    }
    New-ZhiFolder $Folder
    # Only the process that created this new tree owns the exclusive marker.
    $marker = Join-Path $Folder ('.zhi-stage-' + [Guid]::NewGuid().ToString('N'))
    $script:stageLease = [IO.FileStream]::new($marker, [IO.FileMode]::CreateNew,
        [IO.FileAccess]::ReadWrite, [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
}
function Close-ZhiStage([IO.FileStream]$Lease) {
    $folder = [IO.Path]::GetDirectoryName($Lease.Name)
    try {
        if ($keepStage -or $env:ZHI_QA_KEEP_TEMP -eq '1') { return }
        Confirm-ZhiPath $Lease.Name
        if (!(Test-Path -LiteralPath $Lease.Name -PathType Leaf)) { throw 'Missing ownership marker' }
        # Refuse the whole removal before touching a busy runtime or an unexpected link.
        foreach ($item in Get-ChildItem -LiteralPath $folder -Force -Recurse) {
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link' }
            if (!$item.PSIsContainer -and $item.FullName -ne $Lease.Name) {
                [IO.File]::Open($item.FullName, 'Open', 'Read', 'None').Dispose()
            }
        }
        $Lease.Dispose()
        [IO.Directory]::Delete($folder, $true)
    } catch {
        Write-Warning "Could not remove temporary build directory $folder. $_"
    } finally {
        $Lease.Dispose()
    }
}
function Get-ZhiSha([string]$Item) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $Item).Hash.ToLowerInvariant()
}
function Get-ZhiSourceHash {
    $value = & python.exe -B -X utf8 -c "import sys; sys.path.insert(0,'native/pack'); import assemble; print(assemble.source_digest())"
    Confirm-ZhiExit 'source digest'
    if ($value -cnotmatch '^[0-9a-f]{64}$'){throw 'Missing source SHA-256.'}
    return $value
}
function Confirm-ZhiChecksums([string]$Folder) {
    $file=Join-Path $Folder 'SHA256SUMS.txt'
    Confirm-ZhiPath $file
    $sums=[IO.File]::ReadAllLines($file)
    $all=@(Get-ChildItem -LiteralPath $Folder -Force -Recurse)
    if ($all | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }){throw 'Unexpected link in package'}
    $entries=@($all | Where-Object { !$_.PSIsContainer -and $_.FullName -ine $file } | Sort-Object FullName)
    if($entries.Count -ne $sums.Count -or !$sums.Count){throw 'Inventory file count mismatch.'}
    for ($i=0;$i -lt $entries.Count;$i++) {
        $p=$entries[$i].FullName
        $expect=(Get-ZhiSha $p)+'  '+[IO.Path]::GetRelativePath($Folder,$p).Replace('\','/')
        if($sums[$i] -cne $expect){throw "Inventory or checksum mismatch for $p"}
    }
}
function Get-ZhiCompiler {
    $dir=Get-ChildItem (Join-Path $VS 'VC\Tools\MSVC') -Directory | Sort-Object -Property Name -Descending | Select-Object -First 1
    $dump=Join-Path $dir.FullName 'bin\Hostx64\x64\dumpbin.exe'
    if(!(Test-Path -LiteralPath $dump)){throw 'Install the Visual Studio x64 build tools and Windows SDK.'}
    return $dump
}
function Invoke-ZhiNativeTool([string]$Script) {
    # vcvars64 imports many variables. Contain those changes in a child,
    # including MSVC/Windows SDK variables absent from the calling shell.
    & (Join-Path $PSHOME 'pwsh.exe') -NoLogo -NoProfile -NonInteractive -File $Script @args
    Confirm-ZhiExit $Script
}
function New-ZhiAssets([string]$Stage){
    New-ZhiStage $Stage
    & python.exe -B -X utf8 "$native\pack\notices.py" (Join-Path $Stage 'licenses')
    Confirm-ZhiExit 'dependency notices'
    Invoke-ZhiNativeTool "$native\engine\build.ps1" -OutDir (Join-Path $Stage 'cef') -Version $version -Jobs ([Math]::Min($Jobs,2))
    Confirm-ZhiExit 'sandboxed CEF'
}
function Invoke-ZhiBootstrap {
    $install=Join-Path $work 'tools\rustup-init.exe'
    $sha='38027d51d69a5d05493627a0634dbea52d6cd793c8f072d2373d3f4163eec7db'
    Confirm-ZhiPath $install
    $null=[IO.Directory]::CreateDirectory((Split-Path -Parent $install))
    $env:CARGO_HOME=Join-Path $work 'tools\cargo'
    $env:RUSTUP_HOME=Join-Path $work 'tools\rustup'
    if(!(Test-Path -LiteralPath "$env:CARGO_HOME\bin\rustup.exe")){
        if(!(Test-Path -LiteralPath $install)){
            & curl.exe --proto '=https' -fSL --retry 3 --max-time 480 -o $install 'https://static.rust-lang.org/rustup/archive/1.29.3/x86_64-pc-windows-msvc/rustup-init.exe'
            Confirm-ZhiExit 'private rustup download'
        }
        if((Get-ZhiSha $install) -ne $sha){throw 'rustup signature digest mismatch'}
        & $install -y --no-modify-path --profile minimal --default-toolchain 1.100.1-x86_64-pc-windows-msvc
        Confirm-ZhiExit 'private rustup'
    }
    . "$native\env.ps1"
    if((& rustc.exe -V) -notlike 'rustc 1.100.1 *'){throw 'Use the project Rust toolchain, version 1.100.1.'}
    foreach($component in @('rustfmt','clippy')) {
        if(!(& rustup.exe component list --installed|Where-Object {$_ -like ($component+'-*')})){
            & rustup.exe component add $component
            Confirm-ZhiExit $component
        }
    }
    foreach ($m in $manifests){
        & cargo.exe fetch --manifest-path (Join-Path $native $m) --locked --target x86_64-pc-windows-msvc
        Confirm-ZhiExit $m
    }
    & python.exe -X utf8 -B -c "import PIL,psutil,numpy;assert (PIL.__version__,psutil.__version__,numpy.__version__)==('13.0.0','7.2.2','2.4.4')"
    if ($LASTEXITCODE) {
        & python.exe -m pip install --disable-pip-version-check --only-binary=:all: --no-user --target (Join-Path $work 'tools\python') 'pillow==13.0.0' 'psutil==7.2.2' 'numpy==2.4.4'
        Confirm-ZhiExit 'isolated QA packages'
    }
    Invoke-ZhiNativeTool "$native\engine\build.ps1" -OnlyWrapper -Jobs ([Math]::Min($Jobs,2))
    Confirm-ZhiExit 'pinned CEF SDK'
}
if ($Batch -and ($Batch.EndsWith('.') -or $Batch -match '^(CON|PRN|LPT\d|AUX|NUL|COM\d)(\.|$)')){throw 'Invalid batch id'}
if (!$Batch) {
    if($Task -in 'Seal','Verify','Exercise'){throw 'A completed package batch ID is required.'}
    $Batch="zhi-$version-$(Get-Date -Format yyyyMMdd-HHmmss)"
}
$name='Default'
$base=if($Trial){Join-Path $work 'packages'}else{Join-Path $PSScriptRoot 'dist'}
$release=Join-Path $base $Batch
$stage=Join-Path $work "shipping\$Batch"
$stageLease=$null
$keepStage=$false
$envKeys=@('PATH','CARGO_HOME','RUSTUP_HOME','CARGO_HTTP_MULTIPLEXING','CARGO_BUILD_JOBS','CARGO_INCREMENTAL','RUSTUP_NO_UPDATE_CHECK','CARGO_TERM_COLOR','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','PYTHONPATH','PYTHONUTF8','PYTHONDONTWRITEBYTECODE')
$initial=@{}
foreach ($k in $envKeys){$initial[$k]=[Environment]::GetEnvironmentVariable($k,'Process')}
Push-Location $PSScriptRoot
try {
    . "$native\env.ps1"
    $env:PYTHONUTF8='1'
    $env:PYTHONDONTWRITEBYTECODE='1'
    if (Test-Path -LiteralPath "$work\tools\python") { $env:PYTHONPATH="$work\tools\python;$env:PYTHONPATH" }
    if ($Task -in 'Check','Test','Qa','Compile','Package') {
        & python.exe -B -X utf8 "$native\build_cache.py"
        Confirm-ZhiExit 'build cache maintenance'
    }
    if ($Task -notin 'Verify','Seal') {
        $free = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($work)).AvailableFreeSpace
        if ($free -lt 8GB) { throw "Low disk space. The project drive needs 8 GiB free before $Task." }
    }
    if ($Task -eq 'Prepare') { Invoke-ZhiBootstrap; return }
    $versionRust = & rustc.exe -V
    if ($versionRust -notlike 'rustc 1.100.1 *') { throw 'Expected Rust 1.100.1 x64.' }
    if ($Task -in 'Check','Test') {
        foreach($m in $manifests) {
            $path=Join-Path $native $m
            $opts=@('--manifest-path',$path,'--locked','--offline','--jobs',"$Jobs")
            if ($Task -eq 'Check') {
                & cargo.exe check @opts --tests
                Confirm-ZhiExit "$m check"
                if ($m -eq 'Cargo.toml') {
                    & cargo.exe check @opts --tests --features qa
                    Confirm-ZhiExit 'QA check'
                }
            } elseif ($m -eq 'Cargo.toml') {
                & cargo.exe test @opts --release --lib -- --test-threads=2 --nocapture
                Confirm-ZhiExit 'application tests'
            } else {
                & cargo.exe test @opts -- --test-threads=2
                Confirm-ZhiExit "$m tests"
            }
        }
        return
    }
    if($Task -eq 'Tools'){
        foreach($script in 'engine\qa\build.ps1','qa\access.ps1','qa\frames.ps1'){
            Invoke-ZhiNativeTool (Join-Path $native $script)
            Confirm-ZhiExit $script
        }
        return
    }
    if ($Task -eq 'Qa') {
        $qa=Join-Path $work $Batch
        New-ZhiStage $qa
        & cargo.exe build --manifest-path "$native\Cargo.toml" --release --locked --offline --features qa --lib --jobs $Jobs
        Confirm-ZhiExit 'instrumented shell'
        & cargo.exe build --manifest-path "$native\intelligence\Cargo.toml" --release --locked --offline --bin zhi-bridge --jobs $Jobs
        Confirm-ZhiExit 'test bridge'
        Invoke-ZhiNativeTool "$native\engine\build.ps1" -OutDir $qa -Version $version -Jobs ([Math]::Min($Jobs,2))
        Confirm-ZhiExit 'QA CEF'
        Copy-Item -LiteralPath "$native\target\release\zhi_ui.dll","$native\intelligence\target\release\zhi-bridge.exe","$PSScriptRoot\resources\mihomo.exe" -Destination $qa
        if ($Cases){
            & python.exe -B -X utf8 "$native\qa\suite.py" --src $qa --id ($Batch.Replace('.','-')+'-qa') --cases $Cases
            Confirm-ZhiExit 'desktop suite'
        } else {
            # Explicit build-only output, reusable via suite.py --src.
            $keepStage=$true
        }
        return
    }
    if ($Task -eq 'Assets') { New-ZhiAssets $stage; $keepStage=$true; return }
    if ($Task -in 'Compile','Package') {
        if ($Task -eq 'Package') {
            $snapshot=Get-ZhiSourceHash
            New-ZhiFolder $release
            New-ZhiAssets $stage
        }
        . "$native\shipping.ps1"
        Invoke-ZhiCargoBuild -Product Bridge -Concurrency $Jobs
        Invoke-ZhiCargoBuild -Product $name -Concurrency $Jobs
        if($Task -eq 'Package'){
            $folder=Join-Path $release $name
            & python.exe -B -X utf8 "$native\pack\assemble.py" --edition $name --dest $folder --cef "$stage\cef" --licenses "$stage\licenses" --dumpbin (Get-ZhiCompiler)
            Confirm-ZhiExit "assemble $name"
        }
        if ($Task -eq 'Compile') {return}
    }
    if ($Task -in 'Package','Seal') {
        Confirm-ZhiPath $release
        if ($Task -eq 'Seal') {
            # Only non-distributable practice builds can be resumed after tool failure.
            if (!$Trial) { throw 'A distributable must be built in one Package invocation.' }
            if (Get-ChildItem -LiteralPath $release -Force -File) { throw 'A previous output exists. Refusing to replace it.' }
            $version=''
        }
        $inventory=Join-Path $release "$name\build-manifest.json"
        Confirm-ZhiPath $inventory
        $meta=[IO.File]::ReadAllText($inventory) | ConvertFrom-Json
        if (!$version) { $version=$meta.version }
        if ($version -cnotmatch '^5\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?$' -or
            $meta.edition -cne $name -or $meta.version -cne $version) {throw 'Mismatched build identities.'}
        if ($Task -eq 'Package' -and $meta.source_sha256 -cne $snapshot){throw 'Source changed during assembly.'}
        $receipts=@()
        $folder=Join-Path $release $name
        $setup=Join-Path $release "智浏览器-$version-x64-Setup.exe"
        $opts=@{}
        if ($Previous) {
            $prior=if ($Trial){Join-Path $base $Previous}else{Join-Path $work "packages\$Previous"}
            $opts.Previous=Join-Path $prior $name
        }
        if ($MakeNsis) {$opts.MakeNsis=$MakeNsis}
        $raw=& "$native\installer\build.ps1" -Runtime $folder -OutputFile $setup -Edition $name -Version $version @opts
        $receipt=$raw | Select-Object -Last 1
        if(!$receipt.sha256 -or (Get-ZhiSha $setup) -ne $receipt.sha256){throw 'Missing or mismatched NSIS receipt.'}
        $receipts+=$receipt
        if ($Task -eq 'Package' -and (Get-ZhiSourceHash) -cne $snapshot){throw 'Source changed during packaging.'}
        [IO.File]::WriteAllText("$release\receipts.json",($receipts|ConvertTo-Json -Depth 6 -AsArray),$utf)
        $lines=Get-ChildItem $release -File -Recurse|Sort-Object FullName|ForEach-Object{
            (Get-ZhiSha $_.FullName)+'  '+[IO.Path]::GetRelativePath($release,$_.FullName).Replace('\','/')
        }
        [IO.File]::WriteAllLines("$release\SHA256SUMS.txt",[string[]]$lines,$utf)
    }
    if ($Task -in 'Package','Seal','Verify','Exercise') {
        Confirm-ZhiPath $release
        Confirm-ZhiChecksums $release
        $receipts=[IO.File]::ReadAllText("$release\receipts.json")|ConvertFrom-Json
        foreach($item in $receipts) {
            if ($item.edition -cne $name -or $item.version -cnotmatch '^5\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?$') {throw 'Bad release identity'}
        }
        $r=@($receipts|Where-Object edition -CEQ $name)
        if($r.Count -ne 1){throw 'Missing unique receipt'}
        $r=$r[0]
        $folder=Join-Path $release $name
        $setup=Join-Path $release "智浏览器-$($r.version)-x64-Setup.exe"
        & python.exe -B -X utf8 "$native\installer\verify.py" --runtime $folder --manifest-sha256 $r.manifest_sha256 --setup $setup --setup-sha256 $r.sha256
        Confirm-ZhiExit "verify $name"
        if($Task -eq 'Exercise'){
            $opts=@('--runtime',$folder,'--setup',$setup,'--launch')
            if($KeepInstalled){$opts+='--keep-installed'}
            if ($Previous) {
                $prior=Join-Path $work "packages\$Previous"
                Confirm-ZhiPath $prior
                Confirm-ZhiChecksums $prior
                if ($r.previous -cnotmatch '^5\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?$') {throw 'Bad previous release identity'}
                $priorSetup=Join-Path $prior "智浏览器-$($r.previous)-x64-Setup.exe"
                $older=[IO.File]::ReadAllText("$prior\receipts.json") | ConvertFrom-Json | Where-Object edition -CEQ $name
                if ($older.manifest_sha256 -ne $r.previous_manifest_sha256 -or (Get-ZhiSha $priorSetup) -ne $older.sha256){throw 'Prior build mismatch'}
                $opts+=@('--previous-runtime',(Join-Path $prior $name),'--previous-setup',$priorSetup)
            }
            & python.exe -B -X utf8 "$native\installer\exercise.py" @opts
            Confirm-ZhiExit "installation $name"
        }
        Write-Output $release
    }
} finally {
    if ($stageLease) { Close-ZhiStage $stageLease }
    Pop-Location
    foreach ($k in $envKeys) {
        if ($null -eq $initial[$k]) {
            [Environment]::SetEnvironmentVariable($k,[NullString]::Value,'Process')
        } else {
            [Environment]::SetEnvironmentVariable($k,$initial[$k],'Process')
        }
    }
}

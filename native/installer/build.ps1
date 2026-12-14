# Windows x64, per-user, offline. Never launches the installer or a browser.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Runtime,
    [Parameter(Mandatory)][string]$OutputFile,
    [Parameter(Mandatory)][ValidateSet('Default')][string]$Edition,
    [Parameter(Mandatory)][string]$Version,
    [string]$Previous,
    [string]$MakeNsis
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Resolve-InstallInput([string] $Value) {
    if ($Value -notmatch '^[a-zA-Z]:[\\/]' -or $Value -match '[\u0000-\u001f"\$\*\?]' -or
        $Value.Substring(2).Contains(':')) {
        throw 'Expected an absolute local path without wildcards or NSIS substitutions.'
    }
    $path = [IO.Path]::GetFullPath($Value).TrimEnd('\','/')
    $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($path))
    if ($drive.DriveType -notin @([IO.DriveType]::Fixed, [IO.DriveType]::Removable, [IO.DriveType]::Ram)) {
        throw 'Use an available local drive for installer inputs and outputs.'
    }
    $p = $path
    while ($p) {
        if (Test-Path -LiteralPath $p) {
            $info = Get-Item -LiteralPath $p -Force
            if (($info.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw 'Setup paths must not be junctions or symbolic links.'
            }
        }
        $p = [IO.Path]::GetDirectoryName($p)
    }
    return $path
}

function Get-ZhiVersion([string]$Value) {
    if ($Value -cnotmatch '^5\.(0|[1-9]\d{0,4})\.(0|[1-9]\d{0,4})(?:-(alpha|beta|rc)\.(0|[1-9]\d{0,4}))?$') {
        throw "Unexpected 5.x version $Value"
    }
    $minor = [int]$Matches[1]
    $patch = [int]$Matches[2]
    $stage = 3
    $counter = 0
    if ($Matches.ContainsKey(3)) {
        $stage = @{alpha=0;beta=1;rc=2}[$Matches[3]]
        $counter = [int]$Matches[4]
    }
    if ($minor -gt 65535 -or $patch -gt 65535 -or $counter -gt 15999) {
        throw 'Version exceeds the Windows file-version range.'
    }
    return [Version]::new(5, $minor, $patch, ($stage * 16000 + $counter))
}

function Get-Sha256Hex([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Confirm-ZhiGuardPaths([string]$Path, [string]$Repository) {
    # Match bytes directly for UTF-8 as well as UTF-16LE, including odd offsets.
    $bytes = [Text.Encoding]::GetEncoding(28591)
    $image = $bytes.GetString([IO.File]::ReadAllBytes($Path))
    foreach ($base in @($Repository, $env:USERPROFILE)) {
        if ([string]::IsNullOrWhiteSpace($base) -or $base.Length -le 3) { continue }
        foreach ($root in @($base, $base.Replace('\','/'))) {
            foreach ($encoding in @([Text.Encoding]::UTF8, [Text.Encoding]::Unicode)) {
                $needle = $bytes.GetString($encoding.GetBytes($root))
                if ($image.IndexOf($needle,[StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    throw 'Installer guard contains an absolute development path.'
                }
            }
        }
    }
}

function Confirm-ZhiRuntime([string]$Folder, [string]$Expected, [string]$Guard) {
    $manifest = Resolve-InstallInput (Join-Path $Folder 'build-manifest.json')
    $m = Get-Item -LiteralPath $manifest -Force
    if ($m.Length -gt 16MB) { throw 'Oversize build manifest.' }
    $data = [IO.File]::ReadAllText($manifest,[Text.Encoding]::UTF8) | ConvertFrom-Json
    if ($data.edition -cne $Edition -or $data.arch -cne 'x64' -or
        ($Expected -and $data.version -cne $Expected)) { throw 'Build identity mismatch.' }
    $sha = Get-Sha256Hex $manifest
    $numeric = Get-ZhiVersion $data.version
    & $Guard check $Folder $Edition $data.version $sha
    if ($LASTEXITCODE -ne 0) { throw 'Runtime manifest verification failed.' }
    return [pscustomobject]@{ Version=$data.version; SHA=$sha; Numeric=$numeric }
}

if ($Edition -cnotin @('Default')) { throw 'Edition is case sensitive.' }
$null = Get-ZhiVersion $Version
$Runtime = Resolve-InstallInput $Runtime
$OutputFile = Resolve-InstallInput $OutputFile
if ($OutputFile -notmatch '\.exe$' -or (Test-Path -LiteralPath $OutputFile)) {
    throw 'Provide a new, unique .exe destination. Existing packages are never overwritten.'
}
if ($Previous) { $Previous = Resolve-InstallInput $Previous }
foreach ($folder in @($Runtime, $Previous)) {
    if ($folder -and $OutputFile.StartsWith($folder + '\',[StringComparison]::OrdinalIgnoreCase)) {
        throw 'Keep Setup.exe outside the runtime directories.'
    }
}
$repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$work = Resolve-InstallInput (Join-Path $repository 'tmp\v5\data\installer')
$id = [Guid]::NewGuid().ToString('N')
$config = Join-Path $work $id
$target = Join-Path $work 'target'
$parent = [IO.Path]::GetDirectoryName($OutputFile)
if (!$MakeNsis) {
    $cache = 'electron-builder\Cache\nsis\nsis-3.0.4.1\makensis.exe'
    $MakeNsis = Join-Path $env:LOCALAPPDATA $cache
    if (!(Test-Path -LiteralPath $MakeNsis -PathType Leaf) -and $env:USERPROFILE) {
        $MakeNsis = Join-Path (Join-Path $env:USERPROFILE 'AppData\Local') $cache
    }
}
$MakeNsis = Resolve-InstallInput $MakeNsis
if (!(Test-Path -LiteralPath $MakeNsis -PathType Leaf)) { throw 'NSIS 3 is not available.' }
$null = [IO.Directory]::CreateDirectory($config)
$null = [IO.Directory]::CreateDirectory($parent)
$staging = Join-Path $parent ('.zhi-setup-' + $id + '.exe')
$save = @{}
foreach ($key in @('PATH','CARGO_HOME','RUSTUP_HOME','CARGO_HTTP_MULTIPLEXING','CARGO_BUILD_JOBS',
    'RUSTUP_NO_UPDATE_CHECK','CARGO_TERM_COLOR','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS')) {
    $save[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
}
try {
    . (Join-Path $PSScriptRoot '..\env.ps1')
    [Environment]::SetEnvironmentVariable('RUSTFLAGS',[NullString]::Value,'Process')
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        '-Ctarget-feature=+crt-static'
        '-Clink-arg=/PDBALTPATH:%_PDB%'
        "--remap-path-prefix=$repository=/zhi"
    ) -join [char]31
    $cargo = (Get-Command 'cargo.exe' -CommandType Application | Select-Object -First 1).Source
    $cargoFile = Join-Path $PSScriptRoot 'guard\Cargo.toml'
    & $cargo build --manifest-path $cargoFile --offline --locked --target-dir $target --target x86_64-pc-windows-msvc --release -j1
    if ($LASTEXITCODE -ne 0) { throw 'Installer guard build failed.' }
    $guard = Resolve-InstallInput (Join-Path $target 'x86_64-pc-windows-msvc\release\zhi-install-guard.exe')
    Confirm-ZhiGuardPaths $guard $repository
    $current = Confirm-ZhiRuntime $Runtime $Version $guard
    $prior = '-'
    $priorSha = '-'
    if ($Previous) {
        $p = Confirm-ZhiRuntime $Previous '' $guard
        if ($p.Numeric -ge $current.Numeric) { throw 'The previous release must be older.' }
        $prior = $p.Version
        $priorSha = $p.SHA
    }
    $icon = Resolve-InstallInput (Join-Path $repository 'icon.ico')
    $iconSha = Get-Sha256Hex $icon
    $configValues = [ordered]@{
        APP_ICON=$icon
        RUNTIME=$Runtime; GUARD=$guard; EDITION=$Edition; VERSION=$Version
        FILE_VERSION=$current.Numeric.ToString(); OUTPUT=$staging; SHA=$current.SHA
        PREVIOUS=$prior; PREVIOUS_SHA=$priorSha
    }
    $lines = foreach ($key in $configValues.Keys) {
        $value = $configValues[$key]
        if ($value -match '[\u0000-\u001f"\$]') { throw 'Unsafe NSIS value.' }
        '!define ' + $key + ' "' + $value + '"'
    }
    $script = Join-Path $config 'setup.nsi'
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'setup.nsi') -Destination $script
    [IO.File]::WriteAllLines((Join-Path $config 'release.nsh'), [string[]]$lines, [Text.UTF8Encoding]::new($true))
    # NSIS is a native process. Own both pipes even when the caller captures
    # a structured receipt and redirects its entire PowerShell output.
    $start = [Diagnostics.ProcessStartInfo]::new($MakeNsis)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($item in @('/V2','/INPUTCHARSET','UTF8',$script)) { $start.ArgumentList.Add($item) }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        $messages = $stdout.GetAwaiter().GetResult() + $stderr.GetAwaiter().GetResult()
        [IO.File]::WriteAllText((Join-Path $config 'makensis.log'), $messages)
        if ($process.ExitCode -ne 0 -or !(Test-Path -LiteralPath $staging -PathType Leaf)) {
            throw "NSIS failed ($($process.ExitCode)) $messages"
        }
    } finally {
        $process.Dispose()
    }
    $after = Confirm-ZhiRuntime $Runtime $Version $guard
    if ($after.SHA -cne $current.SHA) { throw 'Build input changed while packaging.' }
    if ((Get-Sha256Hex $icon) -cne $iconSha) { throw 'Installer icon changed during packaging.' }
    $sha = Get-Sha256Hex $staging
    $bytes = (Get-Item -LiteralPath $staging).Length
    if ($bytes -le 0 -or [IO.Path]::GetDirectoryName($staging) -cne $parent) {
        throw 'Unexpected setup destination.'
    }
    [IO.File]::Move($staging, $OutputFile)
    $receipt = [ordered]@{
        edition=$Edition; version=$Version; arch='x64'; size=$bytes; sha256=$sha
        manifest_sha256=$current.SHA; previous=$prior; previous_manifest_sha256=$priorSha
        icon_sha256=$iconSha; guard_sha256=(Get-Sha256Hex $guard); makensis_sha256=(Get-Sha256Hex $MakeNsis)
        script_sha256=(Get-Sha256Hex $script); cargo_lock_sha256=(Get-Sha256Hex (Join-Path $PSScriptRoot 'guard\Cargo.lock'))
        built_utc=[DateTime]::UtcNow.ToString('o'); signed=$false
    }
    [IO.File]::WriteAllText((Join-Path $config 'receipt.json'), ($receipt | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
    [pscustomobject]$receipt
} finally {
    foreach ($key in $save.Keys) {
        if ($null -eq $save[$key]) {
            [Environment]::SetEnvironmentVariable($key, [NullString]::Value, 'Process')
        } else {
            [Environment]::SetEnvironmentVariable($key, $save[$key], 'Process')
        }
    }
}

# Inspect only our disposable child process. This helper returns a comparison
# result, never any collected label, browser content, password or field value.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][long]$WindowHandle,
    [Parameter(Mandatory)][int]$OwnerProcess,
    [Parameter(Mandatory)][ValidateSet('ports','stale','repeated')][string]$CheckName
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$staging = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\tmp\v5'))
$process = Get-Process -Id $OwnerProcess
$binary = [IO.FileInfo]::new($process.Path)
if ($process.HasExited -or $binary.Name -ne 'zhi5.exe' -or
    $binary.Directory.Parent.FullName -ne $staging -or
    $binary.Directory.Name -notmatch '^(alpha[0-9]{1,4}(-ui)?|agent-transfer)$') {
    throw 'Not a local QA package'
}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$target = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$WindowHandle)
if (-not $target -or $target.Current.ProcessId -ne $OwnerProcess) {
    throw 'QA HWND changed'
}
$filters = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $OwnerProcess)
$expected = switch ($CheckName) {
    'ports' { '混合端口17890·控制端口19090' }
    'stale' { '预览后来源已变化，请重新核对' }
    'repeated' { '全部规则已存在，原状态保留' }
}
for ($attempt=0; $attempt -lt 10; $attempt++) {
    if ($process.HasExited -or $target.Current.ProcessId -ne $OwnerProcess) {
        throw 'QA ownership changed'
    }
    $found = $false
    $matching = 0
    $static = 0
    $nodes = $target.FindAll([System.Windows.Automation.TreeScope]::Descendants, $filters)
    foreach ($node in $nodes) {
        $item = $node.Current
        if ($item.ProcessId -ne $OwnerProcess -or $item.IsPassword -or $item.IsOffscreen -or
            $item.ControlType -ne [System.Windows.Automation.ControlType]::Text) {
            continue
        }
        $visible = ($item.Name -replace '\s','')
        $static++
        if ($visible.Contains('17890') -or $visible.Contains('来源已变化') -or
            $visible.Contains('全部规则已存在')) { $matching++ }
        if ($visible.Contains('DO_NOT_COPY')) {
            throw 'Private test marker in read-only label'
        }
        if ($visible.Contains($expected)) { $found = $true }
    }
    if ($found) {
        Write-Output 'PASS'
        exit 0
    }
    Start-Sleep -Milliseconds 175
}
throw "Expected local status was not found ($($nodes.Count) nodes, $static text, $matching partial)"

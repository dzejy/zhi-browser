param(
  [Parameter(Mandatory=$true)]
  [int]$RootPid,
  [string]$OutDir = "tmp-qa-ui"
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class ZhiWin32Capture {
  public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr hWnd, System.Text.StringBuilder text, int count);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdcBlt, uint nFlags);
  public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
}
"@

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$all = Get-CimInstance Win32_Process
$ids = New-Object 'System.Collections.Generic.HashSet[uint32]'
[void]$ids.Add([uint32]$RootPid)
$changed = $true
while ($changed) {
  $changed = $false
  foreach ($p in $all) {
    if ($ids.Contains([uint32]$p.ParentProcessId) -and -not $ids.Contains([uint32]$p.ProcessId)) {
      [void]$ids.Add([uint32]$p.ProcessId)
      $changed = $true
    }
  }
}

$captures = New-Object System.Collections.Generic.List[object]
$callback = [ZhiWin32Capture+EnumWindowsProc]{
  param([IntPtr]$hWnd, [IntPtr]$lParam)
  if (-not [ZhiWin32Capture]::IsWindowVisible($hWnd)) { return $true }
  [uint32]$ownerPid = 0
  [void][ZhiWin32Capture]::GetWindowThreadProcessId($hWnd, [ref]$ownerPid)
  if (-not $ids.Contains($ownerPid)) { return $true }

  $rect = New-Object ZhiWin32Capture+RECT
  if (-not [ZhiWin32Capture]::GetWindowRect($hWnd, [ref]$rect)) { return $true }
  $width = $rect.Right - $rect.Left
  $height = $rect.Bottom - $rect.Top
  if ($width -lt 80 -or $height -lt 80) { return $true }

  $titleBuffer = New-Object System.Text.StringBuilder 512
  [void][ZhiWin32Capture]::GetWindowText($hWnd, $titleBuffer, $titleBuffer.Capacity)
  $file = Join-Path $OutDir ("window-{0}-{1}.png" -f $RootPid, $captures.Count)
  $bitmap = New-Object System.Drawing.Bitmap($width, $height)
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  $hdc = $graphics.GetHdc()
  $printed = [ZhiWin32Capture]::PrintWindow($hWnd, $hdc, 2)
  $graphics.ReleaseHdc($hdc)
  if (-not $printed) {
    $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
  }
  $bitmap.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
  $graphics.Dispose()
  $bitmap.Dispose()

  $captures.Add([pscustomobject]@{
    rootPid = $RootPid
    pid = $ownerPid
    hwnd = $hWnd.ToInt64()
    title = $titleBuffer.ToString()
    x = $rect.Left
    y = $rect.Top
    width = $width
    height = $height
    path = (Resolve-Path $file).Path
  })
  return $true
}

[void][ZhiWin32Capture]::EnumWindows($callback, [IntPtr]::Zero)
$captures | ConvertTo-Json -Depth 4

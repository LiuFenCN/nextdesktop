//! Notification area — the tray is where a hidden-by-design IM client signals
//! a new message, and it is also the only place the "hidden icons" live.
//!
//! The two jobs need different readers, because Windows 11 draws the
//! notification area as a XAML island: its icons have no child windows and no
//! `ToolbarWindow32` to message (that Win32 route is what Windows 10 shells
//! like Cairo and RetroBar use, and it simply does not exist here).
//!
//! * Watching the *visible* icons still needs UI Automation: a pixel hash of
//!   each button is the only way to see a badge change. `hit <name>` reports it
//!   and [`crate::dock_native`] decides which dock key carries the dot.
//! * Listing the *hidden* ones does not, and must not: the shell keeps one key
//!   per icon under `HKCU\Control Panel\NotifyIconSettings`, with `IsPromoted`
//!   as the real switch and `InitialTooltip` / `IconSnapshot` as the name and
//!   picture. `panel <json>` is read straight from there — nothing is opened,
//!   parked or pressed, so no shell flyout can ever appear by itself.
//! * `acted <result> <name>` answers a tile click; the overflow is only pressed
//!   when it is already on screen, otherwise the program is started instead.
//!
//! PowerShell is the UIA client because it is on every box this project does
//! not have to compile for. Commands go the other way through the command file
//! named by `NEXDESK_TRAY_CMD`, because a piped stdin would block the helper's
//! scan loop on `ReadLine`.
//!
//! Two things the helper must not do: report the overflow's own icons as
//! notifications, and die silently. See `IN-THE-TRAY` and the respawn loop in
//! [`start`].

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static STARTED: AtomicBool = AtomicBool::new(false);
static PANEL: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static PANEL_AT_MS: AtomicU64 = AtomicU64::new(0);
/// When the last read was asked for. A read runs through the shell's own
/// flyout, which steals foreground — see `reading()`.
static READ_BEGAN_AT_MS: AtomicU64 = AtomicU64::new(0);
/// Set while the helper has the shell's flyout open, cleared when it has closed
/// it again - the shell's window is topmost and holds the foreground for that
/// whole span, see the `trip open`/`trip end` records on the helper's stdout.
static TRIP: AtomicBool = AtomicBool::new(false);
/// Bounded background retries after a read that could not happen (typically the
/// first one after a boot, while the shell is still settling). Without these the
/// panel stays empty until the tray set happens to change, which can be minutes.
static READ_RETRIES: AtomicUsize = AtomicUsize::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn panel() -> &'static Mutex<Option<String>> {
    PANEL.get_or_init(|| Mutex::new(None))
}

/// Script body. Kept ASCII so the file on disk cannot be mis-read by whatever
/// codepage `powershell.exe` happens to assume.
const SCRIPT: &str = r##"$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase, System.Drawing
Add-Type -MemberDefinition @'
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
public static void Escape() {
  keybd_event(0x1B, 0, 0, IntPtr.Zero);
  keybd_event(0x1B, 0, 2, IntPtr.Zero); // KEYEVENTF_KEYUP
}
[DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
public static bool Move(IntPtr h, int x, int y) {
  // SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE: the shell owns this window's size,
  // its place in the z-order and its activation, and none of them may change
  // while we only want it out of the way.
  return SetWindowPos(h, IntPtr.Zero, x, y, 0, 0, 0x1 | 0x4 | 0x10);
}
[DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int idx);
[DllImport("user32.dll")] public static extern int SetWindowLong(IntPtr h, int idx, int val);
[DllImport("user32.dll")] public static extern bool SetLayeredWindowAttributes(IntPtr h, uint key, byte alpha, uint flags);
// GWL_EXSTYLE is -20, WS_EX_LAYERED 0x80000, LWA_ALPHA 0x2. A layered window at
// alpha 0 composes nothing at all, so the shell can place the flyout wherever it
// likes and there are still no pixels - while PrintWindow keeps rendering the
// real content into our DC, which is where the panel's icons come from. Measured
// against a screenshot: the region is byte-identical to the idle desktop for the
// whole trip, and the capture still produced every tile picture.
public static int ExStyle(IntPtr h) { return GetWindowLong(h, -20); }
public static bool Ghost(IntPtr h, int ex) {
  SetWindowLong(h, -20, ex | 0x80000);
  return SetLayeredWindowAttributes(h, 0, 0, 2);
}
public static void Unghost(IntPtr h, int ex) {
  SetLayeredWindowAttributes(h, 0, 255, 2);
  SetWindowLong(h, -20, ex);
}
public delegate bool EnumProc(IntPtr h, IntPtr l);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
[DllImport("user32.dll")] static extern bool GetCursorPos(out POINT p);
public static void Cursor(out int x, out int y) {
  POINT p;
  if (GetCursorPos(out p)) { x = p.X; y = p.Y; } else { x = -1; y = -1; }
}
public static IntPtr ByClass(string want) {
  IntPtr hit = IntPtr.Zero;
  EnumProc cb = delegate(IntPtr h, IntPtr l) {
    System.Text.StringBuilder sb = new System.Text.StringBuilder(256);
    GetClassNameW(h, sb, 256);
    if (string.Equals(sb.ToString(), want, System.StringComparison.OrdinalIgnoreCase)) { hit = h; return false; }
    return true;
  };
  EnumWindows(cb, IntPtr.Zero);
  GC.KeepAlive(cb);
  return hit;
}
'@ -Name NexTW -Namespace NexTWns | Out-Null

$md5 = [System.Security.Cryptography.MD5]::Create()
$AE = [System.Windows.Automation.AutomationElement]
$SCOPE = [System.Windows.Automation.TreeScope]::Descendants

# The three things every tile picture is judged by, taken from a bitmap that is
# already ours: a hash for the change detector, base64 PNG for the panel, and the
# raw BGR bytes for the difference share.
function Bitmap-Out($bmp) {
  $rw = $bmp.Width; $rh = $bmp.Height
  if ($rw -le 0 -or $rh -le 0) { return $null }
  try {
    $rect = New-Object System.Drawing.Rectangle(0, 0, $rw, $rh)
    $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $bytes = New-Object byte[] ($data.Stride * $rh)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $bytes, 0, $bytes.Length)
    [void]$bmp.UnlockBits($data)
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $png = $ms.ToArray()
    $ms.Dispose()
    $hash = (($md5.ComputeHash($bytes) | ForEach-Object { $_.ToString('x2') }) -join '')
    # A map, not @(): returning an array lets PowerShell enumerate it, so the
    # byte[] unrolls into thousands of trailing elements and the caller's [1]
    # silently becomes the second character of the hash. `-join` makes that
    # worse - it swallows the commas after it, so the whole tuple collapsed to
    # the hash string and every panel icon shipped a one-character PNG.
    return [ordered]@{ hash = $hash; png = [Convert]::ToBase64String($png); px = $bytes }
  } catch { return $null }
}

function Grab($x, $y, $w, $h) {
  $rx = [int]$x; $ry = [int]$y; $rw = [int]$w; $rh = [int]$h
  if ($rw -le 0 -or $rh -le 0) { return $null }
  $bmp = New-Object System.Drawing.Bitmap($rw, $rh, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
  try {
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($rx, $ry, 0, 0, (New-Object System.Drawing.Size($rw, $rh)))
    $g.Dispose()
    return Bitmap-Out $bmp
  } catch { return $null } finally { $bmp.Dispose() }
}

# Share of visibly different pixels between two grabs of the same rect.
function Diff-Frac($a, $b) {
  if ($null -eq $a -or $null -eq $b) { return 1.0 }
  if ($a.Length -ne $b.Length) { return 1.0 }
  $ch = 0; $tot = 0
  for ($i = 0; $i -lt ($a.Length - 2); $i += 3) {
    $tot++
    $d = [Math]::Abs($a[$i] - $b[$i]) + [Math]::Abs($a[($i + 1)] - $b[($i + 1)]) + [Math]::Abs($a[($i + 2)] - $b[($i + 2)])
    if ($d -gt 18) { $ch++ }
  }
  if ($tot -eq 0) { return 1.0 }
  return ($ch / $tot)
}

# Everything this script writes to stdout has to survive two things it cannot
# control: Rust reads the pipe as UTF-8, and Windows PowerShell writes anything
# above ASCII in the OEM codepage (GBK here), which is not valid UTF-8 and used
# to end the reader on the first Chinese icon name. So nothing but ASCII leaves
# through here; the \uXXXX escapes are read back by Rust for the hit names and
# by the page's JSON parser for the panel.
function To-Wire($s) {
  if ($s -eq $null) { return '' }
  $sb = New-Object System.Text.StringBuilder
  foreach ($ch in "$s".ToCharArray()) {
    $c = [int]$ch
    if ($c -eq 10 -or $c -eq 13) { continue }
    if ($c -ge 32 -and $c -le 126) { [void]$sb.Append($ch); continue }
    [void]$sb.Append('\u').Append($c.ToString('x4'))
  }
  return $sb.ToString()
}

function Say($s) {
  Write-Output (To-Wire $s)
  [Console]::Out.Flush()
}

function Tray-Rect {
  $r = New-Object 'NexTWns.NexTW+RECT'
  if ([NexTWns.NexTW]::GetWindowRect($script:shell, [ref]$r)) { return $r }
  return $null
}

function In-Tray($b, $t) {
  if ($t -eq $null) { return $true }
  return ($b.Left -ge $t.Left -and $b.Right -le $t.Right -and $b.Top -ge $t.Top -and $b.Bottom -le $t.Bottom)
}

function Find-Icons {
  return (Search-Icons (Tray-Root $false))
}

# UIA hands back a tree rooted at a window handle, and a root built once at
# helper start goes stale: after a trip through the overflow, or an explorer
# restart, `FindAll` on it answers with nothing at all while a handle re-lookup
# still finds every button. Measured: the same search on a freshly resolved root
# returns the chevron, the cached one returns zero. So the root is looked up on
# demand and any empty answer is retried against a fresh one before it is
# believed - the empty pass is exactly what used to be reported as `no-chevron`.
function Search-Icons($src) {
  if ($src -eq $null) { return $null }
  try {
    return $src.FindAll($SCOPE, (New-Object System.Windows.Automation.PropertyCondition($AE::AutomationIdProperty, 'NotifyItemIcon')))
  } catch { return $null }
}

# The hidden-icons list is NOT under Shell_TrayWnd: while the shell flyout is up
# its icons live in a top-level island window of their own. Searching the tray
# subtree only ever returns the visible buttons, which the in-tray filter then
# throws away - that is why the panel came back with zero items every time.
function Overflow-Hwnd {
  # FindWindowW never finds it - the island is not in the chain that call walks,
  # so only a full EnumWindows pass sees it. That pass costs milliseconds, and
  # the park loop below needs the answer far more often than that, so the handle
  # is remembered: the island survives every close and only goes away with the
  # shell itself, which IsWindow then reports and the next scan replaces.
  if ($script:island -ne [IntPtr]::Zero -and [NexTWns.NexTW]::IsWindow($script:island)) {
    return $script:island
  }
  $h = [NexTWns.NexTW]::ByClass('TopLevelWindowForOverflowXamlIsland')
  if ($h -eq [IntPtr]::Zero) { $h = [NexTWns.NexTW]::ByClass('NotifyIconOverflowWindow') }
  $script:island = $h
  return $h
}

# The island window is not destroyed when the shell closes the flyout, and its
# buttons keep the rectangles from the last time it was up. So "there is an
# island" says nothing on its own - reading one that is hidden returns names
# whose pixels belong to whatever is really on screen there, which is how our
# own panel ended up as the source of a tray icon's picture.
function Overflow-Visible {
  $h = Overflow-Hwnd
  if ($h -eq [IntPtr]::Zero) { return $false }
  return [NexTWns.NexTW]::IsWindowVisible($h)
}

function Overflow-Root($refresh) {
  $h = Overflow-Hwnd
  if ($h -eq [IntPtr]::Zero) { return $null }
  if ($h -ne $script:ovH) { $script:ovRoot = $null; $script:ovH = $h }
  if (-not $refresh -and $script:ovRoot -ne $null) { return $script:ovRoot }
  try {
    $script:ovRoot = $AE::FromHandle($h)
    return $script:ovRoot
  } catch { $script:ovRoot = $null; return $null }
}

# The taskbar's own UIA root, with the same re-lookup the overflow gets. The
# shell hwnd can be replaced under us (an explorer restart), so it is re-found
# here rather than trusted from the one lookup at helper start.
function Tray-Root($refresh) {
  $h = [NexTWns.NexTW]::FindWindowW('Shell_TrayWnd', $null)
  if ($h -eq [IntPtr]::Zero) { return $null }
  if ($h -ne $script:trayH) { $script:trayRoot = $null; $script:trayH = $h; $script:shell = $h }
  if (-not $refresh -and $script:trayRoot -ne $null) { return $script:trayRoot }
  try {
    $script:trayRoot = $AE::FromHandle($h)
    return $script:trayRoot
  } catch { $script:trayRoot = $null; return $null }
}

# State for the two island windows (the overflow itself and the taskbar root),
# looked up on demand because both can be replaced under us by an explorer
# restart. The old "open the flyout, park it off screen, ghost it invisible"
# machinery is gone: the hidden list is read from the registry now, so nothing
# here ever presses, moves or hides a shell window.
$script:island = [IntPtr]::Zero
$script:ovRoot = $null
$script:ovH = [IntPtr]::Zero
$script:trayRoot = $null
$script:trayH = [IntPtr]::Zero

# The chevron that opens the overflow. While the overflow is up the shell moves
# every button into the island, so the in-tray search comes back empty and the
# caller falls back to the leftmost one anywhere - that is the island's copy of
# the same button, and invoking it is what closes the panel again.
#
# Every tray button shares AutomationId `SystemTrayIcon`, so "furthest left" was
# standing in for "the chevron" - and that is only true on a machine that has
# one. A laptop with every icon shown has no chevron at all, and the leftmost
# button is then the *network* one: pressing it opens Windows' own quick
# settings panel, which is what kept popping up on laptops on every tray read.
# The chevron is therefore matched by name and nothing else may ever be pressed.
$script:chevNames = @(
  'show hidden icons',
  '顯示隱藏的圖示',
  'versteckte symbole anzeigen',
  'afficher les icônes cachées',
  'mostrar iconos ocultos',
  'mostra icone nascoste',
  '隠れているインジケーターを表示する',
  '숨겨진 아이콘 표시',
  'показать скрытые значки',
  'exibir ícones ocultos'
)

function Is-Chevron($e) {
  $n = "$($e.Current.Name)".Trim().ToLower()
  if ($n -eq '') { return $false }
  foreach ($c in $script:chevNames) { if ($n -eq $c) { return $true } }
  # Locale variants we have not spelled out: the chevron's own name always says
  # "hidden"; network says a network, volume says a level, the clock says a time.
  return ($n.Contains('hidden') -or $n.Contains('隐藏') -or $n.Contains('隱藏'))
}

function Search-Chevron($src, $t, $inTrayOnly) {
  if ($src -eq $null) { return $null }
  $all = $null
  try {
    $all = $src.FindAll($SCOPE, (New-Object System.Windows.Automation.PropertyCondition($AE::ClassNameProperty, 'SystemTray.AccentButton')))
  } catch { return $null }
  $best = $null; $left = [double]::MaxValue
  for ($i = 0; $i -lt $all.Count; $i++) {
    if ($all[$i].Current.AutomationId -ne 'SystemTrayIcon') { continue }
    if (-not (Is-Chevron $all[$i])) { continue }
    $r = $all[$i].Current.BoundingRectangle
    if ($inTrayOnly -and -not (In-Tray $r $t)) { continue }
    if ($r.Left -lt $left) { $left = $r.Left; $best = $all[$i] }
  }
  return $best
}

function Find-Chevron($t, $inTrayOnly) {
  # Both windows hold a copy depending on whether the flyout is up, so the
  # answer is whichever button is furthest left of the two.
  $best = $null
  foreach ($src in @((Tray-Root $false), (Overflow-Root $false))) {
    $c = Search-Chevron $src $t $inTrayOnly
    if ($c -eq $null) { continue }
    if ($best -eq $null -or $c.Current.BoundingRectangle.Left -lt $best.Current.BoundingRectangle.Left) {
      $best = $c
    }
  }
  if ($best -ne $null) { return $best }
  # Nothing found: the same question again with roots built from handles looked
  # up fresh, before concluding the button is not there at all.
  $best = $null
  foreach ($src in @((Tray-Root $true), (Overflow-Root $true))) {
    $c = Search-Chevron $src $t $inTrayOnly
    if ($c -eq $null) { continue }
    if ($best -eq $null -or $c.Current.BoundingRectangle.Left -lt $best.Current.BoundingRectangle.Left) {
      $best = $c
    }
  }
  return $best
}

function Invoke-Chevron($btn) {
  if ($btn -eq $null) { return }
  try { $btn.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() } catch {}
}


function Click-Icon($src, $want) {
  $all = Search-Icons $src
  if ($null -eq $all) { return 'no-match' }
  for ($i = 0; $i -lt $all.Count; $i++) {
    $raw = $all[$i].Current.Name
    if ([string]::IsNullOrWhiteSpace($raw)) { continue }
    $n = ($raw.Trim().Split([char]10)[0]).Trim()
    if ($n -ne $want) { continue }
    try {
      $all[$i].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
      return 'ok'
    } catch { return ('failed ' + $_.Exception.Message) }
  }
  return 'no-match'
}

# Left click the shell's own button for one icon. This is what a real click on
# the overflow does, so every app behaves the way it does in the taskbar - the
# executable path the shell remembers is often stale or missing entirely.
function Invoke-ByName($want) {
  $src = Overflow-Root $false
  if ($src -eq $null) { return 'no-island' }
  $r = Click-Icon $src $want
  if ($r -ne 'no-match') { return $r }
  return (Click-Icon (Overflow-Root $true) $want)
}

# The hidden list, read straight out of the registry — no shell flyout, no
# button press, nothing to see on screen.
#
# Windows 11 keeps one key per registered tray icon under
# `HKCU\Control Panel\NotifyIconSettings`, and `IsPromoted` is the real switch
# behind the "Other system tray icons" page: 1 = shown in the tray corner,
# anything else = living in the overflow. The same key carries the tooltip the
# app registered (`InitialTooltip`) and the exact PNG the taskbar paints
# (`IconSnapshot`), which is a better tile picture than a screenshot ever was.
#
# This is the answer to the whole class of "read the overflow" bugs: the old
# route had to press the tray's chevron to make the island render its buttons,
# and on a tray without a chevron that press landed on the network/volume
# cluster — Windows' quick settings panel, popping up on every read. Reading the
# registry cannot press anything at all.
function Live-Exes {
  $live = @{}
  try {
    foreach ($p in Get-Process -ErrorAction SilentlyContinue) {
      try { if ($p.Path) { $live[$p.Path.ToLower()] = $true } } catch {}
    }
  } catch {}
  return $live
}

function Read-Hidden-From-Registry {
  $map = @{}
  $live = Live-Exes
  try {
    foreach ($k in Get-ChildItem 'HKCU:\Control Panel\NotifyIconSettings' -ErrorAction Stop) {
      $v = Get-ItemProperty $k.PSPath -ErrorAction SilentlyContinue
      if ($null -eq $v -or -not $v.ExecutablePath) { continue }
      # Promoted = it is in the tray already; the panel lists what is not.
      if ("$($v.IsPromoted)" -eq '1') { continue }
      $path = "$($v.ExecutablePath)"
      # The shell keeps every program that ever registered an icon, including the
      # ones that are gone. A key whose program is not running is not an icon on
      # the tray, it is a leftover.
      if (-not $live.ContainsKey($path.ToLower())) { continue }
      $name = ''
      if ($v.InitialTooltip) {
        $lines = @("$($v.InitialTooltip)" -split '[\r\n]+' | Where-Object { "$_".Trim() -ne '' } | ForEach-Object { $_.Trim() })
        if ($lines.Count -gt 0) { $name = $lines[0] }
      }
      if ($name -eq '') { $name = [System.IO.Path]::GetFileNameWithoutExtension($path) }
      $png = ''
      if ($null -ne $v.IconSnapshot) {
        $snap = [byte[]]$v.IconSnapshot
        # Only real PNGs - a blob that is not an image would give the page a
        # broken tile, and the shell has only ever stored PNGs here.
        if ($snap.Length -gt 8 -and $snap[0] -eq 0x89 -and $snap[1] -eq 0x50 -and $snap[2] -eq 0x4E -and $snap[3] -eq 0x47) {
          $png = [Convert]::ToBase64String($snap)
        }
      }
      # One row per program: every build or path it ever ran from leaves its own
      # key, and rows for the same exe would be a wall of duplicates.
      $key = $path.ToLower()
      if ($map.ContainsKey($key)) {
        $old = $map[$key]
        if ($old['png'] -eq '' -and $png -ne '') { $old['png'] = $png }
        $map[$key] = $old
        continue
      }
      $map[$key] = @{ name = $name; png = $png; exe = $path }
    }
  } catch {}
  $items = @()
  foreach ($key in ($map.Keys | Sort-Object)) {
    $m = $map[$key]
    $items += [ordered]@{ name = $m['name']; png = $m['png']; exe = $m['exe'] }
  }
  return ,$items
}

function Refresh-Panel {
  # A registry read is always the whole truth, empty list included - it is not a
  # read that failed, so it is reported as authoritative and replaces the last
  # answer even when there is nothing hidden at all.
  $items = Read-Hidden-From-Registry
  Say ('note reg=' + $items.Count)
  Say ('panel 1 ' + (ConvertTo-Json -Compress -InputObject @($items)))
}


$script:shell = [NexTWns.NexTW]::FindWindowW('Shell_TrayWnd', $null)
if ($script:shell -eq [IntPtr]::Zero) { Say 'dead no-shell'; exit }
[void](Tray-Root $false)

$prev = @{}
$prevPx = @{}
$prevKeys = ''
$wasVis = $false
# Name -> tick of the last report. The shell repaints a tray icon over several
# passes (a wallpaper cross-fade lasts longer than one 1.4 s scan), so without
# this the same icon is announced three times in a row and looks like spam.
$lastHit = @{}
# Consecutive clean passes since the taskbar acrylic last changed. See below.
$tintHash = ''
$tintAge = 0
$primed = $false
$tick = 0
# The command file is named after the NextDesktop that started this helper, so a
# helper left behind by an older instance cannot steal the refresh this one asks
# for - it only ever reads its own, dead, file.
$cmdFile = Join-Path $env:TEMP 'nextdesktop-tray-cmd.txt'
# Rust names the file after its own pid and hands it over in the environment;
# an argument would be chopped at the drive colon by pwsh's -File parser.
if ($env:NEXDESK_TRAY_CMD) { $cmdFile = $env:NEXDESK_TRAY_CMD }

# A helper whose NextDesktop was killed keeps running and keeps polling; several of
# them on a machine is waste, so reap the ones whose own parent is gone. Helpers
# with a live parent, including this one's siblings, are left alone, and so is
# every process this script did not start.
try {
  foreach ($w in (Get-CimInstance Win32_Process -Filter "Name='powershell.exe' OR Name='pwsh.exe'" -ErrorAction SilentlyContinue)) {
    if ($w.ProcessId -eq $PID) { continue }
    if ($null -eq $w.CommandLine -or -not $w.CommandLine.Contains('nextdesktop-tray-watch')) { continue }
    $parent = Get-Process -Id $w.ParentProcessId -ErrorAction SilentlyContinue
    if ($null -eq $parent) { Stop-Process -Id $w.ProcessId -Force -ErrorAction SilentlyContinue }
  }
} catch {}

# Remember the app that owns this helper. An uninstaller kills nextdesktop.exe
# but not PowerShell children, and a helper that kept running after its app
# exited would keep the install directory busy. Exit as soon as the owner is
# gone (or its PID was recycled by something else).
$parentId = 0
try {
  $self = Get-CimInstance Win32_Process -Filter "ProcessId=$PID" -ErrorAction Stop
  if ($self) { $parentId = [int]$self.ParentProcessId }
} catch {}

while ($true) {
  try {
    if ($parentId -gt 0 -and $tick % 10 -eq 0) {
      $ownerAlive = $false
      try {
        $owner = Get-Process -Id $parentId -ErrorAction Stop
        if ($owner.ProcessName -eq 'nextdesktop') { $ownerAlive = $true }
      } catch {}
      if (-not $ownerAlive) { Say 'dead parent-gone'; exit }
    }
    if (Test-Path $cmdFile) {
      $verb = ''
      try { $verb = (Get-Content $cmdFile -Raw -ErrorAction Stop).Trim(); Remove-Item $cmdFile -Force -ErrorAction Stop } catch { $verb = '' }
      if ($verb -eq 'refresh') {
        Refresh-Panel
        # The open/close pass moves every button on screen; start the compare
        # from a clean slate rather than reading that as a message.
        $prev = @{}; $prevPx = @{}; $prevKeys = ''; $primed = $false
      } elseif ($verb -eq 'system') {
        # Leave the shell's own flyout open: it is where per-icon context menus
        # live, and our panel cannot draw them. This one is only ever asked for
        # by a user click, never by a background read.
        $t = Tray-Rect
        $btn = Find-Chevron $t $true
        if ($btn -eq $null) { $btn = Find-Chevron $t $false }
        if ($btn -ne $null) {
          Invoke-Chevron $btn
        } else {
          # No overflow chevron on this tray: the per-icon switches live on the
          # taskbar settings page, which is the closest thing to it.
          try { Start-Process 'ms-settings:taskbar' | Out-Null } catch {}
        }
      } elseif ($verb -eq 'ping') {
        Say 'hit nextdesktop-ping'
      } elseif ($verb.StartsWith('activate|')) {
        # `activate|<exe>|<name>`. The tray itself is only pressed when the
        # overflow is already up; otherwise the program is started (a running
        # single-instance app answers that by raising its own window), which is
        # what the icon's click does for everything that has a window at all.
        # Nothing here opens, parks or presses the tray on its own.
        $rest = $verb.Substring(9)
        $bar = $rest.IndexOf('|')
        $exePath = if ($bar -ge 0) { $rest.Substring(0, $bar) } else { '' }
        $want = if ($bar -ge 0) { $rest.Substring($bar + 1) } else { $rest }
        $r = 'no-island'
        if (Overflow-Visible) { $r = Invoke-ByName $want }
        if ($r -ne 'ok' -and $exePath -ne '' -and (Test-Path -LiteralPath $exePath)) {
          try {
            Start-Process -FilePath $exePath | Out-Null
            $r = 'launched'
          } catch { $r = 'launch-failed' }
        }
        Say ('acted ' + $r + ' ' + $want)
      }
    }
    if ($tick % 7 -eq 0) {
      $t = Tray-Rect
      # Bare taskbar acrylic, one strip above the icon row: it has no button of
      # its own, so it moves only when the whole surface is re-tinted - which is
      # exactly what a wallpaper switch does to every icon at once. Measured over
      # 80 s it changes on the rotation tick and nowhere near it otherwise.
      $tint = ''
      if ($t -ne $null) {
        $g2 = Grab ([int]($t.Right - (($t.Right - $t.Left) / 10))) ([int]($t.Top + 2)) 24 3
        if ($null -ne $g2) { $tint = $g2.hash }
      }
      if ($tint -eq '' -or $tint -ne $tintHash) { $tintAge = 0 } else { $tintAge++ }
      $all = Find-Icons
      $cur = @{}
      $curPx = @{}
      $fired = @()
      $cand = @()
      $cx = 0; $cy = 0
      [NexTWns.NexTW]::Cursor([ref]$cx, [ref]$cy)
      for ($i = 0; $i -lt $all.Count; $i++) {
        $e = $all[$i]
        $name = $e.Current.Name
        if ([string]::IsNullOrWhiteSpace($name)) { continue }
        $name = $name.Trim()
        # One name per stdout line: a multi-line tooltip would otherwise write
        # the tail of it as bare lines the reader cannot attribute to any icon.
        $name = ($name.Split([char]10)[0]).Trim()
        $r = $e.Current.BoundingRectangle
        if ($r.Width -le 0 -or $r.Height -le 0) { continue }
        # Icons from the overflow island share their names with the taskbar
        # copies, and the island repaints continuously while it is up. Hashing
        # both into one name makes every pass look like a new message.
        if (-not (In-Tray $r $t)) { continue }
        # The hover plate repaints the button, which is not a notification. Keep
        # the previous hash for that icon so leaving it does not fire either.
        if ($cx -ge [int]$r.Left -and $cx -lt ([int]$r.Right) -and $cy -ge [int]$r.Top -and $cy -lt ([int]$r.Bottom)) {
          if ($prev.ContainsKey($name)) { $cur[$name] = $prev[$name]; $curPx[$name] = $prevPx[$name] }
          continue
        }
        $g = Grab $r.Left $r.Top $r.Width $r.Height
        if ($null -eq $g) { continue }
        $h = $g.hash
        if ($h -eq '') { continue }
        if ($primed -and $prev.ContainsKey($name) -and $prev[$name] -ne $h) {
          $frac = Diff-Frac $prevPx[$name] $g.px
          $cand += , @($name, $frac)
        }
        $cur[$name] = $h
        $curPx[$name] = $g.px
      }
      # A wallpaper switch repaints the acrylic behind the whole tray, so every
      # icon changes at once and every one of them changes edge to edge. None of
      # that is a message. A badge is local (small share) and an app swapping its
      # own icon is alone in the pass - either one still gets through. Three
      # changed names in one pass is the repaint, whatever the individual shares
      # say: the tint that lands on an icon differs by only a few pixels, and
      # only the icons with transparent margins even pick it up. So while the
      # acrylic itself is still moving, nothing on the tray is real.
      if ($cand.Count -lt 3 -and $tintAge -ge 1) {
        foreach ($c in $cand) {
          if ($c[1] -lt 0.55 -or $cand.Count -eq 1) { $fired += $c[0] }
        }
      }
      # An icon arriving or leaving shifts every neighbour's rectangle, which
      # changes their pixels for a reason that has nothing to do with messages.
      # Only report when the set of names is the same as last pass.
      $keys = ($cur.Keys | Sort-Object) -join ';'
      if ($primed -and $keys -eq $prevKeys) {
        foreach ($n in $fired) {
          if ($lastHit.ContainsKey($n) -and ($tick - [int]$lastHit[$n]) -lt 100) { continue }
          $lastHit[$n] = $tick
          Say ('hit ' + $n)
        }
      }
      $wasPrimed = $primed
      $primed = $true
      # A different set of buttons means an app started or quit, which is the
      # only moment the hidden list we cached stops being the list. Rust
      # re-reads on this instead of on a click, because a read has to open the
      # shell's own flyout. Both edges of that opening move buttons into the
      # island, so a pass that saw the flyout up - or is watching it come down -
      # is never a baseline worth comparing against.
      if ($wasPrimed -and $keys -ne $prevKeys -and (-not (Overflow-Visible)) -and (-not $wasVis)) {
        Say 'set changed'
      }
      $wasVis = Overflow-Visible
      $prevKeys = $keys
      $prev = $cur
      $prevPx = $curPx
      if ($tint -ne '') { $tintHash = $tint }
    }
  } catch {
    Say ('dead ' + $_.Exception.Message)
    exit
  }
  Start-Sleep -Milliseconds 200
  $tick++
}
"##;

/// Start the watcher once. Each `hit <name>` line goes to
/// [`crate::dock_native::tray_attention`], which decides which dock icon owns
/// the notification.
pub fn start() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    // One read up front, while nobody has clicked yet: the panel cannot be
    // filled without opening the shell's flyout, and a click should not have to
    // wait for that trip or watch it paint over our own panel.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(8));
        refresh();
    });
    std::thread::spawn(|| {
        let path = crate::paths::work_dir().join("nextdesktop-tray-watch.ps1");
        if std::fs::write(&path, SCRIPT).is_err() {
            crate::blog("tray watch: script write failed");
            return;
        }
        // A helper that dies immediately is a bug, not a blip: relaunching it on
        // a flat 5 s timer would reopen a console every 5 s for as long as the
        // bug lasts. Back off while it keeps dying young, reset once one survives.
        let mut backoff = Duration::from_secs(5);
        loop {
            let began = std::time::Instant::now();
            match run(&path) {
                Ok(why) => crate::blog(&format!("tray watch: helper exited ({why})")),
                Err(e) => crate::blog(&format!("tray watch: helper failed: {e}")),
            }
            if began.elapsed() < Duration::from_secs(30) {
                backoff = (backoff * 2).min(Duration::from_secs(120));
            } else {
                backoff = Duration::from_secs(5);
            }
            std::thread::sleep(backoff);
        }
    });
}

/// PowerShell 7 if it is installed, Windows PowerShell if it is not.
///
/// `Add-Type -MemberDefinition` on 5.1 hands the source to CodeDom, which first
/// makes its own scratch directory with an explicit ACL. On a token that already
/// has `SeBackupPrivilege` and `SeRestorePrivilege` enabled - which is what this
/// app's children inherit whenever the machine runs without UAC filtering - that
/// `CreateDirectory` fails with "A required privilege is not held by the client",
/// the native type is silently missing, and the helper dies on its first refresh
/// with nothing but a "type not found" behind it. PowerShell 7 compiles in
/// memory and never asks for the directory.
fn shell_exe() -> &'static str {
    static EXE: OnceLock<&'static str> = OnceLock::new();
    *EXE.get_or_init(|| {
        let mut probe = Command::new("pwsh.exe");
        probe
            .args(["-NoProfile", "-Command", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::hide_console(&mut probe);
        let ok = probe
            .spawn()
            .map(|mut c| c.wait().is_ok())
            .unwrap_or(false);
        crate::blog(&format!("tray watch: shell={}", if ok { "pwsh" } else { "powershell" }));
        if ok {
            "pwsh.exe"
        } else {
            "powershell.exe"
        }
    })
}

/// Spawn the helper and pump its stdout until it closes. The returned string
/// describes why it stopped.
fn run(script: &std::path::Path) -> std::io::Result<String> {
    let cmd = cmd_file();
    let mut helper = Command::new(shell_exe());
    helper
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        // The command file travels as an environment variable, not an argument:
        // `pwsh -File x.ps1 --cmd=C:\dir\file` splits that token in two at the
        // drive colon, so the helper would watch a path of `F` and never see a
        // refresh request.
        .env("NEXDESK_TRAY_CMD", &cmd)
        // Never inherit the app's working directory. On Windows a helper still
        // running during uninstall would hold the install folder open and make
        // the uninstaller leave an empty directory behind.
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    // `-WindowStyle Hidden` only applies once the console host exists; on a
    // Windows 11 machine whose default terminal is Windows Terminal, the window
    // is already on screen by then. This helper is restarted whenever it stops,
    // so that flash used to repeat every few minutes.
    crate::hide_console(&mut helper);
    let mut child = helper.spawn()?;
    let out = child.stdout.take();
    let mut reason = "eof".to_string();
    if let Some(out) = out {
        // Read bytes, not `Lines`: the one non-UTF-8 record on the pipe would
        // end the loop and leave the helper running, mute forever, while its
        // stdout buffer slowly fills up.
        let mut reader = std::io::BufReader::new(out);
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut stopped = false;
        while !stopped {
            let n = match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            buf.extend_from_slice(&chunk[..n]);
            while let Some(pos) = buf.iter().position(|&c| c == b'\n') {
                let raw: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&raw[..raw.len() - 1]);
                let line = line.trim();
                if let Some(name) = line.strip_prefix("hit ") {
                    crate::dock_native::tray_attention(&from_wire(name.trim()));
                } else if let Some(json) = line.strip_prefix("panel ") {
                    let (ok, body) = match json.split_once(' ') {
                        // `panel 0 …` = the helper could not read the overflow
                        // at all this pass.
                        Some((flag, rest)) => (flag == "1", rest),
                        None => (true, json),
                    };
                    store_panel(ok, body);
                } else if let Some(note) = line.strip_prefix("note ") {
                    crate::blog(&format!("tray watch: {}", note.trim()));
                } else if let Some(done) = line.strip_prefix("acted ") {
                    crate::blog(&format!("tray watch: activate -> {}", from_wire(done.trim())));
                } else if line == "trip open" {
                    // The shell's flyout is up and it has the foreground. That
                    // span now ends *after* the panel is reported, because the
                    // close is slower than the read - until 'trip end' arrives
                    // the panel must survive it.
                    TRIP.store(true, Ordering::SeqCst);
                    READ_BEGAN_AT_MS.store(now_ms(), Ordering::SeqCst);
                } else if line == "trip end" {
                    TRIP.store(false, Ordering::SeqCst);
                    READ_BEGAN_AT_MS.store(0, Ordering::SeqCst);
                } else if line.starts_with("set ") {
                    // The shell's visible buttons changed: an app started or
                    // quit, which is when the cached hidden list stops being the
                    // list. Reading it costs one trip through the shell's own
                    // flyout, and that window paints over our panel — so never
                    // take the trip while the panel is up, and never on a click.
                    if !reading() && !crate::platform::flyout_showing() {
                        crate::blog("tray watch: tray set changed, re-reading");
                        refresh();
                    }
                } else if let Some(why) = line.strip_prefix("dead ") {
                    reason = why.to_string();
                    stopped = true;
                    break;
                }
            }
        }
    }
    let _ = child.wait();
    Ok(reason)
}

/// Turn the helper's `\uXXXX` escapes back into text. Its stdout has to be ASCII
/// because Windows PowerShell writes the pipe in the OEM codepage; see `To-Wire`.
fn from_wire(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'\\' && i + 6 <= b.len() && b[i + 1] == b'u' {
            if let Ok(hex) = std::str::from_utf8(&b[i + 2..i + 6]) {
                if let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                    i += 6;
                    continue;
                }
            }
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}

fn store_panel(authoritative: bool, json: &str) {
    // With exactly one hidden icon `ConvertTo-Json` unwraps the array into a
    // bare object, and the page only knows how to draw a list.
    let fixed = if json.is_empty() || json.starts_with('[') {
        json.to_string()
    } else {
        format!("[{json}]")
    };
    let items = fixed.matches("\"name\":").count();
    if !authoritative && items == 0 {
        // A read that could not happen is not an empty overflow. Never store an
        // empty list over a good one, and never store it as the first answer
        // either: an empty first answer paints "no hidden icons" until the tray
        // set changes, which is exactly the blank panel users saw after a boot.
        let had = panel().lock().map(|p| p.is_some()).unwrap_or(false);
        crate::blog(if had {
            "tray watch: read failed, keeping the last list"
        } else {
            "tray watch: read failed, no list yet - retrying"
        });
        if READ_RETRIES.load(Ordering::SeqCst) < 6 {
            READ_RETRIES.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(4));
                refresh();
            });
        }
        return;
    }
    READ_RETRIES.store(0, Ordering::SeqCst);
    if let Ok(mut p) = panel().lock() {
        *p = Some(fixed);
    }
    PANEL_AT_MS.store(now_ms(), Ordering::SeqCst);
    // The panel is the answer, but a trip that is still closing the shell's
    // flyout is not over — only `trip end` ends it.
    if !TRIP.load(Ordering::SeqCst) {
        READ_BEGAN_AT_MS.store(0, Ordering::SeqCst);
    }
    crate::blog(&format!(
        "tray watch: panel {} bytes / {} items",
        json.len(),
        items
    ));
}

fn send_cmd(verb: &str) {
    let path = cmd_file();
    // The activate verb carries a tooltip, which is often not ASCII, and Windows
    // PowerShell reads a BOM-less file in the ANSI codepage — the name would come
    // back as mojibake and never match the icon it belongs to.
    let mut bytes = vec![0xEFu8, 0xBB, 0xBF];
    bytes.extend_from_slice(verb.as_bytes());
    let _ = std::fs::write(&path, bytes);
}

/// This NextDesktop's own command file. A helper spawned by an earlier instance is
/// still polling, and one shared path would let it eat the request meant for the
/// live one — which is exactly how the tray panel ended up reading "正在读取…"
/// forever after a crash-and-relaunch.
fn cmd_file() -> std::path::PathBuf {
    crate::paths::work_dir().join(format!("nextdesktop-tray-cmd-{}.txt", std::process::id()))
}

/// Ask the helper for the overflow list. It has to open the shell's own flyout
/// for a moment to read it, so callers should not do this on every click.
pub fn refresh() {
    READ_BEGAN_AT_MS.store(now_ms(), Ordering::SeqCst);
    send_cmd("refresh");
}

/// A read is in flight. Self-expiring: a helper that died mid-read must not hold
/// the flyout open forever.
pub fn reading() -> bool {
    let at = READ_BEGAN_AT_MS.load(Ordering::SeqCst);
    if at == 0 {
        return false;
    }
    let age = now_ms().saturating_sub(at);
    // The shell's flyout is up: the trip is slower than the read alone, because
    // the close waits on the shell's own animation.
    if TRIP.load(Ordering::SeqCst) {
        age < 15000
    } else {
        age < 6000
    }
}

/// Open the shell's own overflow flyout and leave it up — the only way to reach
/// a tray icon's context menu.
pub fn system_overflow() {
    send_cmd("system");
}

/// The cached overflow list as JSON, or `""` until the helper has produced one.
pub fn json() -> String {
    panel()
        .lock()
        .ok()
        .and_then(|p| p.clone())
        .unwrap_or_default()
}

/// Bring an overflow app to the front. The tile's label is the shell's own
/// tooltip, and the helper can hand that tooltip back as a clickable button, so
/// it goes first: a tray icon's left click is app-defined and the executable the
/// shell remembers is often stale or missing. Focus/launch by path is the
/// fallback for a panel row that arrived without a name.
pub fn activate(exe: &str, name: &str) -> bool {
    if !name.is_empty() {
        // The helper gets both: the shell's own button for that tooltip when the
        // overflow happens to be up, and the executable to start when it is not.
        send_cmd(&format!("activate|{exe}|{name}"));
        return true;
    }
    if exe.is_empty() || !std::path::Path::new(exe).exists() {
        return false;
    }
    let want = exe
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(hwnd) = window_of_exe(&want) {
        crate::blog(&format!("tray: focus {exe} hwnd={hwnd}"));
        let _ = crate::dock::focus_window(hwnd);
        return true;
    }
    crate::blog(&format!("tray: launch {exe}"));
    std::thread::spawn({
        let exe = exe.to_string();
        move || {
            let _ = crate::shell_ops::shell_execute("open", &exe, None);
        }
    });
    true
}

/// The most taskbar-like window belonging to `exe_lower`, if one is open.
/// Reuses the dock's own enumeration so the panel and the strip agree about
/// what counts as "the app is already running".
fn window_of_exe(exe_lower: &str) -> Option<isize> {
    crate::dock::running_apps_loose()
        .into_iter()
        .find(|r| {
            r.exe
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or("")
                .eq_ignore_ascii_case(exe_lower)
        })
        .map(|r| r.hwnd)
}

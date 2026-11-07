//! Notification area — the tray is where a hidden-by-design IM client signals
//! a new message, and it is also the only place the "hidden icons" live.
//!
//! Both jobs run into the same wall: Windows 11 draws the notification area as
//! a XAML island. The icons have no child windows and no `ToolbarWindow32` to
//! message, so `System.Windows.Automation` (UIA) is the only reader — and
//! PowerShell is the only UIA client on every box that this project does not
//! have to compile. So one persistent helper does all the UIA work and talks
//! to us over two one-line protocols:
//!
//! * `hit <name>` — a taskbar tray icon's pixels changed, i.e. an app that has
//!   no dock icon of its own wants attention. [`crate::dock_native`] decides
//!   which key carries the dot.
//! * `panel <json>` — the overflow list (name, PNG icon, executable) that
//!   [`crate::platform::open_flyout`] renders as our own tray panel.
//! * `acted <result> <name>` — the answer to a tile click: the helper pressed
//!   that icon's own button in the shell.
//!
//! Commands go the other way through `%TEMP%\nexdesk-tray-cmd.txt`, because a
//! piped stdin would block the helper's scan loop on `ReadLine`.
//!
//! Two things the helper must not do: report the overflow's own icons as
//! notifications, and die silently. See `IN-THE-TRAY` and the respawn loop in
//! [`start`].

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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

# The island paints its buttons whether or not anyone can see them, and
# PrintWindow asks the window for those pixels directly - so a parked island
# still hands over every icon, including the ones from programs that never
# registered a tooltip and have no snapshot in the shell's settings to fall back
# on. One capture per read, cropped per row.
function Island-Shot {
  $h = Overflow-Hwnd
  if ($h -eq [IntPtr]::Zero) { return $false }
  $r = New-Object 'NexTWns.NexTW+RECT'
  if (-not [NexTWns.NexTW]::GetWindowRect($h, [ref]$r)) { return $false }
  $w = [int]($r.Right - $r.Left); $ht = [int]($r.Bottom - $r.Top)
  if ($w -le 0 -or $ht -le 0 -or $w -gt 4000 -or $ht -gt 4000) { return $false }
  $bmp = New-Object System.Drawing.Bitmap($w, $ht, [System.Drawing.Imaging.PixelFormat]::Format32bppPArgb)
  try {
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    # PW_RENDERFULLCONTENT: without it a XAML island, which composes through the
    # DWM rather than painting into the DC, comes back as a black rectangle.
    $ok = [NexTWns.NexTW]::PrintWindow($h, $hdc, 2)
    $g.ReleaseHdc($hdc)
    $g.Dispose()
    if (-not $ok) { $bmp.Dispose(); return $false }
    if ($script:islBmp -ne $null) { $script:islBmp.Dispose() }
    $script:islBmp = $bmp
    $script:islL = [int]$r.Left
    $script:islT = [int]$r.Top
    return $true
  } catch { $bmp.Dispose(); return $false }
}

function Crop-Island($x, $y, $w, $h) {
  if ($script:islBmp -eq $null) { return $null }
  $rw = [int]$w; $rh = [int]$h
  $ox = [int]($x - $script:islL); $oy = [int]($y - $script:islT)
  if ($rw -le 0 -or $rh -le 0) { return $null }
  if ($ox -lt 0 -or $oy -lt 0) { return $null }
  if (($ox + $rw) -gt $script:islBmp.Width -or ($oy + $rh) -gt $script:islBmp.Height) { return $null }
  $out = New-Object System.Drawing.Bitmap($rw, $rh, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
  try {
    $g = [System.Drawing.Graphics]::FromImage($out)
    $g.DrawImage($script:islBmp, (New-Object System.Drawing.Rectangle(0, 0, $rw, $rh)), $ox, $oy, $rw, $rh, [System.Drawing.GraphicsUnit]::Pixel)
    $g.Dispose()
    return Bitmap-Out $out
  } catch { return $null } finally { $out.Dispose() }
}

# Reading the hidden list costs one trip through the shell's own flyout: the
# island has no icons in its UIA tree until the shell has opened it. The trip is
# what the user sees as "our tray button opens the taskbar tray" - the shell's
# panel is topmost, so it paints over ours.
#
# So the flyout is *opened* and then parked 32000px off every monitor for the
# length of the trip. The shell still believes it is showing its panel, and its
# buttons stay invokable through UIA at a parked position - only the pixels move
# somewhere nobody can see them. The position the shell chose is remembered and
# put back once the flyout is closed again, so a real chevron click by the user
# still lands exactly where the shell wants it.
$script:parkH = [IntPtr]::Zero
$script:parkR = $null
$script:ghostH = [IntPtr]::Zero
$script:ghostEx = 0
$script:island = [IntPtr]::Zero
$script:ovRoot = $null
$script:ovH = [IntPtr]::Zero
$script:trayRoot = $null
$script:trayH = [IntPtr]::Zero

function Park-Overflow {
  $h = Overflow-Hwnd
  if ($h -eq [IntPtr]::Zero) { return $false }
  $script:parkH = $h
  if ($script:parkR -eq $null) {
    $r = New-Object 'NexTWns.NexTW+RECT'
    if ([NexTWns.NexTW]::GetWindowRect($h, [ref]$r)) {
      if ($r.Left -ne -32000) { $script:parkR = $r }
    }
  }
  [void](Ghost-Overflow $h)
  [void][NexTWns.NexTW]::Move($h, -32000, -32000)
  return $true
}

# Moving the window out of the way is not enough on its own: the shell gives the
# flyout its normal position back as part of showing it, and that lands roughly
# 20 ms before our next move - one frame of the system panel on the user's
# screen, which is the whole complaint about the tray key. Making the window
# transparent covers that gap, because a reposition cannot make it paint.
#
# The style is remembered per handle and put back exactly, so a shell that was
# already layered, or one that is restarted mid-trip, is not left with our bits.
function Ghost-Overflow($h) {
  if ($script:ghostH -ne $h) {
    $script:ghostH = $h
    $script:ghostEx = [NexTWns.NexTW]::ExStyle($h)
  }
  return [NexTWns.NexTW]::Ghost($h, $script:ghostEx)
}

function Unghost-Overflow {
  if ($script:ghostH -eq [IntPtr]::Zero) { return }
  if ([NexTWns.NexTW]::IsWindow($script:ghostH)) {
    [NexTWns.NexTW]::Unghost($script:ghostH, $script:ghostEx)
  }
  $script:ghostH = [IntPtr]::Zero
}

# Put the flyout back exactly as the shell left it, whether or not it still
# thinks it is open. The panel's "show them in the taskbar" link is the one place
# the shell's own flyout is the answer the user asked for, so the hiding this
# file otherwise does has to be off completely first - position and transparency.
function Reveal-Overflow {
  if ($script:parkH -ne [IntPtr]::Zero -and $script:parkR -ne $null) {
    [void][NexTWns.NexTW]::Move($script:parkH, $script:parkR.Left, $script:parkR.Top)
  }
  $script:parkH = [IntPtr]::Zero
  $script:parkR = $null
  $script:parkDue = $false
  Unghost-Overflow
}

$script:parkDue = $false

function Unpark-Overflow {
  if ($script:parkH -eq [IntPtr]::Zero) { $script:parkDue = $false; Unghost-Overflow; return }
  # Only once the shell itself has closed it: restoring the position of a flyout
  # the shell still considers open would put the panel back on screen. The rest
  # of the loop keeps asking (see the tick below) - leaving the island parked
  # forever means the next time the *user* opens it there is nothing to see.
  if (Overflow-Visible) {
    [void](Ghost-Overflow $script:parkH)
    [void][NexTWns.NexTW]::Move($script:parkH, -32000, -32000)
    $script:parkDue = $true
    return
  }
  if ($script:parkR -ne $null) {
    [void][NexTWns.NexTW]::Move($script:parkH, $script:parkR.Left, $script:parkR.Top)
  }
  Unghost-Overflow
  $script:parkH = [IntPtr]::Zero
  $script:parkR = $null
  $script:parkDue = $false
}

# The chevron that opens the overflow. While the overflow is up the shell moves
# every button into the island, so the in-tray search comes back empty and the
# caller falls back to the leftmost one anywhere - that is the island's copy of
# the same button, and invoking it is what closes the panel again.
function Search-Chevron($src, $t, $inTrayOnly) {
  if ($src -eq $null) { return $null }
  $all = $null
  try {
    $all = $src.FindAll($SCOPE, (New-Object System.Windows.Automation.PropertyCondition($AE::ClassNameProperty, 'SystemTray.AccentButton')))
  } catch { return $null }
  $best = $null; $left = [double]::MaxValue
  for ($i = 0; $i -lt $all.Count; $i++) {
    if ($all[$i].Current.AutomationId -ne 'SystemTrayIcon') { continue }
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

# ToolTip -> the program behind it and the picture the shell saved for it, from
# the shell's own per-icon settings. Stale entries linger here for every app
# that ever ran, so this is only ever a lookup table for names the live tree
# just handed us - never a list in its own right.
#
# `IconSnapshot` is the icon as the app registered it (a PNG, 16-256px) and it
# is what the taskbar paints, so it is a better tile picture than a photograph
# of the flyout ever was - and unlike the photograph it needs the flyout open
# for no part of the read.
function Exe-Map {
  $m = @{}
  # One tooltip can belong to several entries - every build of an app that ever
  # ran from a different path registers its own, and the shell keeps them all.
  # The tile's picture comes from whichever path we name here, so a first-wins
  # walk over the keys let NexDesk's own row render an old dev build's icon
  # while the taskbar showed the current one. A live process settles it.
  $live = @{}
  try {
    foreach ($p in Get-Process -ErrorAction SilentlyContinue) {
      try { if ($p.Path) { $live[$p.Path.ToLower()] = $true } } catch {}
    }
  } catch {}
  try {
    foreach ($k in Get-ChildItem 'HKCU:\Control Panel\NotifyIconSettings' -ErrorAction Stop) {
      $v = Get-ItemProperty "HKCU:\Control Panel\NotifyIconSettings\$($k.PSChildName)" -ErrorAction SilentlyContinue
      if (-not $v.ExecutablePath) { continue }
      # An app re-states its tooltip on every status change ("Steam -
      # synchronizing"), but the shell remembers the one it first saw, and half
      # the entries on a real machine never recorded one at all. So the keys are
      # the tooltip's first line, the whole tooltip, and the program's own file
      # name - the last is the only one an app that never set a tooltip has.
      $path = $v.ExecutablePath
      $lines = @()
      if ($v.InitialTooltip) {
        $lines = @("$($v.InitialTooltip)".Trim() -split '[\r\n]+' | Where-Object { "$_".Trim() -ne '' } | ForEach-Object { $_.Trim() })
      }
      $png = ''
      if ($v.IconSnapshot -ne $null) {
        $snap = [byte[]]$v.IconSnapshot
        # Only real PNGs: everything the shell has ever stored here is one, but a
        # future build could change the format and a blob that is not an image
        # would give the page a broken tile.
        if ($snap.Length -gt 8 -and $snap[0] -eq 0x89 -and $snap[1] -eq 0x50 -and $snap[2] -eq 0x4E -and $snap[3] -eq 0x47) {
          $png = [Convert]::ToBase64String($snap)
        }
      }
      $on = $live.ContainsKey($path.ToLower())
      $keys = @()
      if ($lines.Count -gt 0) {
        $keys = @(,$lines[0].ToLower())
        if ($lines.Count -gt 1) { $keys += (@($lines -join [char]10).ToLower()) }
      }
      # The file name the shell recorded for the icon's owner. The known-folder
      # GUID prefixes (Program Files, Windows) are part of the path, not the
      # name, so take what is left of the last backslash.
      $leaf = "$path".ToLower()
      $leaf = $leaf.Substring($leaf.LastIndexOf('\') + 1)
      if ($leaf.EndsWith('.exe')) { $leaf = $leaf.Substring(0, $leaf.Length - 4) }
      if ($leaf -ne '') { $keys += $leaf }
      if ($keys.Count -eq 0) { continue }
      foreach ($key in $keys) {
        if (-not $m.ContainsKey($key)) { $m[$key] = @{ exe = $path; png = $png; on = $on }; continue }
        $old = $m[$key]
        $better = ($on -and -not $old.on) -or ($old.png -eq '' -and $png -ne '')
        if ($better) { $m[$key] = @{ exe = $path; png = $png; on = $on } }
      }
    }
  } catch {}
  return $m
}

# What a program puts between its name and its latest thought in a tooltip. The
# full-width colon and the two dashes are written as codes because this script
# has to stay pure ASCII for the pipe it writes into.
$seps = @(':', [char]0xFF1A, '|', '-', [char]0x2013, [char]0x2014)

function Read-Island($exe) {
  $items = @()
  if (-not (Overflow-Visible)) { return ,$items }
  $src = Overflow-Root $false
  if ($src -eq $null) { return ,$items }
  $shot = Island-Shot
  $all = Search-Icons $src
  # Nothing in the tree of a flyout that is demonstrably on screen is the stale
  # root, not an empty tray - retry against a handle looked up again.
  if ($null -eq $all -or $all.Count -eq 0) { $all = Search-Icons (Overflow-Root $true) }
  if ($null -eq $all) { return ,$items }
  for ($i = 0; $i -lt $all.Count; $i++) {
    $e = $all[$i]
    $r = $e.Current.BoundingRectangle
    if ($r.Width -le 0 -or $r.Height -le 0) { continue }
    $raw = $e.Current.Name
    if ([string]::IsNullOrWhiteSpace($raw)) { continue }
    $raw = $raw.Trim()
    # A tooltip carries its whole status text on separate lines; the panel has
    # one label per icon, so show the first line and match the executable
    # against both the full tooltip and that label.
    $name = ($raw.Split([char]10)[0]).Trim()
    $pic = $e.FindFirst($SCOPE, (New-Object System.Windows.Automation.PropertyCondition($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Image)))
    $b = $null
    # The island's own pixels come first and are the only source that survives
    # the park - while the flyout is parked for the length of the trip its
    # buttons sit 32000px off every monitor, so a photograph of those
    # coordinates would return whatever is really on screen, which is how our
    # own panel once became a tray icon's picture. A screen grab is only ever a
    # stand-in for the rare pass where the capture itself fails.
    if ($shot) {
      if ($pic -ne $null) { $ir = $pic.Current.BoundingRectangle; $b = Crop-Island $ir.Left $ir.Top $ir.Width $ir.Height }
      if ($null -eq $b) { $b = Crop-Island ($r.Left + 3) ($r.Top + 3) ($r.Width - 6) ($r.Height - 6) }
    }
    if ($null -eq $b -and $r.Left -gt -30000) {
      if ($pic -ne $null) { $b = Grab $pic.Current.BoundingRectangle.Left $pic.Current.BoundingRectangle.Top $pic.Current.BoundingRectangle.Width $pic.Current.BoundingRectangle.Height }
      if ($null -eq $b) { $b = Grab ($r.Left + 3) ($r.Top + 3) ($r.Width - 6) ($r.Height - 6) }
      if ($null -eq $b) { continue }
    }
    $path = ''
    $snap = ''
    $png = ''
    if ($null -ne $b) { $png = $b.png }
    # The island's elements all report Explorer as their process, so the shell's
    # own per-icon settings are the only way to name the program behind one.
    $k = (@($raw -split '[\r\n]+' | Where-Object { "$_".Trim() -ne '' } | ForEach-Object { $_.Trim() }) -join [char]10).ToLower()
    $k2 = $name.ToLower()
    # An app re-states its tooltip as it works ("Steam - synchronizing",
    # "WeGame: something"), so the label the island shows is often the shell's
    # first sentence plus the app's latest afterthought. The part before the
    # first separator is what the program is called.
    $cut = $name
    foreach ($sp in $seps) {
      $spAt = $cut.IndexOf($sp)
      if ($spAt -gt 0) { $cut = $cut.Substring(0, $spAt) }
    }
    $cut = $cut.Trim().ToLower()
    $hit = $null
    if ($exe.ContainsKey($k2)) { $hit = $exe[$k2] } elseif ($exe.ContainsKey($k)) { $hit = $exe[$k] } elseif ($cut -ne '' -and $exe.ContainsKey($cut)) { $hit = $exe[$cut] }
    if ($hit -ne $null) { $path = $hit.exe; $snap = $hit.png }
    if ($png -eq '') { $png = $snap }
    $items += [ordered]@{ name = $name; png = $png; exe = $path }
  }
  return ,$items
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

function Refresh-Panel {
  $why = @()
  $tripped = $false
  $exe = Exe-Map
  # The island has nothing to read unless the shell's own flyout is up, so every
  # read of the hidden list costs one trip through it - the trip steals the
  # foreground and paints the shell's panel over ours. Everything below is about
  # taking that trip without the user seeing it.
  $items = Read-Island $exe
  $why += ('up=' + $items.Count)
  $ok = $true
  if ($items.Count -eq 0) {
    $t = Tray-Rect
    $btn = Find-Chevron $t $true
    if ($btn -eq $null) { $btn = Find-Chevron $t $false }
    if ($btn -eq $null) {
      # Nothing to open the flyout with: the list we would report is not the
      # list, it is the absence of a reader. Say so and let the caller keep the
      # last real answer instead of painting an empty panel.
      $why += 'no-chevron'
      $ok = $false
    } else {
      $tripped = $true
      # Get the island out of the way before the shell even starts to show it.
      [void](Park-Overflow)
      # The whole trip is the window in which the shell's flyout has the
      # foreground, and it now ends *after* the panel is reported (the close is
      # slower than the read). Rust keeps the panel alive for exactly this span.
      Say 'trip open'
      Invoke-Chevron $btn
      # The shell positions and shows the island itself as it opens, which undoes
      # that move - so chase it for the first moments at a frame rate, then settle
      # into the slower read loop. Measured: without the chase one frame of the
      # shell's panel lands on screen; with it none does.
      for ($quick = 0; $quick -lt 30; $quick++) {
        if (Overflow-Visible) { [void](Park-Overflow) }
        Start-Sleep -Milliseconds 5
      }
      for ($try = 0; $try -lt 25 -and $items.Count -eq 0; $try++) {
        Start-Sleep -Milliseconds 60
        [void](Park-Overflow)
        $items = Read-Island $exe
      }
      $why += ('opened=' + $items.Count)
      # A trip that opened the flyout and still found nothing is not an empty
      # overflow - it is a read that could not happen. Reported as the real
      # answer it would replace the last good list with "[]", and the next tray
      # click would show a blank panel until the tray set changed again.
      if ($items.Count -eq 0) { $ok = $false }
    }
  }
  Say ('note ' + ($why -join ' '))
  Say ('panel ' + [int]$ok + ' ' + (ConvertTo-Json -Compress -InputObject @($items)))
  # Tidying the trip away is up to a few seconds of waiting on the shell's close
  # animation; the panel above is already the answer and does not wait for it.
  if ($tripped) {
    $tidy = @()
    # Whatever happens to the close, the trip has to end in Rust's eyes: a read
    # it believes is still in flight keeps the panel from ever auto-hiding.
    try {
      if (-not (Close-Overflow $t)) { $tidy += 'stuck-open' }
    } finally {
      Unpark-Overflow
      Say 'trip end'
    }
    if ($tidy.Count) { Say ('note ' + ($tidy -join ' ')) }
  }
}

# The shell's flyout is topmost and sits over everything, our panel included,
# so the read has to leave it exactly as it found it. Pressing the chevron's own
# button is the clean close; Escape covers the pass where the button moved out
# from under the search while the flyout was up.
# The shell does not drop the flyout the instant its button is pressed - it
# animates the window away, and a fixed nap shorter than that animation reads as
# "still open", so the next press re-opened what was already on its way out and
# the trip ended stuck. Wait for the window itself instead of for a timer.
function Wait-Closed($ms) {
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $ms) {
    if (-not (Overflow-Visible)) { return $true }
    Start-Sleep -Milliseconds 30
  }
  return (-not (Overflow-Visible))
}

function Close-Overflow($t) {
  for ($i = 0; $i -lt 3; $i++) {
    if (Wait-Closed 1200) { return $true }
    # The close is part of the same trip: keep the island off screen while the
    # shell animates it away, or the panel flashes on the way out.
    [void](Park-Overflow)
    Invoke-Chevron (Find-Chevron $t $false)
    [void](Wait-Closed 1200)
  }
  if (Overflow-Visible) {
    [void](Park-Overflow)
    try { [NexTWns.NexTW]::Escape() } catch {}
    [void](Wait-Closed 1200)
  }
  return (-not (Overflow-Visible))
}

$script:shell = [NexTWns.NexTW]::FindWindowW('Shell_TrayWnd', $null)
if ($script:shell -eq [IntPtr]::Zero) { Say 'dead no-shell'; exit }
[void](Tray-Root $false)
# A helper killed mid-trip leaves the island transparent and the next instance
# has no way of knowing it did, so the first thing any helper does is give the
# flyout its normal appearance back. Nothing here depends on the shell being
# asked politely: the style is read and written back as it already is.
$h0 = Overflow-Hwnd
if ($h0 -ne [IntPtr]::Zero) {
  $script:ghostH = $h0
  $script:ghostEx = [NexTWns.NexTW]::ExStyle($h0)
  Unghost-Overflow
}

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
# The command file is named after the NexDesk that started this helper, so a
# helper left behind by an older instance cannot steal the refresh this one asks
# for - it only ever reads its own, dead, file.
$cmdFile = Join-Path $env:TEMP 'nexdesk-tray-cmd.txt'
# Rust names the file after its own pid and hands it over in the environment;
# an argument would be chopped at the drive colon by pwsh's -File parser.
if ($env:NEXDESK_TRAY_CMD) { $cmdFile = $env:NEXDESK_TRAY_CMD }

# A helper whose NexDesk was killed keeps running and keeps polling; several of
# them on a machine is waste, so reap the ones whose own parent is gone. Helpers
# with a live parent, including this one's siblings, are left alone, and so is
# every process this script did not start.
try {
  foreach ($w in (Get-CimInstance Win32_Process -Filter "Name='powershell.exe' OR Name='pwsh.exe'" -ErrorAction SilentlyContinue)) {
    if ($w.ProcessId -eq $PID) { continue }
    if ($null -eq $w.CommandLine -or -not $w.CommandLine.Contains('nexdesk-tray-watch')) { continue }
    $parent = Get-Process -Id $w.ParentProcessId -ErrorAction SilentlyContinue
    if ($null -eq $parent) { Stop-Process -Id $w.ProcessId -Force -ErrorAction SilentlyContinue }
  }
} catch {}

while ($true) {
  try {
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
        # live, and our panel cannot draw them. Undo every trace of the hiding
        # first, or the user asks to see them and gets an empty patch of desktop.
        Reveal-Overflow
        $t = Tray-Rect
        $btn = Find-Chevron $t $true
        if ($btn -eq $null) { $btn = Find-Chevron $t $false }
        Invoke-Chevron $btn
      } elseif ($verb -eq 'ping') {
        Say 'hit nexdesk-ping'
      } elseif ($verb.StartsWith('activate|')) {
        $want = $verb.Substring(9)
        $r = Invoke-ByName $want
        if ($r -ne 'ok') {
          # A hidden flyout leaves the island with no clickable buttons, so borrow
          # the shell's own open/close for one invoke - the same trip the panel
          # read makes, hidden exactly the same way.
          $t = Tray-Rect
          $btn = Find-Chevron $t $true
          if ($btn -eq $null) { $btn = Find-Chevron $t $false }
          if ($btn -ne $null) {
            Say 'trip open'
            [void](Park-Overflow)
            Invoke-Chevron $btn
            try {
              for ($quick = 0; $quick -lt 30; $quick++) {
                if (Overflow-Visible) { [void](Park-Overflow) }
                Start-Sleep -Milliseconds 5
              }
              for ($try = 0; $try -lt 10 -and ($r -ne 'ok'); $try++) {
                Start-Sleep -Milliseconds 60
                [void](Park-Overflow)
                $r = Invoke-ByName $want
              }
              [void](Close-Overflow $t)
            } finally {
              Unpark-Overflow
              Say 'trip end'
            }
          }
        }
        Say ('acted ' + $r + ' ' + $want)
      }
    }
    # A flyout that outlived the close wait is still parked 32000px out; the
    # user's own chevron click would then open an empty patch of desktop. Ask
    # again every tick, and only the shell's answer can say when it is safe.
    if ($script:parkDue) { Unpark-Overflow }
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
        let path = crate::paths::work_dir().join("nexdesk-tray-watch.ps1");
        if std::fs::write(&path, SCRIPT).is_err() {
            crate::blog("tray watch: script write failed");
            return;
        }
        loop {
            match run(&path) {
                Ok(why) => crate::blog(&format!("tray watch: helper exited ({why})")),
                Err(e) => crate::blog(&format!("tray watch: helper failed: {e}")),
            }
            std::thread::sleep(Duration::from_secs(5));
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
        let ok = Command::new("pwsh.exe")
            .args(["-NoProfile", "-Command", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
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
    let mut child = Command::new(shell_exe())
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
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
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
        // A read that could not happen is not an empty overflow. Keep whatever
        // the last real read found, and do not stamp the cache as fresh - the
        // next click asks again instead of showing a stale list for two minutes.
        let had = panel().lock().map(|p| p.is_some()).unwrap_or(false);
        if had {
            crate::blog("tray watch: read failed, keeping the last list");
            return;
        }
    }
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

/// This NexDesk's own command file. A helper spawned by an earlier instance is
/// still polling, and one shared path would let it eat the request meant for the
/// live one — which is exactly how the tray panel ended up reading "正在读取…"
/// forever after a crash-and-relaunch.
fn cmd_file() -> std::path::PathBuf {
    crate::paths::work_dir().join(format!("nexdesk-tray-cmd-{}.txt", std::process::id()))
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
        send_cmd(&format!("activate|{name}"));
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
    crate::dock::running_apps()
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

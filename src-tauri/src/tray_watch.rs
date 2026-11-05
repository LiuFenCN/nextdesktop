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
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
public static void Escape() {
  keybd_event(0x1B, 0, 0, IntPtr.Zero);
  keybd_event(0x1B, 0, 2, IntPtr.Zero); // KEYEVENTF_KEYUP
}
[DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
public delegate bool EnumProc(IntPtr h, IntPtr l);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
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

function Grab($x, $y, $w, $h) {
  $rx = [int]$x; $ry = [int]$y; $rw = [int]$w; $rh = [int]$h
  if ($rw -le 0 -or $rh -le 0) { return $null }
  $bmp = New-Object System.Drawing.Bitmap($rw, $rh)
  try {
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($rx, $ry, 0, 0, (New-Object System.Drawing.Size($rw, $rh)))
    $g.Dispose()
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
  return $root.FindAll($SCOPE, (New-Object System.Windows.Automation.PropertyCondition($AE::AutomationIdProperty, 'NotifyItemIcon')))
}

# The hidden-icons list is NOT under Shell_TrayWnd: while the shell flyout is up
# its icons live in a top-level island window of their own. Searching the tray
# subtree only ever returns the visible buttons, which the in-tray filter then
# throws away - that is why the panel came back with zero items every time.
function Overflow-Hwnd {
  # FindWindowW never finds it - the island is not in the chain that call walks,
  # so only a full EnumWindows pass sees it.
  $h = [NexTWns.NexTW]::ByClass('TopLevelWindowForOverflowXamlIsland')
  if ($h -eq [IntPtr]::Zero) { $h = [NexTWns.NexTW]::ByClass('NotifyIconOverflowWindow') }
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

function Overflow-Root {
  $h = Overflow-Hwnd
  if ($h -eq [IntPtr]::Zero) { return $null }
  try { return $AE::FromHandle($h) } catch { return $null }
}

# The chevron that opens the overflow. While the overflow is up the shell moves
# every button into the island, so the in-tray search comes back empty and the
# caller falls back to the leftmost one anywhere - that is the island's copy of
# the same button, and invoking it is what closes the panel again.
function Find-Chevron($t, $inTrayOnly) {
  $all = $root.FindAll($SCOPE, (New-Object System.Windows.Automation.PropertyCondition($AE::ClassNameProperty, 'SystemTray.AccentButton')))
  $best = $null; $left = [double]::MaxValue
  for ($i = 0; $i -lt $all.Count; $i++) {
    if ($all[$i].Current.AutomationId -ne 'SystemTrayIcon') { continue }
    $r = $all[$i].Current.BoundingRectangle
    if ($inTrayOnly -and -not (In-Tray $r $t)) { continue }
    if ($r.Left -lt $left) { $left = $r.Left; $best = $all[$i] }
  }
  return $best
}

function Invoke-Chevron($btn) {
  if ($btn -eq $null) { return }
  try { $btn.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() } catch {}
}

# ToolTip -> executable, from the shell's own per-icon settings. Stale entries
# linger here for every app that ever ran, so this is only ever a lookup table
# for names the live tree just handed us - never a list in its own right.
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
      if (-not ($v.InitialTooltip -and $v.ExecutablePath)) { continue }
      $key = $v.InitialTooltip.Trim().ToLower()
      $path = $v.ExecutablePath
      if (-not $m.ContainsKey($key)) { $m[$key] = $path; continue }
      if ($live.ContainsKey($path.ToLower()) -and -not $live.ContainsKey($m[$key].ToLower())) {
        $m[$key] = $path
      }
    }
  } catch {}
  return $m
}

function Read-Island($exe) {
  $items = @()
  if (-not (Overflow-Visible)) { return ,$items }
  $src = Overflow-Root
  if ($src -eq $null) { return ,$items }
  $all = $src.FindAll($SCOPE, (New-Object System.Windows.Automation.PropertyCondition($AE::AutomationIdProperty, 'NotifyItemIcon')))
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
    if ($pic -ne $null) { $b = Grab $pic.Current.BoundingRectangle.Left $pic.Current.BoundingRectangle.Top $pic.Current.BoundingRectangle.Width $pic.Current.BoundingRectangle.Height }
    if ($null -eq $b) { $b = Grab ($r.Left + 3) ($r.Top + 3) ($r.Width - 6) ($r.Height - 6) }
    if ($null -eq $b) { continue }
    $path = ''
    # The island's elements all report Explorer as their process, so the shell's
    # own per-icon settings are the only way to name the program behind one.
    $k = $raw.ToLower()
    $k2 = $name.ToLower()
    if ($exe.ContainsKey($k)) { $path = $exe[$k] } elseif ($exe.ContainsKey($k2)) { $path = $exe[$k2] }
    $items += [ordered]@{ name = $name; png = $b.png; exe = $path }
  }
  return ,$items
}

# Left click the shell's own button for one icon. This is what a real click on
# the overflow does, so every app behaves the way it does in the taskbar - the
# executable path the shell remembers is often stale or missing entirely.
function Invoke-ByName($want) {
  $src = Overflow-Root
  if ($src -eq $null) { return 'no-island' }
  $all = $src.FindAll($SCOPE, (New-Object System.Windows.Automation.PropertyCondition($AE::AutomationIdProperty, 'NotifyItemIcon')))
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

function Refresh-Panel {
  $why = @()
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
      Invoke-Chevron $btn
      for ($try = 0; $try -lt 25 -and $items.Count -eq 0; $try++) {
        Start-Sleep -Milliseconds 60
        $items = Read-Island $exe
      }
      $why += ('opened=' + $items.Count)
      if (-not (Close-Overflow $t)) { $why += 'stuck-open' }
    }
  }
  Say ('note ' + ($why -join ' '))
  Say ('panel ' + [int]$ok + ' ' + (ConvertTo-Json -Compress -InputObject @($items)))
}

# The shell's flyout is topmost and sits over everything, our panel included,
# so the read has to leave it exactly as it found it. Pressing the chevron's own
# button is the clean close; Escape covers the pass where the button moved out
# from under the search while the flyout was up.
function Close-Overflow($t) {
  for ($i = 0; $i -lt 3; $i++) {
    if (-not (Overflow-Visible)) { return $true }
    Invoke-Chevron (Find-Chevron $t $false)
    Start-Sleep -Milliseconds 140
  }
  if (Overflow-Visible) {
    try { [NexTWns.NexTW]::Escape() } catch {}
    Start-Sleep -Milliseconds 160
  }
  return (-not (Overflow-Visible))
}

$script:shell = [NexTWns.NexTW]::FindWindowW('Shell_TrayWnd', $null)
if ($script:shell -eq [IntPtr]::Zero) { Say 'dead no-shell'; exit }
$root = $AE::FromHandle($script:shell)

$prev = @{}
$prevPx = @{}
$prevKeys = ''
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
foreach ($a in $args) {
  if ("$a".StartsWith('--cmd=')) { $cmdFile = ([string]$a).Substring(6) }
}

# A helper whose NexDesk was killed keeps running and keeps polling; several of
# them on a machine is waste, so reap the ones whose own parent is gone. Helpers
# with a live parent, including this one's siblings, are left alone, and so is
# every process this script did not start.
try {
  foreach ($w in (Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue)) {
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
        # live, and our panel cannot draw them.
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
          # read makes.
          $t = Tray-Rect
          $btn = Find-Chevron $t $true
          if ($btn -eq $null) { $btn = Find-Chevron $t $false }
          if ($btn -ne $null) {
            Invoke-Chevron $btn
            for ($try = 0; $try -lt 10 -and ($r -ne 'ok'); $try++) {
              Start-Sleep -Milliseconds 60
              $r = Invoke-ByName $want
            }
            [void](Close-Overflow $t)
          }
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
      $primed = $true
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
    std::thread::spawn(|| {
        let path = std::env::temp_dir().join("nexdesk-tray-watch.ps1");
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

/// Spawn the helper and pump its stdout until it closes. The returned string
/// describes why it stopped.
fn run(script: &std::path::Path) -> std::io::Result<String> {
    let cmd = cmd_file();
    let mut child = Command::new("powershell.exe")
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
        .arg(format!("--cmd={}", cmd.display()))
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
    READ_BEGAN_AT_MS.store(0, Ordering::SeqCst);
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
    std::env::temp_dir().join(format!("nexdesk-tray-cmd-{}.txt", std::process::id()))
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
    at != 0 && now_ms().saturating_sub(at) < 6000
}

/// Open the shell's own overflow flyout and leave it up — the only way to reach
/// a tray icon's context menu.
pub fn system_overflow() {
    send_cmd("system");
}

/// Refresh unless the cached list is younger than `max_age`.
pub fn refresh_if_stale(max_age: Duration) {
    let at = PANEL_AT_MS.load(Ordering::SeqCst);
    if at != 0 && now_ms().saturating_sub(at) < max_age.as_millis() as u64 {
        return;
    }
    refresh();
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

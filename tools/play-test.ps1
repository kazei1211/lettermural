# Tests the running wallpaper: pauses, tray menu, lost windows, a second start,
# leaks. Sends the messages Windows would send, only to the Lettermural started
# here. Takes about a minute; the menu flashes near the top left corner.
param([string]$Picture = '')
Add-Type -ReferencedAssemblies System.Drawing @'
using System; using System.Text; using System.Drawing; using System.Diagnostics; using System.Runtime.InteropServices; using System.Collections.Generic;
public static class Lp {
  delegate bool Each(IntPtr w, IntPtr l);
  [DllImport("user32")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32")] static extern bool EnumChildWindows(IntPtr p, Each e, IntPtr l);
  [DllImport("user32")] static extern int GetClassName(IntPtr w, StringBuilder s, int n);
  [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint p);
  [DllImport("user32")] static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32")] public static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
  [DllImport("user32")] public static extern IntPtr SendMessageTimeout(IntPtr w, uint m, IntPtr a, IntPtr b, uint f, uint ms, out IntPtr r);
  [DllImport("user32", CharSet=CharSet.Unicode)] public static extern uint RegisterWindowMessage(string s);
  [DllImport("user32")] public static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int cx, int cy, uint f);
  [DllImport("user32")] public static extern IntPtr GetWindow(IntPtr w, uint c);
  [DllImport("user32")] public static extern IntPtr GetShellWindow();
  [DllImport("user32")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint f);
  [DllImport("user32")] public static extern int GetGuiResources(IntPtr p, int k);
  [DllImport("user32")] static extern bool SetProcessDPIAware();
  [DllImport("user32")] static extern int GetSystemMetrics(int i);
  [DllImport("user32")] static extern bool RedrawWindow(IntPtr w, IntPtr r, IntPtr g, uint f);
  public static string Class(IntPtr w) { var s = new StringBuilder(64); GetClassName(w, s, 64); return s.ToString(); }
  public static IntPtr[] Find(uint pid, string name) {
    var found = new List<IntPtr>();
    Each add = (w, l) => { uint p; GetWindowThreadProcessId(w, out p); if (p == pid && Class(w) == name && (name != "#32768" || IsWindowVisible(w))) found.Add(w); return true; };
    EnumWindows(add, IntPtr.Zero); EnumChildWindows(GetShellWindow(), add, IntPtr.Zero);
    return found.ToArray();
  }
  [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w, StringBuilder s, int n);
  public static IntPtr Titled(int pid) {
    IntPtr found = IntPtr.Zero; var s = new StringBuilder(64);
    EnumWindows((w, l) => { uint p; GetWindowThreadProcessId(w, out p); if (p == pid && IsWindowVisible(w)) { GetWindowText(w, s, 64); if (s.ToString() == "Lettermural") found = w; } return true; }, IntPtr.Zero);
    return found;
  }
  public static double Menu(uint pid, IntPtr owner, uint key) {
    var t = Stopwatch.StartNew();
    PostMessage(owner, 0x8000, (IntPtr)((300 << 16) | 100), (IntPtr)((1 << 16) | 0x7B));
    while (Find(pid, "#32768").Length == 0) { if (t.ElapsedMilliseconds > 2000) return -1; System.Threading.Thread.Sleep(1); }
    double opened = t.Elapsed.TotalMilliseconds;
    PostMessage(owner, 0x100, (IntPtr)key, IntPtr.Zero);
    while (Find(pid, "#32768").Length != 0) { if (t.ElapsedMilliseconds > 4000) return -2; System.Threading.Thread.Sleep(1); }
    return opened;
  }
  public static void Shoot(string to) {
    SetProcessDPIAware();
    int w = GetSystemMetrics(78), h = GetSystemMetrics(79);
    using (var b = new Bitmap(w, h)) { using (var g = Graphics.FromImage(b)) { var dc = g.GetHdc(); PrintWindow(GetShellWindow(), dc, 2); g.ReleaseHdc(dc); } b.Save(to); }
  }
}
'@
$ErrorActionPreference = "Stop"
$exe = if ($env:LETTERMURAL_EXE) { $env:LETTERMURAL_EXE } else { Join-Path (Split-Path $PSScriptRoot) 'target\release\lettermural.exe' }
$dir = Join-Path $env:TEMP 'lettermural-test'
$null = New-Item -ItemType Directory -Force $dir
$script:failed = 0
# Never the user's own settings.
$env:LETTERMURAL_HOME = "$dir\home-tray"
function Check($name, $ok, $detail = '') {
    if (-not $ok) { $script:failed++ }
    '{0} {1} {2}' -f $(if ($ok) { 'pass' } else { 'FAIL' }), $name, $detail
}
function Start-Wall($log, $more = '--ignore-cover') {
    $p = Start-Process $exe -ArgumentList "play $script:files --seconds 120 $more" -PassThru -WindowStyle Hidden -RedirectStandardOutput "$dir\$log.txt" -RedirectStandardError "$dir\$log.err"
    $null = $p.Handle
    $p
}
# The settings window started from the tray, then closed again.
function Test-Settings($name, $open) {
    $before = @(Get-Process lettermural).Id
    & $open
    $t = [Diagnostics.Stopwatch]::StartNew(); $w = [IntPtr]0
    while ($w -eq 0 -and $t.ElapsedMilliseconds -lt 4000) { Start-Sleep -Milliseconds 20; $new = Get-Process lettermural | Where-Object Id -notin $before; if ($new) { $w = [Lp]::Titled($new.Id) } }
    $ms = $t.ElapsedMilliseconds
    if ($w -ne 0) { $null = [Lp]::PostMessage($w, 0x10, [IntPtr]0, [IntPtr]0); $null = $new.WaitForExit(4000) }
    Check $name ($w -ne 0 -and $new.HasExited -and -not $p1.HasExited) "$ms ms"
}
function Get-Lines($log) { @(Get-Content "$dir\$log.txt") }
# Waits until the last line is the wanted one.
function Wait-Line($log, $want) {
    $t = [Diagnostics.Stopwatch]::StartNew()
    while ($t.ElapsedMilliseconds -lt 4000) { if (@(Get-Lines $log)[-1] -like $want) { return $true }; Start-Sleep -Milliseconds 20 }
    $false
}
function Send($message, $a = 0, $b = 0) { if (-not [Lp]::PostMessage($script:owner, $message, [IntPtr]$a, [IntPtr]$b)) { throw "Windows refused message $message." } }
function Get-Time { $p1.Refresh(); ($p1.Threads | Sort-Object StartTime | Select-Object -First 1).TotalProcessorTime.TotalMilliseconds; $p1.TotalProcessorTime.TotalMilliseconds }
function Get-Use { $p1.Refresh(); [pscustomobject]@{ Handles = $p1.HandleCount; Gdi = [Lp]::GetGuiResources($p1.Handle, 0); User = [Lp]::GetGuiResources($p1.Handle, 1); MB = [math]::Round($p1.PrivateMemorySize64 / 1MB, 1) } }

$sizes = @(& $exe screens | ForEach-Object { $_ })
$i = 0
$script:files = ($sizes | ForEach-Object { $f = "$dir\part$i.lpw"; & $exe sample $f part $_.Split(" ")[0] $_.Split(" ")[1] | Out-Null; $i++; "`"$f`"" }) -join ' '
$p1 = Start-Wall 'one'
$p2 = $null
try {
    Check 'plays' (Wait-Line 'one' 'playing') ((Get-Content "$dir\one.err") -join ' ')
    $script:owner = [Lp]::Find($p1.Id, 'LettermuralOwnerTest')[0]
    $panes = [Lp]::Find($p1.Id, 'LettermuralPane')
    Check 'one window per screen' ($panes.Count -eq $sizes.Count) $panes.Count
    if ($Picture) { [Lp]::Shoot($Picture) }

    Send 0x2B1 7
    Check 'lock pauses' (Wait-Line 'one' 'paused, screen*')
    # One last look at the screens after 2 s; memory of the start is given back after 3 s.
    Start-Sleep -Milliseconds 3500
    # The first thread is Lettermural's own; the others belong to Windows and the
    # graphics driver, which does a little housekeeping every few seconds.
    $a = Get-Time; Start-Sleep 4; $b = Get-Time
    Check 'sleeps completely while paused' ($b[0] -eq $a[0]) "$($b[0] - $a[0]) ms in 4 s"
    $load = ($b[1] - $a[1]) / 4000 / [Environment]::ProcessorCount * 100
    Check 'driver near 0 while paused' ($load -lt 0.2) ('{0:n3} %' -f $load)
    Send 0x2B1 8
    Check 'unlock plays' (Wait-Line 'one' 'playing')

    $m = [Lp]::Menu($p1.Id, $owner, 0x50)
    Check 'menu pauses' (Wait-Line 'one' 'paused') "$([math]::Round($m)) ms"
    $null = [Lp]::Menu($p1.Id, $owner, 0x50)
    Check 'menu resumes' (Wait-Line 'one' 'playing')
    $times = @(1..20 | ForEach-Object { [Lp]::Menu($p1.Id, $owner, 0x1B) } | Sort-Object)
    Check 'menu 20 times' ($times[0] -ge 0 -and $times[-1] -lt 300) "lowest $([math]::Round($times[0])) (-1 not opened, -2 not closed), median $([math]::Round($times[10])) ms, worst $([math]::Round($times[-1])) ms"
    Test-Settings 'menu opens the settings' { $null = [Lp]::Menu($p1.Id, $owner, 0x53) }
    Test-Settings 'a click opens the settings' { Send 0x8000 0x640064 0x10400 }
    # Three clicks at once: one menu, still alive afterwards.
    1..3 | ForEach-Object { Send 0x8000 0x640064 0x1007B }
    Start-Sleep -Milliseconds 300
    $open = [Lp]::Find($p1.Id, '#32768').Count
    1..3 | ForEach-Object { Send 0x100 0x1B; Start-Sleep -Milliseconds 100 }
    Check 'three clicks, one menu' ($open -eq 1 -and [Lp]::Find($p1.Id, '#32768').Count -eq 0) $open

    # Behind everything else, then a wallpaper change is announced. Windows does
    # not allow posting this message. The wait ends the check after the unlock.
    Start-Sleep -Milliseconds 2100
    foreach ($w in $panes) { $null = [Lp]::SetWindowPos($w, [IntPtr]1, 0, 0, 0, 0, 0x13) }
    $low = [Lp]::Class([Lp]::GetWindow($panes[0], 3)), [Lp]::Class([Lp]::GetWindow($panes[-1], 3))
    $r = [IntPtr]0
    $null = [Lp]::SendMessageTimeout($owner, 0x1A, [IntPtr]0, [IntPtr]0, 2, 1000, [ref]$r)
    Start-Sleep -Milliseconds 500
    $above = [Lp]::GetWindow($panes[0], 3), [Lp]::GetWindow($panes[-1], 3) | ForEach-Object { [Lp]::Class($_) }
    Check 'back below the icons' ($low -notcontains 'SHELLDLL_DefView' -and $above -contains 'SHELLDLL_DefView') ($above -join ', ')

    # What an ending Explorer does to the windows, and its new start.
    $first = $null
    foreach ($round in 1..25) {
        foreach ($w in [Lp]::Find($p1.Id, 'LettermuralPane')) { $null = [Lp]::PostMessage($w, 0x10, [IntPtr]0, [IntPtr]0) }
        Start-Sleep -Milliseconds 50
        Send ([Lp]::RegisterWindowMessage('TaskbarCreated'))
        $t = [Diagnostics.Stopwatch]::StartNew()
        while (@(Get-Lines 'one' | Where-Object { $_ -like 'ready*' }).Count -le $round -and $t.ElapsedMilliseconds -lt 3000) { Start-Sleep -Milliseconds 20 }
        if ($round -eq 5) { $first = Get-Use }
    }
    $last = Get-Use
    $ready = @(Get-Lines 'one' | Where-Object { $_ -like 'ready*' }).Count
    Check 'comes back after Explorer' ($ready -ge 26 -and [Lp]::Find($p1.Id, 'LettermuralPane').Count -eq $sizes.Count) "$ready times"
    Check 'nothing left behind' ($last.Handles - $first.Handles -le 5 -and $last.Gdi -le $first.Gdi -and $last.User -le $first.User -and $last.MB - $first.MB -lt 2) "$first -> $last"

    $p2 = Start-Wall 'two'
    $ended = $p1.WaitForExit(5000)
    Check 'a second start takes over' ($ended -and $p1.ExitCode -eq 0 -and (Wait-Line 'two' 'playing')) @(Get-Lines 'one')[-1]
    $script:owner = [Lp]::Find($p2.Id, 'LettermuralOwnerTest')[0]
    $null = [Lp]::Menu($p2.Id, $owner, 0x51)
    Check 'menu quits' ($p2.WaitForExit(3000) -and $p2.ExitCode -eq 0)

    # Screens that are off, as the settings window leaves them.
    if ($sizes.Count -gt 1) {
        $null = New-Item -ItemType Directory -Force $env:LETTERMURAL_HOME
        foreach ($off in 1, 0) {
            $made = 0..($sizes.Count - 1) | ForEach-Object { if ($_ -eq $off) { "made off`nfile " } else { "made x`nfile $dir\part$_.lpw" } }
            [IO.File]::WriteAllText("$env:LETTERMURAL_HOME\settings.txt", "opened true`n$($made -join "`n")`n")
            $p2 = Start-Process $exe -ArgumentList 'start' -PassThru -WindowStyle Hidden -RedirectStandardOutput "$dir\off.txt" -RedirectStandardError "$dir\off.err"; $null = $p2.Handle
            $t = [Diagnostics.Stopwatch]::StartNew(); while (-not (@(Get-Lines 'off') -like 'ready*') -and $t.ElapsedMilliseconds -lt 4000) { Start-Sleep -Milliseconds 20 }
            $count = [Lp]::Find($p2.Id, 'LettermuralPane').Count
            Check "nothing on screen $($off + 1) when it is off" ($count -eq $sizes.Count - 1 -and -not $p2.HasExited) "$count windows"
            $script:owner = [Lp]::Find($p2.Id, 'LettermuralOwnerTest')[0]; Send 0x10
            Check 'ends as always' ($p2.WaitForExit(3000) -and $p2.ExitCode -eq 0) (Get-Content "$dir\off.err")
        }
        Remove-Item "$env:LETTERMURAL_HOME\settings.txt"
    }

    [IO.File]::WriteAllBytes("$dir\bad.lpw", [byte[]](1..200))
    foreach ($wrong in "$dir\none.lpw", "$dir\bad.lpw") {
        $e = Start-Process $exe -ArgumentList "play `"$wrong`"" -PassThru -Wait -WindowStyle Hidden -RedirectStandardError "$dir\e.txt"
        Check 'wrong file gives a message' ($e.ExitCode -eq 1 -and (Get-Content "$dir\e.txt")) (Get-Content "$dir\e.txt")
    }
} catch {
    Check "script ran to the end" $false $_
} finally {
    foreach ($p in $p1, $p2) { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id } }
}
"$script:failed failed"
exit $script:failed

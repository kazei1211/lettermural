# Helpers to work the settings window from a script: finds it by its process,
# presses controls by name and takes pictures without bringing it to the front.
# Always with its own settings folder, never the user's.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -ReferencedAssemblies System.Drawing @'
using System; using System.Text; using System.Drawing; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class Win {
  delegate bool Each(IntPtr w, IntPtr l);
  [DllImport("user32")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint p);
  [DllImport("user32")] static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w, StringBuilder s, int n);
  [DllImport("user32")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint f);
  [DllImport("user32")] static extern bool GetClientRect(IntPtr w, out Box r);
  [DllImport("user32")] static extern bool GetWindowRect(IntPtr w, out Box r);
  [DllImport("user32")] static extern bool SetProcessDPIAware();
  [DllImport("user32")] public static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
  [DllImport("user32")] public static extern IntPtr SendMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
  [DllImport("user32")] public static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int cx, int cy, uint f);
  [DllImport("user32")] public static extern int GetGuiResources(IntPtr p, int k);
  [StructLayout(LayoutKind.Sequential)] public struct Box { public int L, T, R, B; }
  static Win() { SetProcessDPIAware(); }
  public static IntPtr Find(uint pid) {
    IntPtr found = IntPtr.Zero; var s = new StringBuilder(64);
    EnumWindows((w, l) => { uint p; GetWindowThreadProcessId(w, out p); if (p == pid && IsWindowVisible(w)) { GetWindowText(w, s, 64); if (s.ToString() == "Lettermural") { found = w; return false; } } return true; }, IntPtr.Zero);
    return found;
  }
  public static int[] Client(IntPtr w) { Box r; GetClientRect(w, out r); return new[] { r.R, r.B }; }
  // Size of the inside in pixels.
  public static void Size(IntPtr w, int x, int y) { Box a, b; GetWindowRect(w, out a); GetClientRect(w, out b); SetWindowPos(w, IntPtr.Zero, 0, 0, x + a.R - a.L - b.R, y + a.B - a.T - b.B, 0x14); }
  public static Bitmap Shot(IntPtr w) { Box r; GetClientRect(w, out r); var b = new Bitmap(r.R, r.B); using (var g = Graphics.FromImage(b)) { var dc = g.GetHdc(); PrintWindow(w, dc, 3); g.ReleaseHdc(dc); } return b; }
  // Share of the points, every 7th each way, that differ between two pictures.
  public static double Differ(Bitmap a, Bitmap b) {
    if (a.Size != b.Size) return 1; int n = 0, d = 0;
    for (int y = 3; y < a.Height; y += 7) for (int x = 3; x < a.Width; x += 7) { n++; if (a.GetPixel(x, y) != b.GetPixel(x, y)) d++; }
    return (double)d / n;
  }
  [StructLayout(LayoutKind.Sequential)] struct Dot { public int X, Y; }
  [DllImport("user32")] static extern bool ClientToScreen(IntPtr w, ref Dot p);
  public static int[] Origin(IntPtr w) { var p = new Dot(); ClientToScreen(w, ref p); return new[] { p.X, p.Y }; }
  [DllImport("user32", CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string c, string t);
  // The window of the wallpaper process of the tests, 0 without one. The user's has another class.
  public static IntPtr Owner() { return FindWindow("LettermuralOwnerTest", null); }
  [DllImport("user32")] static extern bool EnumChildWindows(IntPtr p, Each e, IntPtr l);
  [DllImport("user32")] static extern IntPtr GetShellWindow();
  [DllImport("user32")] static extern int GetClassName(IntPtr w, StringBuilder s, int n);
  // How many screens that process draws on.
  public static int Panes() {
    uint owner; GetWindowThreadProcessId(Owner(), out owner); int n = 0; var s = new StringBuilder(64);
    Each count = (w, l) => { uint p; GetWindowThreadProcessId(w, out p); GetClassName(w, s, 64); if (owner != 0 && p == owner && s.ToString() == "LettermuralPane") n++; return true; };
    EnumWindows((w, l) => { EnumChildWindows(w, count, IntPtr.Zero); return true; }, IntPtr.Zero); return n;
  }
  static IntPtr At(int x, int y) { return (IntPtr)((y << 16) | (x & 0xffff)); }
  public static void Drag(IntPtr w, int x, int y, int x2, int y2) {
    PostMessage(w, 0x200, IntPtr.Zero, At(x, y)); PostMessage(w, 0x201, (IntPtr)1, At(x, y));
    for (int i = 1; i <= 8; i++) { PostMessage(w, 0x200, (IntPtr)1, At(x + (x2 - x) * i / 8, y + (y2 - y) * i / 8)); System.Threading.Thread.Sleep(15); }
    PostMessage(w, 0x202, IntPtr.Zero, At(x2, y2)); System.Threading.Thread.Sleep(60);
  }
  // Tells the window that it is in front, without taking the focus from anyone.
  public static void Front(IntPtr w, bool on) { PostMessage(w, 0x86, (IntPtr)(on ? 1 : 0), IntPtr.Zero); PostMessage(w, on ? 0x7u : 0x8u, IntPtr.Zero, IntPtr.Zero); }
  // One notch of the wheel at a place inside; up is towards 1.
  public static void Wheel(IntPtr w, int x, int y, int notches) { var o = Origin(w); PostMessage(w, 0x200, IntPtr.Zero, At(x, y)); PostMessage(w, 0x20A, (IntPtr)(notches * 120 << 16), At(o[0] + x, o[1] + y)); System.Threading.Thread.Sleep(60); }
  public static void Leave(IntPtr w) { PostMessage(w, 0x200, IntPtr.Zero, At(4, 4)); }
  public static void Key(IntPtr w, int key) { PostMessage(w, 0x100, (IntPtr)key, (IntPtr)1); PostMessage(w, 0x101, (IntPtr)key, (IntPtr)(unchecked((int)0xC0000001))); System.Threading.Thread.Sleep(40); }
}
'@
$exe = if ($env:LETTERMURAL_EXE) { $env:LETTERMURAL_EXE } else { Join-Path (Split-Path $PSScriptRoot) 'target\release\lettermural.exe' }
# -First: as if the program was never opened, so the full opening plays.
function New-Home($name, $text, [switch]$First) {
    if (-not $First) { $text = "opened true`n$text" }
    $env:LETTERMURAL_HOME = Join-Path $env:TEMP "lettermural-test\home-$name"
    $null = New-Item -ItemType Directory -Force $env:LETTERMURAL_HOME
    [IO.File]::WriteAllText("$env:LETTERMURAL_HOME\settings.txt", $text)
}
function Open-Window([string]$log = 'window') {
    $p = Start-Process $exe -PassThru -RedirectStandardError "$env:TEMP\lettermural-test\$log.err"
    $null = $p.Handle
    $t = [Diagnostics.Stopwatch]::StartNew()
    while (($w = [Win]::Find($p.Id)) -eq 0) { if ($p.HasExited -or $t.ElapsedMilliseconds -gt 8000) { throw "No window. $(Get-Content "$env:TEMP\lettermural-test\$log.err")" }; Start-Sleep -Milliseconds 5 }
    [pscustomobject]@{ Process = $p; Window = $w; Opened = $t.ElapsedMilliseconds; Root = [Windows.Automation.AutomationElement]::FromHandle($w) }
}
function Get-Part($o, $name, [switch]$Maybe) {
    $t = [Diagnostics.Stopwatch]::StartNew()
    do {
        $e = $o.Root.FindFirst('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $name))
        if ($e -or $Maybe) { return $e }
        Start-Sleep -Milliseconds 30
    } while ($t.ElapsedMilliseconds -lt 3000)
    throw "No control '$name'."
}
function Push-Part($o, $name) {
    $e = Get-Part $o $name; $r = $null
    foreach ($kind in 'InvokePattern', 'TogglePattern', 'SelectionItemPattern', 'ExpandCollapsePattern') {
        if ($e.TryGetCurrentPattern(("Windows.Automation.$kind" -as [type])::Pattern, [ref]$r)) {
            switch ($kind) { InvokePattern { $r.Invoke() } TogglePattern { $r.Toggle() } SelectionItemPattern { $r.Select() } ExpandCollapsePattern { $r.Expand() } }
            Start-Sleep -Milliseconds 60; return
        }
    }
    throw "'$name' cannot be pressed."
}
function Get-Names($o) { $o.Root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.ControlType } | ForEach-Object { '{0}|{1}' -f $_.Current.ControlType.ProgrammaticName.Replace('ControlType.', ''), $_.Current.Name } }
function Save-Shot($o, $to) { $b = [Win]::Shot($o.Window); $b.Save($to); $b.Dispose() }
function Wait-Text($o, $like, $ms = 5000) {
    $t = [Diagnostics.Stopwatch]::StartNew()
    do { if (@(Get-Names $o) -like $like) { return $true }; Start-Sleep -Milliseconds 50 } while ($t.ElapsedMilliseconds -lt $ms)
    $false
}

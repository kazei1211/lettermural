# Tests the settings window with its own settings folder: preview, zones, colors,
# errors, cancel, apply, start with Windows, leaks. Takes about a minute. During
# the apply part the test picture is on the desktop for some seconds.
# -Video: an MP4 longer than 60 seconds. -Shots: a folder for pictures.
param([string]$Video = '', [string]$Shots = '')
. "$PSScriptRoot\window.ps1"
$ErrorActionPreference = 'Stop'
$dir = "$env:TEMP\letterpane-test"; $null = New-Item -ItemType Directory -Force $dir
$script:failed = 0
function Check($name, $ok, $detail = '') { if (-not $ok) { $script:failed++ }; '{0} {1} {2}' -f $(if ($ok) { 'pass' } else { 'FAIL' }), $name, $detail }
function Close-Window($o) {
    $t = [Diagnostics.Stopwatch]::StartNew()
    $null = [Win]::PostMessage($o.Window, 0x10, 0, 0)
    if (-not $o.Process.WaitForExit(5000)) { $o.Process.Kill(); throw 'The window did not end.' }
    if ($o.Process.ExitCode) { throw "The window ended with $($o.Process.ExitCode): $(Get-Content "$dir\window.err")" }
    $t.ElapsedMilliseconds
}
function Shoot($o, $name) { if ($Shots) { Save-Shot $o "$Shots\$name.png" } }
function Get-Saved { Get-Content "$env:LETTERPANE_HOME\settings.txt" }
function Get-Box($o, $like) { $e = $o.Root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.Name -like $like } | Select-Object -First 1; $r = $e.Current.BoundingRectangle; $c = [Win]::Origin($o.Window); @(($r.X - $c[0]), ($r.Y - $c[1]), $r.Width, $r.Height) }
# From one place in the preview to another, in shares.
function Move-In($o, $x, $y, $x2, $y2) { $b = Get-Box $o 'Preview of*'; [Win]::Drag($o.Window, $b[0] + $x * $b[2], $b[1] + $y * $b[3], $b[0] + $x2 * $b[2], $b[1] + $y2 * $b[3]); Start-Sleep -Milliseconds 80 }
function Get-Value($o, $name) { $r = $null; $null = (Get-Part $o $name).TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$r); $r.Current.Value }
function Set-Value($o, $name, $value) { $r = $null; $e = Get-Part $o $name; $e.SetFocus(); $null = $e.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$r); $r.SetValue($value); Start-Sleep -Milliseconds 80 }
function Get-Use($o) { $o.Process.Refresh(); [pscustomobject]@{ Handles = $o.Process.HandleCount; Gdi = [Win]::GetGuiResources($o.Process.Handle, 0); User = [Win]::GetGuiResources($o.Process.Handle, 1); MB = [math]::Round($o.Process.PrivateMemorySize64 / 1MB, 1) } }

# Left half red, right half blue, on gray.
$b = New-Object Drawing.Bitmap 1600, 900; $g = [Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(120, 120, 120))
$g.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(220, 30, 30))), 200, 200, 400, 500)
$g.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(30, 60, 220))), 1000, 200, 400, 500)
$g.Dispose(); $b.Save("$dir\two.png"); $b.Dispose()
[IO.File]::WriteAllText("$dir\broken.png", 'no picture at all')
$bytes = [IO.File]::ReadAllBytes("$dir\two.png"); [IO.File]::WriteAllBytes("$dir\half.png", $bytes[0..60])
$screens = @(& $exe screens | ForEach-Object { $_ }).Count
$file = "screen`npath $dir\two.png"
$o = $null
try {
    New-Home 'empty' ''
    $times = foreach ($i in 1..5) { $o = Open-Window; $null = Get-Part $o 'Apply'; if ($i -eq 5) { Start-Sleep -Milliseconds 200; Shoot $o 'empty'; $off = -not (Get-Part $o 'Apply').Current.IsEnabled }; [pscustomobject]@{ Open = $o.Opened; Close = Close-Window $o } }
    Check 'opens 5 times' (($times.Open | Measure-Object -Maximum).Maximum -lt 1000) "open $($times.Open -join ' ') ms, close $($times.Close -join ' ') ms"
    Check 'nothing to apply without a file' $off

    New-Home 'edit' $file
    $o = Open-Window
    Check 'shows the file' (Wait-Text $o '*Not on your desktop yet*')
    [Win]::Size($o.Window, 1180, 1200); Start-Sleep -Milliseconds 300
    Push-Part $o 'Selective'; Push-Part $o 'Pick color'; Move-In $o 0.8 0.5 0.8 0.5
    $picked = Get-Value $o 'Color to replace, six digits and letters'
    Check 'picks the color under the pointer' ($picked -match '^[12].3.D.$') $picked
    Set-Value $o 'New color, six digits and letters' 'nonsense'
    [Win]::Key($o.Window, 0x0D)
    Check 'refuses a wrong color' (Wait-Text $o '*Six digits or letters*')
    Set-Value $o 'New color, six digits and letters' '#00ff80'
    [Win]::Key($o.Window, 0x0D)
    Check 'takes a typed color' (-not (Get-Part $o 'Six digits or letters A to F, for example F0384F.' -Maybe))
    Push-Part $o 'Limit to a zone'; Move-In $o 0.6 0.2 0.9 0.8
    Shoot $o 'zone'
    foreach ($i in 2..8) { Push-Part $o 'Add zone' }
    Check 'eight zones at most' (-not (Get-Part $o 'Add zone').Current.IsEnabled)
    Push-Part $o 'Zone 1'; Push-Part $o 'Move zone down'; Push-Part $o 'Zone 8'; Push-Part $o 'Remove zone'
    Shoot $o 'zones'
    Push-Part $o 'About Zones'
    Check 'explains zones' (Wait-Text $o '*lower number wins*')
    Push-Part $o 'Undo'
    Check 'undo brings the zone back' ([bool](Get-Part $o 'Zone 8'))
    if ($screens -gt 1) {
        Push-Part $o (@((Get-Names $o) -match '^RadioButton\|2  ')[0] -replace '^RadioButton\|')
        Start-Sleep -Milliseconds 200; Move-In $o 0.8 0.5 0.2 0.5; Shoot $o 'second'
    }
    $null = Close-Window $o
    $s = Get-Saved
    $zones = @($s -match '^zone ')
    $area = $zones[1].Split(' ')[5..8] | ForEach-Object { [double]$_ }
    Check 'zone is where it was drawn' ([math]::Abs($area[0] - 0.6) -lt 0.02 -and [math]::Abs($area[1] - 0.2) -lt 0.02 -and [math]::Abs($area[2] - 0.3) -lt 0.02 -and [math]::Abs($area[3] - 0.6) -lt 0.02) $zones[1]
    Check 'color and zones are kept' ($zones.Count -eq 8 * $screens -and $zones[1] -match ' 00FF80 ') $zones.Count
    $focus = @($s -match '^focus ')
    if ($screens -gt 1) { Check 'each screen keeps its own part' ($focus[0] -eq 'focus 0.5 0.5' -and $focus[1] -ne $focus[0]) ($focus -join ', ') }

    foreach ($case in @("$dir\broken.png", '*not a JPG, PNG or MP4*'), @("$dir\half.png", '*damaged*'), @("$dir\gone.png", '*no longer there*')) {
        New-Home 'error' "screen`npath $($case[0])"
        $o = Open-Window
        Check 'says what is wrong' (Wait-Text $o $case[1]) ((Get-Names $o) -like $case[1])
        Shoot $o 'error'; $null = Close-Window $o
    }

    if ($Video) {
        New-Home 'video' "screen`npath $Video"
        $o = Open-Window
        Check 'reads a video' (Wait-Text $o '*Start of the 60 seconds*' 15000)
        Push-Part $o 'Apply'; $busy = Wait-Text $o '*Converting*: [1-9]*' 15000; Shoot $o 'busy'
        $child = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($o.Process.Id)" | Where-Object CommandLine -like '* convert *'
        $t = [Diagnostics.Stopwatch]::StartNew(); Push-Part $o 'Cancel'
        $back = Wait-Text $o '*Not on your desktop yet*'; $ms = $t.ElapsedMilliseconds
        Start-Sleep -Milliseconds 200
        Check 'cancel ends the conversion' ($busy -and $back -and $child -and -not (Get-Process -Id $child.ProcessId -ErrorAction Ignore)) "$ms ms"
        Check 'cancel leaves nothing' (@(Get-ChildItem $env:LETTERPANE_HOME -Filter '*.lpw*').Count -eq 0 -and [Win]::Owner() -eq 0)
        $null = Close-Window $o
    }

    New-Home 'apply' $file
    $o = Open-Window
    $null = Wait-Text $o '*Not on your desktop yet*'
    [Win]::Size($o.Window, 1180, 1200); Push-Part $o 'Original'; Push-Part $o 'Apply'
    Check 'applies' (Wait-Text $o '*This is on your desktop*' 20000) ((Get-Names $o) -like '*desktop*')
    $made = @(Get-ChildItem $env:LETTERPANE_HOME -Filter '*.lpw')
    Check 'one wallpaper per screen' ($made.Count -eq $screens -and [Win]::Owner() -ne 0) $made.Count
    Push-Part $o 'More settings'
    $r = $null
    $slider = $o.Root.FindAll('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty), ([Windows.Automation.ControlType]::Slider))) | Where-Object { $_.Current.Name -eq 'Dimming' }
    $null = $slider.TryGetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern, [ref]$r); $r.SetValue(50)
    $changed = Wait-Text $o '*Not on your desktop yet*'
    Push-Part $o 'Apply'
    $again = Wait-Text $o '*This is on your desktop*' 5000
    $same = @(Get-ChildItem $env:LETTERPANE_HOME -Filter '*.lpw')
    Check 'dimming needs no new conversion' ($changed -and $again -and (Compare-Object $made.Name $same.Name) -eq $null)
    Push-Part $o 'Start with Windows'
    $key = 'HKCU:\Software\Letterpane-Test'
    $entry = (Get-ItemProperty $key).Letterpane
    Push-Part $o 'Start with Windows'
    Check 'start with Windows on and off' ($entry -eq "`"$exe`" start" -and -not (Get-ItemProperty $key).Letterpane) $entry
    Remove-Item $key
    $second = Start-Process $exe -PassThru; $null = $second.Handle
    Check 'only one window' ($second.WaitForExit(3000) -and $second.ExitCode -eq 0 -and -not $o.Process.HasExited)

    foreach ($i in 1..10) { foreach ($n in 'Blocks', 'Small', 'Dots', 'Large', 'ASCII', 'Medium') { Push-Part $o $n }; if ($i -eq 3) { Start-Sleep -Milliseconds 300; $first = Get-Use $o } }
    Start-Sleep -Milliseconds 300; $last = Get-Use $o
    Check 'nothing left behind' ($last.Handles - $first.Handles -le 5 -and $last.Gdi -le $first.Gdi + 1 -and $last.User -le $first.User + 1 -and $last.MB - $first.MB -lt 8) "$first -> $last"
    $a = $o.Process.TotalProcessorTime.TotalMilliseconds; Start-Sleep 3; $o.Process.Refresh(); $use = $o.Process.TotalProcessorTime.TotalMilliseconds - $a
    Check 'rests when nothing happens' ($use -lt 50) "$use ms in 3 s"
    $null = Close-Window $o
    Check 'the wallpaper stays when the window closes' ([Win]::Owner() -ne 0)
} catch {
    Check 'script ran to the end' $false "$_ $($_.InvocationInfo.PositionMessage)"
} finally {
    if ($o -and -not $o.Process.HasExited) { $o.Process.Kill() }
    # Only the wallpaper of this test: its settings folder is the test's.
    if ($w = [Win]::Owner()) { if ($made) { $null = [Win]::PostMessage($w, 0x10, 0, 0) } }
    Remove-Item Env:LETTERPANE_HOME -ErrorAction Ignore
    "$script:failed failed"
}

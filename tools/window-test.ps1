# Tests the settings window with its own settings folder: preview, zones, colors,
# errors, cancel, apply, start with Windows, leaks, opening and waiting. Takes about
# a minute. During the apply part the test picture is on the desktop for some seconds,
# over a wallpaper the user has running, which goes on.
# -Video: an MP4 longer than 60 seconds. -Shots: a folder for pictures.
param([string]$Video = '', [string]$Shots = '')
. "$PSScriptRoot\window.ps1"
$ErrorActionPreference = 'Stop'
$dir = "$env:TEMP\lettermural-test"; $null = New-Item -ItemType Directory -Force $dir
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
function Get-Saved { Get-Content "$env:LETTERMURAL_HOME\settings.txt" }
function Get-Box($o, $like) { $e = $o.Root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.Name -like $like } | Select-Object -First 1; $r = $e.Current.BoundingRectangle; $c = [Win]::Origin($o.Window); @(($r.X - $c[0]), ($r.Y - $c[1]), $r.Width, $r.Height) }
# From one place in the preview to another, in shares.
function Move-In($o, $x, $y, $x2, $y2) { $b = Get-Box $o 'Preview of*'; [Win]::Drag($o.Window, $b[0] + $x * $b[2], $b[1] + $y * $b[3], $b[0] + $x2 * $b[2], $b[1] + $y2 * $b[3]); Start-Sleep -Milliseconds 80 }
function Get-Value($o, $name) { $r = $null; $null = (Get-Part $o $name).TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$r); $r.Current.Value }
function Set-Value($o, $name, $value) { $r = $null; $e = Get-Part $o $name; $e.SetFocus(); $null = $e.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$r); $r.SetValue($value); Start-Sleep -Milliseconds 80 }
function Get-On($o, $name) { $r = $null; $null = (Get-Part $o $name).TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$r); "$($r.Current.ToggleState)" }
function Get-Use($o) { $o.Process.Refresh(); [pscustomobject]@{ Handles = $o.Process.HandleCount; Gdi = [Win]::GetGuiResources($o.Process.Handle, 0); User = [Win]::GetGuiResources($o.Process.Handle, 1); MB = [math]::Round($o.Process.PrivateMemorySize64 / 1MB, 1) } }

# Milliseconds until the finished window is seen, which is `$end`.
function Wait-Look($o, $end, $ms = 4000) {
    $t = [Diagnostics.Stopwatch]::StartNew()
    do { $now = [Win]::Shot($o.Window); $d = [Win]::Differ($now, $end); $now.Dispose(); if ($d -lt 0.002) { return $t.ElapsedMilliseconds } } while ($t.ElapsedMilliseconds -lt $ms)
    -1
}
function Get-Number($o, $name, $what = 'Value') { $r = $null; $e = Get-Part $o $name; $null = $e.TryGetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern, [ref]$r); $r.Current.$what }
function Get-Progress($o) { $o.Root.FindFirst('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty), ([Windows.Automation.ControlType]::ProgressBar))) }
function Get-Percent($o) { $e = Get-Progress $o; $r = $null; if ($e -and $e.TryGetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern, [ref]$r)) { $r.Current.Value } elseif ($e -and $e.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$r)) { [double]$r.Current.Value } else { -1 } }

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

    # The opening: the finished window first, without movement, to compare with.
    New-Home 'first' '' -First
    $env:LETTERMURAL_STILL = 1; $o = Open-Window; $null = Get-Part $o 'Apply'; Start-Sleep -Milliseconds 250
    $end = [Win]::Shot($o.Window); $null = Close-Window $o
    $o = Open-Window; $still = Wait-Look $o $end; $null = Close-Window $o
    Remove-Item Env:LETTERMURAL_STILL
    Check 'no opening without animations' ($still -ge 0 -and $still -lt 300 -and (Get-Saved) -contains 'opened false') "$still ms"
    $o = Open-Window; $full = Wait-Look $o $end; $null = Close-Window $o
    Check 'full opening at the first start' ($full -gt 1500 -and $full -lt 2600 -and (Get-Saved) -contains 'opened true') "$full ms"
    $o = Open-Window; $brief = Wait-Look $o $end; $null = Close-Window $o
    Check 'short opening afterwards' ($brief -gt 200 -and $brief -lt 900) "$brief ms"
    New-Home 'first' '' -First; $o = Open-Window; Start-Sleep -Milliseconds 500; [Win]::Key($o.Window, 0x41); $key = Wait-Look $o $end; $null = Close-Window $o
    Check 'a key ends the opening' ($key -ge 0 -and $key -lt 300) "$key ms"
    New-Home 'first' '' -First; $o = Open-Window; $b = Get-Box $o 'Settings'; Start-Sleep -Milliseconds 400
    $at = [int]($b[0] + 20), [int]($b[1] + 15); [Win]::Drag($o.Window, $at[0], $at[1], $at[0], $at[1]); [Win]::Leave($o.Window); $click = Wait-Look $o $end
    Check 'a click ends the opening and presses nothing' ($click -ge 0 -and $click -lt 400 -and -not (Get-Part $o 'Check for updates' -Maybe)) "$click ms"
    $null = Close-Window $o; $end.Dispose()
    # The top row of the logo at 125 %: squares of 3 pixels, 3 apart, not stretched.
    New-Home 'logo' ''; $env:SLINT_SCALE_FACTOR = 1.25; $o = Open-Window; Remove-Item Env:SLINT_SCALE_FACTOR; Start-Sleep -Milliseconds 1200
    $shot = [Win]::Shot($o.Window); $row = -join (39..52 | ForEach-Object { if ($shot.GetPixel($_, 24).R -gt 128) { '#' } else { '.' } }); $shot.Dispose(); $null = Close-Window $o
    Check 'logo in whole pixels at 125 %' ($row -eq '.###...###....') $row

    New-Home 'edit' $file
    $o = Open-Window
    Check 'shows the file' (Wait-Text $o '*Not on your desktop yet*')
    foreach ($size in @(860, 520), @(2500, 1300), @(860, 1300), @(2500, 520)) {
        [Win]::Size($o.Window, $size[0], $size[1]); Start-Sleep -Milliseconds 300
        $p = Get-Box $o 'Preview of*'; $q = Get-Box $o 'Original file*'
        $apart = $q[0] -ge $p[0] + $p[2] -or $q[1] -ge $p[1] + $p[3]
        Check "original beside the preview at $($size -join ' x ')" ($apart -and $q[2] -ge 50 -and $q[0] + $q[2] -le $size[0] - 372 -and $q[1] + $q[3] -le $size[1] - 100) "$([int]$q[2]) x $([int]$q[3])"
    }
    [Win]::Size($o.Window, 1180, 1200); Start-Sleep -Milliseconds 300
    # The red and the blue field of the file, in their own colors.
    $q = Get-Box $o 'Original file*'; $b = [Win]::Shot($o.Window); $c = 0.25, 0.75 | ForEach-Object { $b.GetPixel([int]($q[0] + $_ * $q[2]), [int]($q[1] + 0.5 * $q[3])) }; $b.Dispose()
    Check 'original has the colors of the file' ([math]::Abs($c[0].R - 220) -lt 8 -and $c[0].G -lt 40 -and [math]::Abs($c[1].B - 220) -lt 8 -and $c[1].R -lt 40) "$($c[0].Name) $($c[1].Name)"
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
        Push-Part $o 'Screen 2'
        Start-Sleep -Milliseconds 200; Move-In $o 0.8 0.08 0.2 0.08; Shoot $o 'second'
    }
    $null = Close-Window $o
    $s = Get-Saved
    $zones = @($s -match '^zone ')
    $area = $zones[1].Split(' ')[5..8] | ForEach-Object { [double]$_ }
    Check 'zone is where it was drawn' ([math]::Abs($area[0] - 0.6) -lt 0.02 -and [math]::Abs($area[1] - 0.2) -lt 0.02 -and [math]::Abs($area[2] - 0.3) -lt 0.02 -and [math]::Abs($area[3] - 0.6) -lt 0.02) $zones[1]
    Check 'color and zones are kept' ($zones.Count -eq 8 * $screens -and $zones[1] -match ' 00FF80 ') $zones.Count
    $focus = @($s -match '^focus ')
    if ($screens -gt 1) { Check 'each screen keeps its own part' ($focus[0] -eq 'focus 0.5 0.5' -and $focus[1] -ne $focus[0]) ($focus -join ', ') }

    # Zoom, reset, all screens and the settings of the window.
    New-Home 'view' $file; $o = Open-Window; $null = Wait-Text $o '*Not on your desktop yet*'
    [Win]::Size($o.Window, 1180, 1200); Start-Sleep -Milliseconds 300; $b = Get-Box $o 'Preview of*'
    Push-Part $o 'Selective'; Push-Part $o 'Limit to a zone'; Move-In $o 0.5 0.5 0.7 0.7
    1..4 | ForEach-Object { [Win]::Wheel($o.Window, $b[0] + 0.25 * $b[2], $b[1] + 0.5 * $b[3], 1) }
    Shoot $o 'zoomed'; Check 'the wheel zooms' ((Wait-Text $o '*Zoom 175 %*')) ((Get-Names $o) -like '*Zoom *%')
    Push-Part $o 'Reset'; Check 'reset' ((Wait-Text $o '*Zoom 100 %*') -and -not (Get-Part $o 'Remove zone' -Maybe) -and -not (Get-Part $o 'Reset').Current.IsEnabled)
    Push-Part $o 'Undo'; Check 'undo takes the reset back' ((Wait-Text $o '*Zoom 175 %*') -and [bool](Get-Part $o 'Remove zone' -Maybe))
    if ($screens -gt 1) {
        Push-Part $o 'All'; Start-Sleep -Milliseconds 300; $boards = 1..$screens | ForEach-Object { , (Get-Box $o "Screen $_  *") }
        $c = $boards[1]; [Win]::Drag($o.Window, $c[0] + 0.5 * $c[2], $c[1] + 0.5 * $c[3], $c[0] + 0.5 * $c[2], $c[1] + 0.5 * $c[3]); 1..2 | ForEach-Object { [Win]::Wheel($o.Window, $c[0] + 0.5 * $c[2], $c[1] + 0.5 * $c[3], -1) }
        Shoot $o 'all'; $apart = $boards[0][0] + $boards[0][2] -le $c[0] -or $c[0] + $c[2] -le $boards[0][0] -or $boards[0][1] + $boards[0][3] -le $c[1] -or $c[1] + $c[3] -le $boards[0][1]
        Check 'all screens side by side' ($apart -and $c[2] -gt 50)
        [Win]::Wheel($o.Window, $c[0] + 0.5 * $c[2], $c[1] + 0.5 * $c[3], 3)
    }
    Push-Part $o 'Settings'; Push-Part $o 'Light'; Push-Part $o 'Theme: Blue'; Push-Part $o 'Reduced'; Push-Part $o 'None'; Start-Sleep -Milliseconds 200; Shoot $o 'settings'
    $a = [Win]::Shot($o.Window); $light = $a.GetPixel(5, 100); $a.Dispose(); [Win]::Key($o.Window, 0x1B); Start-Sleep -Milliseconds 200
    Check 'Esc leaves the settings' (-not (Get-Part $o 'Check for updates' -Maybe)); Shoot $o 'light'
    $null = Close-Window $o; $s = Get-Saved
    Check 'light colors, kept for the next time' ($light.R -gt 220 -and $s -contains 'paper 1' -and $s -contains 'theme 2' -and $s -contains 'motion 2' -and $s -contains 'opening 2') $light.Name
    if ($screens -gt 1) { $zoom = @($s -match '^zoom '); Check 'each screen keeps its own zoom' ($zoom[0] -ne $zoom[1]) ($zoom -join ', ') }

    # Screens that are off. Only looked at here, applied further down.
    if ($screens -gt 1) {
        New-Home 'off' $file; $o = Open-Window; $null = Wait-Text $o '*Not on your desktop yet*'
        [Win]::Size($o.Window, 1180, 800); Push-Part $o 'Screen 2'; Push-Part $o 'Use on screen 2'
        Check 'a screen is switched off' ((Wait-Text $o '*Screen 2 will be off*') -and (Get-On $o 'Use on screen 2') -eq 'Off'); Shoot $o 'off'
        Push-Part $o 'Undo'; $back = Get-On $o 'Use on screen 2'; Push-Part $o 'Use on screen 2'
        Push-Part $o 'Blocks'; Push-Part $o 'Reset'; $kept = Get-On $o 'Use on screen 2'
        Check 'undo switches it on again, reset leaves it' ($back -eq 'On' -and $kept -eq 'Off') "$back, $kept"
        Push-Part $o 'All'; Start-Sleep -Milliseconds 300; $c = Get-Box $o 'Screen 2  *'; [Win]::Wheel($o.Window, $c[0] + 0.5 * $c[2], $c[1] + 0.5 * $c[3], 1)
        Check 'all screens show which is off' ((Wait-Text $o '*nothing to move here*') -and (Wait-Text $o '*Screen 2  *Off.') -and (Wait-Text $o '*Zoom 100 %*')); Shoot $o 'all-off'
        [Win]::Size($o.Window, 860, 520); Start-Sleep -Milliseconds 200; $a = Get-Box $o 'Use on screen 2'; $b = Get-Box $o 'Same on all screens'; Shoot $o 'off-small'
        Check 'both checks fit in the smallest window' ($a[0] -ge 32 -and $a[0] + $a[2] -le $b[0] -and $b[0] + $b[2] -le 860) "$($a[0]) + $($a[2]), $($b[0]) + $($b[2])"
        [Win]::Size($o.Window, 1180, 800)
        foreach ($i in 1..$screens) { if ($i -ne 2) { Push-Part $o "Screen $i"; Push-Part $o "Use on screen $i" } }
        Push-Part $o 'Apply'
        Check 'refuses when every screen is off' ((Wait-Text $o '*Every screen is off*') -and [Win]::Owner() -eq 0); Shoot $o 'none'
        $null = Close-Window $o; $s = Get-Saved
        Check 'screens stay off for the next time' (@($s -match '^on false$').Count -eq $screens)
    }

    # A zone is still in reach after its color was changed.
    New-Home 'zone' $file; $o = Open-Window; $null = Wait-Text $o '*Not on your desktop yet*'
    [Win]::Size($o.Window, 1180, 1200); Start-Sleep -Milliseconds 300; Push-Part $o 'Selective'
    Push-Part $o 'Limit to a zone'; Move-In $o 0.2 0.2 0.5 0.5
    Push-Part $o 'New color: Blue'; Move-In $o 0.35 0.35 0.55 0.45; Shoot $o 'moved'
    Move-In $o 0.7 0.6 0.8 0.9; Move-In $o 0.1 0.1 0.2 0.2
    $pick = Get-Value $o 'Color to replace, six digits and letters'
    Push-Part $o 'Use picked color'; $kept = Get-Value $o 'New color, six digits and letters'
    Check 'uses the picked color' ($kept -eq $pick) "$pick, $kept"
    Push-Part $o 'Color picker'; $b = Get-Box $o 'New color, strength*'
    $at = [int]($b[0] + $b[2] - 7), [int]($b[1] + 7); [Win]::Drag($o.Window, $at[0] - 60, $at[1] + 30, $at[0], $at[1]); $full = Get-Value $o 'New color, six digits and letters'
    $h = Get-Box $o 'New color, hue'; $x = [int]($h[0] + 5 + ($h[2] - 10) * 120 / 359); [Win]::Drag($o.Window, $x, $h[1] + 14, $x, $h[1] + 14); $green = Get-Value $o 'New color, six digits and letters'
    Check 'the color picker reaches full colors and hues' ($full -match '^FF' -and $full -match '00' -and $green -match '^0.FF0.$') "$full, $green"
    Shoot $o 'picker'; $null = Close-Window $o
    $zone = @((Get-Saved) -match '^zone ')[0].Split(' '); $area = $zone[5..8] | ForEach-Object { [double]$_ }
    $off = (0..3 | ForEach-Object { [math]::Abs($area[$_] - (0.4, 0.3, 0.4, 0.6)[$_]) } | Measure-Object -Maximum).Maximum
    Check 'a zone moves and grows after its color changed' ($off -lt 0.02) ($area -join ' ')

    foreach ($case in @("$dir\broken.png", '*not a JPG, PNG or MP4*'), @("$dir\half.png", '*damaged*'), @("$dir\gone.png", '*no longer there*')) {
        New-Home 'error' "screen`npath $($case[0])"
        $o = Open-Window
        Check 'says what is wrong' ((Wait-Text $o $case[1]) -and -not (Get-Progress $o)) ((Get-Names $o) -like $case[1])
        Shoot $o 'error'; $null = Close-Window $o
    }

    if ($Video) {
        New-Home 'video' "screen`npath $Video"
        $o = Open-Window
        $seen = Wait-Text $o 'ProgressBar|Reading the file'; $number = Get-Percent $o; $e = Get-Progress $o; $place = $(if ($e) { $e.Current.BoundingRectangle.ToString() }); Shoot $o 'reading'
        Check 'shows that it reads, without a number' ($seen -and $number -le 0)
        Check 'reads a video' (Wait-Text $o '*Section start*' 15000)
        # The timeline is there before the video is read, so wait for the end itself.
        $t = [Diagnostics.Stopwatch]::StartNew(); while ((Get-Progress $o) -and $t.ElapsedMilliseconds -lt 15000) { Start-Sleep -Milliseconds 100 }
        Check 'reading ends' (-not (Get-Progress $o)) "$($t.ElapsedMilliseconds) ms"
        # The live preview: only while the window is in front. It is told so, nobody loses the focus.
        $reads = { @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($o.Process.Id)" | Where-Object CommandLine -like '* film *') }
        $moves = { $a = [Win]::Shot($o.Window); Start-Sleep -Milliseconds 600; $b = [Win]::Shot($o.Window); [Win]::Differ($a, $b); $a.Dispose(); $b.Dispose() }
        [Win]::Front($o.Window, $true); Start-Sleep 2; $on = & $moves; Shoot $o 'live'
        [Win]::Front($o.Window, $false); Start-Sleep -Milliseconds 500; $away = & $moves
        [Win]::Front($o.Window, $true); Start-Sleep -Milliseconds 700; $again = & $moves
        Check 'the preview plays, and stands while the window is behind' ($on -gt 0.002 -and $away -eq 0 -and $again -gt 0.002 -and @(& $reads).Count -eq 1) "$on, $away, $again"
        Push-Part $o 'Pause the preview'; Start-Sleep -Milliseconds 500; $off = & $moves
        $p = Get-Process -Id @(& $reads)[0].ProcessId; $a = $p.TotalProcessorTime.TotalMilliseconds; Start-Sleep 1; $p.Refresh(); $used = $p.TotalProcessorTime.TotalMilliseconds - $a
        Check 'paused: a still picture, nothing works' ($off -eq 0 -and $used -lt 20) "$off, $used ms"
        # The timeline: looking around, then the section by its hands, the buttons and the keyboard.
        $t = Get-Box $o 'Section start'; $e = Get-Box $o 'Section end'; $strip = $t[0] + $t[2]; $wide = (Get-Box $o 'Section end')[0] - $strip; $length = Get-Number $o 'Section end' 'Maximum'; $second = $wide / (Get-Number $o 'Section end')
        $from = $strip + 5 * $second; $a = [Win]::Shot($o.Window); [Win]::Drag($o.Window, $from, $t[1] + 45, $strip + 40 * $second, $t[1] + 45); Start-Sleep 1; $b = [Win]::Shot($o.Window)
        $at = Get-Number $o 'Position'; Check 'the timeline shows the place under the hand' ([math]::Abs($at - 40) -lt 0.5 -and [Win]::Differ($a, $b) -gt 0.01) "$at s"; $a.Dispose(); $b.Dispose()
        [Win]::Wheel($o.Window, $from, $t[1] + 45, -1); $next = Get-Number $o 'Position'; Check 'the wheel goes on by a second' ([math]::Abs($next - $at - 1) -lt 0.1) "$next s"
        Push-Part $o 'Section ends here'; $end = Get-Number $o 'Section end'; Check 'a section ends where one looks' ([math]::Abs($end - $next) -lt 0.1) "$end s"
        $h = Get-Box $o 'Section start'; [Win]::Drag($o.Window, $h[0] + 6, $h[1] + 30, $h[0] + 6 + 10 * $second, $h[1] + 30); $start = Get-Number $o 'Section start'; Check 'a hand moves the start' ([math]::Abs($start - 10) -lt 0.5) "$start s"
        $h = Get-Box $o 'Section'; [Win]::Drag($o.Window, $h[0] + 20, $h[1] + 6, $h[0] + 20 + 5 * $second, $h[1] + 6); $s = (Get-Number $o 'Section start'), (Get-Number $o 'Section end'); Check 'the bar moves the section' ([math]::Abs($s[0] - $start - 5) -lt 0.5 -and [math]::Abs($s[1] - $end - 5) -lt 0.5) ($s -join ' to '); Shoot $o 'section'
        Push-Part $o 'Full length'; $s = (Get-Number $o 'Section start'), (Get-Number $o 'Section end'); Check 'full length' ($s[0] -eq 0 -and [math]::Abs($s[1] - $length) -lt 0.1 -and $length -gt 60) ($s -join ' to ')
        Push-Part $o 'Undo'; Push-Part $o 'Reset'; $s = (Get-Number $o 'Section start'), (Get-Number $o 'Section end'); Check 'reset brings the usual section back' ($s[0] -eq 0 -and $s[1] -eq 60 -and -not (Get-Part $o 'Reset').Current.IsEnabled) ($s -join ' to ')
        Push-Part $o 'Play the preview'; Start-Sleep 1; Check 'plays again' ((& $moves) -gt 0.002)
        $film = @(& $reads)[0].ProcessId
        Push-Part $o 'Apply'; $t = [Diagnostics.Stopwatch]::StartNew()
        while (($number = Get-Percent $o) -lt 2 -and $t.ElapsedMilliseconds -lt 15000) { Start-Sleep -Milliseconds 50 }
        $busy = $number -ge 2; Shoot $o 'busy'
        Check 'shows how much is converted' ($busy -and (Get-Progress $o).Current.Name -like 'Converting*') "$number %"
        $now = (Get-Progress $o).Current.BoundingRectangle.ToString(); Check 'the block stays in its place' ($place -eq $now) "$place, then $now"
        $o.Process.Refresh(); $a = $o.Process.TotalProcessorTime.TotalMilliseconds; Start-Sleep 2; $o.Process.Refresh()
        $use = ($o.Process.TotalProcessorTime.TotalMilliseconds - $a) / 2000 * 100
        Check 'the moving block costs little' ($use -lt 25) "$([math]::Round($use, 1)) % of one core"
        $child = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($o.Process.Id)" | Where-Object CommandLine -like '* convert *'
        $t = [Diagnostics.Stopwatch]::StartNew(); Push-Part $o 'Cancel'
        $back = Wait-Text $o '*Not on your desktop yet*'; $ms = $t.ElapsedMilliseconds
        Start-Sleep -Milliseconds 200
        Check 'cancel ends the conversion' ($busy -and $back -and $child -and -not (Get-Process -Id $child.ProcessId -ErrorAction Ignore)) "$ms ms"
        Check 'cancel leaves nothing' (@(Get-ChildItem $env:LETTERMURAL_HOME -Filter '*.lpw*').Count -eq 0 -and [Win]::Owner() -eq 0 -and -not (Get-Progress $o))
        $null = Close-Window $o
        Check 'the film ends with the window' ($film -and -not (Get-Process -Id $film -ErrorAction Ignore))
    }

    New-Home 'apply' $file
    $o = Open-Window
    $null = Wait-Text $o '*Not on your desktop yet*'
    [Win]::Size($o.Window, 1180, 1200); Push-Part $o 'Original'; Push-Part $o 'Apply'
    Check 'applies' (Wait-Text $o '*This is on your desktop*' 20000) ((Get-Names $o) -like '*desktop*')
    $made = @(Get-ChildItem $env:LETTERMURAL_HOME -Filter '*.lpw')
    Check 'one wallpaper per screen' ($made.Count -eq $screens -and [Win]::Owner() -ne 0) $made.Count
    $r = $null
    $slider = $o.Root.FindAll('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty), ([Windows.Automation.ControlType]::Slider))) | Where-Object { $_.Current.Name -eq 'Dimming' }
    $null = $slider.TryGetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern, [ref]$r); $r.SetValue(50)
    $changed = Wait-Text $o '*Not on your desktop yet*'
    Push-Part $o 'Apply'
    $again = Wait-Text $o '*This is on your desktop*' 5000
    $same = @(Get-ChildItem $env:LETTERMURAL_HOME -Filter '*.lpw')
    Check 'dimming needs no new conversion' ($changed -and $again -and (Compare-Object $made.Name $same.Name) -eq $null)
    if ($screens -gt 1) {
        Push-Part $o 'Screen 2'; Push-Part $o 'Use on screen 2'; Push-Part $o 'Apply'
        $done = Wait-Text $o '*Screen 2 is off. You see*' 5000; $left = @(Get-ChildItem $env:LETTERMURAL_HOME -Filter '*.lpw').Count
        Check 'a screen that is off is taken from the desktop' ($done -and $left -eq $screens - 1 -and [Win]::Panes() -eq $screens - 1) "$left files, $([Win]::Panes()) windows"
        Push-Part $o 'Use on screen 2'; Push-Part $o 'Apply'
        Check 'and comes back' ((Wait-Text $o '*This is on your desktop*' 20000) -and [Win]::Panes() -eq $screens) "$([Win]::Panes()) windows"
    }
    Push-Part $o 'Settings'; Push-Part $o 'Start with Windows'
    $key = 'HKCU:\Software\Lettermural-Test'
    $entry = (Get-ItemProperty $key).Lettermural
    Push-Part $o 'Start with Windows'
    Check 'start with Windows on and off' ($entry -eq "`"$exe`" start" -and -not (Get-ItemProperty $key).Lettermural) $entry
    Remove-Item $key; Push-Part $o 'Back to home'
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
    Remove-Item Env:LETTERMURAL_HOME, Env:LETTERMURAL_STILL -ErrorAction Ignore
    "$script:failed failed"
}

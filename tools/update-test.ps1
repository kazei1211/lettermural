# Tests the update inside the app with a small stand-in for GitHub on this computer, a copy
# of the program in a scratch folder and settings of its own. Takes about half a minute; a
# test picture is on the desktop for some seconds. -Real also asks the real GitHub.
param([switch]$Real)
. "$PSScriptRoot\window.ps1"
$ErrorActionPreference = 'Stop'
$from = $exe
$dir = "$env:TEMP\lettermural-update-test"; if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
$null = New-Item -ItemType Directory "$dir\web", "$dir\new", "$dir\my folder", "$env:TEMP\lettermural-test" -Force
$exe = "$dir\my folder\lettermural.exe"; Copy-Item $from $exe
$script:failed = 0
$clock = [Diagnostics.Stopwatch]::StartNew()
function Check($name, $ok, $detail = '') { if (-not $ok) { $script:failed++ }; '{0,4:0.0} s {1} {2} {3}' -f $clock.Elapsed.TotalSeconds, $(if ($ok) { 'pass' } else { 'FAIL' }), $name, $detail }
function Get-Mine { @(Get-Process lettermural -ErrorAction SilentlyContinue | Where-Object Path -like "$dir\*") }
function Close-Window($o) { $null = [Win]::PostMessage($o.Window, 0x10, 0, 0); if (-not $o.Process.WaitForExit(5000)) { $o.Process.Kill(); throw 'The window did not end.' } }
function Set-Latest($text) { [IO.File]::WriteAllText("$dir\web\latest", $text) }
function Get-Asked { if (Test-Path "$dir\web\log") { @(Get-Content "$dir\web\log") } }

# The new version: the same program with some bytes more, so that its checksum differs.
$bytes = [IO.File]::ReadAllBytes($exe) + [byte[]](1, 2, 3); [IO.File]::WriteAllBytes("$dir\new\lettermural.exe", $bytes)
'license' > "$dir\new\LICENSE.txt"; 'others' > "$dir\new\THIRD-PARTY.txt"; 'old' > "$dir\my folder\LICENSE.txt"
Compress-Archive "$dir\new\*" "$dir\web\lettermural-9.9.9.zip"
$new = (Get-FileHash "$dir\new\lettermural.exe").Hash; $own = (Get-FileHash $exe).Hash
$good = "$((Get-FileHash "$dir\web\lettermural-9.9.9.zip").Hash.ToLower())  lettermural-9.9.9.zip`n"
[IO.File]::WriteAllText("$dir\web\SHA256SUMS.txt", $good.Replace($good.Substring(0, 8), '00000000'))

$listener = New-Object Net.Sockets.TcpListener ([Net.IPAddress]::Loopback, 0); $listener.Start(); $port = $listener.LocalEndpoint.Port; $listener.Stop()
$server = Start-Job -ArgumentList $port, "$dir\web" {
    param($port, $web)
    $l = New-Object Net.Sockets.TcpListener ([Net.IPAddress]::Loopback, $port); $l.Start(); [IO.File]::WriteAllText("$web\up", $PID)
    while ($true) {
        $c = $l.AcceptTcpClient()
        try {
            $s = $c.GetStream(); $r = New-Object IO.StreamReader $s; $path = ($r.ReadLine() -split ' ')[1]; while ($r.ReadLine()) { }
            Add-Content "$web\log" $path
            $file = "$web\$(Split-Path $path -Leaf)"; $body = [byte[]]@()
            if ($path -like '*/releases/latest') { $head = "302 Found`r`nLocation: $([IO.File]::ReadAllText("$web\latest"))" }
            elseif ($path -like '*/download/v9.9.9/*' -and (Test-Path $file)) { $head = '200 OK'; $body = [IO.File]::ReadAllBytes($file) }
            else { $head = '404 Not Found' }
            $h = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 $head`r`nContent-Length: $($body.Length)`r`nConnection: close`r`n`r`n"); $s.Write($h, 0, $h.Length)
            for ($i = 0; $i -lt $body.Length; $i += 262144) { $s.Write($body, $i, [Math]::Min(262144, $body.Length - $i)); if (Test-Path "$web\slow") { Start-Sleep -Milliseconds 200 } }
        } catch { } finally { $c.Close() }
    }
}
$o = $null
try {
    while (-not (Test-Path "$dir\web\up")) { if ($server.State -ne 'Running') { throw 'No server.' }; Start-Sleep -Milliseconds 50 }
    New-Home 'update' "contrast 1`nsame true"
    $null = & $exe sample "$env:LETTERMURAL_HOME\wall-1-1.lpw" still 640 360 | ForEach-Object { $_ }
    [IO.File]::AppendAllText("$env:LETTERMURAL_HOME\settings.txt", "`ndim 35`nshown-dim 0`nmade x`nfile $env:LETTERMURAL_HOME\wall-1-1.lpw`n")
    $null = Start-Process $exe start -WindowStyle Hidden; Start-Sleep 1; $wall = Get-Mine

    $env:LETTERMURAL_UPDATES = 1; $o = Open-Window; Push-Part $o 'Settings'; Push-Part $o 'Check for updates'
    Check 'no connection' (Wait-Text $o '*cannot be reached*')
    Close-Window $o
    $env:LETTERMURAL_UPDATES = $port; $o = Open-Window; Push-Part $o 'Settings'; Start-Sleep 1
    $loaded = (Get-Process -Id $o.Process.Id, $wall[0].Id).Modules.ModuleName -match 'winhttp'
    Check 'nothing is asked before the click' (-not (Get-Asked) -and -not $loaded) "$loaded"
    $answers = [ordered]@{ "https://github.com/x/releases/tag/v0.0.9" = '*have the newest version*'; "https://github.com/x/releases/tag/v9.9" = '*does not understand*'; "https://github.com/x/releases/tag/v1.2.3/../../evil" = '*does not understand*'; "https://github.com/x/releases/tag/v8.8.8" = '*newer version is there*' }
    foreach ($a in $answers.Keys) { Set-Latest $a; Push-Part $o 'Check for updates'; Check "answer $(($a -split 'releases/')[1])" (Wait-Text $o $answers[$a]) }
    Push-Part $o 'Update to 8.8.8'; Check 'a version without files' (Wait-Text $o '*does not have the files*')
    Close-Window $o

    Set-Latest 'https://github.com/x/releases/tag/v9.9.9'
    $o = Open-Window; Push-Part $o 'Settings'; Push-Part $o 'Check for updates'; Push-Part $o 'Update to 9.9.9'
    Check 'a damaged download changes nothing' ((Wait-Text $o '*damaged, nothing was changed*' 15000) -and (Get-FileHash $exe).Hash -eq $own -and -not (Test-Path "$dir\my folder\lettermural-update"))
    [IO.File]::WriteAllText("$dir\web\SHA256SUMS.txt", $good); 'x' > "$dir\web\slow"
    Push-Part $o 'Update to 9.9.9'; $shown = Wait-Text $o '*Downloading, * %' 8000; Push-Part $o 'Cancel'; Start-Sleep -Milliseconds 500
    Check 'cancel ends the download' ($shown -and (Get-Mine).Count -eq 2 -and (Get-Part $o 'Update to 9.9.9') -and (Get-FileHash $exe).Hash -eq $own) "$((Get-Mine).Count) processes"
    Remove-Item "$dir\web\slow"

    $before = $o.Process; Push-Part $o 'Update to 9.9.9'
    Check 'the old window closes' ($before.WaitForExit(20000) -and $before.ExitCode -eq 0) "code $($before.ExitCode)"
    $t = [Diagnostics.Stopwatch]::StartNew(); $w = 0
    while (-not $w -and $t.ElapsedMilliseconds -lt 10000) { foreach ($p in Get-Mine) { if ($p.Id -ne $wall[0].Id -and [Win]::Find($p.Id) -ne 0) { $w = [Win]::Find($p.Id); break } }; Start-Sleep -Milliseconds 50 }
    Check 'the new one opens' ($w -ne 0) "$($t.ElapsedMilliseconds) ms"
    $o = [pscustomobject]@{ Process = $p; Window = $w; Root = [Windows.Automation.AutomationElement]::FromHandle($w) }
    Check 'and says so' (Wait-Text $o '*Updated to version*')
    Check 'it is the new program' ((Get-FileHash $exe).Hash -eq $new -and (Get-Content "$dir\my folder\LICENSE.txt") -eq 'license')
    $now = @(Get-Mine | Where-Object Id -ne $p.Id)
    Check 'the wallpaper runs again' ($now.Count -eq 1 -and $now[0].Id -ne $wall[0].Id)
    Check 'settings stay' ((Get-Content "$env:LETTERMURAL_HOME\settings.txt") -contains 'dim 35')
    Close-Window $o; $o = Open-Window; Close-Window $o; $o = $null
    Check 'nothing is left over' (((Get-ChildItem "$dir\my folder").Name -join ' ') -eq 'lettermural.exe LICENSE.txt') ((Get-ChildItem "$dir\my folder").Name -join ' ')

    if ($Real) {
        Remove-Item Env:LETTERMURAL_UPDATES
        $say = & $exe update check | ForEach-Object { $_ }; Check 'the real GitHub answers' ("$say" -match '^latest \d+\.\d+\.\d+$') "$say"
        $version = "$say".Split(' ')[1]; $say = & $exe update get $version | ForEach-Object { $_ }
        $sum = (Get-FileHash "$dir\my folder\lettermural-update\lettermural.exe").Hash.ToLower()
        Check 'its download is unpacked' ($say[-1] -eq 'done') "$version $sum"
    }
} finally {
    Get-Mine | Stop-Process -Force
    # Waiting for a call it cannot be stopped as a job, which takes two minutes to notice.
    if (Test-Path "$dir\web\up") { Stop-Process -Id (Get-Content "$dir\web\up") -Force -ErrorAction SilentlyContinue }
    $server | Remove-Job -Force
    Remove-Item Env:LETTERMURAL_UPDATES, Env:LETTERMURAL_HOME -ErrorAction SilentlyContinue
}
"$script:failed failed"; exit $script:failed

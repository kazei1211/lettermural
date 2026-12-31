# Logs clock and power of the graphics card once a second: before, during and
# after playing a wallpaper file. Shows whether it keeps the card awake.
param([Parameter(Mandatory)][string]$File, [int]$Before = 6, [int]$During = 34, [int]$After = 14)
$exe = if ($env:LETTERMURAL_EXE) { $env:LETTERMURAL_EXE } else { Join-Path (Split-Path $PSScriptRoot) 'target\release\lettermural.exe' }
$log = Join-Path $env:TEMP 'lp-clock.txt'
$out = Join-Path $env:TEMP 'lp-run.txt'
$smi = Start-Process nvidia-smi -ArgumentList '--query-gpu=clocks.gr,power.draw,utilization.gpu --format=csv,noheader,nounits -lms 1000' -PassThru -WindowStyle Hidden -RedirectStandardOutput $log
Start-Sleep $Before
$p = Start-Process $exe -ArgumentList "play `"$File`" --seconds $During" -PassThru -WindowStyle Hidden -RedirectStandardOutput $out
$p.WaitForExit()
Start-Sleep $After
Stop-Process -Id $smi.Id
Start-Sleep -Milliseconds 200
"'$File' from second $Before to $($Before + $During): $((Get-Content $out)[-1])"
$all = foreach ($line in Get-Content $log) { $v = $line.Split(','); if ($v.Count -eq 3) { "$($v[0].Trim())/$([math]::Round([double]$v[1]))W" } }
"MHz/W per second: $($all -join ' ')"

# Measures what the wallpaper costs: GPU and CPU time of it and of dwm.exe,
# with runs without it in between. GPU load is converted to the highest clock,
# because the plain percentage is relative to the current one.
# Runs are separated by commas: "none,--kind part,none,--kind all"
param([string]$Runs = 'none,--kind part,none,--kind all', [int]$Seconds = 9)
$exe = Join-Path (Split-Path $PSScriptRoot) 'target\release\letterpane.exe'
$temp = $env:TEMP
$dwm = (Get-Process dwm | Select-Object -First 1).Id
$max = [double](nvidia-smi --query-gpu=clocks.max.gr --format=csv,noheader,nounits)
$cores = [Environment]::ProcessorCount

function Read-Gpu {
    $sum = @{}
    foreach ($c in (Get-Counter "\GPU Engine(*)\Running Time" -ErrorAction SilentlyContinue).CounterSamples) {
        if ($c.InstanceName -match '^pid_(\d+)_.*engtype_3d') { $sum[$Matches[1]] += [double]$c.RawValue }
    }
    @{ At = [Diagnostics.Stopwatch]::GetTimestamp(); Sum = $sum }
}
function Read-Cpu($id) {
    [double](Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$id").PercentProcessorTime
}

$rows = foreach ($run in $Runs.Split(',')) {
    $p = $null
    if ($run -ne 'none') {
        $p = Start-Process $exe -ArgumentList "--seconds $($Seconds + 10) $run" -PassThru -WindowStyle Hidden -RedirectStandardOutput "$temp\lp.txt"
        $null = $p.Handle
        Start-Sleep 6 # the card speeds up for about 4 s when a program starts using it
    }
    $smi = Start-Process nvidia-smi -ArgumentList '--query-gpu=clocks.gr,power.draw --format=csv,noheader,nounits -lms 500' -PassThru -WindowStyle Hidden -RedirectStandardOutput "$temp\smi.txt"
    $dc0 = Read-Cpu $dwm
    $g0 = Read-Gpu
    if ($p) { $p.Refresh(); $c0 = $p.TotalProcessorTime }
    $t0 = Get-Date
    Start-Sleep $Seconds
    if ($p) { $p.Refresh(); $c1 = $p.TotalProcessorTime; $mem = $p.PrivateMemorySize64 / 1MB; $ws = (Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$($p.Id)").WorkingSetPrivate / 1MB }
    $cs = ((Get-Date) - $t0).TotalSeconds
    $g1 = Read-Gpu
    $dc1 = Read-Cpu $dwm
    Stop-Process -Id $smi.Id
    $s = ($g1.At - $g0.At) / [Diagnostics.Stopwatch]::Frequency
    $clock = @(); $watt = @()
    foreach ($line in Get-Content "$temp\smi.txt") {
        $part = $line.Split(',')
        if ($part.Count -eq 2) { $clock += [double]$part[0]; $watt += [double]$part[1] }
    }
    $clock = ($clock | Measure-Object -Average).Average
    $watt = ($watt | Measure-Object -Average).Average
    $own = 0
    if ($p) { $own = ($g1.Sum["$($p.Id)"] - $g0.Sum["$($p.Id)"]) / 1e5 / $s }
    $d = ($g1.Sum["$dwm"] - $g0.Sum["$dwm"]) / 1e5 / $s
    $all = 0
    foreach ($k in $g1.Sum.Keys) { $x = $g1.Sum[$k] - $g0.Sum[$k]; if ($x -gt 0) { $all += $x / 1e5 / $s } }
    $note = ''; $cpu = ''
    if ($p) {
        $p.WaitForExit()
        $note = (Get-Content "$temp\lp.txt")[-1]
        $cpu = '{0:n3}' -f (($c1 - $c0).TotalSeconds / $cs / $cores * 100)
    } else { $mem = 0; $ws = 0 }
    [pscustomobject]@{
        Run = $run; OwnGpu = '{0:n2}' -f $own; DwmGpu = '{0:n2}' -f $d; AllGpu = '{0:n1}' -f $all
        MHz = '{0:n0}' -f $clock; OwnAtMax = '{0:n3}' -f ($own * $clock / $max); DwmAtMax = '{0:n3}' -f ($d * $clock / $max)
        Watt = '{0:n1}' -f $watt; OwnCpu = $cpu; DwmCpu = '{0:n3}' -f (($dc1 - $dc0) / 1e5 / $s / $cores)
        CommitMB = '{0:n1}' -f $mem; TaskManagerMB = '{0:n1}' -f $ws; Note = $note
    }
}
$rows | ConvertTo-Csv -NoTypeInformation | ForEach-Object { $_.Replace([string][char]34, "") }

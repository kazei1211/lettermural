# Measures what the wallpaper costs: GPU and CPU time of it and of dwm.exe,
# with runs without it in between. GPU load is converted to the highest clock,
# because the plain percentage is relative to the current one.
# Runs are separated by commas: none, or all, part or still with an optional
# number of frames per second. -Cover also draws where windows cover the screen.
param([string]$Runs = 'none,part,none,all', [int]$Seconds = 9, [switch]$Cover)
$exe = if ($env:LETTERMURAL_EXE) { $env:LETTERMURAL_EXE } else { Join-Path (Split-Path $PSScriptRoot) 'target\release\lettermural.exe' }
$temp = $env:TEMP
$dwm = (Get-Process dwm | Select-Object -First 1).Id
$max = [double](nvidia-smi --query-gpu=clocks.max.gr --format=csv,noheader,nounits)
$cores = [Environment]::ProcessorCount

# Busy time per graphics engine; values of programs that just ended are invalid.
function Read-Gpu {
    $time = @{}
    foreach ($c in (Get-Counter '\GPU Engine(*)\Running Time' -ErrorAction SilentlyContinue).CounterSamples) {
        if ($c.Status -eq 0 -and $c.InstanceName -like 'pid_*engtype_3d') { $time[$c.InstanceName] = [double]$c.RawValue }
    }
    @{ At = [Diagnostics.Stopwatch]::GetTimestamp() / [Diagnostics.Stopwatch]::Frequency; Time = $time }
}
# Percent of the time an engine was busy, over all programs or one.
function Get-Load($from, $to, $id = '*') {
    $both = @($to.Time.Keys | Where-Object { $_ -like "pid_$($id)_*" -and $from.Time.ContainsKey($_) })
    if (-not $both) { throw "No graphics counter for program $id." }
    $sum = 0
    foreach ($k in $both) { $sum += $to.Time[$k] - $from.Time[$k] }
    $sum / 1e5 / ($to.At - $from.At)
}
function Read-Cpu($id) {
    [double](Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$id").PercentProcessorTime
}

# One made-up wallpaper per screen.
function New-Files($kind, $fps) {
    $i = 0
    (& $exe screens | ForEach-Object {
        $file = "$temp\lp-$kind-$fps-$i.lpw"; $i++
        $size = $_.Split(' ')
        & $exe sample $file $kind $size[0] $size[1] $fps | Out-Null
        "`"$file`""
    }) -join ' '
}

$header = $null
foreach ($run in $Runs.Split(',')) {
    $p = $null
    if ($run -ne 'none') {
        $kind, $fps = "$run 15".Split(' ')
        $files = New-Files $kind @($fps)[0]
        $more = if ($Cover) { '--ignore-cover' }
        $p = Start-Process $exe -ArgumentList "play $files --seconds $($Seconds + 16) $more" -PassThru -WindowStyle Hidden -RedirectStandardOutput "$temp\lp.txt"
        $null = $p.Handle
        Start-Sleep 6 # the card speeds up for about 4 s when a program starts using it
    }
    $smi = Start-Process nvidia-smi -ArgumentList '--query-gpu=clocks.gr,power.draw --format=csv,noheader,nounits -lms 500' -PassThru -WindowStyle Hidden -RedirectStandardOutput "$temp\smi.txt"
    $dc0 = Read-Cpu $dwm
    $g0 = Read-Gpu
    if ($p) { $p.Refresh(); $c0 = $p.TotalProcessorTime }
    $t0 = Get-Date
    # Waits for the whole time and gives the average processor clock in percent of the
    # base clock: at a low clock the same work takes a larger share of the time.
    $speed = (Get-Counter '\Processor Information(_Total)\% Processor Performance' -SampleInterval $Seconds -MaxSamples 1).CounterSamples[0].CookedValue
    if ($p) { $p.Refresh(); $c1 = $p.TotalProcessorTime; $mem = $p.PrivateMemorySize64 / 1MB; $ws = (Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$($p.Id)").WorkingSetPrivate / 1MB }
    $cs = ((Get-Date) - $t0).TotalSeconds
    $g1 = Read-Gpu
    $dc1 = Read-Cpu $dwm
    Stop-Process -Id $smi.Id
    if ($p -and $p.HasExited) { throw 'Lettermural ended before the last reading.' }
    $s = $g1.At - $g0.At
    # Takes the numbers only: the file can hold stray characters and a half-written last line.
    $text = [string](Get-Content "$temp\smi.txt" -Raw)
    $clock = @(); $watt = @()
    foreach ($m in [regex]::Matches($text, '(\d+), (\d+\.\d\d)(?=\s)')) {
        $clock += [double]$m.Groups[1].Value; $watt += [double]$m.Groups[2].Value
    }
    if (-not $clock) { throw 'nvidia-smi gave no clock values.' }
    $clock = ($clock | Measure-Object -Average).Average
    $watt = ($watt | Measure-Object -Average).Average
    $own = 0
    if ($p) { $own = Get-Load $g0 $g1 $p.Id }
    $d = Get-Load $g0 $g1 $dwm
    $all = Get-Load $g0 $g1
    $note = ''; $cpu = ''
    if ($p) {
        $p.WaitForExit()
        $note = (Get-Content "$temp\lp.txt")[-1]
        $cpu = '{0:n3}' -f (($c1 - $c0).TotalSeconds / $cs / $cores * 100)
    } else { $mem = 0; $ws = 0 }
    $row = [pscustomobject]@{
        Run = $run; OwnGpu = '{0:n2}' -f $own; DwmGpu = '{0:n2}' -f $d; AllGpu = '{0:n1}' -f $all
        MHz = '{0:n0}' -f $clock; OwnAtMax = '{0:n3}' -f ($own * $clock / $max); DwmAtMax = '{0:n3}' -f ($d * $clock / $max)
        Watt = '{0:n1}' -f $watt; OwnCpu = $cpu; DwmCpu = '{0:n3}' -f (($dc1 - $dc0) / 1e5 / $s / $cores)
        CpuClock = '{0:n0}' -f $speed; CommitMB = '{0:n1}' -f $mem; TaskManagerMB = '{0:n1}' -f $ws; Note = $note
    }
    # One line at a time, so a later fault does not lose earlier results.
    $csv = $row | ConvertTo-Csv -NoTypeInformation | ForEach-Object { $_.Replace([string][char]34, '') }
    if (-not $header) { $header = $csv[0]; $header }
    $csv[1]
}

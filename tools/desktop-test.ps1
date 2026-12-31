# The deciding test: shows the empty desktop, measures the visible wallpaper
# and brings the windows back. Takes about two minutes, hands off meanwhile.
if (Get-Process wallpaper64, wallpaper32 -ErrorAction SilentlyContinue) {
    'Wallpaper Engine is running. Quit it from its tray icon first, then start this again.'
    exit 1
}
$result = Join-Path (Split-Path $PSScriptRoot) "target\desktop-test-$(Get-Date -Format HHmmss).csv"
'The desktop will show in 5 seconds. Please do not touch mouse or keyboard for about two minutes.'
Start-Sleep 5
$shell = New-Object -ComObject Shell.Application
$shell.MinimizeAll()
try {
    Start-Sleep 6 # let the minimizing settle
    & (Join-Path $PSScriptRoot 'measure.ps1') -Seconds 6 -Runs 'none,--kind part,none,--kind all,none,--kind all --fps 10,none' |
        ForEach-Object { Add-Content $result $_ -Encoding utf8 }
} finally {
    $shell.UndoMinimizeALL()
}
Get-Content $result
"Saved to $result"

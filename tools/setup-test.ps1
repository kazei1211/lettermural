# Installs, updates and uninstalls what release.ps1 built, into a scratch folder, with
# settings of its own. The Start menu entry and the entry in Windows' list of programs are
# real for some seconds, so it refuses to run if Lettermural is installed.
$ErrorActionPreference = 'Stop'
$out = "$(Split-Path $PSScriptRoot)\target\release-files"
$setup = (Get-ChildItem "$out\*-setup.exe").FullName
$list = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{6E0B5E0B-7B0A-4C39-9E2D-3F6E3B0E9A41}_is1'
$menu = "$([Environment]::GetFolderPath('Programs'))\Lettermural.lnk"
$run = 'HKCU:\Software\Lettermural-Test'
if ((Test-Path $list) -or (Test-Path $menu)) { throw 'Lettermural is installed here, this test would remove it.' }
$dir = "$env:TEMP\lettermural-setup-test"; if (Test-Path $dir) { Remove-Item -Recurse $dir }
$env:LETTERMURAL_HOME = "$dir\home"; $app = "$dir\app"; $null = New-Item -ItemType Directory "$dir\home"
$script:failed = 0
function Check($name, $ok, $detail = '') { if (-not $ok) { $script:failed++ }; '{0} {1} {2}' -f $(if ($ok) { 'pass' } else { 'FAIL' }), $name, $detail }
function Start-And($file, $arguments) { $p = Start-Process $file $arguments -PassThru -WindowStyle Hidden; if (-not $p.WaitForExit(60000)) { $p.Kill(); throw "$file does not end." }; $p.ExitCode }
function Get-Mine { @(Get-Process lettermural -ErrorAction SilentlyContinue | Where-Object Path -eq "$app\lettermural.exe") }
function Install { Start-And $setup "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$app`"" }
function Uninstall { $code = Start-And "$app\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'; for ($i = 0; $i -lt 50 -and (Test-Path $app); $i++) { Start-Sleep -Milliseconds 100 }; $code }
try {
    $code = Install
    Check 'installs' ($code -eq 0 -and (Test-Path "$app\lettermural.exe") -and (Test-Path "$app\THIRD-PARTY.txt") -and (Test-Path "$app\LICENSE.txt")) "code $code"
    Check 'is the published program' ((Get-FileHash "$app\lettermural.exe").Hash -eq (Get-FileHash "$out\lettermural.exe").Hash)
    Check 'Start menu and list of programs' ((Test-Path $menu) -and (Test-Path $list))

    # A wallpaper that plays, with start with Windows on, and a file that is not ours.
    $null = & "$app\lettermural.exe" sample "$dir\home\wall-1-1.lpw" still 640 360 | ForEach-Object { $_ }
    [IO.File]::WriteAllText("$dir\home\settings.txt", "made x`nfile $dir\home\wall-1-1.lpw`n")
    [IO.File]::WriteAllText("$dir\home\mine.txt", 'keep')
    $null = New-Item $run -Force; Set-ItemProperty $run Lettermural 'test'
    $null = Start-Process "$app\lettermural.exe" start -WindowStyle Hidden; Start-Sleep 2
    $first = Get-Mine
    Check 'wallpaper plays' ($first.Count -eq 1)
    Check 'quit ends it' ((Start-And "$app\lettermural.exe" 'quit') -eq 0 -and (Get-Mine).Count -eq 0)
    Check 'quit without a wallpaper' ((Start-And "$app\lettermural.exe" 'quit') -eq 0)
    $code = Install
    Check 'installs over itself, settings stay' ($code -eq 0 -and (Test-Path "$dir\home\settings.txt")) "code $code"

    $null = Start-Process "$app\lettermural.exe" start -WindowStyle Hidden; Start-Sleep 2
    $code = Uninstall
    Check 'uninstalls while the wallpaper plays' ($code -eq 0 -and -not (Test-Path $app) -and (Get-Mine).Count -eq 0) "code $code"
    Check 'nothing left in Windows' (-not (Test-Path $menu) -and -not (Test-Path $list) -and $null -eq (Get-ItemProperty $run).Lettermural)
    Check 'settings and wallpapers stay without a yes' ((Test-Path "$dir\home\settings.txt") -and (Test-Path "$dir\home\wall-1-1.lpw"))

    $code = Start-And "$out\lettermural.exe" 'remove --all'
    Check 'remove --all deletes only our files' ($code -eq 0 -and ((Get-ChildItem "$dir\home").Name -join ' ') -eq 'mine.txt') ((Get-ChildItem "$dir\home").Name -join ' ')
} finally {
    Get-Mine | Stop-Process -Force
    if (Test-Path "$app\unins000.exe") { $null = Uninstall }
    if (Test-Path $run) { Remove-Item $run }
    Remove-Item Env:LETTERMURAL_HOME
}
"$script:failed failed"; exit $script:failed

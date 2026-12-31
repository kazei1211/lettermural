# Builds into target\release-files. Published are the installer, the zip and the checksums.
# Needs Inno Setup 6.
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot; Set-Location $repo
$iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 is missing.' }
$out = "$repo\target\release-files"
if (Test-Path $out) { Remove-Item "$out\*" } else { $null = New-Item -ItemType Directory $out }
$triple = 'x86_64-pc-windows-msvc'

# Without this the program holds the paths of this PC, with the name of the user.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$rust = & rustc --print sysroot
$flags = "'--remap-path-prefix=$repo=.'", "'--remap-path-prefix=$cargo=cargo'", "'--remap-path-prefix=$rust=rust'", "'-Clink-arg=/PDBALTPATH:%_PDB%'"
& cargo --config "target.$triple.rustflags=[$($flags -join ',')]" build --release --locked --target-dir "$repo\target\publish" -j 8
if ($LASTEXITCODE) { throw 'The build failed.' }
Copy-Item "$repo\target\publish\release\lettermural.exe" $out
$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes("$out\lettermural.exe"))
foreach ($name in $env:USERNAME, $repo) { if ($text.IndexOf($name, [StringComparison]::OrdinalIgnoreCase) -ge 0 -or $text.Replace("`0", '').IndexOf($name, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "The program contains '$name'." } }

# The license texts of everything that is linked in, each text once.
$meta = & cargo metadata --format-version 1 --locked --filter-platform $triple | Out-String | ConvertFrom-Json
$used = & cargo tree --target $triple -e normal --prefix none -f '{p}' | ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique
$texts = [ordered]@{}; $none = @()
foreach ($p in $meta.packages | Where-Object { $_.name -ne 'lettermural' -and "$($_.name) v$($_.version)" -in $used }) {
    $label = "$($p.name) $($p.version) ($($p.license))"
    $files = Get-ChildItem (Split-Path $p.manifest_path) -File | Where-Object Name -Match '^(licen[sc]e|copying|copyright|notice|unlicense)'
    if (-not $files) { $none += $label + ' ' + $p.repository }
    foreach ($f in $files) { $t = [IO.File]::ReadAllText($f.FullName).Replace("`r", '').Trim(); if (-not $texts.Contains($t)) { $texts[$t] = @() }; $texts[$t] += $label }
}
$line = '=' * 78
$all = @("Lettermural contains the libraries below. Its own license is GPL-3.0-only, under which Slint is used too.", '', 'Without a license file of their own:') + $none
foreach ($t in $texts.Keys) { $all += '', $line, ($texts[$t] -join "`n"), $line, $t }
$all += '', $line, "Rust standard library (MIT OR Apache-2.0), https://www.rust-lang.org", $line
[IO.File]::WriteAllText("$out\THIRD-PARTY.txt", ($all -join "`n") + "`n")

$version = ($meta.packages | Where-Object name -eq 'lettermural').version
& $iscc /Q "/DVersion=$version" "/DRepo=$repo" "/DOut=$out" "$PSScriptRoot\setup.iss"
if ($LASTEXITCODE) { throw 'The installer failed.' }
Copy-Item "$repo\LICENSE" "$out\LICENSE.txt"
Compress-Archive "$out\lettermural.exe", "$out\LICENSE.txt", "$out\THIRD-PARTY.txt" "$out\lettermural-$version.zip"
$sums = Get-ChildItem "$out\lettermural-*", "$out\lettermural.exe" -File | ForEach-Object { "$((Get-FileHash $_.FullName).Hash.ToLower())  $($_.Name)" }
[IO.File]::WriteAllText("$out\SHA256SUMS.txt", ($sums -join "`n") + "`n")
Get-ChildItem $out | ForEach-Object { '{0,10:N1} KB  {1}' -f ($_.Length / 1KB), $_.Name }

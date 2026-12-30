# Installs Sprout, passes it a link and uninstalls it again. For CI only, since
# this changes the Nexus Mods links of whoever runs it.
param([Parameter(Mandatory)] [string] $Installer)
$ErrorActionPreference = "Stop"

function Wait-Until([string] $What, [scriptblock] $Condition) {
    foreach ($i in 1..60) {
        if (& $Condition) { Write-Host "ok: $What"; return }
        Start-Sleep -Milliseconds 500
    }
    throw "Failed: $What"
}

$folder = "$env:LOCALAPPDATA\Programs\Sprout"
$exe = "$folder\sprout.exe"
$key = "HKCU:\Software\Classes\nxm"

Start-Process $Installer -ArgumentList "/S" -Wait
Wait-Until "installs" { Test-Path $exe }

$first = Start-Process $exe -PassThru
Wait-Until "waits for links" { Test-Path "$env:LOCALAPPDATA\.sprout\links-address" }

$link = "nxm://stardewvalley/mods/1/files/2?key=k&expires=9"
$second = Start-Process $exe -ArgumentList $link -PassThru
Wait-Until "passes a link on" { $second.HasExited }

# The same as the button in the settings does.
New-Item "$key\shell\open\command" -Force -Value "`"$exe`" `"%1`"" | Out-Null
New-ItemProperty $key "URL Protocol" -Value "" | Out-Null

if ($first.HasExited) { throw "Failed: the first Sprout stays open" }
Stop-Process -Id $first.Id
$first.WaitForExit()

Start-Process "$folder\uninstall.exe" -ArgumentList "/S" -Wait
Wait-Until "uninstalls" { -not (Test-Path $exe) }
Wait-Until "gives the links back" { -not (Test-Path $key) }

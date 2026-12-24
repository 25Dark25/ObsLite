# Installs, upgrades and uninstalls the MSI for the current user, checking files, shortcuts and
# clean-up at each step. Run by CI; also safe to run by hand (it uninstalls what it installed).
#   installer/test.ps1 -Msi tinycorder.msi -UpgradeMsi tinycorder-newer.msi -FormerMsi obs-lite-1.2.0-windows-x64.msi
param(
    [Parameter(Mandatory)] [string] $Msi,
    # The same installer with a higher version, to check that an upgrade keeps the choices.
    [Parameter(Mandatory)] [string] $UpgradeMsi,
    # The last installer with the application's former name, obs-lite, to check that this one replaces it.
    [Parameter(Mandatory)] [string] $FormerMsi
)
$ErrorActionPreference = 'Stop'

$installDir = Join-Path $env:LOCALAPPDATA 'Programs\tinycorder'
$startMenu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Tinycorder.lnk'
$desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Tinycorder.lnk'
$exe = Join-Path $installDir 'tinycorder.exe'
$formerDir = Join-Path $env:LOCALAPPDATA 'Programs\obs-lite'

function Msiexec([string[]] $arguments) {
    $log = Join-Path $env:TEMP 'tinycorder-msi.log'
    $p = Start-Process msiexec.exe -ArgumentList ($arguments + @('/qn', '/l*v', "`"$log`"")) -Wait -PassThru
    if ($p.ExitCode -ne 0) {
        Get-Content $log -Tail 40
        throw "msiexec $arguments failed with exit code $($p.ExitCode)"
    }
}

function Check([bool] $ok, [string] $what) {
    if (-not $ok) { throw "FAILED: $what" }
    "ok: $what"
}

function ShortcutTarget([string] $path) {
    (New-Object -ComObject WScript.Shell).CreateShortcut($path).TargetPath
}

# What Settings › Apps lists: per-user MSI products are registered under the user's SID.
function Installed {
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    Get-ChildItem "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\$sid\Products" -ErrorAction SilentlyContinue |
        ForEach-Object { Get-Item (Join-Path $_.PSPath 'InstallProperties') -ErrorAction SilentlyContinue } |
        Where-Object { $_.GetValue('DisplayName') -in 'Tinycorder', 'Obs Lite' }
}

function CheckRemoved {
    Check (-not (Test-Path $installDir)) 'install folder removed'
    Check (-not (Test-Path $formerDir)) 'no folder with the former name left'
    Check (-not (Test-Path $startMenu)) 'Start menu shortcut removed'
    Check (-not (Test-Path $desktop)) 'no desktop shortcut left'
    Check (-not (Installed)) 'no entry left in Installed apps'
    Check (-not (Test-Path 'HKCU:\Software\tinycorder\Installer')) 'installer registry key removed'
}

Check (-not (Installed)) 'Tinycorder is not installed before the test'

# 1. Default install: Start menu only.
Msiexec @('/i', "`"$Msi`"")
foreach ($file in 'tinycorder.exe', 'LICENSE.txt', 'THIRD-PARTY-LICENSES.html') {
    Check (Test-Path (Join-Path $installDir $file)) "$file installed"
}
Check ((ShortcutTarget $startMenu) -eq $exe) 'Start menu shortcut "Tinycorder" points to tinycorder.exe'
Check (-not (Test-Path $desktop)) 'no desktop shortcut by default'
$entry = Installed
Check ($null -ne $entry) 'listed in Installed apps as "Tinycorder"'
Check ($entry.GetValue('InstallLocation') -eq "$installDir\") 'Installed apps entry has the install folder'
$icon = Get-ChildItem 'HKCU:\Software\Microsoft\Installer\Products' |
    Where-Object { $_.GetValue('ProductName') -eq 'Tinycorder' } | ForEach-Object { $_.GetValue('ProductIcon') }
Check ([bool] $icon -and (Test-Path $icon)) 'Installed apps entry has the tinycorder icon'
Msiexec @('/x', "`"$Msi`"")
CheckRemoved

# 2. Desktop shortcut chosen; an upgrade keeps it without being asked again.
Msiexec @('/i', "`"$Msi`"", 'DESKTOPSHORTCUT=1')
Check ((ShortcutTarget $desktop) -eq $exe) 'desktop shortcut "Tinycorder" points to tinycorder.exe'
$before = (Installed).GetValue('DisplayVersion')
Msiexec @('/i', "`"$UpgradeMsi`"")
$after = Installed
Check (@($after).Count -eq 1 -and $after.GetValue('DisplayVersion') -ne $before) "upgraded in place ($before -> $($after.GetValue('DisplayVersion')))"
Check ((ShortcutTarget $desktop) -eq $exe) 'desktop shortcut kept by the upgrade'
Check ((ShortcutTarget $startMenu) -eq $exe) 'Start menu shortcut kept by the upgrade'
Msiexec @('/x', "`"$UpgradeMsi`"")
CheckRemoved

# 3. Updating a copy with the former name replaces it. Its executable's name stays, for shortcuts
# pinned to the taskbar, until the application is uninstalled.
Msiexec @('/i', "`"$FormerMsi`"", 'DESKTOPSHORTCUT=1')
Check (Test-Path "$formerDir\obs-lite.exe") 'the version with the former name is installed'
foreach ($step in $Msi, $UpgradeMsi) {
    Msiexec @('/i', "`"$step`"")
    $entry = @(Installed)
    Check ($entry.Count -eq 1 -and $entry[0].GetValue('DisplayName') -eq 'Tinycorder') 'replaced: one entry in Installed apps, "Tinycorder"'
    Check ((ShortcutTarget $desktop) -eq $exe) 'desktop shortcut kept, with the new name'
    Check ((ShortcutTarget $startMenu) -eq $exe) 'Start menu shortcut with the new name'
    foreach ($shortcut in $startMenu, $desktop) {
        Check (-not (Test-Path (Join-Path (Split-Path $shortcut) 'Obs Lite.lnk'))) 'no shortcut with the former name'
    }
    Check ((Get-FileHash "$formerDir\obs-lite.exe").Hash -eq (Get-FileHash $exe).Hash) 'obs-lite.exe is the new program'
    Check (@(Get-ChildItem $formerDir).Count -eq 1) 'nothing else in the former folder'
    Check (-not (Test-Path 'HKCU:\Software\obs-lite\Installer')) 'registry key of the former name removed'
}
Msiexec @('/x', "`"$UpgradeMsi`"")
CheckRemoved

# Installs, updates and removes the app on a GitHub runner and checks that the
# data folder (tags and memos) survives every step.
# SPEC-20261227-windows-installer. Each check prints "CHECK <name>: ok".
#
# Refuses to run anywhere else: it uses the real data folder of the current user
# and its last step makes an unprotected uninstaller delete that folder. This
# script itself deletes nothing.
#
# Runs on PowerShell 7. Keep this file ASCII only, like measure-idle.ps1.
#
# Exit code 0: every check passed. Exit code 1: "CHECK FAILED <name>: <reason>".

param(
    # The installer to hand out: <app name>_<version>_x64-setup.exe
    [Parameter(Mandatory = $true)][string]$Installer,
    # The same app as a lower version and without installerHooks.
    [Parameter(Mandatory = $true)][string]$UnprotectedInstaller,
    # The script tauri-cli generated for makensis (target/release/nsis/x64).
    [Parameter(Mandatory = $true)][string]$InstallerScript,
    [Parameter(Mandatory = $true)][string]$ConfigFile
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

$SizeLimit = 15000000
$SetupTimeoutSeconds = 180
$ReadyTimeoutSeconds = 60
$BackupTimeoutSeconds = 60
$CloseTimeoutSeconds = 30
# "Abort" in .onInit ends a silent NSIS installer with this code.
$RefusedExitCode = 2

$CspOffTitle = 'file-tidy-csp-off'
$WebViewFolder = 'EBWebView' # WebView2 changes it on its own
$UninstallKeys = 'Software\Microsoft\Windows\CurrentVersion\Uninstall'

$CurrentCheck = 'setup'

function Invoke-Check([string]$Name, [scriptblock]$Body) {
    $script:CurrentCheck = $Name
    [void](& $Body)
    Write-Host "CHECK ${Name}: ok"
}

function Read-SetupName([string]$Path) {
    $name = [System.IO.Path]::GetFileName($Path)
    if ($name -cnotmatch '^(?<app>.+)_(?<version>\d+\.\d+\.\d+)_x64-setup\.exe$') {
        throw "'$name' is not named <app name>_<version>_x64-setup.exe"
    }
    if ($Matches['app'] -cne $AppName) { throw "'$name' does not start with the productName '$AppName'" }
    return $Matches['version']
}

function Read-Latin1([string]$Path) {
    return [System.Text.Encoding]::Latin1.GetString([System.IO.File]::ReadAllBytes($Path))
}

# Runs an installer or uninstaller and returns its exit code. The arguments are
# one string because NSIS takes everything after _?= as the path, without quotes.
function Invoke-Setup([string]$Exe, [string]$Arguments) {
    $name = [System.IO.Path]::GetFileName($Exe)
    Write-Host "run: $name $Arguments"
    $info = [System.Diagnostics.ProcessStartInfo]::new($Exe)
    $info.UseShellExecute = $false
    $info.Arguments = $Arguments
    $process = [System.Diagnostics.Process]::Start($info)
    try {
        if (-not $process.WaitForExit($SetupTimeoutSeconds * 1000)) {
            $process.Kill($true)
            throw "'$name $Arguments' did not finish in $SetupTimeoutSeconds s; it may be waiting behind a message box"
        }
        return $process.ExitCode
    } finally {
        $process.Dispose()
    }
}

# The uninstall information of the current user, or $null.
function Get-Registration {
    $key = Get-Item -LiteralPath "HKCU:\$UninstallKeys\$AppName" -ErrorAction SilentlyContinue
    if ($null -eq $key) { return $null }
    $found = [pscustomobject]@{
        Version = [string]$key.GetValue('DisplayVersion')
        Location = ([string]$key.GetValue('InstallLocation')).Trim('"')
        Uninstaller = ([string]$key.GetValue('UninstallString')).Trim('"')
    }
    # The next installer or uninstaller replaces or deletes this key.
    $key.Dispose()
    return $found
}

function Confirm-Installed([string]$Version) {
    $found = Get-Registration
    if ($null -eq $found) { throw "no uninstall information for '$AppName' in HKCU" }
    if ($found.Version -cne $Version) { throw "installed version: expected '$Version', found '$($found.Version)'" }
    if ($found.Location -ine $InstallFolder) { throw "install folder: expected '$InstallFolder', found '$($found.Location)'" }
    if ($found.Uninstaller -ine $UninstallExe) { throw "uninstaller: expected '$UninstallExe', found '$($found.Uninstaller)'" }
    foreach ($file in $AppExe, $UninstallExe) {
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "'$file' was not installed" }
    }
}

function Install-App([string]$Setup, [string]$Version) {
    $started = [datetime]::UtcNow
    $code = Invoke-Setup $Setup '/S'
    if ($code -ne 0) { throw "install of ${Version}: expected exit code 0, found $code" }
    Confirm-Installed $Version
    # Every installation writes a new uninstaller, also over the same version.
    $written = [System.IO.File]::GetLastWriteTimeUtc($UninstallExe)
    if ($written -lt $started) {
        throw "install of $Version did nothing: uninstall.exe is from $($written.ToString('o')), the installer started at $($started.ToString('o'))"
    }
}

# An uninstaller copies itself to the temp folder and returns at once. With _?=
# it runs in place, so its end can be awaited, but it cannot delete itself. The
# uninstall.exe that stays behind is replaced by the next installation.
function Uninstall-App([string]$Switches) {
    $code = Invoke-Setup $UninstallExe "$Switches _?=$InstallFolder"
    if ($code -ne 0) { throw "uninstall with '$Switches': expected exit code 0, found $code" }
    if ($null -ne (Get-Registration)) { throw "uninstall with '$Switches' did nothing: the uninstall information is still in HKCU" }
    if (Test-Path -LiteralPath $AppExe) { throw "uninstall with '$Switches' did nothing: '$AppExe' is still there" }
}

# Relative path and SHA-256 of every file in the data folder, except WebView2's.
function Get-DataFiles {
    $files = [ordered]@{}
    if (-not (Test-Path -LiteralPath $DataFolder -PathType Container)) { return $files }
    $items = Get-ChildItem -LiteralPath $DataFolder -Force |
        Where-Object { $_.Name -ine $WebViewFolder } |
        ForEach-Object { if ($_.PSIsContainer) { Get-ChildItem -LiteralPath $_.FullName -Recurse -Force -File } else { $_ } }
    foreach ($item in @($items | Sort-Object -Property FullName)) {
        $name = [System.IO.Path]::GetRelativePath($DataFolder, $item.FullName)
        $files[$name] = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash
    }
    return $files
}

function Confirm-DataKept($Before) {
    if ($Before.Count -eq 0) { throw 'there is nothing to compare' }
    $after = Get-DataFiles
    $changes = @(
        foreach ($name in $Before.Keys) {
            if (-not $after.Contains($name)) {
                "missing: $name"
            } elseif ($after[$name] -cne $Before[$name]) {
                "changed: $name (expected $($Before[$name]), found $($after[$name]))"
            }
        }
        foreach ($name in $after.Keys) {
            if (-not $Before.Contains($name)) { "new: $name" }
        }
    )
    if ($changes.Count -gt 0) { throw "the data folder is not the same; $($changes -join '; ')" }
    Write-Host "data folder: $($after.Count) files are the same"
}

# Waits until the first backup is written and nothing changes for two seconds.
# The window can be ready while the backup is still running.
function Wait-Backup {
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $last = ''
    while ($true) {
        $names = @()
        $state = ''
        foreach ($item in @(Get-ChildItem -LiteralPath $DataFolder -Force -File)) {
            $names += $item.Name
            $state += "$($item.Name)|$($item.Length)|$($item.LastWriteTimeUtc.Ticks);"
        }
        $done = ($names -contains 'meta.db') -and ($names -contains 'meta-backup.db')
        if ($done -and $state -ceq $last) { return }
        if ($clock.Elapsed.TotalSeconds -ge $BackupTimeoutSeconds) {
            throw "no finished meta.db and meta-backup.db after $BackupTimeoutSeconds s (found: $($names -join ', '))"
        }
        $last = $state
        Start-Sleep -Seconds 2
    }
}

# WebView2 processes can outlive the window for a moment and keep files open.
function Wait-WebViewGone {
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $left = @(Get-CimInstance -ClassName Win32_Process -Filter "Name = 'msedgewebview2.exe'" |
            Where-Object { ([string]$_.CommandLine).Contains($Identifier) })
        if ($left.Count -eq 0) { return }
        if ($clock.Elapsed.TotalSeconds -ge $CloseTimeoutSeconds) {
            throw "$($left.Count) WebView2 process(es) of the app are still running $CloseTimeoutSeconds s after it closed"
        }
        Start-Sleep -Milliseconds 200
    }
}

# Starts the installed app, waits for the title that it only shows after it
# opened the DB, and closes the window. Both installers hold the same program,
# so the version in the title is always the new one.
function Invoke-App([switch]$WaitForBackup) {
    $readyTitle = "$AppName $NewVersion"
    $process = [System.Diagnostics.Process]::Start([System.Diagnostics.ProcessStartInfo]::new($AppExe))
    try {
        $clock = [System.Diagnostics.Stopwatch]::StartNew()
        while ($true) {
            if ($process.HasExited) { throw "the app exited before its window was ready (exit code $($process.ExitCode))" }
            $process.Refresh()
            $title = [string]$process.MainWindowTitle
            if ($title -ceq $CspOffTitle) { throw 'the inline script was not blocked by the CSP' }
            if ($title -ceq $readyTitle) { break }
            if ($clock.Elapsed.TotalSeconds -ge $ReadyTimeoutSeconds) {
                throw "window title after $ReadyTimeoutSeconds s: expected '$readyTitle', found '$title'"
            }
            Start-Sleep -Milliseconds 100
        }
        if ($WaitForBackup) { Wait-Backup }
        if (-not $process.CloseMainWindow()) { throw 'the app window did not take the request to close' }
        if (-not $process.WaitForExit($CloseTimeoutSeconds * 1000)) {
            throw "the app is still running $CloseTimeoutSeconds s after its window was closed"
        }
    } finally {
        if (-not $process.HasExited) { $process.Kill($true) }
        $process.Dispose()
    }
    Wait-WebViewGone
}

$exitCode = 1
try {
    if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
        throw 'this script only runs on a GitHub-hosted runner; it would delete the tags and memos of a real PC'
    }

    $Installer = (Resolve-Path -LiteralPath $Installer).ProviderPath
    $UnprotectedInstaller = (Resolve-Path -LiteralPath $UnprotectedInstaller).ProviderPath
    $config = Get-Content -Raw -LiteralPath $ConfigFile -Encoding utf8 | ConvertFrom-Json
    $AppName = [string]$config.productName
    $Identifier = [string]$config.identifier
    if ($AppName -eq '' -or $Identifier -eq '') { throw "no productName or identifier in '$ConfigFile'" }
    $NewVersion = Read-SetupName $Installer
    $OldVersion = Read-SetupName $UnprotectedInstaller
    if ([version]$OldVersion -ge [version]$NewVersion) { throw "$OldVersion is not lower than $NewVersion" }

    $localAppData = [System.Environment]::GetFolderPath('LocalApplicationData')
    if ($localAppData -eq '') { throw 'the LocalAppData folder is unknown' }
    $DataFolder = Join-Path $localAppData $Identifier
    $InstallFolder = Join-Path $localAppData $AppName
    $AppExe = Join-Path $InstallFolder 'file-tidy-app.exe'
    $UninstallExe = Join-Path $InstallFolder 'uninstall.exe'
    # Anything left from before would make the checks below mean nothing.
    foreach ($folder in $DataFolder, $InstallFolder) {
        if (Test-Path -LiteralPath $folder) { throw "'$folder' already exists" }
    }
    if ($null -ne (Get-Registration)) { throw "'$AppName' is already installed" }

    Invoke-Check 'no-admin' {
        $levels = @([regex]::Matches((Read-Latin1 $Installer), '<requestedExecutionLevel\s+level="([^"]*)"') |
            ForEach-Object { $_.Groups[1].Value })
        if ($levels.Count -eq 0) { throw 'the installer declares no execution level' }
        if (@($levels | Where-Object { $_ -cne 'asInvoker' }).Count -gt 0) {
            throw "execution level: expected 'asInvoker', found '$($levels -join ', ')'"
        }
    }

    Invoke-Check 'size' {
        $size = (Get-Item -LiteralPath $Installer).Length
        Write-Host "installer: $size bytes"
        if ($size -gt $SizeLimit) { throw "installer size: expected at most $SizeLimit bytes, found $size" }
    }

    # tauri-cli downloads this file without checking it and puts it in the installer.
    # Both installers were made from this one file.
    Invoke-Check 'webview2-signature' {
        $generated = Get-Content -Raw -LiteralPath $InstallerScript -Encoding utf8
        if ($generated -cnotmatch '(?m)^!define INSTALLWEBVIEW2MODE "embedBootstrapper"') { throw 'the installer does not embed the WebView2 bootstrapper' }
        if ($generated -cnotmatch '(?m)^!define WEBVIEW2BOOTSTRAPPERPATH "([^"]+)"') { throw "no path of the WebView2 bootstrapper in '$InstallerScript'" }
        $bootstrapper = $Matches[1]
        $signature = Get-AuthenticodeSignature -LiteralPath $bootstrapper
        if ($signature.Status -ne 'Valid') { throw "signature of '$bootstrapper': expected Valid, found $($signature.Status)" }
        $signer = $signature.SignerCertificate.Subject
        if ($signer -cnotmatch '(^|, )O=Microsoft Corporation(,|$)') { throw "signer of '$bootstrapper': expected O=Microsoft Corporation, found '$signer'" }
    }

    $CurrentCheck = 'prepare-data'
    Install-App $UnprotectedInstaller $OldVersion
    Invoke-App -WaitForBackup
    # Files the app does not know. A later version may keep more backups here.
    [System.IO.File]::WriteAllText((Join-Path $DataFolder 'meta-day-1.db'), 'a file the app does not know')
    $inner = New-Item -ItemType Directory -Path (Join-Path $DataFolder 'check-inner')
    [System.IO.File]::WriteAllText((Join-Path $inner.FullName 'inner.txt'), 'a file in a folder the app does not know')
    $data = Get-DataFiles
    foreach ($name in 'meta.db', 'meta-backup.db', 'meta-day-1.db', 'check-inner\inner.txt') {
        if (-not $data.Contains($name)) { throw "'$name' is not in the data folder (found: $(@($data.Keys) -join ', '))" }
    }
    Write-Host "data folder: $(@($data.Keys) -join ', ')"

    Invoke-Check 'upgrade-keeps-data' {
        Install-App $Installer $NewVersion
        Confirm-DataKept $data
    }

    Invoke-Check 'per-user-only' {
        # Confirm-Installed found the app and its uninstall information on the user's side.
        Confirm-Installed $NewVersion
        foreach ($root in "HKLM:\$UninstallKeys", 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall') {
            $keys = @(Get-ChildItem -LiteralPath $root)
            if ($keys.Count -eq 0) { throw "found nothing to look through in '$root'" }
            foreach ($key in $keys) {
                if ($key.PSChildName -ieq $AppName -or [string]$key.GetValue('DisplayName') -ieq $AppName) {
                    throw "the app is registered for all users: $($key.Name)"
                }
            }
        }
        foreach ($path in @(
            (Join-Path $env:ProgramFiles $AppName)
            (Join-Path ${env:ProgramFiles(x86)} $AppName)
            (Join-Path $env:ProgramData $AppName)
            (Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\$AppName.lnk")
            (Join-Path $env:PUBLIC "Desktop\$AppName.lnk")
        )) {
            if (Test-Path -LiteralPath $path) { throw "installed for all users: '$path'" }
        }
    }

    # A dynamically linked program holds the name of this DLL.
    Invoke-Check 'static-runtime' {
        $program = Read-Latin1 $AppExe
        if (-not $program.Contains('KERNEL32.dll', [System.StringComparison]::OrdinalIgnoreCase)) { throw "found no DLL names in '$AppExe'" }
        if ($program.Contains('VCRUNTIME140', [System.StringComparison]::OrdinalIgnoreCase)) { throw "'$AppExe' needs VCRUNTIME140" }
    }

    Invoke-Check 'reinstall-keeps-data' {
        Install-App $Installer $NewVersion
        Confirm-DataKept $data
    }

    Invoke-Check 'refused-downgrade-keeps-data' {
        $written = [System.IO.File]::GetLastWriteTimeUtc($UninstallExe)
        $code = Invoke-Setup $UnprotectedInstaller '/S'
        if ($code -ne $RefusedExitCode) { throw "downgrade to ${OldVersion}: expected exit code $RefusedExitCode, found $code" }
        Confirm-Installed $NewVersion
        if ([System.IO.File]::GetLastWriteTimeUtc($UninstallExe) -ne $written) { throw 'the refused downgrade replaced uninstall.exe' }
        Confirm-DataKept $data
    }

    Invoke-Check 'uninstall-keeps-data' {
        Uninstall-App '/S'
        Confirm-DataKept $data
    }

    Invoke-Check 'delete-flag-keeps-data' {
        Install-App $Installer $NewVersion
        Uninstall-App '/S /DELETEAPPDATA'
        Confirm-DataKept $data
    }

    Invoke-Check 'reopen-after-reinstall' {
        Install-App $Installer $NewVersion
        # Without this the app could open a new, empty DB.
        Confirm-DataKept $data
        Invoke-App
        Uninstall-App '/S'
    }

    # The same steps must lose the data when the hook is missing. Otherwise
    # 'delete-flag-keeps-data' would pass without proving anything.
    Invoke-Check 'unprotected-loses-data' {
        Install-App $UnprotectedInstaller $OldVersion
        $left = Get-DataFiles
        foreach ($name in $data.Keys) {
            if (-not $left.Contains($name)) { throw "'$name' was gone before the uninstall" }
        }
        Uninstall-App '/S /DELETEAPPDATA'
        if (Test-Path -LiteralPath $DataFolder) {
            $names = @(Get-ChildItem -LiteralPath $DataFolder -Recurse -Force | Select-Object -First 20 |
                ForEach-Object { [System.IO.Path]::GetRelativePath($DataFolder, $_.FullName) })
            throw "the data folder is still there (first entries: $($names -join ', '))"
        }
    }

    $exitCode = 0
} catch {
    $text = "CHECK FAILED ${CurrentCheck}: $($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -replace '\s*[\r\n]+\s*', ' '
    Write-Host "::error::$text"
    Write-Host $text
}
exit $exitCode

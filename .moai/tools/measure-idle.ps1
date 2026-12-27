# Measures startup time, idle memory and idle CPU of the empty app window.
# SPEC-20261226-idle-measure. The SPEC explains how to run it on a real PC.
#
# Runs on Windows PowerShell 5.1. Keep this file ASCII only: 5.1 reads a file
# without a BOM in the system code page and would break other characters.
#
# Exit code 0: measured, also when a target is missed. Exit code 1: not measured.

param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [Parameter(Mandatory = $true)][string]$OutFile
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

$MemoryTargetMb = 200
$StartupTargetSeconds = 2
$CpuTargetPercent = 0.5 # percent of one core

$RunCount = 5
$ReadyTimeoutSeconds = 30
$SettleSeconds = 30
$CpuWindowSeconds = 30
$CloseTimeoutSeconds = 10
$TreePollSeconds = 2

# "<app name> <version>". The app adds the version only when the window is ready.
$ReadyTitle = '^.+ \d+\.\d+\.\d+$'
$CspOffTitle = 'file-tidy-csp-off'
$WebViewName = 'msedgewebview2.exe'

$OnGitHub = $env:GITHUB_ACTIONS -eq 'true'

function Format-Number([double]$Value) {
    return $Value.ToString('0.###', [System.Globalization.CultureInfo]::InvariantCulture)
}

function Get-ProcessSnapshot {
    Get-CimInstance -ClassName Win32_Process -Property ProcessId, ParentProcessId, Name, CreationDate, CommandLine, ExecutablePath
}

# Returns the root and everything below it. Windows reuses process ids, so a
# "child" that is older than its parent belongs to an earlier owner of the id.
function Select-Tree($Snapshot, [int]$RootId, [datetime]$RootStart) {
    $children = @{}
    foreach ($item in $Snapshot) {
        if ($null -eq $item.CreationDate) { continue }
        if ([int]$item.ProcessId -eq $RootId) { $item; continue }
        $parentId = [int]$item.ParentProcessId
        if (-not $children.ContainsKey($parentId)) {
            $children[$parentId] = New-Object 'System.Collections.Generic.List[object]'
        }
        $children[$parentId].Add($item)
    }

    $seen = @{ $RootId = $true }
    $queue = New-Object 'System.Collections.Generic.Queue[object]'
    $queue.Enqueue([pscustomobject]@{ Id = $RootId; Start = $RootStart })
    while ($queue.Count -gt 0) {
        $parent = $queue.Dequeue()
        if (-not $children.ContainsKey($parent.Id)) { continue }
        foreach ($child in $children[$parent.Id]) {
            $childId = [int]$child.ProcessId
            if ($seen.ContainsKey($childId) -or $child.CreationDate -lt $parent.Start) { continue }
            $seen[$childId] = $true
            $child
            $queue.Enqueue([pscustomobject]@{ Id = $childId; Start = $child.CreationDate })
        }
    }
}

# Opens a process from the snapshot, or returns $null when it is already gone.
# The open handle keeps the id from being reused and keeps the CPU time readable
# after the process exits. PowerShell can turn a failing property into $null
# without an error, so every value that matters is checked.
function Open-TreeProcess($Item) {
    $processId = [int]$Item.ProcessId
    $process = Get-Process -Id $processId -ErrorAction SilentlyContinue
    if ($null -eq $process) { return $null }
    if ($null -eq $process.Handle) {
        if ($null -eq (Get-Process -Id $processId -ErrorAction SilentlyContinue)) { return $null }
        throw "cannot open process $($Item.Name) ($processId)"
    }
    $started = $process.StartTime
    if ($null -eq $started) { throw "cannot read the start time of $($Item.Name) ($processId)" }
    if ([math]::Abs(($started - $Item.CreationDate).TotalMilliseconds) -gt 100) {
        $process.Dispose()
        return $null
    }
    return $process
}

# Looks up the current tree and opens the processes that are new in it.
function Update-Tree($App) {
    $snapshot = @(Get-ProcessSnapshot)
    $tree = @(Select-Tree $snapshot $App.RootId $App.RootStart)
    foreach ($item in $tree) {
        $processId = [int]$item.ProcessId
        if ($App.Tracked.ContainsKey($processId)) { continue }
        $process = Open-TreeProcess $item
        if ($null -eq $process) {
            $App.Unread += 1
        } else {
            $App.Tracked[$processId] = $process
        }
    }
    return [pscustomobject]@{ Snapshot = $snapshot; Tree = $tree }
}

function Wait-Ready($App, $Clock) {
    $lastTitle = ''
    while ($true) {
        if ($App.Root.HasExited) { throw "the app exited before the window was ready (exit code $($App.Root.ExitCode))" }
        $App.Root.Refresh()
        $title = [string]$App.Root.MainWindowTitle
        if ($title -ceq $CspOffTitle) { throw 'csp-off: the inline script was not blocked by the CSP' }
        if ($title -cmatch $ReadyTitle -and $App.Root.Responding -eq $true) {
            return $Clock.Elapsed.TotalSeconds
        }
        if ($title -ne '') { $lastTitle = $title }
        if ($Clock.Elapsed.TotalSeconds -ge $ReadyTimeoutSeconds) {
            throw "the window was not ready after $ReadyTimeoutSeconds s (last title: '$lastTitle')"
        }
        Start-Sleep -Milliseconds 10
    }
}

function Measure-WebView($View, [string]$ExeName) {
    # The argument name is not documented. When no process in the tree carries it,
    # the search for stray processes would find nothing and prove nothing.
    $pattern = '--webview-exe-name="?' + [regex]::Escape($ExeName) + '(?=["\s]|$)'

    $treeIds = @{}
    foreach ($item in $View.Tree) { $treeIds[[int]$item.ProcessId] = $true }

    $count = 0
    $named = 0
    $stray = 0
    $version = $null
    foreach ($item in $View.Snapshot) {
        if ($item.Name -ne $WebViewName) { continue }
        $isNamed = [string]$item.CommandLine -match $pattern
        if ($treeIds.ContainsKey([int]$item.ProcessId)) {
            $count += 1
            if ($isNamed) { $named += 1 }
            if ($null -eq $version -and $item.ExecutablePath) {
                $version = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($item.ExecutablePath).ProductVersion
            }
        } elseif ($isNamed) {
            $stray += 1
        }
    }

    if ($stray -gt 0) { throw "$stray WebView2 process(es) of this app are outside its process tree" }
    if ($count -eq 0) { throw 'no WebView2 process in the process tree of the app' }
    if ($named -eq 0) { throw "none of the $count WebView2 processes carries --webview-exe-name=$ExeName, so stray processes cannot be detected" }
    if (-not $version) { throw 'cannot read the WebView2 version' }
    return [pscustomobject]@{ Count = $count; Named = $named; Stray = $stray; Version = [string]$version }
}

function Measure-Memory($Tree) {
    $counters = @{}
    foreach ($row in @(Get-CimInstance -ClassName Win32_PerfRawData_PerfProc_Process)) {
        $counters[[int]$row.IDProcess] = $row
    }

    $private = [double]0
    $workingSet = [double]0
    foreach ($item in $Tree) {
        $label = "$($item.Name) ($($item.ProcessId))"
        if (-not $counters.ContainsKey([int]$item.ProcessId)) { throw "no memory counter for $label" }
        $row = $counters[[int]$item.ProcessId]
        $itemPrivate = [double]$row.WorkingSetPrivate
        $itemWorkingSet = [double]$row.WorkingSet
        if ($itemPrivate -le 0 -or $itemPrivate -gt $itemWorkingSet) {
            throw "implausible memory counter for ${label}: private $itemPrivate, working set $itemWorkingSet"
        }
        $private += $itemPrivate
        $workingSet += $itemWorkingSet
    }
    return [pscustomobject]@{
        PrivateMb = [math]::Round($private / 1MB, 3)
        WorkingSetMb = [math]::Round($workingSet / 1MB, 3)
    }
}

function Get-CpuMilliseconds($Process) {
    $time = $Process.TotalProcessorTime
    if ($null -eq $time) { throw "cannot read the CPU time of process $($Process.Id)" }
    return [double]$time.TotalMilliseconds
}

# CPU time of the whole tree as a percentage of one core.
function Measure-Cpu($App) {
    [void](Update-Tree $App)
    $App.Unread = 0
    $before = @{}
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    foreach ($processId in @($App.Tracked.Keys)) {
        $before[$processId] = Get-CpuMilliseconds $App.Tracked[$processId]
    }

    # A process that starts and ends between two looks is not seen at all.
    while ($clock.Elapsed.TotalSeconds -lt $CpuWindowSeconds) {
        Start-Sleep -Seconds $TreePollSeconds
        [void](Update-Tree $App)
    }

    $used = [double]0
    foreach ($processId in @($App.Tracked.Keys)) {
        $used += Get-CpuMilliseconds $App.Tracked[$processId]
        # A process that appeared during the window counts from zero.
        if ($before.ContainsKey($processId)) { $used -= $before[$processId] }
    }
    return [math]::Round(100 * $used / $clock.Elapsed.TotalMilliseconds, 3)
}

function Get-Alive($App) {
    foreach ($process in $App.Tracked.Values) {
        if ($process.HasExited -ne $true) { $process }
    }
}

# Closes the app the normal way and kills only what is left of it. Every process
# in Tracked was matched by id and start time, and its open handle keeps the id.
# Never throws: it runs in a finally block and must not hide the first error.
function Stop-App($App) {
    try { [void](Update-Tree $App) } catch { Write-Host "cleanup: $($_.Exception.Message)" }
    try {
        $App.Root.Refresh()
        [void]$App.Root.CloseMainWindow()
    } catch { Write-Host "cleanup: $($_.Exception.Message)" }

    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    while (@(Get-Alive $App).Count -gt 0 -and $clock.Elapsed.TotalSeconds -lt $CloseTimeoutSeconds) {
        Start-Sleep -Milliseconds 100
    }

    $alive = @(Get-Alive $App)
    foreach ($process in $alive) {
        try {
            $process.Kill()
            [void]$process.WaitForExit(5000)
        } catch { Write-Host "cleanup: $($_.Exception.Message)" }
    }
    $left = @(Get-Alive $App).Count
    foreach ($process in $App.Tracked.Values) { $process.Dispose() }
    return [pscustomobject]@{ ClosedNormally = ($alive.Count -eq 0); Left = $left }
}

function Invoke-Run([string]$Exe, [string]$Label) {
    $exeName = [System.IO.Path]::GetFileName($Exe)
    $baseName = [System.IO.Path]::GetFileNameWithoutExtension($Exe)
    if (@([System.Diagnostics.Process]::GetProcessesByName($baseName)).Count -gt 0) {
        throw "$exeName is already running; close it and start again"
    }

    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $Exe
    $info.UseShellExecute = $false

    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $root = [System.Diagnostics.Process]::Start($info)
    $app = [pscustomobject]@{
        Root = $root
        RootId = [int]$root.Id
        RootStart = $root.StartTime
        Tracked = @{}
        Unread = 0
    }

    $stopped = $null
    try {
        $app.Tracked[$app.RootId] = $root
        $startup = [math]::Round((Wait-Ready $app $clock), 3)

        Start-Sleep -Seconds $SettleSeconds
        $view = Update-Tree $app
        if ($root.HasExited) { throw 'the app exited while it was idle' }
        $webView = Measure-WebView $view $exeName
        $memory = Measure-Memory $view.Tree

        $cpu = Measure-Cpu $app
        if ($root.HasExited) { throw 'the app exited during the CPU measurement' }
    } finally {
        $stopped = Stop-App $app
    }
    # A process that is left over would be shared with the next run.
    if ($stopped.Left -gt 0) { throw "$($stopped.Left) process(es) of the app could not be stopped" }

    Write-Host ("${Label}: startup $(Format-Number $startup) s, private $(Format-Number $memory.PrivateMb) MB, " +
        "working set $(Format-Number $memory.WorkingSetMb) MB, cpu $(Format-Number $cpu) %, WebView2 $($webView.Count)")

    return [ordered]@{
        startup_seconds = $startup
        private_mb = $memory.PrivateMb
        working_set_mb = $memory.WorkingSetMb
        cpu_percent = $cpu
        process_count = @($view.Tree).Count
        webview_count = $webView.Count
        webview_with_exe_name_argument = $webView.Named
        stray_webview = $webView.Stray
        webview2_version = $webView.Version
        cpu_unread_processes = $app.Unread
        closed_normally = $stopped.ClosedNormally
    }
}

function Get-Summary([string]$Name, $Values, [double]$Target, [string]$Unit) {
    $sorted = @($Values | Sort-Object)
    $median = [double]$sorted[[int][math]::Floor($sorted.Count / 2)] # RunCount is odd
    $met = $median -le $Target
    if (-not $met) {
        $text = "TARGET MISSED: $Name median $(Format-Number $median) $Unit, target $(Format-Number $Target) $Unit"
        if ($OnGitHub) { $text = "::warning::$text" }
        Write-Host $text
    }
    return [ordered]@{ median = $median; target = $Target; met = $met; unit = $Unit }
}

$exitCode = 1
try {
    $exe = (Resolve-Path -LiteralPath $ExePath).ProviderPath
    $out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutFile)
    # Checked first: a wrong path must not cost a whole measurement, and an old
    # result must not pass for the result of a failed run.
    if (Test-Path -LiteralPath $out) { throw 'OutFile already exists; delete it or choose another name' }
    if (-not (Test-Path -LiteralPath ([System.IO.Path]::GetDirectoryName($out)) -PathType Container)) {
        throw 'the folder of OutFile does not exist'
    }

    $os = Get-CimInstance -ClassName Win32_OperatingSystem
    $computer = Get-CimInstance -ClassName Win32_ComputerSystem
    $processor = @(Get-CimInstance -ClassName Win32_Processor)[0]
    $revision = (Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').UBR
    $sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()

    # The first run creates the WebView2 data folder and is not in the medians.
    $firstRun = Invoke-Run $exe 'first run'
    $runs = New-Object 'System.Collections.Generic.List[object]'
    for ($number = 1; $number -le $RunCount; $number++) {
        $runs.Add((Invoke-Run $exe "run $number"))
    }

    $result = [ordered]@{
        # Both are facts here: a run only returns after it saw the ready title,
        # and the app sets that title only after the CSP blocked its probe.
        window_ready = $true
        csp_enforced = $true
        memory = Get-Summary 'memory' @($runs | ForEach-Object { $_.private_mb }) $MemoryTargetMb 'MB'
        startup = Get-Summary 'startup' @($runs | ForEach-Object { $_.startup_seconds }) $StartupTargetSeconds 's'
        cpu = Get-Summary 'cpu' @($runs | ForEach-Object { $_.cpu_percent }) $CpuTargetPercent '% of one core'
        # A run with a stray process fails, so a written result always has 0.
        stray_webview = [int](@($runs | ForEach-Object { $_.stray_webview }) | Measure-Object -Sum).Sum
        first_run = $firstRun
        runs = $runs.ToArray()
        exe_sha256 = $sha256
        # No user name, PC name or path: the result is published.
        environment = [ordered]@{
            os_build = "$($os.Version).$revision"
            usable_ram_gb = [math]::Round([double]$computer.TotalPhysicalMemory / 1GB, 1)
            cpu_name = ([string]$processor.Name).Trim()
            logical_processors = [int]$computer.NumberOfLogicalProcessors
            webview2_version = $firstRun.webview2_version
        }
    }
    $json = ConvertTo-Json -InputObject $result -Depth 6
    [System.IO.File]::WriteAllText($out, $json, (New-Object System.Text.UTF8Encoding($false)))
    $exitCode = 0
} catch {
    $text = "MEASUREMENT FAILED: $($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -replace '\s*[\r\n]+\s*', ' '
    if ($OnGitHub) { $text = "::error::$text" }
    Write-Host $text
}
exit $exitCode

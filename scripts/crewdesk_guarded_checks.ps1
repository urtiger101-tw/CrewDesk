# PowerShell 7. This observes a protected daemon; it is not a sandbox.
[CmdletBinding()]
param(
    [string] $ProjectRoot,
    [string] $CommandsJson,
    [string] $EvidenceRoot,
    [string] $RunName,
    [string] $OriginalExe,
    [string] $OriginalExeSha256,
    [string] $PackageBin = ''
)

# Kept pure so the self-test can exercise the same decision code without IPC.
function Get-GuardianDecision($Before, $After, [string] $ChildStatus) {
    if ($null -eq $Before -or $null -eq $After) { return 'identity-unreadable' }
    if ($Before.pid -ne $After.pid -or $Before.started_at_unix_ms -ne $After.started_at_unix_ms -or
        -not [string]::Equals($Before.executable, $After.executable, [StringComparison]::OrdinalIgnoreCase)) {
        return 'identity-changed'
    }
    if ($ChildStatus -ne 'PASS') { return "child-$ChildStatus" }
    return 'PASS'
}

# Persistent block only for evidence that the protected daemon may be affected or
# that owned processes survived. An ordinary child failure with a stable identity
# and no survivors is recorded in the receipt and releases the block.
# TIMEOUT kills only the direct handle and INCOMPLETE_OUTPUT means a descendant
# still holds the pipes; both may leave out-of-tree descendants, so they block.
function Get-BlockPolicy([string] $Decision, [int] $SurvivorCount) {
    if ($SurvivorCount -ne 0) { return 'block' }
    if ($Decision -in @('child-FAIL', 'child-START_OR_CAPTURE_ERROR')) { return 'release' }
    return 'block'
}

# Processes started from the project tree (target\debug, target\release, ...)
# that are alive now but were not in the pre-batch baseline. Path-prefix only:
# out-of-tree descendants and unreadable paths are not detected (see guardian.md).
function Get-ProjectSurvivors([string] $Root, $Processes, $BaselinePids = @()) {
    $prefix = $Root.TrimEnd('\') + '\'
    @($Processes | Where-Object {
        $_.ExecutablePath -and $_.ExecutablePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -and
        $_.ProcessId -notin $BaselinePids
    } | ForEach-Object { [pscustomobject]@{ pid=$_.ProcessId; executable=$_.ExecutablePath } })
}

# The caller supplies internal callbacks; the CLI always binds these to the real
# verified doctor and trusted command. Self-tests bind only synthetic callbacks.
function Invoke-GuardianStep($Probe, $Child, $OnBefore) {
    $before = & $Probe
    if ($null -eq $before -or $before.error) {
        return [pscustomobject]@{ before=$before; after=$null; child_status='NOT_RUN'; child=$null; decision='identity-unreadable' }
    }
    $beforeStatus = & $OnBefore $before
    if ($beforeStatus -ne 'PASS') {
        return [pscustomobject]@{ before=$before; after=$null; child_status='NOT_RUN'; child=$null; decision=$beforeStatus }
    }
    $result = $null
    $status = 'START_OR_CAPTURE_ERROR'
    try {
        $result = & $Child
        $status = if ($result.TimedOut) { 'TIMEOUT' } elseif ($result.DrainIncomplete) { 'INCOMPLETE_OUTPUT' } elseif ($result.ExitCode -ne 0) { 'FAIL' } else { 'PASS' }
    } catch { $status = 'START_OR_CAPTURE_ERROR' }
    finally { $after = & $Probe }
    $safeAfter = if ($null -eq $after -or $after.error) { $null } else { $after }
    return [pscustomobject]@{ before=$before; after=$after; child_status=$status; child=$result; decision=(Get-GuardianDecision $before $safeAfter $status) }
}

# Dot-sourcing defines only the pure function and never runs a probe or child.
if ($MyInvocation.InvocationName -eq '.') { return }
$ErrorActionPreference = 'Stop'

function Invoke-BoundedProcess($Executable, [string[]] $Arguments, $WorkingDirectory, $Environment, [int] $TimeoutSeconds, [int] $Limit) {
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $Executable
    $psi.WorkingDirectory = $WorkingDirectory
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    foreach ($arg in $Arguments) { [void] $psi.ArgumentList.Add($arg) }
    foreach ($key in @($psi.Environment.Keys)) {
        if ($key -match '^(CREW|CREW_.*|CREWDESK|CREWDESK_.*|TMUXLIKE|TMUXLIKE_.*)$') { [void] $psi.Environment.Remove($key) }
    }
    foreach ($key in $Environment.Keys) { $psi.Environment[$key] = [string] $Environment[$key] }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $psi
    $out = [Text.StringBuilder]::new()
    $err = [Text.StringBuilder]::new()
    $outBuffer = [char[]]::new(4096)
    $errBuffer = [char[]]::new(4096)
    $outTask = $null; $errTask = $null
    $outDone = $false; $errDone = $false; $truncated = $false
    $timedOut = $false; $drainIncomplete = $false
    $watch = [Diagnostics.Stopwatch]::StartNew()
    try {
        if (-not $process.Start()) { throw 'process did not start' }
        while (-not ($process.HasExited -and $outDone -and $errDone)) {
            if (-not $outDone -and $null -eq $outTask) { $outTask = $process.StandardOutput.ReadAsync($outBuffer, 0, $outBuffer.Length) }
            if (-not $errDone -and $null -eq $errTask) { $errTask = $process.StandardError.ReadAsync($errBuffer, 0, $errBuffer.Length) }
            foreach ($which in @('out','err')) {
                $task = if ($which -eq 'out') { $outTask } else { $errTask }
                if ($null -ne $task -and $task.IsCompleted) {
                    $count = $task.GetAwaiter().GetResult()
                    if ($which -eq 'out') { $buffer = $outBuffer; $builder = $out; $outTask = $null } else { $buffer = $errBuffer; $builder = $err; $errTask = $null }
                    if ($count -eq 0) { if ($which -eq 'out') { $outDone = $true } else { $errDone = $true } }
                    else {
                        $keep = [Math]::Min($count, [Math]::Max(0, $Limit - $builder.Length))
                        if ($keep -gt 0) { [void] $builder.Append($buffer, 0, $keep) }
                        if ($keep -lt $count) { $truncated = $true }
                    }
                }
            }
            if (-not $process.HasExited -and $watch.Elapsed.TotalSeconds -ge $TimeoutSeconds) {
                $timedOut = $true
                # Only the direct process handle is owned. No descendant-tree termination.
                $process.Kill()
                if (-not $process.WaitForExit(2000)) { throw 'owned process did not exit after timeout' }
            }
            # Descendants may retain inherited pipe handles. Never wait for them indefinitely.
            if ($process.HasExited -and $watch.Elapsed.TotalSeconds -ge ($TimeoutSeconds + 2)) { $drainIncomplete = $true; break }
            Start-Sleep -Milliseconds 20
        }
        return [pscustomobject]@{ ExitCode = $process.ExitCode; TimedOut = $timedOut; DrainIncomplete = $drainIncomplete; Truncated = $truncated; Stdout = $out.ToString(); Stderr = $err.ToString() }
    } finally { $process.Dispose() }
}

function Get-Observation($Exe, $Cwd) {
    $at = [DateTimeOffset]::UtcNow.ToString('o')
    try {
        $r = Invoke-BoundedProcess $Exe @('doctor','--json') $Cwd @{ CREW_SOCKET = 'crew-eda.sock' } 10 16384
        if ($r.ExitCode -ne 0 -or $r.TimedOut -or $r.DrainIncomplete -or $r.Truncated) { throw 'doctor did not return a complete successful response' }
        $v = ($r.Stdout | ConvertFrom-Json -ErrorAction Stop).result
        if ($null -eq $v -or $v.pid -isnot [ValueType] -or [long]$v.pid -le 0 -or
            $v.started_at_unix_ms -isnot [ValueType] -or [long]$v.started_at_unix_ms -le 0 -or
            $v.executable -isnot [string] -or [string]::IsNullOrWhiteSpace($v.executable) -or
            -not [string]::Equals([IO.Path]::GetFullPath($v.executable), $Exe, [StringComparison]::OrdinalIgnoreCase)) { throw 'invalid doctor identity' }
        return [pscustomobject]@{ at = $at; pid = [long]$v.pid; started_at_unix_ms = [long]$v.started_at_unix_ms; executable = [IO.Path]::GetFullPath($v.executable) }
    } catch { return [pscustomobject]@{ at = $at; error = 'doctor identity unavailable or invalid' } }
}

if (-not $IsWindows -or $PSVersionTable.PSVersion.Major -lt 7) { throw 'Requires Windows PowerShell 7.' }
if (@($ProjectRoot,$CommandsJson,$EvidenceRoot,$RunName,$OriginalExe,$OriginalExeSha256) -contains '') { throw 'All required arguments must be supplied.' }
if ($RunName -notmatch '^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$') { throw 'RunName must be a simple new directory name.' }
$root = (Resolve-Path -LiteralPath $ProjectRoot).ProviderPath
$evidence = (Resolve-Path -LiteralPath $EvidenceRoot).ProviderPath
$exe = (Resolve-Path -LiteralPath $OriginalExe).ProviderPath
$separator = [IO.Path]::DirectorySeparatorChar
$protectedExeRoot = (Resolve-Path -LiteralPath 'D:/Crew/target/releases').ProviderPath.TrimEnd($separator) + $separator
# The live daemon may run from either a release directory or the per-user install; the hash pin and doctor identity still apply.
$installedExe = [IO.Path]::GetFullPath((Join-Path ([Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData, [Environment+SpecialFolderOption]::DoNotVerify)) 'Programs/Crew/crew.exe'))
$isProtectedPath = $exe.StartsWith($protectedExeRoot, [StringComparison]::OrdinalIgnoreCase) -or [string]::Equals($exe, $installedExe, [StringComparison]::OrdinalIgnoreCase)
if (-not $isProtectedPath -or [IO.Path]::GetFileName($exe) -ine 'crew.exe') { throw 'OriginalExe must be the verified original crew.exe in D:/Crew/target/releases or the per-user install.' }
if ($OriginalExeSha256 -notmatch '^[0-9a-fA-F]{64}$' -or (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ine $OriginalExeSha256) { throw 'Original executable hash mismatch.' }
$osProfile = [Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile)
if (-not $osProfile -or -not [IO.Path]::IsPathFullyQualified($osProfile) -or -not [IO.Directory]::Exists($osProfile)) { throw 'Windows profile folder is unavailable.' }
if (-not $env:USERPROFILE -or -not [IO.Path]::IsPathFullyQualified($env:USERPROFILE) -or
    -not [string]::Equals([IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($env:USERPROFILE)), [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($osProfile)), [StringComparison]::OrdinalIgnoreCase)) { throw 'Parent USERPROFILE does not match the Windows profile folder.' }
$roamingRoot = [Environment]::GetFolderPath([Environment+SpecialFolder]::ApplicationData, [Environment+SpecialFolderOption]::DoNotVerify)
$localRoot = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData, [Environment+SpecialFolderOption]::DoNotVerify)
if (-not $roamingRoot -or -not $localRoot -or -not [IO.Path]::IsPathFullyQualified($roamingRoot) -or -not [IO.Path]::IsPathFullyQualified($localRoot)) { throw 'Windows protected data roots are unavailable.' }
$protected = [ordered]@{ endpoint='crew-eda.sock'; roaming=[IO.Path]::GetFullPath((Join-Path $roamingRoot 'crew')); local=[IO.Path]::GetFullPath((Join-Path $localRoot 'crew')); executable_tree=$protectedExeRoot; executable=$exe; executable_sha256=$OriginalExeSha256.ToUpperInvariant() }
$commands = @(Get-Content -LiteralPath $CommandsJson -Raw | ConvertFrom-Json)
if ($commands.Count -eq 0) { throw 'Command list must not be empty.' }
foreach ($command in $commands) {
    if ($command.exe -isnot [string] -or -not [IO.Path]::IsPathFullyQualified($command.exe) -or -not (Test-Path -LiteralPath $command.exe -PathType Leaf) -or
        $command.args -isnot [array] -or @($command.args | Where-Object { $_ -isnot [string] }).Count -gt 0 -or
        $command.timeout_seconds -isnot [ValueType] -or [int]$command.timeout_seconds -lt 1 -or [int]$command.timeout_seconds -gt 86400) { throw 'Every command needs an absolute executable, string args array, and timeout_seconds from 1 to 86400.' }
}
if ($PackageBin) {
    $PackageBin = (Resolve-Path -LiteralPath $PackageBin).ProviderPath
    if (-not (Test-Path -LiteralPath (Join-Path $PackageBin 'crew.exe') -PathType Leaf)) { throw 'PackageBin must contain the reviewed refusal-only crew.exe guard.' }
}
$runDir = Join-Path $evidence $RunName
if (Test-Path -LiteralPath $runDir) { throw 'Run directory must be new.' }
$block = Join-Path $evidence 'guardian-block.json'
$pending = [ordered]@{ status='BLOCKED'; reason='Batch in progress or interrupted; inspect run evidence before recovery.'; run=$RunName; at=[DateTimeOffset]::UtcNow.ToString('o') }
try {
    $lease = [IO.File]::Open($block, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
} catch { throw 'Guardian block already exists or cannot be created. Stop and inspect it; do not start another batch.' }
try {
    $bytes = [Text.Encoding]::UTF8.GetBytes(($pending | ConvertTo-Json))
    $lease.Write($bytes, 0, $bytes.Length)
} finally { $lease.Dispose() }
$ok = $false
$released = $false
$baselinePids = @(Get-ProjectSurvivors $root (Get-CimInstance Win32_Process) | ForEach-Object { $_.pid })
try {
    [void] (New-Item -ItemType Directory -Path $runDir -ErrorAction Stop)
    $receipt = [ordered]@{ status='RUNNING'; protected=$protected; run=$RunName; commands=@() }
    $receiptPath = Join-Path $runDir 'receipt.json'
    $index = 0
    $previousAfter = $null
    foreach ($command in $commands) {
        $index++
        $id = [guid]::NewGuid().ToString('N')
        $private = Join-Path $runDir "private-$id"
        [void] (New-Item -ItemType Directory -Path $private -ErrorAction Stop)
        [void] (New-Item -ItemType Directory -Path (Join-Path $private 'roaming') -ErrorAction Stop)
        [void] (New-Item -ItemType Directory -Path (Join-Path $private 'local') -ErrorAction Stop)
        $socket = "crewdesk-test-$id.sock"
        $guardUser = $env:USERNAME -replace '[^a-zA-Z0-9_-]', '_'
        if (-not $guardUser) { throw 'Cannot construct reserved guard socket.' }
        $childEnv = @{
            CREWDESK_HOME=$private; CREWDESK_SOCKET=$socket; CREWDESK_CONFIG=(Join-Path $private 'config.toml');
            CREWDESK_STATE=(Join-Path $private 'state.json'); CREWDESK_PLUGIN_HOME=(Join-Path $private 'plugins');
            CREWDESK_INBOX_STORE=(Join-Path $private 'inbox.json'); CREWDESK_MACHINES=(Join-Path $private 'machines.json');
            CREWDESK_LOG=(Join-Path $private 'crewdesk.log'); CREW_SOCKET="crewdesk-guard-$guardUser.sock";
            HOME=$private; USERPROFILE=$osProfile; APPDATA=(Join-Path $private 'roaming'); LOCALAPPDATA=(Join-Path $private 'local')
        }
        if ($PackageBin) {
            $childEnv.PATH = "$PackageBin$([IO.Path]::PathSeparator)$env:PATH"
            $childEnv.CREWDESK_TEST_PACKAGE_BIN = $PackageBin
        }
        $item = [ordered]@{ index=$index; before=$null; after=$null; child_status='NOT_RUN'; child_exit=$null; decision='NOT_RUN'; private_root=$private; socket=$socket }
        $receipt.commands += $item
        $step = Invoke-GuardianStep { Get-Observation $exe $root } {
            Invoke-BoundedProcess $command.exe $command.args $root $childEnv ([int]$command.timeout_seconds) 262144
        } {
            param($observation)
            $item.before = $observation
            [IO.File]::WriteAllText($receiptPath, ($receipt | ConvertTo-Json -Depth 12))
            if ($null -ne $previousAfter -and (Get-GuardianDecision $previousAfter $observation 'PASS') -ne 'PASS') { return 'identity-changed-between-commands' }
            return 'PASS'
        }
        $item.before = $step.before
        $item.after = $step.after
        $item.child_status = $step.child_status
        $item.decision = $step.decision
        if ($null -ne $step.child) {
            $item.child_exit = $step.child.ExitCode
            $item.output_truncated = $step.child.Truncated
        }
        # Persist both observations before writing potentially sensitive command output.
        [IO.File]::WriteAllText($receiptPath, ($receipt | ConvertTo-Json -Depth 12))
        if ($null -ne $step.child) {
            [IO.File]::WriteAllText((Join-Path $runDir "command-$index.stdout.log"), $step.child.Stdout)
            [IO.File]::WriteAllText((Join-Path $runDir "command-$index.stderr.log"), $step.child.Stderr)
        }
        if ($item.decision -ne 'PASS') { $receipt.status='FAIL'; break }
        $previousAfter = $item.after
    }
    if ($receipt.status -ne 'FAIL') { $receipt.status = 'PASS' }
    [IO.File]::WriteAllText($receiptPath, ($receipt | ConvertTo-Json -Depth 12))
    if ($receipt.status -eq 'PASS') { $ok = $true }
    else {
        $survivors = @(Get-ProjectSurvivors $root (Get-CimInstance Win32_Process) $baselinePids)
        $receipt.survivors = $survivors
        $receipt.block_policy = Get-BlockPolicy $item.decision $survivors.Count
        [IO.File]::WriteAllText($receiptPath, ($receipt | ConvertTo-Json -Depth 12))
        if ($receipt.block_policy -eq 'release') { $released = $true }
        $pending.reason = "Run $RunName failed: $($item.decision); survivors=$($survivors.Count). Inspect receipt and any surviving owned descendants before lead recovery."
    }
} catch {
    $pending.reason = "Run $RunName encountered an error; inspect its partial evidence and any surviving owned descendants before lead recovery."
} finally {
    if ($ok -or $released) { [IO.File]::Delete($block) }
    else { [IO.File]::WriteAllText($block, ($pending | ConvertTo-Json)) }
}
if ($released) { Write-Error "Guardian: run failed ($($item.decision)); protected identity stable and no survivors, block released. Receipt: $runDir"; exit 1 }
if (-not $ok) { Write-Error "Guardian failed; persistent block: $block"; exit 1 }
Write-Output "PASS: $runDir"

# Synthetic only: dot-sourcing defines functions and never runs the driver.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'crewdesk_guarded_checks.ps1')
$first = [pscustomobject]@{ pid=100; started_at_unix_ms=42; executable='D:\fake\crew.exe' }
$changed = [pscustomobject]@{ pid=101; started_at_unix_ms=42; executable='D:\fake\crew.exe' }
$changedStart = [pscustomobject]@{ pid=100; started_at_unix_ms=43; executable='D:\fake\crew.exe' }
$changedExe = [pscustomobject]@{ pid=100; started_at_unix_ms=42; executable='D:\fake\other.exe' }
function Assert-Equal($Actual, $Expected, $Name) {
    if ($Actual -cne $Expected) { throw "$Name expected $Expected, got $Actual" }
}
function Run-Fake($Before, $After, $ChildKind, $Gate = 'PASS') {
    $script:observations = @($Before, $After)
    $script:probeCount = 0
    $script:childCount = 0
    $script:fakeChildKind = $ChildKind
    $script:fakeGate = $Gate
    $step = Invoke-GuardianStep {
        $value = $script:observations[$script:probeCount]
        $script:probeCount++
        return $value
    } {
        $script:childCount++
        if ($script:fakeChildKind -eq 'throw') { throw 'synthetic start failure' }
        return [pscustomobject]@{ ExitCode = $(if ($script:fakeChildKind -eq 'fail') { 1 } else { 0 }); TimedOut = ($script:fakeChildKind -eq 'timeout'); DrainIncomplete = $false }
    } { return $script:fakeGate }
    return $step
}
$r = Run-Fake $first $first 'pass'
Assert-Equal $r.decision 'PASS' 'unchanged'
Assert-Equal $script:probeCount 2 'after success'
Assert-Equal $script:childCount 1 'child success'
foreach ($different in @($changed, $changedStart, $changedExe)) {
    $r = Run-Fake $first $different 'pass'
    Assert-Equal $r.decision 'identity-changed' 'identity change'
    Assert-Equal $script:probeCount 2 'after changed'
}
$r = Run-Fake $null $first 'pass'
Assert-Equal $r.decision 'identity-unreadable' 'missing before'
Assert-Equal $script:childCount 0 'missing before prevents child'
Assert-Equal $script:probeCount 1 'missing before stops'
$r = Run-Fake $first $null 'pass'
Assert-Equal $r.decision 'identity-unreadable' 'missing after'
Assert-Equal $script:probeCount 2 'missing after probe'
foreach ($kind in @('fail', 'throw', 'timeout')) {
    $r = Run-Fake $first $first $kind
    $expected = switch ($kind) { 'fail' { 'child-FAIL' } 'throw' { 'child-START_OR_CAPTURE_ERROR' } 'timeout' { 'child-TIMEOUT' } }
    Assert-Equal $r.decision $expected "child $kind"
    Assert-Equal $script:probeCount 2 "after child $kind"
}
$r = Run-Fake $first $changed 'fail'
Assert-Equal $r.decision 'identity-changed' 'identity failure takes precedence'
$r = Run-Fake $first $first 'pass' 'identity-changed-between-commands'
Assert-Equal $r.decision 'identity-changed-between-commands' 'batch gate'
Assert-Equal $script:childCount 0 'batch gate prevents child'
foreach ($releasable in @('child-FAIL', 'child-START_OR_CAPTURE_ERROR')) {
    Assert-Equal (Get-BlockPolicy $releasable 0) 'release' "release $releasable"
    Assert-Equal (Get-BlockPolicy $releasable 1) 'block' "survivor blocks $releasable"
}
foreach ($hard in @('child-TIMEOUT', 'child-INCOMPLETE_OUTPUT', 'identity-changed', 'identity-unreadable', 'identity-changed-between-commands', 'NOT_RUN', '')) {
    Assert-Equal (Get-BlockPolicy $hard 0) 'block' "hard block $hard"
}
$procs = @(
    [pscustomobject]@{ ProcessId=1; ExecutablePath='D:\Proj\target\debug\app.exe' },
    [pscustomobject]@{ ProcessId=2; ExecutablePath='d:\proj\TARGET\x.exe' },
    [pscustomobject]@{ ProcessId=3; ExecutablePath='D:\Proj2\target\app.exe' },
    [pscustomobject]@{ ProcessId=4; ExecutablePath=$null },
    [pscustomobject]@{ ProcessId=5; ExecutablePath='C:\Windows\System32\cmd.exe' }
)
Assert-Equal ((@(Get-ProjectSurvivors 'D:\Proj' $procs) | ForEach-Object { $_.pid }) -join ',') '1,2' 'in-tree prefix, case-insensitive, sibling dir excluded'
Assert-Equal ((@(Get-ProjectSurvivors 'D:\Proj\' $procs @(1)) | ForEach-Object { $_.pid }) -join ',') '2' 'baseline subtracted, trailing slash root'
Write-Output 'PASS: synthetic guardian decision, after-probe, block-policy and survivor rules'

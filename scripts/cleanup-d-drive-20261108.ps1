# D: cleanup for 2026-11-08 — removes only temporary build/worktree folders created during
# the AcmeUI / CrewDesk work. Every AcmeUI worktree listed here is merged into master and
# had no uncommitted changes when checked; branches stay in git and on GitHub.
# Run:  powershell -NoProfile -ExecutionPolicy Bypass -File D:\crewdesk\scripts\cleanup-d-drive-20261108.ps1
$ErrorActionPreference = 'Continue'
$before = (Get-PSDrive D).Free

# 1) Merged AcmeUI worktrees (about 24 GB, mostly their target/ folders).
$worktrees = 'AcmeUI-013-a11y','AcmeUI-014-a11y','AcmeUI-014-arc','AcmeUI-014-mobile',
             'AcmeUI-015-clip','AcmeUI-016-host','AcmeUI-clippy','AcmeUI-crewdesk-pin'
foreach ($w in $worktrees) {
    $path = "D:\$w"
    if (-not (Test-Path $path)) { continue }
    $dirty = git -C $path status --porcelain
    if ($dirty) { Write-Warning "skip $w: uncommitted changes"; continue }
    git -C D:\AcmeUI-Native worktree remove --force $path
    if (Test-Path $path) { Remove-Item -LiteralPath $path -Recurse -Force }
    Write-Host "removed $path"
}
git -C D:\AcmeUI-Native worktree prune

# 2) Scratch Cargo target folders used by the Haiku workers and the reviewer (about 12 GB).
foreach ($t in 'D:\crewdesk-wt-target','D:\crewdesk-wt-target-b','D:\crewdesk-wt-target-review') {
    if (Test-Path $t) { Remove-Item -LiteralPath $t -Recurse -Force; Write-Host "removed $t" }
}

$after = (Get-PSDrive D).Free
'{0:N1} GB freed, {1:N1} GB free now' -f (($after - $before) / 1GB), ($after / 1GB)

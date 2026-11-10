# Swap the running CrewDesk (GUI + daemon) to the release exes in target\release.
# Run it from a shell OUTSIDE CrewDesk (e.g. Windows Terminal), because stopping
# the daemon ends every pane, including any agent running inside CrewDesk.
$ErrorActionPreference = 'Stop'
$rel = 'D:\CrewDesk\target\release'
$hub = Join-Path $rel 'crewdesk-hub.exe'
$gui = Join-Path $rel 'crewdesk.exe'

function Get-CrewProcs {
    Get-CimInstance Win32_Process |
        Where-Object { ($_.Name -in 'crewdesk.exe', 'crewdesk-hub.exe', 'crewdesk-cli.exe') -and
                       ($_.CommandLine -like '*D:\CrewDesk\target\release\*') }
}

Write-Host 'Stopping the daemon gracefully...'
try { & $hub server stop } catch { Write-Warning "server stop: $_" }

$deadline = (Get-Date).AddSeconds(15)
while ((Get-CrewProcs) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }

$left = Get-CrewProcs
if ($left) {
    Write-Warning ('Still running, stopping by PID: ' + (($left | ForEach-Object ProcessId) -join ', '))
    $left | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 1
}

Write-Host 'Starting the new CrewDesk...'
Start-Process -FilePath $gui -WorkingDirectory 'D:\CrewDesk'
Start-Sleep -Seconds 3
Get-CimInstance Win32_Process | Where-Object { $_.Name -like 'crewdesk*' } |
    Select-Object ProcessId, Name, CreationDate | Format-Table -AutoSize

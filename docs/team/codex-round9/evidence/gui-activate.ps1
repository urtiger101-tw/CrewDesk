param([string]$Stage='gui')
$ErrorActionPreference='Stop'
$ad='C:\Users\eda\.agents\tools\agent-desktop\bin\agent-desktop.exe'
$session='run-1794179063536-27128-0'
$wantedPid=[int](Get-Content D:\CrewDesk\docs\team\codex-round9\evidence\gui-pid.txt)
$before=(& $ad list-windows | ConvertFrom-Json).data | Where-Object is_focused
$action=$null
if($before.pid -ne $wantedPid){
 $snapshot=& $ad --session $session snapshot --surface taskbar --compact | ConvertFrom-Json
 if(-not $snapshot.ok){throw 'Taskbar observation failed'}
 $nodes=@($snapshot.data.tree)
 for($i=0;$i -lt $nodes.Count;$i++){if($nodes[$i].children){$nodes+=@($nodes[$i].children)}}
 $button=@($nodes | Where-Object { $_.role -eq 'button' -and $_.native_id.value -eq 'D:\CrewDesk-verify-target\debug\crewdesk-round9.exe' })
 if($button.Count -ne 1){throw 'No unique observed test-GUI taskbar entry'}
 $action=& $ad --session $session click $button[0].ref_id | ConvertFrom-Json
}
$after=(& $ad list-windows | ConvertFrom-Json).data | Where-Object is_focused
[pscustomobject]@{wanted_pid=$wantedPid;before=$before;action=$action;after=$after} | ConvertTo-Json -Depth 9 | Set-Content -Encoding utf8 "D:\CrewDesk\docs\team\codex-round9\evidence\$Stage-focus.json"
if($after.pid -ne $wantedPid){throw 'Focus not confirmed; observe before any retry'}
Write-Output "Confirmed isolated GUI foreground pid=$wantedPid"

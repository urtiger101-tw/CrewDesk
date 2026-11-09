param([Parameter(Mandatory)][string]$Stage)
$ErrorActionPreference='Stop'
Set-Location D:\CrewDesk
$pidFile='docs/team/codex-round10/evidence/gui-pid.txt'
if(Test-Path $pidFile){
 $oldPid=[int](Get-Content $pidFile)
 $old=Get-Process -Id $oldPid -ErrorAction SilentlyContinue
 if($old){
  if($old.Path -notin @('D:\CrewDesk-verify-target\debug\crewdesk.exe','D:\CrewDesk-verify-target\debug\crewdesk-round10.exe')){throw 'Refusing to stop an unexpected process'}
  Stop-Process -Id $oldPid
 }
}
Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item -LiteralPath ('Env:'+$_.Name) }
& cargo +1.96.1 build --locked --bin crewdesk --target-dir D:\CrewDesk-verify-target *> "docs/team/codex-round10/evidence/$Stage-gui-build.log"
$buildExit=$LASTEXITCODE
Write-Output "$Stage GUI build exit=$buildExit"
if($buildExit -ne 0){exit $buildExit}
Copy-Item -LiteralPath 'D:\CrewDesk-verify-target\debug\crewdesk.exe' -Destination 'D:\CrewDesk-verify-target\debug\crewdesk-round10.exe' -Force
. .\docs\team\codex-round10\evidence\iso-env.ps1
$gui=Start-Process -FilePath 'D:\CrewDesk-verify-target\debug\crewdesk-round10.exe' -WorkingDirectory D:\CrewDesk -WindowStyle Normal -PassThru
$gui.Id | Set-Content $pidFile
$null=$gui.WaitForInputIdle(5000)
$ad='C:\Users\eda\.agents\tools\agent-desktop\bin\agent-desktop.exe'
$w=(& $ad list-windows | ConvertFrom-Json).data | Where-Object pid -eq $gui.Id
if(-not $w){throw "GUI $($gui.Id) is running but no observed window yet; inspect before retrying"}
$w.id | Set-Content docs/team/codex-round10/evidence/gui-window-id.txt
& $ad resize-window --window-id $w.id --width 1296 --height 808
& $ad move-window --window-id $w.id --x 20 --y 20
$w | Select-Object id,pid,is_focused | ConvertTo-Json | Set-Content "docs/team/codex-round10/evidence/$Stage-gui-window.json"
Get-FileHash -Algorithm SHA256 'D:\CrewDesk-verify-target\debug\crewdesk.exe','D:\CrewDesk-verify-target\debug\crewdesk-round10.exe' | Select-Object Path,Hash | ConvertTo-Json | Set-Content "docs/team/codex-round10/evidence/$Stage-gui-hashes.json"


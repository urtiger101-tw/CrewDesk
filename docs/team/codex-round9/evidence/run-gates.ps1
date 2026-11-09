param([Parameter(Mandatory)][string]$Prefix, [string]$Focus='desktop_acme')
$ErrorActionPreference='Stop'
Set-Location D:\CrewDesk
Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item -LiteralPath ('Env:'+$_.Name) }
$env:CREWDESK_SOCKET='crewdesk-round9-unit.sock'
$env:CREWDESK_HOME='D:\CrewDesk\target\round9-unit-home'
$env:CREWDESK_TEST_PACKAGE_BIN='D:\CrewDesk\target\debug'
$results=@()
$checks=@(
 @{Name='fmt';Args=@('+1.96.1','fmt','--all','--check')},
 @{Name='clippy';Args=@('+1.96.1','clippy','--locked','--workspace','--all-targets','--','-D','warnings')},
 @{Name='focused';Args=@('+1.96.1','test','--locked','--lib',$Focus)}
)
foreach($check in $checks){
 $log="docs/team/codex-round9/evidence/$Prefix-$($check.Name).log"
 $argv=$check.Args
 & cargo @argv *> $log
 $code=$LASTEXITCODE
 $result=if($code -eq 0){'PASS'}else{'FAIL'}
 $results += [pscustomobject]@{name=$check.Name;command=('cargo '+($argv -join ' '));cwd='D:\CrewDesk';exit_code=$code;result=$result;log=$log}
 Write-Output "$Prefix $($check.Name) $result exit=$code"
}
$results | ConvertTo-Json -Depth 4 | Set-Content -Encoding utf8 "docs/team/codex-round9/evidence/$Prefix-gates.json"
if(@($results | Where-Object exit_code -ne 0).Count -gt 0){exit 1}

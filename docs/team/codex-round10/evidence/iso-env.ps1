Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item -LiteralPath ('Env:'+$_.Name) }
$round10Root = 'D:\CrewDesk\target\round10-gui'
New-Item -ItemType Directory -Force $round10Root | Out-Null
$env:CREWDESK_SOCKET='crewdesk-round10-isolated-20261109.sock'
$env:CREWDESK_HOME=$round10Root
$env:CREWDESK_CONFIG=Join-Path $round10Root 'config.toml'
$env:CREWDESK_STATE=Join-Path $round10Root 'state.json'
$env:CREWDESK_LOG=Join-Path $round10Root 'crewdesk.log'
$env:CREWDESK_MACHINES=Join-Path $round10Root 'machines.json'
$env:CREWDESK_PLUGIN_HOME=Join-Path $round10Root 'plugins'
$env:CREWDESK_INBOX_STORE=Join-Path $round10Root 'inbox.json'
$env:CREWDESK_SESSION_ROOTS='[]'
$env:CREWDESK_NATIVE_NPM_BINS='[]'
$round10Cli='D:\CrewDesk-verify-target\debug\crewdesk-cli.exe'


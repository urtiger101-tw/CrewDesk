Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item -LiteralPath ('Env:'+$_.Name) }
$round9Root = 'D:\CrewDesk\target\round9-gui'
New-Item -ItemType Directory -Force $round9Root | Out-Null
$env:CREWDESK_SOCKET='crewdesk-round9-isolated-20261109.sock'
$env:CREWDESK_HOME=$round9Root
$env:CREWDESK_CONFIG=Join-Path $round9Root 'config.toml'
$env:CREWDESK_STATE=Join-Path $round9Root 'state.json'
$env:CREWDESK_LOG=Join-Path $round9Root 'crewdesk.log'
$env:CREWDESK_MACHINES=Join-Path $round9Root 'machines.json'
$env:CREWDESK_PLUGIN_HOME=Join-Path $round9Root 'plugins'
$env:CREWDESK_INBOX_STORE=Join-Path $round9Root 'inbox.json'
$env:CREWDESK_SESSION_ROOTS='[]'
$env:CREWDESK_NATIVE_NPM_BINS='[]'
$round9Cli='D:\CrewDesk-verify-target\debug\crewdesk-cli.exe'

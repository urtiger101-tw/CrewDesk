param([string]$Root = 'D:\CrewDesk', [string]$Out)
$ErrorActionPreference = 'Stop'
$private = Join-Path $env:TEMP ("crewdesk-ci-" + [guid]::NewGuid().ToString('N'))
foreach ($n in 'home','roaming','local','plugins','tmp','xdg-config','xdg-data','xdg-cache','codex','claude','opencode') { New-Item -ItemType Directory -Force (Join-Path $private $n) | Out-Null }
foreach ($k in @(Get-ChildItem env: | ForEach-Object Name)) { $u = $k.ToUpper(); foreach ($p in 'CREW','CREWDESK','TMUXLIKE') { if ($u -eq $p -or $u.StartsWith($p + '_')) { Remove-Item "env:$k" } } }
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $HOME '.rustup' }
$bin = Join-Path $Root 'target\debug'
$set = @{
 CREWDESK_HOME=(Join-Path $private 'home'); CREWDESK_SOCKET=('crewdesk-ci-' + [guid]::NewGuid().ToString('N') + '.sock')
 CREWDESK_CONFIG=(Join-Path $private 'config.toml'); CREWDESK_STATE=(Join-Path $private 'state.json')
 CREWDESK_PLUGIN_HOME=(Join-Path $private 'plugins'); CREWDESK_INBOX_STORE=(Join-Path $private 'inbox.json')
 CREWDESK_MACHINES=(Join-Path $private 'machines.json'); CREWDESK_LOG=(Join-Path $private 'crewdesk.log')
 CREWDESK_TEST_PACKAGE_BIN=$bin; CREWDESK_SESSION_ROOTS='[]'; CREWDESK_NATIVE_NPM_BINS='[]'
 CREW_SOCKET='crewdesk-guard-eda.sock'; HOME=(Join-Path $private 'home'); APPDATA=(Join-Path $private 'roaming')
 LOCALAPPDATA=(Join-Path $private 'local'); TMP=(Join-Path $private 'tmp'); TEMP=(Join-Path $private 'tmp'); TMPDIR=(Join-Path $private 'tmp')
 XDG_CONFIG_HOME=(Join-Path $private 'xdg-config'); XDG_DATA_HOME=(Join-Path $private 'xdg-data'); XDG_CACHE_HOME=(Join-Path $private 'xdg-cache')
 CODEX_HOME=(Join-Path $private 'codex'); CLAUDE_CONFIG_DIR=(Join-Path $private 'claude'); OPENCODE_DB=(Join-Path $private 'opencode')
 CARGO_TARGET_DIR=(Join-Path $Root 'target'); CARGO_HOME=$cargoHome; RUSTUP_HOME=$rustupHome
}
foreach ($k in $set.Keys) { Set-Item "env:$k" $set[$k] }
$env:PATH = $bin + ';' + $env:PATH
Set-Location $Root
& cargo +1.96.1 test --locked --workspace --no-fail-fast *> $Out
"exit=$LASTEXITCODE"

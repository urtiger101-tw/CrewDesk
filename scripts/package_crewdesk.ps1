[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^\d{1,5}\.\d{1,5}\.\d{1,5}$')][string]$Version,
    [Parameter(Mandatory)][string]$BinaryDirectory,
    [Parameter(Mandatory)][string]$RuntimeDirectory,
    [Parameter(Mandatory)][string]$DependencyDirectory,
    [Parameter(Mandatory)][string]$NoticeDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$IsccPath,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot

function Get-SafePath([string]$Path, [bool]$Directory) {
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer -ne $Directory) { throw "Unexpected file type: $Path" }
    $current = $item
    while ($null -ne $current) {
        if (($current.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Reparse points are not accepted: $($current.FullName)"
        }
        if ($current -is [IO.FileInfo]) { $current = $current.Directory }
        else { $current = $current.Parent }
    }
    if ($item.FullName.Contains('"')) { throw 'A path contains a quote and cannot be passed to Inno Setup.' }
    return $item.FullName
}

function Assert-FlatFiles([string]$Directory, [string[]]$Names) {
    $items = @(Get-ChildItem -LiteralPath $Directory -Force)
    if (@($items | Where-Object { $_.PSIsContainer -or (($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) }).Count -ne 0) {
        throw "Only regular files are allowed in $Directory"
    }
    $actual = @($items | ForEach-Object { $_.Name } | Sort-Object)
    $expected = @($Names | Sort-Object)
    if ($actual.Count -ne $expected.Count -or ($actual -join [char]0) -ine ($expected -join [char]0)) {
        throw "File set mismatch in $Directory. Expected: $($expected -join ', '); found: $($actual -join ', ')"
    }
}

function Assert-InventoryEntry($Entry, [string]$Directory, [string[]]$NoticeNames) {
    if ($Entry.name -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*$' -or $Entry.sha256 -notmatch '^[A-Fa-f0-9]{64}$') {
        throw "Invalid inventory name or SHA-256 in $Directory"
    }
    if (@($Entry.notices).Count -eq 0) { throw "A notice is required for $($Entry.name)" }
    foreach ($notice in @($Entry.notices)) {
        if ($notice -notin $NoticeNames) { throw "Unknown notice $notice for $($Entry.name)" }
    }
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $Directory $Entry.name)).Hash
    if ($actual -ne $Entry.sha256) { throw "SHA-256 mismatch: $($Entry.name)" }
}

foreach ($part in $Version.Split('.')) { if ([int]$part -gt 65535) { throw 'Version components must be <= 65535.' } }
$binary = Get-SafePath $BinaryDirectory $true
$runtime = Get-SafePath $RuntimeDirectory $true
$dependency = Get-SafePath $DependencyDirectory $true
$noticeDir = Get-SafePath $NoticeDirectory $true
$output = Get-SafePath $OutputDirectory $true
$iscc = $null
if (-not $DryRun) {
    if ([string]::IsNullOrWhiteSpace($IsccPath)) { throw 'IsccPath is required unless -DryRun is set.' }
    $iscc = Get-SafePath $IsccPath $false
}
$license = Get-SafePath (Join-Path $root 'LICENSE') $false
$iss = Get-SafePath (Join-Path $root 'installer\crewdesk\crewdesk.iss') $false

# Windows KnownFolders, rather than caller-controlled APPDATA values, identify
# the original product's protected data. Check profile identity as in the guard.
$osProfile = [Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile)
if (-not $osProfile -or $osProfile -notmatch '^(?:[A-Za-z]:\\|\\\\[^\\]+\\[^\\]+(?:\\|$))' -or
    -not [IO.Directory]::Exists($osProfile)) { throw 'Windows profile folder is unavailable.' }
if (-not $env:USERPROFILE -or $env:USERPROFILE -notmatch '^(?:[A-Za-z]:\\|\\\\[^\\]+\\[^\\]+(?:\\|$))' -or
    -not [string]::Equals([IO.Path]::GetFullPath($env:USERPROFILE).TrimEnd('\'),
        [IO.Path]::GetFullPath($osProfile).TrimEnd('\'), [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Parent USERPROFILE does not match the Windows profile folder.'
}
$roamingRoot = [Environment]::GetFolderPath([Environment+SpecialFolder]::ApplicationData, [Environment+SpecialFolderOption]::DoNotVerify)
$localRoot = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData, [Environment+SpecialFolderOption]::DoNotVerify)
if (-not $roamingRoot -or -not $localRoot -or
    $roamingRoot -notmatch '^(?:[A-Za-z]:\\|\\\\[^\\]+\\[^\\]+(?:\\|$))' -or
    $localRoot -notmatch '^(?:[A-Za-z]:\\|\\\\[^\\]+\\[^\\]+(?:\\|$))') { throw 'Windows protected data roots are unavailable.' }
$protectedRoots = @('D:\Crew')
foreach ($dataRoot in @($roamingRoot, $localRoot)) {
    foreach ($product in @('crew', 'tmuxlike')) { $protectedRoots += (Join-Path $dataRoot $product) }
}
foreach ($protectedRoot in $protectedRoots) {
    $protected = [IO.Path]::GetFullPath($protectedRoot).TrimEnd('\')
    if ($output.Equals($protected, [StringComparison]::OrdinalIgnoreCase) -or
        $output.StartsWith($protected + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw "OutputDirectory must be outside protected original product roots: $protected"
    }
}
$releaseName = "CrewDesk-$Version-windows-x64"
$releaseDir = Join-Path $output $releaseName
if (Test-Path -LiteralPath $releaseDir) { throw "Output already exists: $releaseDir" }
Assert-FlatFiles $binary @('crewdesk.exe', 'crewdesk-hub.exe', 'crewdesk-cli.exe', 'crew.exe', 'crewdesk-shim.exe')
Assert-FlatFiles $runtime @('conpty.dll', 'OpenConsole.exe')

$inventoryFile = Get-SafePath (Join-Path $noticeDir 'inventory.json') $false
$inventory = Get-Content -LiteralPath $inventoryFile -Raw -Encoding UTF8 | ConvertFrom-Json
if ($inventory.schema -ne 1) { throw 'Expected inventory schema 1.' }
$notices = @($inventory.notices)
$runtimeEntries = @($inventory.runtime)
$dependencies = @($inventory.dependencies)
$noticeNames = @($notices | ForEach-Object { $_.name })
$runtimeNames = @($runtimeEntries | ForEach-Object { $_.name })
$dependencyNames = @($dependencies | ForEach-Object { $_.name })
if (@($noticeNames | Select-Object -Unique).Count -ne $noticeNames.Count -or
    @($runtimeNames | Select-Object -Unique).Count -ne $runtimeNames.Count -or
    @($dependencyNames | Select-Object -Unique).Count -ne $dependencyNames.Count) { throw 'Duplicate inventory names.' }
if ($noticeNames.Count -eq 0 -or $runtimeNames.Count -ne 2 -or
    (($runtimeNames | Sort-Object) -join [char]0) -ine ((@('conpty.dll', 'OpenConsole.exe') | Sort-Object) -join [char]0)) {
    throw 'Inventory must name both runtime files and at least one notice.'
}
foreach ($entry in $notices) {
    if ($entry.name -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*$' -or
        ($entry.name -notmatch '\.(txt|md|license)$' -and $entry.name -notmatch '^(LICENSE|NOTICE|COPYING)(\.[A-Za-z0-9._-]+)?$') -or
        $entry.sha256 -notmatch '^[A-Fa-f0-9]{64}$') { throw 'Invalid notice entry.' }
}
foreach ($entry in $dependencies) {
    if ($entry.name -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*\.dll$' -or $entry.name -in $runtimeNames) {
        throw 'Dependencies must be uniquely named DLLs and cannot replace the ConPTY runtime.'
    }
}
Assert-FlatFiles $noticeDir (@('inventory.json') + $noticeNames)
Assert-FlatFiles $dependency $dependencyNames
foreach ($entry in $notices) {
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $noticeDir $entry.name)).Hash -ne $entry.sha256) {
        throw "SHA-256 mismatch: $($entry.name)"
    }
}
foreach ($entry in $runtimeEntries) { Assert-InventoryEntry $entry $runtime $noticeNames }
foreach ($entry in $dependencies) { Assert-InventoryEntry $entry $dependency $noticeNames }

# All input and destination checks above complete before the first output write.
$payload = Join-Path $releaseDir 'payload'
$noticesOut = Join-Path $payload 'notices'
New-Item -ItemType Directory -Path $noticesOut | Out-Null
foreach ($source in @($binary, $runtime, $dependency)) {
    Get-ChildItem -LiteralPath $source -File -Force | Copy-Item -Destination $payload
}
Get-ChildItem -LiteralPath $noticeDir -File -Force | Copy-Item -Destination $noticesOut
Copy-Item -LiteralPath $license -Destination (Join-Path $payload 'LICENSE')
$readme = @'
CrewDesk — Windows x64

Start crewdesk.exe. Closing the window detaches the GUI; CrewDesk daemon and panes
continue until explicitly stopped through CrewDesk. The optional sign-in startup
task is off by default in the installer. crew.exe is a refusal-only compatibility
guard; use crewdesk-hub.exe for command-line access. crewdesk-cli.exe is a legacy
alias of crewdesk-hub.exe with no version promise. crewdesk-shim.exe is the
per-pane agent shim (CrewDesk copies it as claude/codex/agy into its own home and never
writes provider configuration). Keep all five exes together.

繁體中文：執行 crewdesk.exe。關閉視窗只會中斷圖形介面連線，CrewDesk
背景服務與窗格繼續執行，需透過 CrewDesk 明確停止。安裝程式的登入時
啟動選項預設關閉。crew.exe 僅供阻止舊命令，命令列請使用 crewdesk-hub.exe。
crewdesk-cli 為 crewdesk-hub 的舊版別名，不保證版本相容。crewdesk-shim.exe 為窗格代理程式 shim
（只在 CrewDesk 自己的目錄使用，不修改 claude/codex/agy 設定）。五支 exe 必須放在同一目錄。

Update on Windows
Save your work. If Setup lists CrewDesk files in use, leave Setup at Retry.
Closing the GUI leaves the Hub and its panes running. Once pane work is
finished, close the GUI and open PowerShell in the installed CrewDesk folder.
Run .\crewdesk-hub.exe doctor --json and verify the daemon executable and socket
belong to this installation. Use the same CREWDESK_HOME and CREWDESK_SOCKET
settings as your Hub if customized. Then run .\crewdesk-hub.exe server stop for
that local Hub and choose Retry after it and other listed programs have exited.
Server stop ends the panes and saves the layout when persistence is enabled.
The GUI's Quit all sessions command clears the saved layout.
An unattended update can use /VERYSILENT /NORESTART /LOG="path-to-update.log".
If Setup exits unsuccessfully because files are in use, close them and run Setup again.

Switching from a portable or local copy in the default install folder
After the Hub and GUI have exited, rename the existing CrewDesk folder under
%LOCALAPPDATA%\Programs to CrewDesk-backup or another unused sibling name.
Keep that entire folder, then choose Retry to install into a new CrewDesk folder.
The default app data folder is separate. If customized config or state resides
inside the old program folder, the rename moves it into the backup; decide
where to keep that data and update its configured path before launching again.
To roll back the installation files, finish jobs and exit CrewDesk, then
uninstall the new registered installation. If a CrewDesk folder remains,
rename it to another unused sibling name before renaming the old backup
to CrewDesk. Keep your separate CrewDesk data directory in place.

Windows 更新
請先儲存工作。如果安裝程式列出占用中的檔案，請保留「重試」對話框。
關閉視窗後，Hub 和窗格仍會執行。窗格工作完成後，關閉視窗，在目前安裝目錄
開啟 PowerShell。執行 .\crewdesk-hub.exe doctor --json，核對 daemon 的
executable 和 socket。若有自訂 CREWDESK_HOME 或 CREWDESK_SOCKET，沿用該
Hub 的設定。接著執行 .\crewdesk-hub.exe server stop。等本機 Hub 和其他
占用程式退出後按「重試」。server stop 會結束窗格，啟用持久化時會先儲存
版面配置。GUI 的「結束全部工作階段」會清除已儲存的版面。
無人值守可用 /VERYSILENT /NORESTART /LOG="path-to-update.log"。若因檔案仍在
使用而失敗，先正常關閉占用程式，再執行安裝程式。

從預設安裝位置的可攜版或本機編譯版遷移
確認 GUI 和 Hub 已結束後，把 %LOCALAPPDATA%\Programs 下的 CrewDesk 整個
資料夾重新命名為 CrewDesk-backup 或同層未使用的名稱。保留備份，再按「重試」
安裝到新的 CrewDesk 資料夾。預設資料目錄獨立存放。若把自訂設定或狀態放在
舊程式資料夾內，改名會把它一併移到備份。再次啟動前請確認資料放置的位置，
並更新自訂路徑。若要還原安裝檔，請先正常退出 CrewDesk，再解除
安裝新版本。若 CrewDesk 資料夾仍存在，把它改為同層另一個未使用的名稱，再將舊
備份改回 CrewDesk。獨立的 CrewDesk 資料目錄留在原處。

LAN access is off by default. The installer never changes Windows Firewall.
Enable a TLS hub on an address and subnet you choose, for example:
  crewdesk-hub lan enable --listen 192.168.1.20:7420 --allow-cidr 192.168.1.0/24
Run crewdesk-hub lan pair, then compare the complete SHA-256 fingerprint on both
machines before confirming the client pairing. A paired device has the hub user's
full command privileges. Use crewdesk-hub lan revoke DEVICE_ID to revoke access.

If Windows Firewall blocks your chosen port, an administrator may manually run
the following command after replacing the executable path and port:
  netsh advfirewall firewall add rule name="CrewDesk Hub" dir=in action=allow program="C:\path\crewdesk-hub.exe" profile=private protocol=TCP localport=7420
This is an example for manual execution; setup does not execute it.

區域網路預設關閉，安裝程式不會變更 Windows 防火牆。啟用 TLS hub 後，
請先在兩台電腦比對完整 SHA-256 指紋，再確認配對。防火牆範例需由系統
管理員自行修改路徑與連接埠後執行；配對裝置擁有 hub 使用者的完整命令權限。

See LICENSE, notices/inventory.json and accompanying notices for third-party
runtime and dependency licensing and source hashes.
'@
Set-Content -LiteralPath (Join-Path $payload 'README.txt') -Value $readme -Encoding UTF8
$payloadFiles = @(Get-ChildItem -LiteralPath $payload -File -Recurse | Sort-Object FullName | ForEach-Object {
    [ordered]@{ path = $_.FullName.Substring($payload.Length + 1).Replace('\', '/'); sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLowerInvariant(); bytes = $_.Length }
})
[ordered]@{ schema = 1; product = 'CrewDesk'; version = $Version; architecture = 'x64'; files = $payloadFiles } |
    ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $payload 'manifest.json') -Encoding UTF8
if ($DryRun) {
    Write-Host "Dry run staged validated payload at $payload; archive and installer were not created."
    return
}
$zip = Join-Path $releaseDir "$releaseName.zip"
Compress-Archive -Path (Join-Path $payload '*') -DestinationPath $zip
$setupName = "$releaseName-setup"
& $iscc "/DCrewDeskVersion=$Version" "/DPayloadDir=$payload" "/DInstallerOutputDir=$releaseDir" "/DInstallerBaseName=$setupName" $iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with exit code $LASTEXITCODE; partial output is retained at $releaseDir" }
$setup = Join-Path $releaseDir "$setupName.exe"
if (-not (Test-Path -LiteralPath $setup -PathType Leaf)) { throw 'Inno Setup did not produce the expected installer.' }
$checksums = foreach ($artifact in @($zip, $setup)) {
    "{0}  {1}" -f (Get-FileHash -Algorithm SHA256 -LiteralPath $artifact).Hash.ToLowerInvariant(), (Split-Path -Leaf $artifact)
}
Set-Content -LiteralPath (Join-Path $releaseDir 'SHA256SUMS.txt') -Value $checksums -Encoding ASCII
Write-Host "Created $releaseDir"

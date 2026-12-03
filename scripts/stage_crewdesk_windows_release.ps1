[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^\d{1,5}\.\d{1,5}\.\d{1,5}$')][string]$Version,
    [Parameter(Mandatory)][string]$BinaryDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$IsccPath,
    [string]$ConPtyPackagePath
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot

function Assert-Sha256([string]$Path, [string]$Expected) {
    if ($Expected -notmatch '^[0-9a-f]{64}$' -or
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Expected) {
        throw "SHA-256 mismatch: $Path"
    }
}

function Get-BytesSha256([byte[]]$Bytes) {
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes))
}

function Copy-VerifiedNotice([string]$Source, [string]$Destination, [string]$Expected) {
    $bytes = [IO.File]::ReadAllBytes($Source)
    if ((Get-BytesSha256 $bytes) -ne $Expected) {
        # Git checkout may have converted line endings. Latin1 maps every byte
        # back to itself, preserving all bytes except the line endings we try.
        $encoding = [Text.Encoding]::Latin1
        $lf = $encoding.GetString($bytes).Replace("`r`n", "`n")
        $bytes = $encoding.GetBytes($lf)
        if ((Get-BytesSha256 $bytes) -ne $Expected) {
            $bytes = $encoding.GetBytes($lf.Replace("`n", "`r`n"))
        }
    }
    if ((Get-BytesSha256 $bytes) -ne $Expected) {
        throw "Notice SHA-256 mismatch: $Source"
    }
    [IO.File]::WriteAllBytes($Destination, $bytes)
}

$noticeDir = Join-Path $root 'notices/crewdesk'
$notices = Get-Content -Raw -LiteralPath (Join-Path $noticeDir 'inventory.json') | ConvertFrom-Json
$design = Get-Content -Raw -LiteralPath (Join-Path $root 'docs/design/dependency-license-inventory.json') | ConvertFrom-Json
$runtime = $design.runtime_manifest.data
$packageId = 'microsoft.windows.console.conpty'
if ($runtime.package -ne $packageId -or $runtime.architecture -ne 'x64' -or
    $runtime.version -notmatch '^\d+\.\d+\.\d+$' -or
    $runtime.package_sha256 -notmatch '^[0-9a-f]{64}$') {
    throw 'Expected a pinned x64 Microsoft.Windows.Console.ConPTY package in the design inventory.'
}
$source = "https://api.nuget.org/v3-flatcontainer/$packageId/$($runtime.version)/$packageId.$($runtime.version).nupkg"
if ($runtime.source -cne $source) { throw 'ConPTY source does not match its official NuGet package URL.' }

$entries = [ordered]@{
    'conpty.dll' = 'runtimes/win-x64/native/conpty.dll'
    'OpenConsole.exe' = 'build/native/runtimes/x64/OpenConsole.exe'
}

if (-not $IsccPath) {
    $iscc = Get-Command -Name 'ISCC.exe' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($iscc) { $IsccPath = $iscc.Source }
    else {
        $programFilesX86 = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86)
        if ($programFilesX86) { $IsccPath = Join-Path $programFilesX86 'Inno Setup 6/ISCC.exe' }
    }
}
if (-not $IsccPath -or -not (Test-Path -LiteralPath $IsccPath -PathType Leaf)) {
    throw 'Inno Setup compiler not found. Pass the full ISCC.exe path with -IsccPath.'
}

$binarySource = (Resolve-Path -LiteralPath $BinaryDirectory).ProviderPath
$null = New-Item -ItemType Directory -Path $OutputDirectory -Force
$output = (Resolve-Path -LiteralPath $OutputDirectory).ProviderPath
$name = "crewdesk-$Version"
$packageName = "CrewDesk-$Version-windows-x64"
$zip = Join-Path $output "$name-windows-x86_64-portable.zip"
$setup = Join-Path $output "$packageName-setup.exe"
foreach ($artifact in @($zip, $setup)) {
    if (Test-Path -LiteralPath $artifact) { throw "Output already exists: $artifact" }
}

$work = Join-Path $output ".w-$Version"
$null = New-Item -ItemType Directory -Path $work
$bin = Join-Path $work 'binaries'
$runtimeDir = Join-Path $work 'runtime'
$deps = Join-Path $work 'dependencies'
$verifiedNotices = Join-Path $work 'notices'
$portable = Join-Path $work $name
$null = New-Item -ItemType Directory -Path $bin, $runtimeDir, $deps, $verifiedNotices, $portable

$archivePath = Join-Path $work 'conpty.nupkg'
if ($ConPtyPackagePath) {
    Copy-Item -LiteralPath $ConPtyPackagePath -Destination $archivePath
} else {
    Invoke-WebRequest -Uri $source -OutFile $archivePath
}
Assert-Sha256 $archivePath $runtime.package_sha256

$archive = [IO.Compression.ZipFile]::OpenRead($archivePath)
try {
    foreach ($fileName in $entries.Keys) {
        $manifestEntry = @($runtime.files | Where-Object name -CEQ $fileName)
        $noticeEntry = @($notices.runtime | Where-Object name -CEQ $fileName)
        if ($manifestEntry.Count -ne 1 -or $noticeEntry.Count -ne 1 -or
            $manifestEntry[0].sha256 -ne $noticeEntry[0].sha256) {
            throw "ConPTY inventories disagree: $fileName"
        }
        $entry = $archive.GetEntry($entries[$fileName])
        if ($null -eq $entry) { throw "ConPTY archive is missing $($entries[$fileName])" }
        $file = Join-Path $runtimeDir $fileName
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $file)
        Assert-Sha256 $file $manifestEntry[0].sha256
    }
} finally {
    $archive.Dispose()
}

$binaries = @('crewdesk.exe', 'crewdesk-hub.exe', 'crewdesk-cli.exe', 'crewdesk-shim.exe', 'crew.exe')
foreach ($exe in $binaries) {
    Copy-Item -LiteralPath (Join-Path $binarySource $exe) -Destination $bin
}

Copy-Item -LiteralPath (Join-Path $noticeDir 'inventory.json') -Destination $verifiedNotices
foreach ($notice in $notices.notices) {
    if ($notice.name -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*$' -or
        $notice.sha256 -notmatch '^[0-9a-f]{64}$') {
        throw 'Invalid notice filename or SHA-256 in the inventory.'
    }
    Copy-VerifiedNotice (Join-Path $noticeDir $notice.name) (Join-Path $verifiedNotices $notice.name) $notice.sha256
}

$packageArguments = @{
    Version = $Version
    BinaryDirectory = $bin
    RuntimeDirectory = $runtimeDir
    DependencyDirectory = $deps
    NoticeDirectory = $verifiedNotices
    OutputDirectory = $work
    IsccPath = $IsccPath
}
& (Join-Path $PSScriptRoot 'package_crewdesk.ps1') @packageArguments

$package = Join-Path $work $packageName
$payload = Join-Path $package 'payload'
$stagedSetup = Join-Path $package "$packageName-setup.exe"
if (-not (Test-Path -LiteralPath $stagedSetup -PathType Leaf)) {
    throw "Expected installer missing: $stagedSetup"
}

# Keep the existing portable product directory, documents, and notice hierarchy.
foreach ($fileName in ($binaries + @($entries.Keys))) {
    Copy-Item -LiteralPath (Join-Path $payload $fileName) -Destination $portable
}
foreach ($document in @('LICENSE', 'README.md', 'README.en.md', 'CHANGELOG.md')) {
    Copy-Item -LiteralPath (Join-Path $root $document) -Destination $portable
}
$portableNotices = Join-Path $portable 'notices/crewdesk'
$null = New-Item -ItemType Directory -Path $portableNotices
Get-ChildItem -LiteralPath (Join-Path $payload 'notices') -File |
    Copy-Item -Destination $portableNotices

$reported = (& (Join-Path $portable 'crewdesk-hub.exe') --version | Out-String).Trim()
if ($LASTEXITCODE -ne 0 -or $reported -ne "crewdesk-hub $Version") {
    throw "Staged crewdesk-hub.exe reports '$reported'; expected 'crewdesk-hub $Version'."
}
Compress-Archive -LiteralPath $portable -DestinationPath $zip -CompressionLevel Optimal
Copy-Item -LiteralPath $stagedSetup -Destination $setup
Write-Host "Created $zip"
Write-Host "Created $setup"

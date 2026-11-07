param(
    [Parameter(Mandatory)][string]$BinaryDirectory,
    [Parameter(Mandatory)][string]$OutputPath
)
$ErrorActionPreference = 'Stop'
function Invoke-ControllerStatus([string]$Binary, [string[]]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($Binary)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($argument in $Arguments) { [void]$info.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::Start($info)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit(10000)) {
        $process.Kill()
        $process.WaitForExit()
        throw "Controller status timed out: $Binary"
    }
    $output = $stdout.GetAwaiter().GetResult()
    $errorOutput = $stderr.GetAwaiter().GetResult()
    $exitCode = $process.ExitCode
    $process.Dispose()
    if ($exitCode -ne 0) { throw "Controller status failed ($exitCode): $errorOutput" }
    return ($output | ConvertFrom-Json)
}
$checks = @()
foreach ($name in @('crewdesk-cli.exe', 'crewdesk.exe')) {
    $binary = Join-Path $BinaryDirectory $name
    foreach ($model in @('gpt-6.1-sol', 'gpt-6.1-terra', 'gpt-6-astra')) {
        foreach ($effort in @('low', 'medium', 'high', 'xhigh', 'max')) {
            $status = Invoke-ControllerStatus $binary @('decision', 'status', '--controller-model', $model, '--controller-effort', $effort)
            if ($status.controller_model -ne $model -or $status.controller_effort -ne $effort -or
                $status.controller_probed -ne $false -or $status.mode -ne 'local') {
                throw "Unexpected controller status for $name / $model / $effort"
            }
            $checks += @{ binary=$name; model=$model; effort=$effort; result='PASS'; network=$false }
        }
    }
    $default = Invoke-ControllerStatus $binary @('decision', 'status')
    if ($default.controller_model -ne 'gpt-6-luna' -or $default.controller_effort -ne 'high') {
        throw "$name default changed"
    }
}
@{ status='PASS'; checks=$checks; count=$checks.Count; default='gpt-6-luna/high'; live_api='NOT_RUN' } |
    ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $OutputPath -Encoding utf8
Write-Output "PASS: $($checks.Count) executable/model/effort selections; default preserved; no API calls"

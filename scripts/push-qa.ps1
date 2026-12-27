param([Parameter(Mandatory)][string]$Notes, [switch]$Full)

$ErrorActionPreference = 'Stop'
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '4' }
$self = Get-Process -Id $PID
$priority = $self.PriorityClass
$self.PriorityClass = 'BelowNormal'
try {
    & "$PSScriptRoot\build-installer.ps1" -Qa -Full:$Full
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & "$PSScriptRoot\publish-qa.ps1" -Notes $Notes
    exit $LASTEXITCODE
} finally {
    $self.PriorityClass = $priority
}

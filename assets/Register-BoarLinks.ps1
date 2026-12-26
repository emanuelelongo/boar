$ErrorActionPreference = 'Stop'
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$packagedBinary = Join-Path $PSScriptRoot 'boar.exe'
$binary = if (Test-Path -LiteralPath $packagedBinary) {
    $packagedBinary
} else {
    (Resolve-Path -LiteralPath (Join-Path $target 'release\boar.exe')).Path
}
$protocol = 'HKCU:\Software\Classes\boar'
$command = Join-Path $protocol 'shell\open\command'
if (!(Test-Path -LiteralPath $protocol)) { New-Item -Path $protocol | Out-Null }
Set-Item -Path $protocol -Value 'URL:Boar Note'
New-ItemProperty -Path $protocol -Name 'URL Protocol' -Value '' -PropertyType String -Force | Out-Null
if (!(Test-Path -LiteralPath $command)) { New-Item -Path $command -Force | Out-Null }
Set-Item -Path $command -Value ('"{0}" --open-note-link "%1"' -f $binary)

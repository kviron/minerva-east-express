param(
    [Parameter(Mandatory=$true)][string]$Executable,
    [string]$Version = '0.1.0'
)
$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $Executable).Path
$pluginRoot = Split-Path -Parent $PSScriptRoot
$destination = Join-Path $pluginRoot 'native/oe-core.exe'
$bytes = [IO.File]::ReadAllBytes($source)
if ($bytes.Length -gt 16MB -or $bytes.Length -lt 2 -or $bytes[0] -ne 77 -or $bytes[1] -ne 90) {
    throw 'Expected a Windows executable no larger than 16 MiB.'
}
Copy-Item -LiteralPath $source -Destination $destination
@{version=$Version;apiVersion='0.1';platform='windows-x86_64';sha256=(Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant()} |
    ConvertTo-Json | Set-Content -LiteralPath (Join-Path $pluginRoot 'native/core.json') -Encoding utf8
Write-Output "Bundled OE Core $Version. Rebuild the plugin to include it."

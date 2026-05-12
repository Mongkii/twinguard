# TwinGuard one-shot runner (Windows).
#
# Detects the architecture, downloads the matching prebuilt binary from the
# latest GitHub Release into the per-user TEMP directory, runs it, then
# cleans up. Nothing is installed system-wide.
#
# Usage (PowerShell or Windows Terminal — not Git Bash):
#   irm https://raw.githubusercontent.com/Jasperhino/twinguard/main/install.ps1 | iex

$ErrorActionPreference = 'Stop'

$repo = 'Jasperhino/twinguard'

$arch = switch -Regex ([System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture) {
    'X64'   { 'x86_64' }
    'Arm64' { 'aarch64' }
    default { throw "twinguard: unsupported architecture: $_" }
}

$asset = "twinguard-windows-$arch.exe"
$url   = "https://github.com/$repo/releases/latest/download/$asset"

$tmpDir = Join-Path $env:TEMP ("twinguard-" + [System.Guid]::NewGuid().ToString('N').Substring(0,8))
New-Item -ItemType Directory -Path $tmpDir | Out-Null

try {
    $bin = Join-Path $tmpDir 'twinguard.exe'
    Write-Host "Downloading $asset ..."
    Invoke-WebRequest -Uri $url -OutFile $bin -UseBasicParsing

    & $bin
    $exit = $LASTEXITCODE
} finally {
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
}

exit $exit

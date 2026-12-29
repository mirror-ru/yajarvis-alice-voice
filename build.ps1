param([switch]$Offline)

$ErrorActionPreference = 'Stop'
$target = 'aarch64-unknown-linux-musl'
$buildArgs = @('zigbuild', '--locked', '--release', '--target', $target)
if ($Offline) { $buildArgs += '--offline' }

Push-Location $PSScriptRoot
try {
    cargo @buildArgs
    if ($LASTEXITCODE -ne 0) { throw "Ошибка сборки Cargo ($LASTEXITCODE)" }

    $targetDir = 'target'
    if ($env:CARGO_TARGET_DIR) { $targetDir = $env:CARGO_TARGET_DIR }
    $binary = Join-Path $targetDir "$target\release\alice-voice"
    $archive = Join-Path $PSScriptRoot 'jarvis-plugin-arm64.zip'
    Compress-Archive -LiteralPath $binary, 'plugin.json' -DestinationPath $archive -Force
    Write-Host "Готово: $archive"
} finally {
    Pop-Location
}

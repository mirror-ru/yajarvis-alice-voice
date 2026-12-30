param([switch]$Offline)

$ErrorActionPreference = 'Stop'
$target = 'aarch64-unknown-linux-musl'
$buildArgs = @('zigbuild', '--locked', '--release', '--target', $target)
if ($Offline) { $buildArgs += '--offline' }

$previousFlags = $env:RUSTFLAGS
Push-Location $PSScriptRoot
try {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $env:RUSTFLAGS = "$previousFlags --remap-path-prefix=$cargoHome=/cargo --remap-path-prefix=$PSScriptRoot=/project".Trim()
    cargo @buildArgs
    if ($LASTEXITCODE -ne 0) { throw "Ошибка сборки Cargo ($LASTEXITCODE)" }

    $targetDir = 'target'
    if ($env:CARGO_TARGET_DIR) { $targetDir = $env:CARGO_TARGET_DIR }
    $binary = Join-Path $targetDir "$target\release\alice-voice"
    $archive = Join-Path $PSScriptRoot 'jarvis-plugin-arm64.zip'
    Compress-Archive -LiteralPath $binary, 'plugin.json' -DestinationPath $archive -Force
    $hash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    $sums = Join-Path $PSScriptRoot 'SHA256SUMS'
    [IO.File]::WriteAllText($sums, "$hash  jarvis-plugin-arm64.zip`n", [Text.Encoding]::ASCII)
    Write-Host "Готово: $archive"
} finally {
    $env:RUSTFLAGS = $previousFlags
    Pop-Location
}

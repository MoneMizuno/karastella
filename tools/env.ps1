# 開發環境：只對目前這個 PowerShell 視窗生效（不改系統設定）。用法： . .\tools\env.ps1
# Rust 工具鏈、下載的相依與編譯暫存檔都放在工作區的 .toolchain\。
$root = Split-Path -Parent $PSScriptRoot
$tc = Join-Path $root '.toolchain'
# 工作區沒有放 Rust 時用系統的 rustup：不改它的位置
if (Test-Path (Join-Path $tc 'cargo')) {
  $env:RUSTUP_HOME = Join-Path $tc 'rustup'
  $env:CARGO_HOME  = Join-Path $tc 'cargo'
}
$env:TMP  = Join-Path $tc 'tmp'
$env:TEMP = Join-Path $tc 'tmp'
New-Item -ItemType Directory -Force $env:TMP | Out-Null
# MinGW-w64（dlltool 等；windows-sys 在 gnu 工具鏈上要用）放在 .toolchain\mingw\
$mingwBin = Join-Path (Join-Path $tc 'mingw') 'bin'
$cargoBin = Join-Path (Join-Path $tc 'cargo') 'bin'
foreach ($bin in @($mingwBin, $cargoBin)) {
  if (-not (Test-Path $bin)) { continue }
  if (-not (($env:Path -split ';') -contains $bin)) { $env:Path = "$bin;$env:Path" }
}
# 綁定套件（karastella-py）的測試程式要 python3.dll；放在最後面，不蓋過自己裝的 Python
$pyDir = Join-Path $tc 'python'
if ((Test-Path (Join-Path $pyDir 'python3.dll')) -and -not (($env:Path -split ';') -contains $pyDir)) { $env:Path = "$env:Path;$pyDir" }
# wasi-sdk（C 的範例外掛編成 Wasm 用）放在 .toolchain\wasi-sdk-<版本>-<平台>\；不加進 PATH，xtask 用 WASI_SDK_PATH 找
$wasi = Get-ChildItem -Directory -Path $tc -Filter 'wasi-sdk-*' -ErrorAction SilentlyContinue | Sort-Object Name | Select-Object -Last 1
if ($wasi) { $env:WASI_SDK_PATH = $wasi.FullName }
# 本機設定（不進版本控制；例如 KARASTELLA_SCAN_PATTERNS、KARASTELLA_CHECK_HOOK），有才讀
$localEnv = Join-Path $PSScriptRoot 'env.local.ps1'
if (Test-Path $localEnv) { . $localEnv }

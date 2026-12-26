# 第一次建置前的準備（Windows）：把需要的工具與來源檔放進工作區的 .toolchain\。只寫工作區，不改系統設定。
# 在 PowerShell 裡、原始碼的資料夾執行：
#
#   Set-ExecutionPolicy -Scope Process Bypass -Force     （Windows 預設不准執行指令碼；這一行只影響這個視窗）
#   .\tools\bootstrap.ps1 [-For check]
#
#   studio（預設）  建置 Studio 與桌面歌詞
#   check           完整檢查（cargo xtask check）
#   release         完整的可攜版（播放器的 SDK 與 Visual Studio Build Tools 要另外取得，執行時會列出）
#   data            只有字型與辭典的來源檔
#   distribute      對外散佈另需的（安裝程式的製作工具、Qt 的原始碼）
#   可以一次給幾個，例如 -For check,release。
#
# 會從各專案的官方網站下載（網址、大小與 SHA-256 列在 tools\sources.json），再經 rustup、pip、cargo 取得 Rust 與套件。
# 已經有的不重抓，中途停下來可以再執行一次。
param([string[]]$For = @('studio'))
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # 進度列會讓 Invoke-WebRequest 慢很多
$For = @($For | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$root = Split-Path -Parent $PSScriptRoot
$tc = Join-Path $root '.toolchain'
Set-Location $root

# ISE 會把各工具寫到標準錯誤的一般訊息當成錯誤而中止
if ($Host.Name -like '*ISE*') { throw '請改用 PowerShell 或 Windows 終端機的視窗執行，不要用 PowerShell ISE。' }

function Stop-IfFailed([string]$What) {
  if ($LASTEXITCODE -ne 0) { throw "$What：失敗（結束碼 $LASTEXITCODE；原因在上面）" }
}

# MinGW-w64 的連結程式打不開有空格、中文的路徑（工具鏈就放在這個資料夾底下）
if ($root -match '[^\x21-\x7e]') {
  throw "這個資料夾的路徑含有空格或非英文的字元：$root。編譯工具不支援這種路徑，請把原始碼移到只有英文字母與數字的位置（例如 C:\src\karastella），再執行一次。"
}
# Windows 沒有開啟長路徑支援時，一條路徑最長 259 個字元；工具與 Python 套件裡最長的約佔 190 個
$long = 0
try { $long = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem' -Name LongPathsEnabled).LongPathsEnabled } catch { }
if ($long -ne 1 -and $root.Length -gt 60) {
  throw "這個資料夾的路徑有 $($root.Length) 個字元，太長：Windows 沒有開啟長路徑支援時，最長 60 個。請把原始碼移到較短的位置（例如 C:\src\karastella），再執行一次。"
}

# 1. Python：先由這支取得，其餘的下載與核對都由它做
$py = Join-Path $tc 'python\python.exe'
if (-not (Test-Path $py)) {
  if (Test-Path (Join-Path $tc 'python')) { throw '.toolchain\python 不完整：請刪除這個資料夾，再執行一次' }
  $item = (Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot 'sources.json') | ConvertFrom-Json).sources | Where-Object { $_.id -eq 'cpython' }
  $file = Join-Path $root ($item.path -replace '/', '\')
  if (-not (Test-Path $file)) {
    New-Item -ItemType Directory -Force (Split-Path -Parent $file) | Out-Null
    Write-Host "下載　$($item.name) $($item.version)"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -UseBasicParsing -Uri $item.url -OutFile "$file.part"
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath "$file.part").Hash -ne $item.sha256) {
      Remove-Item -LiteralPath "$file.part"
      throw "$($item.name)：下載到的內容不對（SHA-256 不符），已刪除。請確認網路（例如代理伺服器回傳的登入頁），再執行一次。"
    }
    Move-Item -LiteralPath "$file.part" -Destination $file
  }
  if ((Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash -ne $item.sha256) {
    throw "$($item.path) 的 SHA-256 不符：請移開那個檔之後再執行一次"
  }
  # 先解到旁邊、完整了才改名：中途停下來不會留下缺檔的 Python
  $part = Join-Path $tc 'python.part'
  if (Test-Path $part) { Remove-Item -Recurse -Force -LiteralPath $part }
  New-Item -ItemType Directory -Force $part | Out-Null
  & "$env:SystemRoot\System32\tar.exe" -xf $file -C $part   # 壓縮檔的最上層就是 python 資料夾
  Stop-IfFailed '解開 Python'
  Set-Content -LiteralPath (Join-Path $part 'python\.source-sha256') -Value $item.sha256 -Encoding Ascii
  Move-Item -LiteralPath (Join-Path $part 'python') -Destination (Join-Path $tc 'python')
  Remove-Item -Recurse -Force -LiteralPath $part
}

# 2. 其他工具、字型與辭典的來源檔
$kinds = @($For | ForEach-Object { '--for'; $_ })
& $py -I -B -X utf8 (Join-Path $PSScriptRoot 'fetch_sources.py') @kinds
Stop-IfFailed '取得來源檔'
if (-not @($For | Where-Object { $_ -in 'studio', 'check', 'release', 'all' }).Count) {
  Write-Host ''
  Write-Host '來源檔備妥了。'
  return
}

# 3. Rust：版本與元件照 rust-toolchain.toml；rustup 維持清單上的版本，不自動更新
$env:RUSTUP_HOME = Join-Path $tc 'rustup'
$env:CARGO_HOME = Join-Path $tc 'cargo'
if (-not (Test-Path (Join-Path $env:CARGO_HOME 'bin\rustup.exe'))) {
  & (Join-Path $tc 'downloads\rustup-init.exe') -y --no-modify-path --profile minimal --default-host x86_64-pc-windows-gnu --default-toolchain none
  Stop-IfFailed '安裝 rustup'
}
. (Join-Path $PSScriptRoot 'env.ps1')
rustup toolchain install --no-self-update
Stop-IfFailed '安裝 Rust'

# 4. Python 套件（快取也放工作區；裝到別處或只准虛擬環境的個人設定在這裡不算）
$env:PIP_CACHE_DIR = Join-Path $tc 'pip-cache'
foreach ($v in 'PIP_TARGET', 'PIP_PREFIX', 'PIP_ROOT') { Remove-Item "Env:$v" -ErrorAction SilentlyContinue }
$env:PIP_USER = '0'
$env:PIP_REQUIRE_VIRTUALENV = '0'
& $py -I -B -X utf8 -m pip install --disable-pip-version-check -r (Join-Path $PSScriptRoot 'requirements.txt')
Stop-IfFailed '安裝 Python 套件'

# 5. 完整檢查另需的
if (@($For | Where-Object { $_ -in 'check', 'all' }).Count) {
  rustup target add wasm32-unknown-unknown
  Stop-IfFailed '加入 wasm32-unknown-unknown'
  if (-not (Test-Path (Join-Path $env:CARGO_HOME 'bin\cargo-deny.exe'))) {
    cargo install cargo-deny --version 0.20.2 --locked
    Stop-IfFailed '安裝 cargo-deny'
  }
}

Write-Host ''
Write-Host '準備好了。接著在這個視窗執行（另開的 PowerShell 視窗要先執行 Set-ExecutionPolicy -Scope Process Bypass -Force）：'
Write-Host '  . .\tools\env.ps1'
Write-Host '  cargo xtask studio'
if (@($For | Where-Object { $_ -in 'release', 'all' }).Count) {
  Write-Host '建置可攜版（上面列為「自行取得」的項目要先放好）：'
  Write-Host '  cargo xtask release --portable'
}

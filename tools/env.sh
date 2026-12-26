# 開發環境：只對目前這個 shell 生效（不改系統設定）。用法： source tools/env.sh（bash；zsh 沒有 BASH_SOURCE，用 $0）
# Rust 工具鏈、下載的相依與編譯暫存檔都放在工作區的 .toolchain/。
_kroot="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)"
# 工作區沒有放 Rust 時用系統的 rustup：不改它的位置
if [ -d "$_kroot/.toolchain/cargo" ]; then
  export RUSTUP_HOME="$_kroot/.toolchain/rustup"
  export CARGO_HOME="$_kroot/.toolchain/cargo"
fi
export TMP="$_kroot/.toolchain/tmp"
export TEMP="$TMP"
export TMPDIR="$TMP"
mkdir -p "$TMP"
# MinGW-w64（dlltool 等；windows-sys 在 gnu 工具鏈上要用）放在 .toolchain/mingw/
for _d in "$_kroot/.toolchain/mingw/bin" "$_kroot/.toolchain/cargo/bin"; do
  [ -d "$_d" ] || continue
  case ":$PATH:" in
    *":$_d:"*) ;;
    *) export PATH="$_d:$PATH" ;;
  esac
done
unset _d
# 綁定套件（karastella-py）的測試程式要 python3.dll（Windows）；放在最後面，不蓋過自己裝的 Python
if [ -f "$_kroot/.toolchain/python/python3.dll" ]; then
  case ":$PATH:" in
    *":$_kroot/.toolchain/python:"*) ;;
    *) export PATH="$PATH:$_kroot/.toolchain/python" ;;
  esac
fi
# wasi-sdk（C 的範例外掛編成 Wasm 用）放在 .toolchain/wasi-sdk-<版本>-<平台>/；不加進 PATH，xtask 用 WASI_SDK_PATH 找
_w=""
for _d in $(ls "$_kroot/.toolchain" 2>/dev/null | grep '^wasi-sdk-'); do
  if [ -d "$_kroot/.toolchain/$_d" ]; then _w="$_d"; fi # 同名的壓縮檔不算
done
[ -n "$_w" ] && [ -d "$_kroot/.toolchain/$_w" ] && export WASI_SDK_PATH="$_kroot/.toolchain/$_w"
unset _w
# 本機設定（不進版本控制；例如 KARASTELLA_SCAN_PATTERNS、KARASTELLA_CHECK_HOOK），有才讀
[ -f "$_kroot/tools/env.local.sh" ] && . "$_kroot/tools/env.local.sh"
unset _kroot

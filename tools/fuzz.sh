#!/bin/bash
# 模糊測試短跑：在 Linux 跑（要 nightly 與 cargo-fuzz）。
# 用法：bash tools/fuzz.sh [每個目標的秒數，預設 60] [目標…]
# - 種子：tests/fixtures/ 的合成樣本匯入 fuzz/corpus/<目標>/（不進版本控制）
# - 條件：每個輸入 1 秒內、記憶體 2 GB 以內（-timeout=1、-rss_limit_mb=2048）
# - 抓到的崩潰在 fuzz/artifacts/<目標>/；確認後搬進 fuzz/regressions/<目標>/（進版本控制，主 workspace 的回歸測試每次讀）
set -u
cd "$(dirname "$0")/.."
SECS="${1:-60}"; shift || true
# 沒有工具時每個目標都跑不起來：先停，不寫成通過
cargo +nightly fuzz --version >/dev/null 2>&1 || { echo "✗ 沒有 nightly 或 cargo-fuzz：rustup toolchain install nightly，再執行 cargo install cargo-fuzz --locked"; exit 2; }
TARGETS="${*:-read_vtt read_ass read_srt read_a2 read_dot read_spec read_simple sniff encoding project skin_toml font_scan bridge plugin_output}"
fail=0
for t in $TARGETS; do
  c="fuzz/corpus/$t"; mkdir -p "$c"
  case "$t" in
    read_*|sniff|encoding) find tests/fixtures/formats tests/fixtures/recognize -type f ! -name '*.json' ! -name '*.toml' -size -64k -exec cp -n {} "$c/" \; 2>/dev/null ;;
    project) find tests/fixtures fuzz/regressions/project \( -name '*.kstproj' -o -name '*.ktnproj' \) -exec cp -n {} "$c/" \; 2>/dev/null ;;
    font_scan) find fuzz/regressions \( -name '*.ttf' -o -name '*.otf' \) -exec cp -n {} "$c/" \; 2>/dev/null ;;
    skin_toml) find tests/fixtures assets -name 'skin.toml' -exec cp -n {} "$c/" \; 2>/dev/null ;;
  esac
  echo "== $t（種子 $(ls "$c" | wc -l) 個，$SECS 秒）"
  log="fuzz/artifacts/$t.log"; mkdir -p fuzz/artifacts
  (cd fuzz && cargo +nightly fuzz run "$t" "corpus/$t" -- -max_total_time="$SECS" -timeout=1 -rss_limit_mb=2048 -print_final_stats=1) > "$log" 2>&1; ran=$?
  grep -aE "Done|stat::number_of_executed_units|ERROR|SUMMARY|crash-|timeout-|oom-" "$log" | tail -6
  # 逾時的單獨再跑三次：都在時限內＝那一刻機器卡住了，不是輸入慢（改名留著，不算抓到）
  for f in fuzz/artifacts/"$t"/timeout-*; do
    [ -f "$f" ] || continue
    if (cd fuzz && for _ in 1 2 3; do cargo +nightly fuzz run "$t" "../$f" -- -runs=1 -timeout=1 >/dev/null 2>&1 || exit 1; done); then
      mv -- "$f" "$(dirname "$f")/stalled-${f##*/timeout-}"; echo "  $t：${f##*/} 單獨跑沒有逾時，不算"; ran=0
    fi
  done
  if ls fuzz/artifacts/"$t"/ 2>/dev/null | grep -qE '^(crash|timeout|oom|leak)-'; then echo "✗ $t 抓到問題：fuzz/artifacts/$t/"; fail=1
  elif [ "$ran" != 0 ]; then echo "✗ $t 沒有跑完（結束碼 $ran；$log）"; tail -5 "$log"; fail=1
  else echo "✓ $t"; fi
done
exit $fail

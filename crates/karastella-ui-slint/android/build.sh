#!/bin/bash
# Android App 的打包（Linux 建置環境；build-tools 35、NDK r30（和 Skia 預編檔同一代）、JDK 17、python3）。
# 步驟：cargo build（cdylib）→ javac＋d8 → aapt2 link → 加進 .so、dex 與素材 → zipalign → 簽章 → 檢查。
#
# 用法：build.sh <輸出資料夾>   結果：<輸出資料夾>/<名稱>.apk，最後一行 `APK_BUILT <大小> <sha256>`。
#
# 兩種建置（docs/design/branding.md §2）：
#   開發版（預設）：可以除錯、名稱是中性名稱加「（非官方建置）」，功能和正式版相同；用 crates/.android/debug.keystore 簽，
#     沒有這個檔時在建置資料夾產生一把除錯用的；KARASTELLA_APK_KEYSTORE 可以改用別把（密碼預設 android）。
#   正式版 KARASTELLA_ANDROID_RELEASE=1：不能除錯、一定附授權聲明（缺一份全文就停）、一定附字型包與辭典；
#     名稱照樣是中性的，另外給 KARASTELLA_ANDROID_OFFICIAL=1 才顯示正式名稱（只給本專案的發行流程用）；
#     只能配 KARASTELLA_APP=next 與 KARASTELLA_STUDIO=1（「授權與第三方聲明」的畫面在那裡）。
#     金鑰由環境變數指定：
#       KARASTELLA_APK_KEYSTORE（金鑰檔）、KARASTELLA_APK_KEYSTORE_PASS（密碼）、
#       KARASTELLA_APK_KEY_ALIAS（可省）、KARASTELLA_APK_KEY_PASS（可省，預設同金鑰檔的密碼）。
#     沒有指定金鑰檔時不簽，結果是 <名稱>-unsigned.apk（要自己簽過才能安裝）；這支不會產生金鑰。
#
# 版本：發行流程給 KARASTELLA_RELEASE_SERIAL=<序號>（1～65535，每次發行加一）——顯示的版本是 `<套件版本>-alpha.<序號>`
#   （「關於」也讀同一個），系統比新舊用的版本代碼是 20000000＋序號；序號只加不減，較舊的才裝不回去。沒給時照 manifest 寫的。
#
# 兩個 App（可以並存；docs/design/tablet-adaptation.md §6）：
#   KARASTELLA_APP=demo（預設）：示範，套件名 io.github.karastella.demo。
#   KARASTELLA_APP=next：套件名 io.github.karastella，cargo 加 --features app-next，輸出 karastella-app.apk。
#     KARASTELLA_STUDIO=1：把 Studio 一起編進去。
#     KARASTELLA_FONTPACK=<tools/fontpack.py 產生的 mincho 資料夾>：附明體包（放進 assets/fontpack/mincho/，App 第一次啟動時複製出來）。
#     KARASTELLA_DICTIONARY=<cargo xtask dict 產生的資料夾>：附讀音自動推測的辭典（KARASTELLA_STUDIO=1 時）。
#     這兩項沒給就停，免得做出少了內容的安裝檔；真的不要附時寫 none（正式版不接受）。
#   Java 類別與 JNI 名稱相同，只換 manifest 的 package；兩個 App 各有自己的資料夾與權限。
#   兩個 App 共用同一個 CARGO_TARGET_DIR（依賴只編一次），.so 在打包當下才複製進 APK。
#
# 架構：KARASTELLA_ABIS 列要打進 APK 的架構，兩種的 .so 放進同一個 APK，系統照裝置挑。預設兩種（部分電視盒只有
#   armeabi-v7a）；只要 64 位元時給 KARASTELLA_ABIS=arm64-v8a。32 位元要先 `rustup target add armv7-linux-androideabi`。
# 其他環境變數：ANDROID_HOME、ANDROID_NDK_ROOT、CARGO_TARGET_DIR（預設是工作區的 target/）。
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out=${1:?要給輸出資料夾}
app=${KARASTELLA_APP:-demo}
case "$app" in
  demo) name=karastella-lyrics-demo; pkg=io.github.karastella.demo; features="" ;;
  next) name=karastella-app; pkg=io.github.karastella; features=app-next ;;
  *) echo "KARASTELLA_APP 只能是 demo 或 next：$app" >&2; exit 1 ;;
esac
if [ "${KARASTELLA_STUDIO:-0}" = 1 ]; then
  [ "$app" = next ] || { echo "KARASTELLA_STUDIO=1 只能配 KARASTELLA_APP=next" >&2; exit 1; }
  features=app-next,android-studio
fi
release=${KARASTELLA_ANDROID_RELEASE:-0}
case "$release" in 0 | 1) ;; *) echo "KARASTELLA_ANDROID_RELEASE 只能是 0 或 1：$release" >&2; exit 1 ;; esac
official=${KARASTELLA_ANDROID_OFFICIAL:-0}
case "$official" in 0 | 1) ;; *) echo "KARASTELLA_ANDROID_OFFICIAL 只能是 0 或 1：$official" >&2; exit 1 ;; esac
if [ "$official" = 1 ] && [ "$release" != 1 ]; then echo "KARASTELLA_ANDROID_OFFICIAL=1 只能配正式版（KARASTELLA_ANDROID_RELEASE=1）" >&2; exit 1; fi
if [ "$release" = 1 ] && { [ "$app" != next ] || [ "${KARASTELLA_STUDIO:-0}" != 1 ]; }; then
  echo "正式版要 KARASTELLA_APP=next 與 KARASTELLA_STUDIO=1" >&2; exit 1
fi
serial=${KARASTELLA_RELEASE_SERIAL:-}
if [ -n "$serial" ]; then
  case "$serial" in 0* | *[!0-9]* | ??????*) ok=0 ;; *) ok=$((serial <= 65535)) ;; esac
  [ "$ok" = 1 ] || { echo "KARASTELLA_RELEASE_SERIAL 要是 1～65535 的整數：$serial" >&2; exit 1; }
  export KARASTELLA_RELEASE_SERIAL
else
  unset KARASTELLA_RELEASE_SERIAL
fi
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
NDK=${ANDROID_NDK_ROOT:-$ANDROID_HOME/ndk/30.0.16248370}
TC=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin
BT=$ANDROID_HOME/build-tools/35.0.0
JAR=$ANDROID_HOME/platforms/android-35/android.jar
grep -q "^Pkg.Revision *= *30\.0\.16248370\b" "$NDK/source.properties" 2>/dev/null || { echo "需要 Android NDK 30.0.16248370：$NDK 沒有或是別的版本（見 android/README.md）" >&2; exit 1; }
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$root/target}
# 32 位元的 Skia 沒有預先編好的檔，從原始碼編：它找 ANDROID_NDK；bindgen 用 NDK 附的 libclang（系統的版本太舊時看不懂 NDK 的標頭）
export ANDROID_NDK=$NDK
export LIBCLANG_PATH=${LIBCLANG_PATH:-$NDK/toolchains/llvm/prebuilt/linux-x86_64/lib}
# 附帶的內容：字型包與辭典都要說清楚
fontpack="" dictionary=""
if [ "$app" = next ]; then
  need() { # <環境變數> <值> <是什麼> <怎麼產生>
    [ -n "$2" ] || { echo "$1 沒有設定：要附$3（$4）。不附時寫 none；做法見 android/README.md" >&2; exit 1; }
    if [ "$2" = none ] && [ "$release" = 1 ]; then echo "正式版一定要附$3（$1）" >&2; exit 1; fi
  }
  need KARASTELLA_FONTPACK "${KARASTELLA_FONTPACK:-}" 明體字型包 "tools/fontpack.py mincho"
  [ "$KARASTELLA_FONTPACK" = none ] || fontpack=$KARASTELLA_FONTPACK
  if [ "${KARASTELLA_STUDIO:-0}" = 1 ]; then
    need KARASTELLA_DICTIONARY "${KARASTELLA_DICTIONARY:-}" 讀音自動推測的辭典 "cargo xtask dict"
    [ "$KARASTELLA_DICTIONARY" = none ] || dictionary=$KARASTELLA_DICTIONARY
  fi
fi
# 簽章：建之前先查，免得編完才發現不能簽
KS=${KARASTELLA_APK_KEYSTORE:-}
sign=(--ks-pass env:KARASTELLA_APK_KEYSTORE_PASS)
# 正式名稱（核心 brand）要明講才用
if [ "$official" = 1 ]; then export KARASTELLA_OFFICIAL_BRAND=1; else unset KARASTELLA_OFFICIAL_BRAND; fi
if [ "$release" = 1 ]; then
  if [ -n "$KS" ] && [ -z "${KARASTELLA_APK_KEYSTORE_PASS:-}" ]; then
    echo "給了 KARASTELLA_APK_KEYSTORE，也要給 KARASTELLA_APK_KEYSTORE_PASS" >&2; exit 1
  fi
else
  export KARASTELLA_APK_KEYSTORE_PASS=${KARASTELLA_APK_KEYSTORE_PASS:-android}
  if [ -z "$KS" ]; then
    KS=$root/crates/.android/debug.keystore
    if [ ! -f "$KS" ]; then
      # 換一把金鑰就不能覆蓋已經裝好的那一版：留在建置資料夾，下次用同一把
      KS=$CARGO_TARGET_DIR/debug.keystore
      if [ ! -f "$KS" ]; then
        mkdir -p "$CARGO_TARGET_DIR"
        keytool -genkeypair -keystore "$KS" -storetype PKCS12 -storepass:env KARASTELLA_APK_KEYSTORE_PASS -alias androiddebugkey \
          -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
        echo "已產生除錯用的簽章金鑰：$KS"
      fi
    fi
  fi
fi
[ -z "$KS" ] || [ -f "$KS" ] || { echo "找不到簽章金鑰：$KS" >&2; exit 1; }
[ -z "${KARASTELLA_APK_KEY_ALIAS:-}" ] || sign+=(--ks-key-alias "$KARASTELLA_APK_KEY_ALIAS")
[ -z "${KARASTELLA_APK_KEY_PASS:-}" ] || sign+=(--key-pass env:KARASTELLA_APK_KEY_PASS)

work=$(mktemp -d)
cp -p "$root/Cargo.lock" "$work/Cargo.lock"
trap 'cp -p "$work/Cargo.lock" "$root/Cargo.lock"; rm -rf "$work"' EXIT
# 本專案對 Slint Android 後端的修改（slint-backend/README.md；手把、兩手打點、兩指手勢、鍵盤的「完成」等）：每一種建置都套。
# 從 cargo 下載的上游原始碼做出改好的一份，放在建置資料夾，用 cargo --config 的 patch.crates-io 換上；套不上就停。
# 換上之後 cargo 會改 Cargo.lock 的那一項，結束時放回原樣
backend=$(python3 -I -B "$here/slint-backend/apply.py" "$CARGO_TARGET_DIR/slint-android-backend") || exit 1
patch_args=(--config "patch.crates-io.i-slint-backend-android-activity.path=\"$backend\"")
export KARASTELLA_SLINT_ANDROID_PATCH=$backend  # build.rs 照它開 kt_touch_down
echo "Slint 的 Android 後端（已套上修改）：$backend"

# 程式庫裡不留建置機器的路徑（錯誤訊息會帶原始碼的位置）：換成短名稱。範圍大的排前面——對到好幾條時用最後一條
remap=""
for m in "$HOME=home" "${RUSTUP_HOME:-$HOME/.rustup}=rustup" "${CARGO_HOME:-$HOME/.cargo}=cargo" "$root=karastella" "$CARGO_TARGET_DIR=target"; do
  remap+=$'\x1f'"--remap-path-prefix=$m"
done
# 1. 原生程式庫：交叉編譯的環境變數（名字含連字號的用 env 傳）；每個架構各編一次
api=30
abis=${KARASTELLA_ABIS:-arm64-v8a armeabi-v7a}
mkdir -p "$out" "$work/classes" "$CARGO_TARGET_DIR/cargo-apk-temp-extra-link-libraries"
for abi in $abis; do
  # （Android 的架構名, Rust 的目標, clang 的目標）
  case "$abi" in
    arm64-v8a) rt=aarch64-linux-android; ct=aarch64-linux-android ;;
    armeabi-v7a) rt=armv7-linux-androideabi; ct=armv7a-linux-androideabi ;;
    *) echo "KARASTELLA_ABIS 只能有 arm64-v8a、armeabi-v7a：$abi" >&2; exit 1 ;;
  esac
  up=$(echo "$rt" | tr 'a-z-' 'A-Z_')
  rustflags="-Clink-arg=--target=$ct$api"$'\x1f'"-L"$'\x1f'"$CARGO_TARGET_DIR/cargo-apk-temp-extra-link-libraries$remap"
  echo "== 原生程式庫：$abi（$rt）"
  (cd "$here/.." && env \
    "AR_$rt=$TC/llvm-ar" \
    "CARGO_ENCODED_RUSTFLAGS=$rustflags" \
    "CARGO_TARGET_${up}_AR=$TC/llvm-ar" \
    "CARGO_TARGET_${up}_LINKER=$TC/clang" \
    "CC_$rt=$TC/clang" \
    "CFLAGS_$rt=--target=$ct$api" \
    "CXXFLAGS_$rt=--target=$ct$api" \
    "CXX_$rt=$TC/clang++" \
    cargo "${patch_args[@]}" build --target "$rt" --lib --release ${features:+--features "$features"})
  so=$CARGO_TARGET_DIR/$rt/release/libkarastella_ui_slint.so
  [ -f "$so" ] || { echo "沒有 .so：$so" >&2; exit 1; }
  mkdir -p "$work/stage/lib/$abi"
  cp "$so" "$work/stage/lib/$abi/"
done
# 2. Java（KarastellaActivity）→ classes.dex
mapfile -t src < <(find "$here/java" -name '*.java' | sort)
javac -source 11 -target 11 -Xlint:-options -encoding UTF-8 -classpath "$JAR" -d "$work/classes" "${src[@]}"
mapfile -t cls < <(find "$work/classes" -name '*.class' | sort)
"$BT/d8" --release --min-api "$api" --lib "$JAR" --output "$work/stage" "${cls[@]}"
# 3. manifest → 空殼 APK；加進 .so 與 dex
# 只換 manifest 的 package（類別名稱都是完整寫法，不受影響）；名稱在字串資源裡
# （分享記錄檔的 authorities 跟著套件名：兩個 App 用同一個名字就不能一起裝）
sed -e "s/package=\"io\.github\.karastella\.demo\"/package=\"$pkg\"/" \
  -e "s/authorities=\"io\.github\.karastella\.demo\.share\"/authorities=\"$pkg.share\"/" \
  "$here/AndroidManifest.xml" > "$work/AndroidManifest.xml"
version=$(sed -n 's/.*android:versionName="\([^"]*\)".*/\1/p' "$work/AndroidManifest.xml")
code=$(sed -n 's/.*android:versionCode="\([0-9]*\)".*/\1/p' "$work/AndroidManifest.xml")
if [ -n "$serial" ]; then
  sed -i -e "s/android:versionName=\"[^\"]*\"/android:versionName=\"$version-alpha.$serial\"/" \
    -e "s/android:versionCode=\"[0-9]*\"/android:versionCode=\"$((20000000 + serial))\"/" "$work/AndroidManifest.xml"
  version=$version-alpha.$serial code=$((20000000 + serial))
fi
grep -q "package=\"$pkg\"" "$work/AndroidManifest.xml" || { echo "manifest 的套件名沒換到（$pkg）" >&2; exit 1; }
grep -q "authorities=\"$pkg.share\"" "$work/AndroidManifest.xml" || { echo "manifest 的分享名稱沒換到（$pkg）" >&2; exit 1; }
# 系統畫面上的名稱（桌面圖示、快速設定），照系統語言；寫法同核心 brand（docs/design/branding.md §1）
strings() { # <資源資料夾> <App 的名稱> <快速設定那一格的名稱>
  mkdir -p "$work/strings/$1"
  printf '<?xml version="1.0" encoding="utf-8"?>\n<resources>\n  <string name="app_name">%s</string>\n  <string name="keep_awake">%s</string>\n</resources>\n' "$2" "$3" > "$work/strings/$1/strings.xml"
}
if [ "$official" = 1 ]; then
  brand=Karastella; mark=("" "" "" "")
else
  brand="Lyric Studio"; mark=(" (Unofficial build)" "（非官方建置）" " (非公式ビルド)" " (비공식 빌드)")
fi
demo=("" "" "" ""); [ "$app" = demo ] && demo=(" Demo" " 示範" " デモ" " 데모")
strings values "$brand${demo[0]}${mark[0]}" "$brand Stay awake"
strings values-zh "$brand${demo[1]}${mark[1]}" "$brand 常亮"
strings values-ja "$brand${demo[2]}${mark[2]}" "$brand 画面をオンのまま"
strings values-ko "$brand${demo[3]}${mark[3]}" "$brand 화면 켜짐 유지"
"$BT/aapt2" compile --dir "$work/strings" -o "$work/strings.zip"
# 資源（通知展開後的版面、圖示；Java 用名字找，不產生 R 類別）
res=$here/res
if [ "$official" != 1 ]; then
  # 正式的圖示只給官方建置；其他建置用 KARASTELLA_ICONS 選的一套（沒寫時 ripple）。只放最大的一張，系統自己縮小
  icons=${KARASTELLA_ICONS:-ripple}
  [ -f "$here/icons/$icons.png" ] || { echo "KARASTELLA_ICONS 沒有這一套圖示：$icons" >&2; exit 1; }
  res=$work/res
  for d in "$here"/res/*/; do
    d=$(basename "$d")
    case $d in mipmap-*) ;; *) mkdir -p "$res/$d"; cp "$here/res/$d"/* "$res/$d/" ;; esac
  done
  mkdir -p "$res/mipmap-xxxhdpi"
  cp "$here/icons/$icons.png" "$res/mipmap-xxxhdpi/ic_launcher.png"
fi
"$BT/aapt2" compile --dir "$res" -o "$work/res.zip"
res_args=(-R "$work/res.zip" -R "$work/strings.zip" --auto-add-overlay)
# 開發版才能除錯
[ "$release" = 1 ] || res_args+=(--debug-mode)
"$BT/aapt2" link -I "$JAR" --manifest "$work/AndroidManifest.xml" "${res_args[@]}" -o "$work/u.apk"
# 新版：明體包（manifest.json 列的檔都要在，大小與 SHA-256 要對）
if [ -n "$fontpack" ]; then
  fp=$fontpack
  [ -f "$fp/manifest.json" ] || { echo "明體包沒有 manifest.json：$fp" >&2; exit 1; }
  mkdir -p "$work/stage/assets/fontpack/mincho"
  python3 - "$fp" "$work/stage/assets/fontpack/mincho" <<'PY'
import hashlib, json, os, shutil, sys
src, dst = sys.argv[1], sys.argv[2]
m = json.load(open(os.path.join(src, "manifest.json"), encoding="utf-8"))
if not m["files"]:
    sys.exit("明體包的清單是空的")
for f in m["files"]:
    p = os.path.join(src, f["name"])
    if os.path.getsize(p) != f["bytes"] or hashlib.sha256(open(p, "rb").read()).hexdigest() != f["sha256"]:
        sys.exit(f"檔案和清單不符：{f['name']}")
    shutil.copyfile(p, os.path.join(dst, f["name"]))
shutil.copyfile(os.path.join(src, "manifest.json"), os.path.join(dst, "manifest.json"))
if os.path.isdir(os.path.join(src, "licenses")):
    shutil.copytree(os.path.join(src, "licenses"), os.path.join(dst, "licenses"))
print("明體包：", len(m["files"]), "個檔")
PY
fi
# Studio 的讀音自動推測（design/auto-reading §2.6；Android 也帶辭典）：KARASTELLA_DICTIONARY＝`cargo xtask dict`
# 產生的資料夾；照 SHA256SUMS 逐檔核對後放進 assets/dictionary/（App 第一次啟動在背景複製到 App 資料夾，android.rs 的 dictionary）
if [ -n "$dictionary" ]; then
  python3 - "$dictionary" "$work/stage/assets/dictionary" <<'PY'
import hashlib, os, shutil, sys
src, dst = sys.argv[1], sys.argv[2]
sums = os.path.join(src, "SHA256SUMS")
lines = [l for l in open(sums, encoding="utf-8").read().splitlines() if l.strip()]
for line in lines:
    want, _, rel = line.partition("  ")
    rel = rel.strip()
    if not rel or os.path.isabs(rel) or ".." in rel.split("/"):
        sys.exit(f"辭典的 SHA256SUMS 有不該有的路徑：{rel}")
    p = os.path.join(src, rel)
    if hashlib.sha256(open(p, "rb").read()).hexdigest() != want.strip().lower():
        sys.exit(f"辭典的檔和 SHA256SUMS 不符：{rel}")
    os.makedirs(os.path.dirname(os.path.join(dst, rel)), exist_ok=True)
    shutil.copyfile(p, os.path.join(dst, rel))
shutil.copyfile(sums, os.path.join(dst, "SHA256SUMS"))
print("辭典：", len(lines), "個檔")
PY
fi
# 授權與第三方聲明（App 的「說明 ▸ 授權與第三方聲明」讀它）：和電腦版同一支產生程式，只列這個安裝檔裡有的
notices=(--android "$features")
[ -n "$fontpack" ] && notices+=(--fontpack "$fontpack")
[ -n "$dictionary" ] && notices+=(--dictionary "$dictionary")
[ "$release" = 1 ] && notices+=(--strict)
notices+=(--cargo-config "${patch_args[1]}")
python3 -I -B "$root/tools/third_party.py" "$work/stage/assets/licenses" "${notices[@]}"
# 檔案時間一律 1980-01-01、照名稱排：同樣的內容做出同樣的安裝檔，也不透露什麼時候建的
(
  cd "$work/stage"
  export TZ=UTC
  find . -exec touch -h -d '1980-01-01 00:00:00' {} +
  find classes.dex lib $( [ -d assets ] && echo assets ) -type f | LC_ALL=C sort | zip -q -X -D "$work/u.apk" -@
)
# 4. 對齊、簽章、驗
if [ -n "$KS" ]; then
  apk=$out/$name.apk
  "$BT/zipalign" -f 4 "$work/u.apk" "$apk"
  "$BT/apksigner" sign --ks "$KS" "${sign[@]}" "$apk"
  "$BT/apksigner" verify "$apk"
else
  apk=$out/$name-unsigned.apk
  "$BT/zipalign" -f 4 "$work/u.apk" "$apk"
fi
# 清單先寫進檔再查（直接 `unzip -l | grep -q` 時 grep 找到就結束、unzip 斷管，pipefail 會誤判失敗；附明體包後 APK 變大才遇到）
unzip -l "$apk" > "$work/list.txt"
grep -q ' assets/licenses/licenses\.json$' "$work/list.txt" || { echo "APK 裡沒有授權清單" >&2; exit 1; }
grep -q ' classes\.dex$' "$work/list.txt" || { echo "APK 裡沒有 classes.dex" >&2; exit 1; }
for abi in $abis; do
  grep -q "lib/$abi/libkarastella_ui_slint\.so\$" "$work/list.txt" || { echo "APK 裡沒有 $abi 的 .so" >&2; exit 1; }
done
"$BT/aapt2" dump packagename "$apk" | grep -qx "$pkg" || { echo "APK 的套件名不是 $pkg" >&2; exit 1; }
# 能不能除錯、名稱、版本：和這次要建的一致
"$BT/aapt2" dump badging "$apk" > "$work/badging.txt"
grep -q "^package: .*versionCode='$code' versionName='$version'" "$work/badging.txt" || { echo "APK 的版本不是 $version（$code）" >&2; exit 1; }
if [ "$release" = 1 ]; then
  ! grep -q '^application-debuggable' "$work/badging.txt" || { echo "正式版不該能除錯" >&2; exit 1; }
else
  grep -q '^application-debuggable' "$work/badging.txt" || { echo "開發版應該能除錯" >&2; exit 1; }
fi
grep -q "^application-label:'$brand" "$work/badging.txt" || { echo "APK 的名稱不是 $brand" >&2; exit 1; }
# 16 KB 記憶體頁：64 位元的 .so 不符就停，不交出裝不上新裝置的 APK
python3 "$(dirname "$0")/check_16k.py" "$apk"
# libc++ 的缺口：.so 留下未定義的 std::__ndk1 符號時，連結器不擋、平板一載入就失敗
python3 "$(dirname "$0")/check_symbols.py" "$apk"
[ -n "$KS" ] || echo "沒有簽署：沒有指定 KARASTELLA_APK_KEYSTORE；$apk 要先簽過才能安裝"
echo "APK_BUILT $(stat -c %s "$apk") $(sha256sum "$apk" | cut -d' ' -f1)"

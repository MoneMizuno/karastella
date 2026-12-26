# 建置 Android 版

在 Linux 上以 `build.sh` 建置。從公開原始碼建出來的版本，功能與內容和官方版相同；差別只有名稱（顯示「非官方建置」）、圖示（以 `KARASTELLA_ICONS` 選擇，見 [docs/design/branding.md](../../../docs/design/branding.md) §2）與簽章。

## 需要的工具

| 工具 | 版本 |
|---|---|
| Rust | 由 `rust-toolchain.toml` 決定，另外 `rustup target add aarch64-linux-android armv7-linux-androideabi` |
| Android SDK | platform `android-35`、build-tools `35.0.0`；位置放在 `ANDROID_HOME`（預設 `~/Android/Sdk`） |
| Android NDK | `30.0.16248370`（版本不同時停止）；預設在 SDK 的 `ndk/` 底下，放在別處時設定 `ANDROID_NDK_ROOT` |
| JDK | 17（`javac`、`keytool`） |
| 其他 | Python 3、C 編譯器（`build-essential`）、`curl`、`zip`、`unzip` 與網路（取得預先編好的 Skia）；32 位元的部分要從原始碼編 Skia，另需 `git`、`ninja` |

`ninja` 不在 `PATH` 上時，以 `SKIA_NINJA_COMMAND` 指定。

## 步驟

字型與辭典的官方網址、雜湊與授權列在 `tools/sources.json`；第一行會下載約 135 MiB，並逐一核對。解開字型要有 `7z` 或 `bsdtar`。

```sh
python3 -I -B tools/fetch_sources.py --for android
python3 -I -B tools/fontpack.py mincho   # 產生 target/fontpack/mincho
cargo xtask dict                         # 產生 target/dictionary

KARASTELLA_APP=next KARASTELLA_STUDIO=1 \
KARASTELLA_FONTPACK=$PWD/target/fontpack/mincho \
KARASTELLA_DICTIONARY=$PWD/target/dictionary \
bash crates/karastella-ui-slint/android/build.sh out
```

結果是 `out/karastella-app.apk`，包含 64 位元與 32 位元。只要 64 位元時加上 `KARASTELLA_ABIS=arm64-v8a`。

- 字型包或辭典沒有指定時，建置會停止並說明原因。確定不附時寫 `none`：字型改用系統的，讀音自動推測不能使用。
- 除錯用的簽章金鑰不存在時會自動產生一把，放在 `target/debug.keystore`。以不同的金鑰簽署的版本不能互相覆蓋安裝，請保留它。
- 對 Slint Android 後端的修改會自動套用，見 [slint-backend/README.md](slint-backend/README.md)。
- 上面的步驟建的是可以除錯的版本。要不能除錯的版本時加上 `KARASTELLA_ANDROID_RELEASE=1`，並指定自己的金鑰（見下節）；沒有指定時產生未簽署的檔。
- 其他選項寫在 `build.sh` 的開頭。

## 以自己的金鑰簽署

Android 只接受以相同金鑰簽署的更新。要給別人安裝的版本，請先產生自己的金鑰並妥善備份：金鑰或密碼遺失之後，已經安裝的人只能先移除再安裝新的版本。

```sh
keytool -genkeypair -keystore my-release.p12 -storetype PKCS12 -alias release \
  -keyalg RSA -keysize 4096 -validity 10950 -dname "CN=<顯示的名稱>"
```

建置時以環境變數指定，密碼不會出現在指令參數裡：

| 環境變數 | 內容 |
|---|---|
| `KARASTELLA_APK_KEYSTORE` | 金鑰檔 |
| `KARASTELLA_APK_KEYSTORE_PASS` | 金鑰檔的密碼 |
| `KARASTELLA_APK_KEY_ALIAS` | 金鑰檔裡有好幾把時，使用哪一把 |

金鑰檔與密碼請勿放進版本庫，並分開存放。

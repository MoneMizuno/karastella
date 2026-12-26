# 第三方原始碼（vendor）

變速不變調用的 Signalsmith Stretch（tech-stack §1；直接綁定）。
只放編譯要用的標頭檔與授權，**不修改內容**；升版時整份換掉並更新下表。

| 資料夾 | 來源 | 版本 | 授權 | 原始壓縮檔的 sha256 |
|---|---|---|---|---|
| `signalsmith-stretch/` | <https://github.com/Signalsmith-Audio/signalsmith-stretch> | tag `1.4.0`（標頭檔內的版本常數寫 1.3.2） | MIT（`LICENSE.txt`） | `077235709ecf2a358545e3ca7bdf32859f70f5c9afb4493e078bd753c9aff284` |
| `signalsmith-linear/` | <https://github.com/Signalsmith-Audio/linear> | tag `0.6.4`（stretch 1.4.0 的 CMakeLists 指定） | MIT（`LICENSE.txt`） | `2cb10d84b96c626255ab46c4aa4c80f64ae532be487063cff6a08903c1445a56` |

- signalsmith-linear 只取 `stft.h`、`fft.h`、`linear.h`、`approx.h`；`platform/` 底下的加速後端（Accelerate、IPP、pffft 等）都沒用到，沒有放進來。
- 壓縮檔是 GitHub 依 tag 產生的原始碼包（`codeload.github.com/<repo>/tar.gz/refs/tags/<tag>`）。

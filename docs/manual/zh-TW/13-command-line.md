# 命令列工具

程式資料夾中的 `karastella.exe` 可以在命令提示字元或 PowerShell 中使用，適合撰寫批次檔。訊息以英文顯示。

以下的例子假設目前位於歌詞檔所在的資料夾，並已將程式資料夾加入 `PATH`；否則請輸入完整的路徑。

## 檢視格式

```
karastella detect song.lrc
```

顯示檔案的格式與編碼。

## 轉換格式

```
karastella convert --to srt -o song.srt song.lrc
```

輸出的檔案會寫入目前的資料夾。要寫入其他位置時，以 `--workdir` 指定工作目錄：

```
karastella convert --workdir D:\歌詞 --to a2 -o song.lrc song.kra
```

| 格式 | 代號 |
|---|---|
| A2 LRC | `a2` |
| Simple LRC | `simple` |
| タイムタグ仕様書 | `spec` |
| LRC（[mm:ss.xxx]） | `dot` |
| SRT、WebVTT、ASS | `srt`、`vtt`、`ass` |

## 轉換多個檔案

```
karastella batch --to a2 --outdir converted "*.lrc"
```

將目前資料夾中所有的 `.lrc` 檔轉換為 A2 LRC，寫入 `converted` 資料夾。

## 檢查檔案

```
karastella validate song.lrc
```

列出檔案中的問題。加上 `--fail-on warning` 時，只要有警告就會傳回錯誤碼，可以用於自動化檢查。

## 傳回值

| 值 | 意義 |
|---|---|
| 0 | 成功 |
| 1 | 有檔案處理失敗 |
| 2 | 參數錯誤 |
| 3 | 程式內部錯誤 |
| 4 | 檢查未通過 |

完整的參數請執行 `karastella --help`。

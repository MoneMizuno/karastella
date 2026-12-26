# コマンドラインツール

プログラムフォルダーの `karastella.exe` は、コマンドプロンプトや PowerShell から使えます。バッチファイルを作るのに便利です。メッセージは英語で表示されます。

以下の例では、歌詞ファイルのあるフォルダーにいて、プログラムフォルダーが `PATH` に追加されているものとします。そうでない場合は、完全なパスを入力してください。

## 形式を調べる

```
karastella detect song.lrc
```

ファイルの形式と文字コードを表示します。

## 形式を変換する

```
karastella convert --to srt -o song.srt song.lrc
```

出力するファイルは、現在のフォルダーに書き込まれます。別の場所に書き込むときは、`--workdir` で作業フォルダーを指定します。

```
karastella convert --workdir D:\Lyrics --to a2 -o song.lrc song.kra
```

| 形式 | 指定 |
|---|---|
| A2 LRC | `a2` |
| Simple LRC | `simple` |
| タイムタグ仕様書 | `spec` |
| LRC（[mm:ss.xxx]） | `dot` |
| SRT、WebVTT、ASS | `srt`、`vtt`、`ass` |

## たくさんのファイルを変換する

```
karastella batch --to a2 --outdir converted "*.lrc"
```

現在のフォルダーの `.lrc` ファイルをすべて A2 LRC に変換し、`converted` フォルダーに書き込みます。

## ファイルを検証する

```
karastella validate song.lrc
```

ファイルの問題を表示します。`--fail-on warning` を付けると、警告が 1 つでもあればエラーコードを返すので、自動の確認に使えます。

## 終了コード

| 値 | 意味 |
|---|---|
| 0 | 成功 |
| 1 | 処理できなかったファイルがある |
| 2 | 引数の間違い |
| 3 | プログラム内部のエラー |
| 4 | 検証で不合格 |

すべての引数は `karastella --help` で確認できます。

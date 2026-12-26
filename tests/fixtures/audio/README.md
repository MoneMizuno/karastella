# 音檔樣本（內嵌歌詞的標籤）

全部是 0.2 秒、8 kHz 的靜音，標籤裡是合成的文字（不是歌詞）。

| 檔 | 內容 | 怎麼產生 |
|---|---|---|
| `lyrics-tag.flac` | Vorbis comment `LYRICS` | FFmpeg 8.1（工作區的 `.toolchain/ffmpeg/`）：`-f lavfi -i anullsrc=r=8000:cl=mono -t 0.2 -metadata LYRICS=…` |
| `lyrics-tag.ogg` | Vorbis comment `UNSYNCEDLYRICS` | 同上，`-c:a libvorbis -metadata UNSYNCEDLYRICS=…` |
| `lyrics-tag.m4a` | MP4 `©lyr` | 同上，`-c:a aac -metadata lyrics=…` |
| `lyrics-txxx.mp3` | ID3v2.4 `TXXX`（描述 `USLT`；FFmpeg 對 `lyrics` 的寫法） | 同上，`-metadata lyrics=…` |
| `lyrics-txxx-lang.mp3` | ID3v2.3 `TXXX`（描述 `lyrics-jpn`） | 同上，`-id3v2_version 3 -metadata lyrics-jpn=…` |
| `song-info-id3.mp3` | ID3v2.4 的曲名、演出者、專輯（合成的英文字）＋一張 4×4 的 PNG 封面（`APIC`）；歌曲資訊用 | 同上，另外產生 4×4 的 PNG 封面再合成（指令見表後） |
| `lyrics-uslt-sjis.mp3` | ID3v2.3 `USLT`，編碼位元標 Latin-1、內容是 Shift_JIS（X-12 的救援） | 拿 `lyrics-txxx.mp3` 的音訊部分，前面換上手工組的標籤（`USLT` 一幀，語言 `jpn`） |

`song-info-id3.mp3` 的產生方式：

- 另一個輸入 `-f lavfi -i color=c=0x2a6f97:s=4x4:d=1 -frames:v 1` 存成 PNG
- 再 `-map 0:a -map 1:v -c:a libmp3lame -c:v png -disposition:v attached_pic -metadata title=… artist=… album=…`

# 連接播放器

Karastella Lyrics 會跟隨播放器顯示歌詞。播放器需要安裝外掛，以便告知目前播放的歌曲與位置。

## 支援的播放器

| 播放器 | 版本 |
|---|---|
| foobar2000 | 2.x（32 位元與 64 位元） |
| AIMP | 5.x（64 位元） |
| Winamp | 5.9 |
| VLC | 3.0（64 位元）。不支援 VLC 4 |

## 由安裝程式安裝（建議）

執行 Karastella 的安裝程式，在「播放器外掛」頁面勾選播放器。已經安裝過 Karastella 時，再執行一次安裝程式即可補裝。

- 安裝前請先關閉播放器。
- foobar2000 會自行顯示確認視窗，請按「Yes」，再依指示重新啟動 foobar2000。
- 找不到播放器時，按「瀏覽...」選擇播放器所在的資料夾。可攜版的播放器也適用。

## 自行安裝

可攜版沒有安裝程式，請自行複製外掛檔。在桌面歌詞設定的「播放器」頁選取播放器，按「開啟外掛檔所在資料夾」即可找到檔案。

### foobar2000

1. 在 foobar2000 開啟 **File › Preferences › Components**。
2. 將 `foo_karastella.fb2k-component` 拖曳至清單中，按「OK」。
3. 重新啟動 foobar2000。

### AIMP

1. 關閉 AIMP。
2. 將 `aimp_karastella` 資料夾複製到 AIMP 資料夾中的 `Plugins`。
3. 啟動 AIMP。

### Winamp

1. 關閉 Winamp。
2. 將 `gen_karastella.dll` 複製到 Winamp 資料夾中的 `Plugins`。
3. 啟動 Winamp。

### VLC

1. 關閉 VLC。
2. 將 `libkarastella_plugin.dll` 複製到 VLC 資料夾中的 `plugins\control`。
3. 更新 VLC 的外掛清單：在「開始」按鈕按右鍵，選擇「終端機（系統管理員）」，輸入以下指令後按 <kbd>Enter</kbd>。VLC 安裝在其他位置時，請變更兩處路徑。

   ```powershell
   & "C:\Program Files\VideoLAN\VLC\vlc-cache-gen.exe" "C:\Program Files\VideoLAN\VLC\plugins"
   ```
4. 啟動 VLC，開啟**工具 › 偏好設定**，將左下角的「顯示設定」改為「全部」，在**介面 › 控制介面**勾選 Karastella。

## 確認連線

1. 啟動 Karastella Lyrics 與播放器，播放一首有歌詞檔的歌曲。在編輯器中，也可以使用**工具 ▸ 啟動桌面歌詞**。
2. 在系統匣的圖示按右鍵。選單最上方顯示目前的歌曲與來源。

同時開啟多個播放器時，桌面歌詞會跟隨最近開始播放的一個。要固定使用某一個播放器時，在系統匣的選單以「來源播放器」指定。

> [!NOTE]
> **以系統管理員身分執行播放器時**
>
> Karastella Lyrics 也必須以系統管理員身分執行，否則兩者無法通訊。一般情況下，兩者都不需要系統管理員權限。

無法顯示歌詞時，請參閱[常見問題](20-troubleshooting.md)。

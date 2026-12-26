# 介紹網頁

GitHub Pages 上的介紹網頁（<https://karastella.github.io/karastella/>）的來源。

```bash
.toolchain/python/python.exe -I -B -X utf8 site/build.py                     # 草稿：輸出至 target/site/
.toolchain/python/python.exe -I -B -X utf8 site/build.py --assets <資料夾>    # 發行：資料夾為 tools/release_assets.py 的輸出
```

- `text.py`：三種語言的文字。鍵與段落的順序各語言相同；用詞依程式與使用手冊。
- `site.css`、`site.js`：樣式與動畫。網頁不載入任何外部的檔案，也不使用 Cookie 或統計程式。
- `build.py`：產生網頁，並核對標籤成對、連結指得到、沒有外部資源。標題的字型只留用到的字，需先有字型包（`cargo xtask studio` 會備妥）。
- 使用手冊頁由 `tools/manual/build.py` 自 `docs/manual/` 產生。

發行時的步驟見 [docs/process/release.md](../docs/process/release.md)。

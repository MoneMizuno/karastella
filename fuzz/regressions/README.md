# 模糊測試的回歸庫

模糊測試抓到的崩潰輸入放在 `<target>/` 底下，一個輸入一個檔；進版本控制。
主 workspace 的 `crates/karastella-core/tests/fuzz_regressions.rs` 每次都會讀這裡的每一個檔，
走過所有入口（sniffer、七種 reader、讀完之後的辨識、驗證、寫回），確認修好之後不再崩潰。
`project/` 另外放合成的專案檔（含嵌入音檔的一份）：當模糊測試的種子，也驗寫回去再讀一樣。

只放自造的或隨機產生的位元組，不放真實歌詞。

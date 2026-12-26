# 長期回歸樣本

每個版本各存一份代表性的專案檔（`.ktnproj`）與設定檔（`kotonoha.toml`），之後的版本都要讀得回來。檢查在 `crates/karastella-core/tests/compat_samples.rs`。

- 一個版本一個資料夾，**提交之後不改**：改了就驗不到「舊版寫、新版讀」。
- 新版本的樣本：`KARASTELLA_COMPAT_BLESS=1 cargo test -p karastella-core --test compat_samples -- --ignored bless`（資料夾已經有就停），看過內容再提交。
- 專案檔由合成樣本 `tests/fixtures/recognize/a2/` 開檔後存成；設定檔是那一版認得的每一個固定鍵各一個合法的值。

//! OpenGL 建不建得起來（`karastella_shell::gl`）。
//!
//! Windows 一定有 opengl32.dll，沒有顯示卡驅動時也有 GDI Generic（1.1 版），所以一般的電腦都要回 `true`；
//! 回 `false` 的話 Rust 版會被迫改用軟體繪製——這個測試防的是檢查本身寫壞、把正常的電腦也判成建不起來。
//! 「建不起來」那一邊用假的 opengl32.dll 實測，不在這裡做。
#![cfg(windows)]

#[test]
fn a_normal_windows_can_create_an_opengl_context() {
    assert!(karastella_shell::gl::context_possible());
    // 第二次也一樣（試驗視窗的類別有註銷，不會因為重複註冊而失敗）
    assert!(karastella_shell::gl::context_possible());
}

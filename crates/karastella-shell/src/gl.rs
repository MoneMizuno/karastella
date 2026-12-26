//! OpenGL 建不建得起來（Rust 版桌面在選繪製後端之前問）。
//!
//! Slint 1.18.1 的 femtovg 繪製器在 Windows 會先試建一個 OpenGL context，沒有 `glCreateShader`（虛擬機沒開 3D、
//! 遠端桌面的 GDI Generic 1.1）就改用軟體繪製；但**連像素格式或 context 都建不出來**時，它當成「試不出來、交給後面」，
//! 後面真的建立 OpenGL 時才失敗，程式就打不開（用假的 opengl32.dll 實測）。這裡只補那一段：
//! 選得到支援 OpenGL 的像素格式、建得出 context、設得成目前的 context 才算建得起來；其餘（版本夠不夠）照舊交給 Slint。
//!
//! 另一種（用假的 opengl32.dll 的 broken 模式實測）：驅動宣稱支援、context 也建得起來，
//! 但函式一用就壞——Slint 底下的 glow 讀 `GL_VERSION` 讀到空值就 panic，程式一樣打不開。所以 context 建得起來之後再試一次：
//! 照 glow 的方式拿函式、讀得到版本字串、編得過一個最小的頂點 shader 才算能用（[`context_usable`]）。

#![allow(unsafe_code)]

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetDC, HDC, ReleaseDC};
use windows::Win32::Graphics::OpenGL::{
    ChoosePixelFormat, PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE, PFD_SUPPORT_OPENGL,
    PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR, SetPixelFormat, wglCreateContext, wglDeleteContext,
    wglGetCurrentContext, wglGetCurrentDC, wglGetProcAddress, wglMakeCurrent,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_OWNDC, CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, UnregisterClassW,
    WINDOW_EX_STYLE, WNDCLASSW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_OVERLAPPED,
};
use windows::core::{PCSTR, w};

use std::ffi::{CStr, c_char, c_void};

/// 這台電腦能不能建立 OpenGL context。試驗用的視窗看不見、大小 1×1，用完就關；連試驗視窗都開不起來時回 `true`
/// （那不是 OpenGL 的問題，交給 Slint 照原本的方式處理）。
#[must_use]
pub fn context_possible() -> bool {
    // SAFETY: 只用自己建立、自己關掉的試驗視窗；原本目前的 context 會放回去。
    unsafe { probe() }.unwrap_or(true)
}

unsafe fn probe() -> Option<bool> {
    unsafe {
        let class_name = w!("KarastellaOpenGLProbe");
        let class = WNDCLASSW {
            style: CS_OWNDC,
            lpfnWndProc: Some(window_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return None;
        }
        // WGL 要的視窗樣式：剪掉子視窗與兄弟視窗
        let result = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!(""),
            WS_OVERLAPPED | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .ok()
        .and_then(|hwnd| {
            let r = probe_window(hwnd);
            let _ = DestroyWindow(hwnd);
            r
        });
        let _ = UnregisterClassW(class_name, None);
        result
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

unsafe fn probe_window(hwnd: HWND) -> Option<bool> {
    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.is_invalid() {
            return None;
        }
        let r = probe_dc(hdc);
        ReleaseDC(Some(hwnd), hdc);
        Some(r)
    }
}

unsafe fn probe_dc(hdc: HDC) -> bool {
    unsafe {
        let pfd = PIXELFORMATDESCRIPTOR {
            nSize: u16::try_from(size_of::<PIXELFORMATDESCRIPTOR>()).unwrap_or(40),
            nVersion: 1,
            dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
            iPixelType: PFD_TYPE_RGBA,
            cColorBits: 32,
            cDepthBits: 24,
            iLayerType: u8::try_from(PFD_MAIN_PLANE.0).unwrap_or(0),
            ..Default::default()
        };
        let format = ChoosePixelFormat(hdc, &pfd);
        if format == 0 || SetPixelFormat(hdc, format, &pfd).is_err() {
            return false;
        }
        let Ok(ctx) = wglCreateContext(hdc) else {
            return false;
        };
        let prev_ctx = wglGetCurrentContext();
        let prev_dc = wglGetCurrentDC();
        let made = wglMakeCurrent(hdc, ctx).is_ok();
        let ok = made && context_usable();
        if made {
            let _ = wglMakeCurrent(prev_dc, prev_ctx);
        }
        let _ = wglDeleteContext(ctx);
        ok
    }
}

/// 照 glow（Slint 的 OpenGL 繪製器用的）的方式拿 gl 函式：先問 `wglGetProcAddress`，回 0、1、2、3、−1 時改從 opengl32.dll 拿。
unsafe fn gl_fn(name: &CStr) -> Option<*const c_void> {
    unsafe {
        let name = PCSTR(name.as_ptr().cast());
        let v = wglGetProcAddress(name).map_or(0, |f| f as usize as isize);
        if !matches!(v, -1..=3) {
            return Some(v as *const c_void);
        }
        let module = GetModuleHandleW(w!("opengl32.dll")).ok()?;
        GetProcAddress(module, name).map(|f| f as *const c_void)
    }
}

/// 目前的 context 真的能用嗎：讀得到 `GL_VERSION`，而且有 `glCreateShader` 時編得過一個最小的頂點 shader。
/// 沒有 `glCreateShader`（OpenGL 1.1，例如遠端桌面的 GDI Generic）回 `true`，照舊交給 Slint 自己改用軟體繪製。
unsafe fn context_usable() -> bool {
    type GetString = unsafe extern "system" fn(u32) -> *const u8;
    type CreateShader = unsafe extern "system" fn(u32) -> u32;
    type ShaderSource = unsafe extern "system" fn(u32, i32, *const *const c_char, *const i32);
    type CompileShader = unsafe extern "system" fn(u32);
    type GetShaderiv = unsafe extern "system" fn(u32, u32, *mut i32);
    type DeleteShader = unsafe extern "system" fn(u32);
    const GL_VERSION: u32 = 0x1F02;
    const GL_VERTEX_SHADER: u32 = 0x8B31;
    const GL_COMPILE_STATUS: u32 = 0x8B81;
    unsafe {
        let Some(get_string) = gl_fn(c"glGetString") else {
            return false;
        };
        let get_string = std::mem::transmute::<*const c_void, GetString>(get_string);
        if get_string(GL_VERSION).is_null() {
            return false;
        }
        let Some(create) = gl_fn(c"glCreateShader") else {
            return true;
        };
        let (Some(source), Some(compile), Some(status), Some(delete)) = (
            gl_fn(c"glShaderSource"),
            gl_fn(c"glCompileShader"),
            gl_fn(c"glGetShaderiv"),
            gl_fn(c"glDeleteShader"),
        ) else {
            return false;
        };
        let create = std::mem::transmute::<*const c_void, CreateShader>(create);
        let source = std::mem::transmute::<*const c_void, ShaderSource>(source);
        let compile = std::mem::transmute::<*const c_void, CompileShader>(compile);
        let status = std::mem::transmute::<*const c_void, GetShaderiv>(status);
        let delete = std::mem::transmute::<*const c_void, DeleteShader>(delete);
        let shader = create(GL_VERTEX_SHADER);
        if shader == 0 {
            return false;
        }
        let text = c"void main() { gl_Position = vec4(0.0); }".as_ptr();
        source(shader, 1, &raw const text, std::ptr::null());
        compile(shader);
        let mut ok = 0;
        status(shader, GL_COMPILE_STATUS, &raw mut ok);
        delete(shader);
        ok != 0
    }
}

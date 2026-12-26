//! Linux：OpenGL 建不建得起來（Rust 版桌面在選繪製後端之前問）。介面和 Windows 版（gl.rs）相同。
//!
//! Slint 的 femtovg 經 glutin 建 context：X11 上先試 GLX、再試 EGL。 在測試環境（Ubuntu 24.04＋Xvfb）實測，
//! 用假的 libEGL／libGL（什麼函式都沒有；和 Windows 那次的假 opengl32.dll 同一種模擬）：
//! - X 伺服器沒有 GLX、Mesa 的驅動找不到：照樣畫得出來（改走 EGL 或 Mesa 的軟體 GL）；
//! - 程式庫**不存在**：glutin 好好地回錯誤、換另一種；
//! - 程式庫**載得到卻缺函式**：glutin 不回錯誤，而是 panic，程式打不開——libGL 壞（「glx function was not loaded」，
//!   EGL 正常也一樣，因為先試 GLX）、或 libEGL 壞而 X 沒有 GLX（EGL 載入時 unwrap 失敗）。
//!
//! 所以這裡先自己查：兩邊有任一個「載得到卻缺 glutin 要的函式」→ 回 `false`；沒有 libGL 時，EGL 初始化得了預設的 display
//! 才算建得起來。回 `false` 時呼叫端改用軟體繪製。
//!
//! 另一種（A2 的 B 級，和 Windows 版同一種情況）：驅動宣稱支援、context 也建得起來，但 gl 函式一用就壞——glow 讀 `GL_VERSION`
//! 讀到空值就 panic。所以真的建一個 1×1 的 pbuffer context（glutin 會用哪一邊就試哪一邊），照 glow 的方式拿函式、讀得到版本字串、
//! 編得過一個最小的頂點 shader 才算能用（[`gl_works`]）。**只有確定建得起來卻一用就壞才回 `false`**；這裡建不起 pbuffer
//! （例如 X 沒有 GLX、平台不支援 pbuffer）就照原本的判斷，交給 Slint。
//! 程式庫的控制代碼不關（glutin 等一下會再載入同一份；Mesa 卸載時的清理不一定安全）。

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};

/// 這台電腦能不能建立 OpenGL context（EGL 或 GLX）。
#[must_use]
pub fn context_possible() -> bool {
    let egl = egl();
    match (glx(), egl) {
        (Lib::Broken, _) | (_, Some(Egl::Broken)) => false,
        (Lib::Present(gl), egl) => match glx_probe(gl) {
            Probe::Usable => true,
            Probe::Broken => false,
            // X 沒有 GLX 之類：glutin 改試 EGL；EGL 確定一用就壞才擋
            Probe::NoContext => !matches!(egl, Some(Egl::Ready(e)) if e.probe() == Probe::Broken),
        },
        (Lib::Absent, Some(Egl::Ready(e))) => e.initializes() && e.probe() != Probe::Broken,
        (Lib::Absent, None) => false,
    }
}

/// 依序試這幾個名字，載入第一個找得到的程式庫。
fn open(names: &[&CStr]) -> Option<*mut c_void> {
    names.iter().find_map(|n| {
        // SAFETY: 名字是 NUL 結尾的常數；載入失敗回 null，不會有副作用。
        let h = unsafe { libc::dlopen(n.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        (!h.is_null()).then_some(h)
    })
}

fn sym(lib: *mut c_void, name: &CStr) -> Option<*mut c_void> {
    // SAFETY: `lib` 是 dlopen 回來、沒關過的控制代碼；名字是 NUL 結尾的常數。
    let p = unsafe { libc::dlsym(lib, name.as_ptr()) };
    (!p.is_null()).then_some(p)
}

/// 程式庫的狀態
enum Lib {
    /// 不存在（glutin 會回錯誤、換另一種）
    Absent,
    /// 在、glutin 要的函式都有（控制代碼）
    Present(*mut c_void),
    /// 在、卻缺函式（glutin 會 panic）
    Broken,
}

/// 照名字依序找程式庫，查這幾個函式都在不在。
fn check(names: &[&CStr], funcs: &[&CStr]) -> Lib {
    let Some(lib) = open(names) else {
        return Lib::Absent;
    };
    if funcs.iter().all(|n| sym(lib, n).is_some()) {
        Lib::Present(lib)
    } else {
        Lib::Broken
    }
}

/// 真的建一個 context 試過的結果
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Probe {
    /// 建得起來、gl 函式正常
    Usable,
    /// 建得起來、設成目前的 context 了，gl 函式卻一用就壞
    Broken,
    /// 這裡建不起 pbuffer context（不代表 glutin 建不起視窗的 context）
    NoContext,
}

/// GLX：libGL（glutin 載入的名字）裡有沒有建 context 要的基本函式（只查有沒有，不呼叫）。
fn glx() -> Lib {
    check(
        &[c"libGL.so.1", c"libGL.so"],
        &[
            c"glXQueryExtension",
            c"glXChooseFBConfig",
            c"glXCreateNewContext",
            c"glXGetProcAddressARB",
            c"glXMakeCurrent",
        ],
    )
}

/// 在預設的 X display 上用 GLX 建 1×1 的 pbuffer context 試 gl 函式。X 連不上、沒有 GLX、選不到設定、建不起來都算 `NoContext`。
fn glx_probe(gl: *mut c_void) -> Probe {
    type XOpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type XDisplayFn = unsafe extern "C" fn(*mut c_void) -> i32;
    type XSync = unsafe extern "C" fn(*mut c_void, i32) -> i32;
    type XFree = unsafe extern "C" fn(*mut c_void) -> i32;
    type XErrorHandler = Option<unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32>;
    type XSetErrorHandler = unsafe extern "C" fn(XErrorHandler) -> XErrorHandler;
    type QueryExtension = unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> i32;
    type ChooseFbConfig =
        unsafe extern "C" fn(*mut c_void, i32, *const i32, *mut i32) -> *mut *mut c_void;
    type CreateNewContext =
        unsafe extern "C" fn(*mut c_void, *mut c_void, i32, *mut c_void, i32) -> *mut c_void;
    type CreatePbuffer =
        unsafe extern "C" fn(*mut c_void, *mut c_void, *const i32) -> std::ffi::c_ulong;
    type MakeContextCurrent =
        unsafe extern "C" fn(*mut c_void, std::ffi::c_ulong, std::ffi::c_ulong, *mut c_void) -> i32;
    type DestroyPbuffer = unsafe extern "C" fn(*mut c_void, std::ffi::c_ulong);
    type DestroyContext = unsafe extern "C" fn(*mut c_void, *mut c_void);
    type GetProcAddress = unsafe extern "C" fn(*const c_char) -> *const c_void;
    // 只在試的時候裝：建不起 pbuffer 等 X 錯誤不能走 Xlib 預設的處理（會結束整個程式）
    unsafe extern "C" fn ignore(_: *mut c_void, _: *mut c_void) -> i32 {
        0
    }
    const GLX_DRAWABLE_TYPE: i32 = 0x8010;
    const GLX_PBUFFER_BIT: i32 = 0x4;
    const GLX_RENDER_TYPE: i32 = 0x8011;
    const GLX_RGBA_BIT: i32 = 0x1;
    const GLX_RGBA_TYPE: i32 = 0x8014;
    const GLX_PBUFFER_WIDTH: i32 = 0x8041;
    const GLX_PBUFFER_HEIGHT: i32 = 0x8040;

    let Some(x11) = open(&[c"libX11.so.6", c"libX11.so"]) else {
        return Probe::NoContext;
    };
    let (Some(xopen), Some(xscreen), Some(xclose), Some(xsync), Some(xfree), Some(xhandler)) = (
        sym(x11, c"XOpenDisplay"),
        sym(x11, c"XDefaultScreen"),
        sym(x11, c"XCloseDisplay"),
        sym(x11, c"XSync"),
        sym(x11, c"XFree"),
        sym(x11, c"XSetErrorHandler"),
    ) else {
        return Probe::NoContext;
    };
    let (Some(query), Some(choose), Some(create), Some(gpa)) = (
        sym(gl, c"glXQueryExtension"),
        sym(gl, c"glXChooseFBConfig"),
        sym(gl, c"glXCreateNewContext"),
        sym(gl, c"glXGetProcAddressARB"),
    ) else {
        return Probe::NoContext;
    };
    let (Some(pbuffer), Some(make), Some(destroy_pb), Some(destroy_ctx)) = (
        sym(gl, c"glXCreatePbuffer"),
        sym(gl, c"glXMakeContextCurrent"),
        sym(gl, c"glXDestroyPbuffer"),
        sym(gl, c"glXDestroyContext"),
    ) else {
        return Probe::NoContext;
    };
    // SAFETY: 都是 Xlib 與 GLX 1.3 的標準函式，簽章照它們的標頭（Display*、GLXFBConfig、GLXContext＝指標，
    // XID／GLXPbuffer＝unsigned long，Bool＝int）；display 是這裡自己開、用完就關的連線，pbuffer 與 context 用完就放開；
    // 錯誤處理只在這段換成忽略、結束前同步完再換回去。拿到的 gl 函式只在 context 是目前的 context 時呼叫。
    unsafe {
        let xopen = std::mem::transmute::<*mut c_void, XOpenDisplay>(xopen);
        let xscreen = std::mem::transmute::<*mut c_void, XDisplayFn>(xscreen);
        let xclose = std::mem::transmute::<*mut c_void, XDisplayFn>(xclose);
        let xsync = std::mem::transmute::<*mut c_void, XSync>(xsync);
        let xfree = std::mem::transmute::<*mut c_void, XFree>(xfree);
        let xhandler = std::mem::transmute::<*mut c_void, XSetErrorHandler>(xhandler);
        let query = std::mem::transmute::<*mut c_void, QueryExtension>(query);
        let choose = std::mem::transmute::<*mut c_void, ChooseFbConfig>(choose);
        let create = std::mem::transmute::<*mut c_void, CreateNewContext>(create);
        let gpa = std::mem::transmute::<*mut c_void, GetProcAddress>(gpa);
        let pbuffer = std::mem::transmute::<*mut c_void, CreatePbuffer>(pbuffer);
        let make = std::mem::transmute::<*mut c_void, MakeContextCurrent>(make);
        let destroy_pb = std::mem::transmute::<*mut c_void, DestroyPbuffer>(destroy_pb);
        let destroy_ctx = std::mem::transmute::<*mut c_void, DestroyContext>(destroy_ctx);

        let dpy = xopen(null());
        if dpy.is_null() {
            return Probe::NoContext;
        }
        let old = xhandler(Some(ignore));
        let (mut err, mut ev) = (0, 0);
        let mut result = Probe::NoContext;
        if query(dpy, &raw mut err, &raw mut ev) != 0 {
            let attrs = [
                GLX_DRAWABLE_TYPE,
                GLX_PBUFFER_BIT,
                GLX_RENDER_TYPE,
                GLX_RGBA_BIT,
                0,
            ];
            let mut n = 0;
            let configs = choose(dpy, xscreen(dpy), attrs.as_ptr(), &raw mut n);
            if !configs.is_null() {
                if n > 0 {
                    let cfg = *configs;
                    let ctx = create(dpy, cfg, GLX_RGBA_TYPE, null_mut(), 1);
                    if !ctx.is_null() {
                        let size = [GLX_PBUFFER_WIDTH, 1, GLX_PBUFFER_HEIGHT, 1, 0];
                        let pb = pbuffer(dpy, cfg, size.as_ptr());
                        xsync(dpy, 0);
                        if pb != 0 {
                            if make(dpy, pb, pb, ctx) != 0 {
                                result = if gl_works(|n| {
                                    let p = gpa(n.as_ptr());
                                    (!p.is_null()).then_some(p)
                                }) {
                                    Probe::Usable
                                } else {
                                    Probe::Broken
                                };
                                make(dpy, 0, 0, null_mut());
                            }
                            destroy_pb(dpy, pb);
                        }
                        destroy_ctx(dpy, ctx);
                    }
                }
                xfree(configs.cast());
            }
        }
        xsync(dpy, 0);
        xhandler(old);
        xclose(dpy);
        result
    }
}

type EglGetDisplay = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type EglInitialize = unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> u32;
type EglTerminate = unsafe extern "C" fn(*mut c_void) -> u32;

enum Egl {
    /// libEGL 在、函式都有（還沒初始化）
    Ready(EglLib),
    /// libEGL 在、卻缺函式
    Broken,
}

struct EglLib(*mut c_void);

/// EGL：libEGL 在不在、glutin 一開始就要的函式（eglGetProcAddress 等）齊不齊；不存在回 `None`。
fn egl() -> Option<Egl> {
    match check(
        &[c"libEGL.so.1", c"libEGL.so"],
        &[
            c"eglGetProcAddress",
            c"eglGetDisplay",
            c"eglInitialize",
            c"eglTerminate",
        ],
    ) {
        Lib::Absent => None,
        Lib::Present(lib) => Some(Egl::Ready(EglLib(lib))),
        Lib::Broken => Some(Egl::Broken),
    }
}

impl EglLib {
    /// 拿得到預設的 display、初始化得了（用完馬上結束）。
    fn initializes(&self) -> bool {
        let (Some(gd), Some(init), Some(term)) = (
            sym(self.0, c"eglGetDisplay"),
            sym(self.0, c"eglInitialize"),
            sym(self.0, c"eglTerminate"),
        ) else {
            return false;
        };
        // SAFETY: 三個都是 EGL 1.0 的標準函式，簽章照 EGL 規格（EGLDisplay＝指標、EGLint＝i32、EGLBoolean＝u32）；
        // EGL_DEFAULT_DISPLAY 是 0（null）；初始化成功的 display 用完就結束，不留下狀態。
        unsafe {
            let gd: EglGetDisplay = std::mem::transmute::<*mut c_void, EglGetDisplay>(gd);
            let init: EglInitialize = std::mem::transmute::<*mut c_void, EglInitialize>(init);
            let term: EglTerminate = std::mem::transmute::<*mut c_void, EglTerminate>(term);
            let display = gd(null_mut());
            if display.is_null() {
                return false;
            }
            let (mut major, mut minor) = (0, 0);
            let ok = init(display, &raw mut major, &raw mut minor) != 0;
            if ok {
                term(display);
            }
            ok
        }
    }

    /// 在預設的 display 上用 EGL 建 1×1 的 pbuffer context（OpenGL）試 gl 函式；初始化不了、選不到設定、建不起來都算 `NoContext`。
    fn probe(&self) -> Probe {
        type BindApi = unsafe extern "C" fn(u32) -> u32;
        type ChooseConfig =
            unsafe extern "C" fn(*mut c_void, *const i32, *mut *mut c_void, i32, *mut i32) -> u32;
        type CreateContext =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const i32) -> *mut c_void;
        type CreatePbufferSurface =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *const i32) -> *mut c_void;
        type MakeCurrent =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> u32;
        type Destroy = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
        type GetProcAddress = unsafe extern "C" fn(*const c_char) -> *const c_void;
        const EGL_OPENGL_API: u32 = 0x30A2;
        const EGL_SURFACE_TYPE: i32 = 0x3033;
        const EGL_PBUFFER_BIT: i32 = 0x0001;
        const EGL_RENDERABLE_TYPE: i32 = 0x3040;
        const EGL_OPENGL_BIT: i32 = 0x0008;
        const EGL_WIDTH: i32 = 0x3057;
        const EGL_HEIGHT: i32 = 0x3056;
        const EGL_NONE: i32 = 0x3038;
        let l = self.0;
        let (Some(gd), Some(init), Some(term), Some(gpa), Some(bind)) = (
            sym(l, c"eglGetDisplay"),
            sym(l, c"eglInitialize"),
            sym(l, c"eglTerminate"),
            sym(l, c"eglGetProcAddress"),
            sym(l, c"eglBindAPI"),
        ) else {
            return Probe::NoContext;
        };
        let (Some(choose), Some(create), Some(surface), Some(make), Some(dsurf), Some(dctx)) = (
            sym(l, c"eglChooseConfig"),
            sym(l, c"eglCreateContext"),
            sym(l, c"eglCreatePbufferSurface"),
            sym(l, c"eglMakeCurrent"),
            sym(l, c"eglDestroySurface"),
            sym(l, c"eglDestroyContext"),
        ) else {
            return Probe::NoContext;
        };
        // SAFETY: 都是 EGL 1.4 的標準函式，簽章照 EGL 規格（EGLDisplay、EGLConfig、EGLContext、EGLSurface＝指標，
        // EGLint＝i32、EGLBoolean、EGLenum＝u32）；屬性表都以 EGL_NONE 結尾；建出來的 surface、context 用完就放開，
        // display 用完就結束。拿到的 gl 函式只在 context 是目前的 context 時呼叫。
        unsafe {
            let gd = std::mem::transmute::<*mut c_void, EglGetDisplay>(gd);
            let init = std::mem::transmute::<*mut c_void, EglInitialize>(init);
            let term = std::mem::transmute::<*mut c_void, EglTerminate>(term);
            let gpa = std::mem::transmute::<*mut c_void, GetProcAddress>(gpa);
            let bind = std::mem::transmute::<*mut c_void, BindApi>(bind);
            let choose = std::mem::transmute::<*mut c_void, ChooseConfig>(choose);
            let create = std::mem::transmute::<*mut c_void, CreateContext>(create);
            let surface = std::mem::transmute::<*mut c_void, CreatePbufferSurface>(surface);
            let make = std::mem::transmute::<*mut c_void, MakeCurrent>(make);
            let dsurf = std::mem::transmute::<*mut c_void, Destroy>(dsurf);
            let dctx = std::mem::transmute::<*mut c_void, Destroy>(dctx);
            let dpy = gd(null_mut());
            if dpy.is_null() {
                return Probe::NoContext;
            }
            let (mut major, mut minor) = (0, 0);
            if init(dpy, &raw mut major, &raw mut minor) == 0 {
                return Probe::NoContext;
            }
            let mut result = Probe::NoContext;
            if bind(EGL_OPENGL_API) != 0 {
                let attrs = [
                    EGL_SURFACE_TYPE,
                    EGL_PBUFFER_BIT,
                    EGL_RENDERABLE_TYPE,
                    EGL_OPENGL_BIT,
                    EGL_NONE,
                ];
                let mut cfg = null_mut();
                let mut n = 0;
                if choose(dpy, attrs.as_ptr(), &raw mut cfg, 1, &raw mut n) != 0 && n > 0 {
                    let none = [EGL_NONE];
                    let ctx = create(dpy, cfg, null_mut(), none.as_ptr());
                    if !ctx.is_null() {
                        let size = [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE];
                        let surf = surface(dpy, cfg, size.as_ptr());
                        if !surf.is_null() {
                            if make(dpy, surf, surf, ctx) != 0 {
                                result = if gl_works(|n| {
                                    let p = gpa(n.as_ptr());
                                    (!p.is_null()).then_some(p)
                                }) {
                                    Probe::Usable
                                } else {
                                    Probe::Broken
                                };
                                make(dpy, null_mut(), null_mut(), null_mut());
                            }
                            dsurf(dpy, surf);
                        }
                        dctx(dpy, ctx);
                    }
                }
            }
            term(dpy);
            result
        }
    }
}

/// 目前的 context 能不能用：照 glow 的方式拿函式，讀得到版本字串、編得過一個最小的頂點 shader（和 Windows 版的 `context_usable` 同一套）。
///
/// # Safety
/// 呼叫時要有一個設成目前的 context，`get` 回的是那個 context 的函式位址。
unsafe fn gl_works(get: impl Fn(&CStr) -> Option<*const c_void>) -> bool {
    type GetString = unsafe extern "C" fn(u32) -> *const u8;
    type CreateShader = unsafe extern "C" fn(u32) -> u32;
    type ShaderSource = unsafe extern "C" fn(u32, i32, *const *const c_char, *const i32);
    type CompileShader = unsafe extern "C" fn(u32);
    type GetShaderiv = unsafe extern "C" fn(u32, u32, *mut i32);
    type DeleteShader = unsafe extern "C" fn(u32);
    const GL_VERSION: u32 = 0x1F02;
    const GL_VERTEX_SHADER: u32 = 0x8B31;
    const GL_COMPILE_STATUS: u32 = 0x8B81;
    // SAFETY: 照本函式的前提，函式位址屬於目前的 context，簽章照 OpenGL 規格；shader 用完就刪。
    unsafe {
        let Some(get_string) = get(c"glGetString") else {
            return false;
        };
        let get_string = std::mem::transmute::<*const c_void, GetString>(get_string);
        if get_string(GL_VERSION).is_null() {
            return false;
        }
        let (Some(create), Some(source), Some(compile), Some(status), Some(delete)) = (
            get(c"glCreateShader"),
            get(c"glShaderSource"),
            get(c"glCompileShader"),
            get(c"glGetShaderiv"),
            get(c"glDeleteShader"),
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
        source(shader, 1, &raw const text, null());
        compile(shader);
        let mut ok = 0;
        status(shader, GL_COMPILE_STATUS, &raw mut ok);
        delete(shader);
        ok != 0
    }
}

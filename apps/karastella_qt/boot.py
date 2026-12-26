"""啟動前的設定：Qt 自己會寫的地方先關掉（design/lyrics-ui §10）。

`prepare` 要在 import PySide6 之前呼叫（環境變數只在 Qt 載入時讀）；`application` 建 QApplication。
"""

import os
import sys

# Qt 的組織名稱（Qt 自己的設定經 settings.py 導到程式的設定資料夾；改名後舊的只有檔案對話框記住的資料夾，重新記一次）
ORGANIZATION = "Karastella"


def prepare():
    # QML 的編譯快取、著色器的磁碟快取：都會寫到使用者資料夾，關掉
    os.environ["QML_DISABLE_DISK_CACHE"] = "1"
    os.environ["QT_DISABLE_SHADER_DISK_CACHE"] = "1"
    # 動畫照實際經過的時間推進（不照「畫了幾幀 × 每幀的時間」）：預設的驅動在主執行緒忙的時候會讓掃光比真實時間
    # 走得慢、一路晚下去，要等跳轉重新對時才回來（「逐字會偏掉、拉時間軸又正常」；
    # 實測：預設的 2 輪後段掉到 −610、−904 ms，開這個之後 2 輪都不偏）
    os.environ["QSG_USE_SIMPLE_ANIMATION_DRIVER"] = "1"
    # 字的反鋸齒用灰階，不用次像素（ClearType）：預覽與桌面歌詞的白字疊在深色或透明的底上，次像素會在字的左右緣
    # 留下藍、橙的細邊。外框改成材質之後主文字不再帶 Text.Outline 樣式（那個樣式剛好會關掉次像素），彩邊就出來了
    # （實測：預設有 2,790 個有色像素，灰階是 0 個）。只影響 Qt Quick 的距離場文字；你自己設了就照你的
    os.environ.setdefault("QSG_DISTANCEFIELD_ANTIALIASING", "gray")


def application(argv, name, icon=None):
    """建 QApplication；`name` 是程式名稱（核心 brand：官方建置是 Karastella Studio，其他建置是中性名稱）；`icon`＝"studio"／"lyrics"（icons.py）。不用 QSettings。"""
    from PySide6.QtCore import QCoreApplication, Qt
    from PySide6.QtGui import QGuiApplication
    from PySide6.QtWidgets import QApplication

    QCoreApplication.setAttribute(Qt.ApplicationAttribute.AA_DisableShaderDiskCache, True)
    if icon is not None and sys.platform.startswith("linux"):
        # 工作列照這個名稱找 `.desktop` 與圖示：Wayland 看 desktopFileName，X11 看 WM_CLASS（xcb 的 -name）。
        # Rust 版用同一個名稱（karastella-ui-slint 的 with_desktop_id）
        from karastella_qt import brand

        desktop_id = brand.desktop_id(icon)
        QGuiApplication.setDesktopFileName(desktop_id)
        if "-name" not in argv:
            argv = [*argv[:1], "-name", desktop_id, *argv[1:]]
    app = QApplication.instance() or QApplication(argv)
    app.setOrganizationName(ORGANIZATION)
    app.setApplicationName(name)
    # 滾輪不改沒有焦點的數字框、下拉選單、滑桿
    from karastella_qt import fieldnames, wheelguard

    wheelguard.install(app)
    # 沒有名稱的欄位補上報讀軟體念的名稱
    fieldnames.install(app)
    if icon is not None:
        from karastella_qt import icons

        app.setWindowIcon(icons.app_icon(icon))
    renderer_fallback()
    return app


def _opengl_possible():
    """建得起 OpenGL context 嗎（離屏試一次；要在 QGuiApplication 之後、第一個 Qt Quick 視窗之前）。"""
    from PySide6.QtGui import QOffscreenSurface, QOpenGLContext

    ctx = QOpenGLContext()
    if not ctx.create():
        return False
    surface = QOffscreenSurface()
    surface.setFormat(ctx.format())
    surface.create()
    ok = surface.isValid() and ctx.makeCurrent(surface)
    if ok:
        ctx.doneCurrent()
    surface.destroy()
    return ok


def renderer_fallback():
    """Qt Quick 的繪製退路（Linux 實測）。

    Windows 用 Direct3D，建不起裝置時 Qt 自己退到 WARP；macOS 用 Metal。Linux 用 OpenGL，建不起來時 Qt **不會**自己退，
    只報「Failed to initialize graphics backend for OpenGL」、視窗空白（遠端 X、沒裝 Mesa 的機器）。所以 Linux 先試一次，
    建不起來就整個程式改用 Qt Quick 的軟體繪製。`KARASTELLA_RENDERER=software|opengl` 手動指定（和 Rust 版同一個變數）。
    回傳採用的方式："software"／"default"。
    """
    import sys

    from PySide6.QtQuick import QQuickWindow, QSGRendererInterface

    choice = os.environ.get("KARASTELLA_RENDERER", "")
    if choice == "opengl":
        return "default"
    if choice == "software" or (sys.platform.startswith("linux") and not _opengl_possible()):
        QQuickWindow.setGraphicsApi(QSGRendererInterface.GraphicsApi.Software)
        print("繪製：" + ("軟體繪製（KARASTELLA_RENDERER）" if choice else "這台電腦建不起 OpenGL，改用軟體繪製"), file=sys.stderr)
        return "software"
    return "default"

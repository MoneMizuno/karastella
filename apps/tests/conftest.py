"""畫面測試的共同設定：`cargo xtask studio-test` 設 KARASTELLA_SITE。"""

import os
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SITE = Path(os.environ.get("KARASTELLA_SITE", ROOT / "target" / "studio" / "site-testing"))
sys.path[:0] = [str(SITE), str(ROOT / "apps")]

from karastella_qt import boot

# pytest-qt 建 QApplication 之前就要關掉 Qt 的磁碟快取
boot.prepare()


QM = Path(os.environ.get("KARASTELLA_I18N", ROOT / "target" / "studio" / "i18n"))


_CLIPBOARD = {}


@pytest.fixture
def os_clipboard(qapp):
    """要用系統剪貼簿的測試：剪貼簿整個寫不進去（別的程式一直開著它）時跳過，寫明原因——和沒有音訊輸出裝置時一樣，
    那是這台電腦當下的狀態，不是程式的錯；Studio 這時的行為（寫明沒有複製成功、剪下不刪）另有測試（test_clipboard.py）。
    Studio 與桌面歌詞的測試共用（從 test_clipboard.py 移來）。"""
    if "ok" not in _CLIPBOARD:
        import time

        from PySide6.QtCore import QMimeData
        from PySide6.QtGui import QGuiApplication

        cb = QGuiApplication.clipboard()
        ok = False
        t0 = time.monotonic()
        while time.monotonic() - t0 < 5 and not ok:
            md = QMimeData()
            md.setText("kotonoha-probe")
            cb.setMimeData(md)
            ok = cb.ownsClipboard()
            # 遠端桌面、剪貼簿紀錄會馬上來要內容：處理訊息它才讀得完，不然下一次寫不進去
            qapp.processEvents()
        _CLIPBOARD["ok"] = ok
    if not _CLIPBOARD["ok"]:
        pytest.skip("系統剪貼簿被別的程式一直開著（5 秒內寫不進去），這次不測真實剪貼簿")


def copy_until(qtbot, action, want, tries=8):
    """觸發「複製」直到剪貼簿的字合 `want`；別的程式（例：監看剪貼簿的工具）剛好佔著剪貼簿時，像人一樣再按一次
    （同 Studio 的 test_clipboard.press）。回傳最後讀到的字。"""
    from PySide6.QtGui import QGuiApplication

    got = ""
    for _ in range(tries):
        action.trigger()
        got = QGuiApplication.clipboard().text()
        if want(got):
            break
        qtbot.wait(300)
    return got


@pytest.fixture
def language(qapp):
    """裝某一種語言的翻譯（Qt 自己的與本程式的 .qm）；測試結束拿掉、地區改回來。"""
    from karastella_qt import i18n
    from PySide6.QtCore import QLocale

    before = QLocale()

    def use(lang):
        got = i18n.install(qapp, lang, QM)
        assert got.missing == [], got.missing
        return got

    yield use
    i18n.uninstall(qapp)
    QLocale.setDefault(before)


@pytest.fixture(autouse=True)
def _flush_deleted_widgets(qapp):
    """每個測試結束、pytest-qt 關掉並 `deleteLater` 視窗之後，馬上處理延遲刪除。

    不處理的話，最後一個測試的主視窗會活到 QApplication 解構；那時預覽的 QQuickView 已經被 Python 回收，
    QWindowContainer 摸到不存在的 QWindow，行程以 0xc0000005 結束（用 gdb 查到：
    QApplication::~QApplication → QWidget::destroy → QWindowContainer::toplevelAboutToBeDestroyed → QWindow::parent）。
    這個 fixture 比 qtbot 先建，所以在 qtbot 收掉視窗之後才收尾。"""
    yield
    from PySide6.QtCore import QCoreApplication, QEvent

    QCoreApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete)
    qapp.processEvents()


@pytest.fixture(autouse=True)
def _no_real_browser(monkeypatch):
    """打開網頁、資料夾的動作（使用手冊、開啟所在資料夾）在測試裡一律不真的叫出瀏覽器與檔案總管，當作開不了；要測的自己再換。"""
    from PySide6.QtGui import QDesktopServices

    monkeypatch.setattr(QDesktopServices, "openUrl", staticmethod(lambda *_a: False))


@pytest.fixture(autouse=True)
def _unsaved_answer(monkeypatch):
    """有未存變更時的詢問（模態對話框會卡住測試）：預設回「不儲存」；要測詢問的測試自己再換。"""
    from karastella_studio import document

    monkeypatch.setattr(document, "ask_unsaved", lambda win, name: "discard")
    monkeypatch.setattr(document, "ask_unapplied", lambda win, panel: True)


@pytest.fixture(autouse=True)
def _autofill_intro_answer(monkeypatch):
    """第一次進打點模式時的自動補完說明（模態對話框會卡住測試）：預設不顯示、當作按了「確認（先不開）」；
    要測它的測試自己再換。"""
    from karastella_studio import autofill_intro
    from PySide6.QtWidgets import QDialog

    monkeypatch.setattr(autofill_intro.AutofillIntro, "run", staticmethod(lambda d: QDialog.DialogCode.Rejected))


@pytest.fixture(autouse=True)
def _no_modal_message_boxes(monkeypatch, request):
    """沒被測試自己換掉的 QMessageBox 靜態對話框（警告、資訊、錯誤、詢問）：直接丟例外讓測試失敗並寫明內容，
    不跳出模態對話框把整輪測試卡住（存專案時沒設工作目錄，「無法儲存」卡了兩小時）。
    要測這些對話框的測試照舊自己 monkeypatch（後設的蓋過這裡）；用計時器按真的對話框的測試標
    `@pytest.mark.real_message_boxes`。"""
    from karastella_qt import plain
    from PySide6.QtWidgets import QMessageBox

    if request.node.get_closest_marker("real_message_boxes"):
        return

    def guard(name):
        def fail(_parent, title, text, *args, **kwargs):
            raise AssertionError(f"modal QMessageBox.{name} in a test: {title}: {text}")

        return staticmethod(fail)

    for name in ("warning", "information", "critical", "question"):
        monkeypatch.setattr(QMessageBox, name, guard(name))
    # 產品程式用的是純文字的版本（karastella_qt.plain）
    for name in ("warning", "information", "question", "confirm"):
        monkeypatch.setattr(plain, name, guard(name).__func__)


@pytest.fixture(autouse=True)
def _no_default_hotkeys(monkeypatch, request):
    """桌面歌詞的預設熱鍵（「叫出桌面歌詞選單」Ctrl+Alt+Shift+L，PV-173）在測試裡不套用：不在這台電腦上真的註冊全域熱鍵，
    同一個測試行程建好幾個桌面歌詞時也不會互相佔用。要測預設值的測試標 `@pytest.mark.real_hotkey_defaults`。"""
    if request.node.get_closest_marker("real_hotkey_defaults"):
        return
    from karastella_lyrics import hotkeys

    monkeypatch.setattr(hotkeys, "DEFAULTS", {})


def pytest_configure(config):
    config.addinivalue_line("markers", "real_message_boxes: 用真的 QMessageBox（測試自己用計時器按掉）")
    config.addinivalue_line("markers", "real_hotkey_defaults: 用桌面歌詞真的預設熱鍵（只測設定值，不註冊）")
    from PySide6.QtCore import QCoreApplication, Qt

    QCoreApplication.setAttribute(Qt.ApplicationAttribute.AA_DisableShaderDiskCache, True)


@pytest.fixture(autouse=True)
def cross_app_messages(monkeypatch):
    """兩個程式之間的訊息在測試裡一律不送出、不啟動對方：你自己的 Studio 或桌面歌詞可能正在執行，
    管道名稱整個登入工作階段共用。換成記錄下來（`sent`、`launched`）；對方一律當作沒在執行。"""
    from karastella_qt import instance

    log = {"sent": [], "launched": []}

    def send(app, kind, wait_ms=2000, **fields):
        log["sent"].append((app, kind, fields))
        return "no_server"

    def launch(app, args, popen=None):
        log["launched"].append((app, list(args)))
        return "launched"

    monkeypatch.setattr(instance, "send", send)
    monkeypatch.setattr(instance, "launch", launch)
    return log


def _macos_bring_to_front():
    """macOS：從終端機啟動的 Python 不是前景程式，視窗拿不到鍵盤焦點（macOS 實測：39 個等焦點逾時）。
    經 Objective-C 執行環境（ctypes，不另裝套件）叫 NSApplication 成為一般程式並搶到前景；已經在前景時什麼都不做。
    回傳之後是不是前景。"""
    import ctypes
    import ctypes.util

    objc = ctypes.cdll.LoadLibrary(ctypes.util.find_library("objc"))
    ctypes.cdll.LoadLibrary(ctypes.util.find_library("AppKit"))
    objc.objc_getClass.restype = ctypes.c_void_p
    objc.objc_getClass.argtypes = [ctypes.c_char_p]
    objc.sel_registerName.restype = ctypes.c_void_p
    objc.sel_registerName.argtypes = [ctypes.c_char_p]
    address = ctypes.cast(objc.objc_msgSend, ctypes.c_void_p).value

    def method(restype, *argtypes):
        return ctypes.CFUNCTYPE(restype, ctypes.c_void_p, ctypes.c_void_p, *argtypes)(address)

    def sel(name):
        return objc.sel_registerName(name)

    app = method(ctypes.c_void_p)(objc.objc_getClass(b"NSApplication"), sel(b"sharedApplication"))
    is_active = method(ctypes.c_bool)
    if not is_active(app, sel(b"isActive")):
        method(ctypes.c_bool, ctypes.c_long)(app, sel(b"setActivationPolicy:"), 0)  # Regular
        method(None, ctypes.c_bool)(app, sel(b"activateIgnoringOtherApps:"), True)
    return bool(is_active(app, sel(b"isActive")))


@pytest.fixture(scope="session", autouse=True)
def _screen_on_macos(request):
    """macOS：螢幕關閉或鎖定時程式不能成為前景，等焦點的測試會全部逾時（實測：鎖定時 69 項假失敗）。
    一開始就停下來說明，不把環境的問題算成失敗。"""
    if sys.platform != "darwin":
        return
    import time

    qapp = request.getfixturevalue("qapp")
    for _ in range(50):
        if _macos_bring_to_front():
            return
        qapp.processEvents()
        time.sleep(0.1)
    pytest.exit("環境無效：程式不能成為前景。請解除螢幕鎖定，並以 caffeinate -dims 執行（只用 -i 時螢幕會關閉、鎖定）。", returncode=3)


@pytest.fixture(autouse=True)
def _front_on_macos(qapp):
    """每個測試開始前，macOS 上讓本程式在前景（Windows、Linux 什麼都不做）。"""
    if sys.platform == "darwin":
        _macos_bring_to_front()
        qapp.processEvents()




@pytest.fixture(autouse=True)
def _front_windows(qapp):
    """Linux 的 X11 與 macOS：測試裡沒有使用者在點視窗，視窗管理員不會替背景啟動的程式切換作用中的視窗。
    - 頂層視窗顯示後請 Qt 切到前景（`activateWindow`；Linux 測試環境實測有用，自己送 EWMH 的請求沒有作用）；
    - 對話框收起後，把它的上層視窗切回前景（真的視窗管理員會自己這樣做；macOS 實測：分割對話框收起後按 M 沒作用）。
    顯示的當下視窗不一定已經映射，所以分幾次請。Windows 不動（那裡原本就照常）。"""
    from PySide6.QtGui import QGuiApplication

    linux_x11 = sys.platform.startswith("linux") and QGuiApplication.platformName() == "xcb"
    if not (linux_x11 or sys.platform == "darwin"):
        yield
        return
    import shiboken6
    from PySide6.QtCore import QEvent, QObject, QTimer
    from PySide6.QtWidgets import QApplication, QMenu

    def later(widget):
        if shiboken6.isValid(widget) and widget.isVisible():
            widget.activateWindow()

    class Watch(QObject):
        def eventFilter(self, obj, ev):
            if obj.isWidgetType() and obj.isWindow():
                if ev.type() == QEvent.Type.Show:
                    # 映射的時間不一定：0、0.1、0.3 秒各請一次（已經是作用中的就沒有影響）
                    for ms in (0, 100, 300):
                        QTimer.singleShot(ms, lambda w=obj: later(w))
                elif ev.type() == QEvent.Type.Hide and obj.parentWidget() is not None and not isinstance(obj, QMenu):
                    # 有上層的視窗（對話框、浮動的停靠面板）收起後，**沒有任何作用中的視窗**時才把上層切回前景
                    # （macOS 的啟用是非同步的：對話框剛顯示就收掉時還沒變成作用中，主視窗卻已經失去作用中；
                    # macOS 實測的診斷）。還有別的視窗是作用中的就不動，免得搶走它
                    top = obj.parentWidget().window()
                    for ms in (0, 100, 300):
                        QTimer.singleShot(ms, lambda w=top: QApplication.activeWindow() is None and later(w))
            return False

    w = Watch()
    qapp.installEventFilter(w)
    yield
    qapp.removeEventFilter(w)

"""Karastella Lyrics 的主體（lyrics-ui §5）：來源 → 歌詞 → 畫面，系統匣 L1 與本體的 L2。

- 播放器來源（`source`）：Rust 的 player-bridge 伺服器；作用來源的曲目、狀態、位置。
- 對時（`follow`）：決定什麼時候重新對時；畫面（`presenter`、共用渲染模組）在繪製執行緒上自己走。
- 歌詞（`finder`）：四層探索、讀檔、重讀；顯示時間軸在背景建好才換上。
- 系統匣的提示寫出目前的情況（lyrics-ui §5 的表）；需要你處理的才跳通知，而且每種只跳一次。
- 設定畫面、控制面板、全域熱鍵、第一次啟動、和 Studio 之間的訊息各在自己的模組；選單只放已登錄的指令。
"""

import json
import sys
from pathlib import Path

import karastella
from karastella_qt import appearance, boot, brand, dialogs
from karastella_qt.commands import Command, Registry, fill_menu, texts
from karastella_qt.i18n import translate  # 會代入句中的名稱佔位（{lyrics} 等）
from karastella_qt.texts import one_line, player_name, plugin_name, visible_bidi
from PySide6.QtCore import QObject, QTimer
from PySide6.QtGui import QActionGroup, QCursor, QGuiApplication
from PySide6.QtWidgets import QApplication, QMenu, QSystemTrayIcon

from karastella_lyrics import menus
from karastella_lyrics.finder import Finder, audio_key, kotonoha_local
from karastella_lyrics.follow import Follower, Sync
from karastella_lyrics.overlay import Overlay
from karastella_lyrics.presenter import Presenter
from karastella_lyrics.source import Source

# 程式名稱（各語言相同；官方建置才是正式名稱，docs/design/branding.md）
APP_NAME = brand.english("lyrics")

_CORE_DEFAULTS = None


def core_default(key):
    """設定模組的預設值（settings §8；`[overlay]` 等開放的表格沒有，回 None）。"""
    global _CORE_DEFAULTS
    if _CORE_DEFAULTS is None:
        from karastella_qt.settings import Settings

        try:
            _CORE_DEFAULTS = Settings.defaults()
        except Exception:  # noqa: BLE001 — 讀不到內建預設就當沒有（照各處自己的預設）
            _CORE_DEFAULTS = {}
    return _CORE_DEFAULTS.get(key)


# 播放器預設偏移（你在「播放器」頁改的存在 [overlay.player_offsets]）：和實際聲音比
# 量到的「播放器回報的位置比聽到的早多少」。aimp 在跳轉、從頭開始、換曲時都是 +236～+246 ms
PLAYER_OFFSETS = {"fb2k": 9, "vlc": 55, "winamp": -2, "aimp": 240}
if sys.platform.startswith("linux"):
    # 桌面環境報告的播放器（PV-571）：沒有 Windows 專用的那三個
    PLAYER_OFFSETS = {"vlc": 55, "rhythmbox": 7, "elisa": 64}
# 讀歌詞超過時間上限（多半是電腦正忙）：隔多久再試、同一首最多幾次（PV-573）
SLOW_RETRY_MS, SLOW_RETRIES = 3_000, 3
# 前奏倒數門檻的上限（600 秒；PV-84）
COUNTDOWN_MAX_MS = 600_000
# 暫定，PV-79
DEFAULTS = {
    "overlay.visible": True,
    "overlay.click_through": True,
    "overlay.translation_visible": True,
    "overlay.translation_track": "auto",
    "overlay.translation_fallback": "first",
    "overlay.reading_display": "ruby",
    "overlay.romaji": True,
    "overlay.simultaneous": True,
    "overlay.font_scale": 100,
    "overlay.cjk_default": "ja",
    # 換句方式與顯示行數（預設捲動、照顯示行數 2～4）
    "overlay.line_flow": "scroll",
    "overlay.lines_shown": 2,
    # 標成伴唱、強調的字（PV-570；style.unit_styles）
    "overlay.part_style": "dim",
    "overlay.emphasis_style": "line",
    # 前奏倒數：行前的空白超過幾毫秒才顯示（0＝不顯示；設定檔以毫秒為單位；門檻暫定，PV-84）
    "overlay.intro_countdown_ms": 5000,
    # 前奏、間奏、尾奏
    "overlay.interlude_gap_ms": 5000,
    "overlay.interlude_hint": "note",
    "overlay.interlude_hint_text": "",
    "overlay.offset_ms": 0,
    "overlay.source": "auto",
    # Linux：讀桌面環境的播放器資訊、瀏覽器也跟（其他平台沒有作用）
    "overlay.mpris": True,
    "overlay.mpris_browsers": False,
    # 互動模式閒置多久回到穿透：0＝不自動結束（暫定，PV-94）
    "overlay.interactive_timeout_s": 0,
    "overlay.when_no_lyrics": "title",
    "overlay.when_player_stopped": "idle",
    "overlay.when_player_closed": "hide",
}
SCALE_STEP, SCALE_MIN, SCALE_MAX = 10, 50, 200
# 程式自己填內容的子選單（每次打開時照目前的狀態填）
DYNAMIC_MENUS = ("menu.lyrics.source", "menu.lyrics.screen", "menu.lyrics.skin")
TICK_MS = 100
# 留空時換曲短暫顯示「找不到歌詞」再淡出（lyrics-ui §5）
NOT_FOUND_FLASH_MS = 3000
# Windows 的系統匣提示約 127 字（lyrics-ui §9.1）
TOOLTIP_MAX = 127


# Unicode 的隔離字元（FSI…PDI）
FSI, PDI = chr(0x2068), chr(0x2069)


def isolate(text):
    """曲名、播放器名稱用 Unicode 隔離字元包起來（lyrics-ui §9.1）；先收成一行。"""
    return FSI + one_line(text) + PDI


def menu_text(text):
    """動態選單的外部文字：`&` 寫成 `&&`。"""
    return text.replace("&", "&&")


class Lyrics(QObject):
    def __init__(self, settings=None, logger=None, plugins=None, config_dir=None, workdir=None, tray=True, parent=None):
        super().__init__(parent)
        self.settings = settings
        # 對話框的大小與位置記在這個設定模組（沒有時不記）
        dialogs.use(settings)
        self._appearance = "system"
        self.apply_appearance()
        self.logger = logger
        self.config_dir = config_dir
        # 選單開關、位置、視窗大小在背景排隊寫；設定畫面的確定與取消照舊直接寫（之前先 flush_settings）
        self.writer = None
        if settings is not None:
            from karastella_lyrics.writer import SettingsWriter

            self.writer = SettingsWriter(settings, on_failed=self._save_failed, on_slow=self._slow_ui, parent=self)
        self._workdir = workdir
        self._conf_gen = None
        self._conf = None
        self.song = None
        self.player = None
        self.play_state = "stop"
        self.result = None
        self.display = None
        self.adjust_ms = 0
        self.channel_busy = False
        self.notified = set()
        self.status = ""
        self.reloaded_at = None

        # 目前套用的樣式包：Overlay 建之前載入（版面照它）；上次匯入沒做完的暫存先清掉
        from karastella_qt import skinpack

        self.skin_fonts = skinpack.SkinFonts()
        self._skin_notes = []
        self.skin = None
        skinpack.clean(self.workdir_path(), config_dir)
        self.skin = self._load_skin()
        self._skin_watch = None
        self._skin_reload = QTimer(self)
        self._skin_reload.setSingleShot(True)
        self._skin_reload.setInterval(skinpack.RELOAD_DELAY_MS)
        self._skin_reload.timeout.connect(self.reload_skin)

        self.source = Source(self)
        self.follower = Follower()
        self.overlay = Overlay(self.conf("overlay.interactive_timeout_s"), self, conf=self.conf)
        self.overlay.position_changed.connect(self._remember_position)
        self.overlay.width_changed.connect(self._remember_width)
        # 拖到另一個螢幕：記成要顯示的螢幕（和系統匣選的一樣）
        # ——停 0.5 秒才記：螢幕拔掉時系統也會把視窗搬到別的螢幕，那不是你選的（`_screens_changed`）
        self.overlay.screen_changed.connect(self._remember_screen)
        self._mon_save = QTimer(self)
        self._mon_save.setSingleShot(True)
        self._mon_save.setInterval(500)
        self._mon_save.timeout.connect(self._save_screen)
        self._mon_pending = None
        # 螢幕接上、拔掉、換大小：各螢幕的範圍還在變，停 0.5 秒才重新擺
        self._screens_settle = QTimer(self)
        self._screens_settle.setSingleShot(True)
        self._screens_settle.setInterval(500)
        self._screens_settle.timeout.connect(self._screens_settled)
        self._screens_watched = []
        self._pos_save = QTimer(self)
        self._pos_save.setSingleShot(True)
        self._pos_save.setInterval(500)
        self._pos_save.timeout.connect(self._save_position)
        self._pos_pending = None
        # 視窗樣式依螢幕記住的位置與大小（介面狀態 `lyrics_window`）
        self.overlay.window_geometry_changed.connect(self._remember_window)
        self.overlay.closed_by_user.connect(lambda: self.set_visible(False))
        self._win_save = QTimer(self)
        self._win_save.setSingleShot(True)
        self._win_save.setInterval(500)
        self._win_save.timeout.connect(self._save_window)
        self.overlay.window_places = self._load_window_places()
        self.overlay.set_window_style(opacity=self._opacity(), topmost=bool(self.conf("overlay.topmost")), background=None)
        self.overlay.set_mode(self._mode())
        self.overlay.set_click_through(self.conf("overlay.click_through") is not False)
        self.presenter = Presenter(self.overlay.host, self.follower)
        self.finder = Finder(settings, plugins, config_dir, workdir=self.read_workdir, parent=self)
        self.finder.conf = self.conf
        # 各播放器最近的錯誤（外掛送來的；只在記憶體，每個播放器最多 100 筆；lyrics-ui §3.1「播放器」）
        self.adapter_errors = {}
        self.overlay.set_scale(self._scale())

        self._build_actions()
        self.tray = None
        self.panel = None
        # 控制面板第一次按關閉時說明（測試關掉）
        self.explain_panel_close = True
        self._want_tray = bool(tray)
        if tray and QSystemTrayIcon.isSystemTrayAvailable():
            self._build_tray()
        # 系統匣可能晚出現或中途消失：執行期間一直偵測（lyrics-ui §4；Qt 沒有通知，5 秒看一次，PV-89）
        self._tray_check = QTimer(self)
        self._tray_check.setInterval(5000)
        self._tray_check.timeout.connect(self.check_tray)
        if tray:
            self._tray_check.start()
        # 系統匣建好之後（字型沒裝時的提示要用它）
        self.apply_fonts()
        # 字型管理庫掃完（背景）、你在管理庫改了停用或改用：照新的字型重建（font-library §2、§3）
        self._font_library().changed.connect(self._fonts_changed)
        self._lib_hooked = True
        self._watch_skin()
        from karastella_lyrics.hotkeys import Hotkeys

        self.hotkeys = Hotkeys(self)
        # 系統的高對比主題開關時重套顏色（跟著系統時）
        hints = QApplication.styleHints()
        if hasattr(hints, "accessibility"):
            hints.accessibility().contrastPreferenceChanged.connect(lambda *_: (self.apply_style(), self.build_display(), self.presenter.refresh()))
        # 程式資料夾（外掛檔等隨程式發佈的檔；main 設，開發版是 target/studio/）
        self.program_dir = None
        # 這次啟動用的介面語言（main 設；另一個程式改了語言時比較）
        self.language = None
        self.restart_requested = False
        self.hotkeys.pressed.connect(self.on_hotkey)
        self.apply_hotkeys(notify=True)
        self.l2 = QMenu()
        # 本體的右鍵選單有自己的一份子選單（和系統匣的分開）：原本共用同一份登記表，後建的蓋掉先建的——系統匣的
        # 「顯示在螢幕 ▸」變成空的、本體的那一份又不重填而留著舊的勾
        self.l2_submenus = {}
        fill_menu(self.l2, menus.l2(translate), self.reg, dynamic=DYNAMIC_MENUS, menus=self.l2_submenus)
        self.l2.aboutToShow.connect(lambda: self._fill_dynamic(self.l2_submenus))
        self.overlay.context_menu.connect(lambda pos: self.l2.popup(pos))
        self.overlay.interactive_changed.connect(self._interactive_changed)
        # 互動模式右上角的時間微調（design/offset-nudge）
        from karastella_lyrics.nudge import Nudge

        self.nudge = Nudge(self)

        self.source.track.connect(self.on_track)
        self.source.state.connect(self.on_state)
        self.source.position.connect(self.on_position)
        self.source.seek.connect(self.on_seek)
        self.source.sources.connect(lambda _l: self._sources_changed())
        self.source.active.connect(lambda _c: self._sources_changed())
        self.source.no_track.connect(self.on_no_track)
        self.source.log.connect(self.on_adapter_log)
        self.source.rejected.connect(self.on_rejected)
        self.source.disconnected.connect(self.on_disconnected)
        self.source.desktop.connect(self.on_desktop)
        self.finder.loaded.connect(self.on_loaded)
        self.finder.index_ready.connect(self.on_index)
        self.finder.reload_failed.connect(self.on_reload_failed)

        self._tick = QTimer(self)
        self._tick.setInterval(TICK_MS)
        self._tick.timeout.connect(self.tick)
        self._flash = QTimer(self)
        self._flash.setSingleShot(True)
        self._flash.timeout.connect(self._end_flash)

    # ── 設定

    def conf(self, key):
        """實際用的值：你的覆寫 ← 目前套用的樣式包 ← 內建預設。樣式包能設定的鍵才有中間那一層。"""
        v = self.user_conf(key, default=False)
        skin = getattr(self, "skin", None)
        if skin is not None and key.startswith("overlay."):
            from karastella_qt import skinpack

            v = skinpack.layer(skin.overlay, key[len("overlay."):], v)
        if v is None:
            return DEFAULTS[key] if key in DEFAULTS else core_default(key)
        return v

    def user_conf(self, key, default=True):
        """只有你的設定（不含樣式包；設定畫面判斷「已覆寫」與改值時用）。`default`：沒設時回內建預設。"""
        # 設定畫面開著時：畫面上改了、還沒按確定的值（只在記憶體，lyrics-ui §1）
        pending = getattr(self, "pending", None) or {}
        if key in pending:
            v = pending[key]
            if v is None and default:
                return DEFAULTS[key] if key in DEFAULTS else core_default(key)
            return v
        gen = getattr(self.settings, "generation", None)
        if self.settings is not None and gen != self._conf_gen:
            self._conf = self.settings.load()
            self._conf_gen = gen
        # 開放的表格（[overlay]）在讀進來的值裡是整張表：照點往裡找（Loaded.get）
        v = self._conf.get(key) if self._conf is not None else None
        # 背景還沒寫完的值疊上去
        if self.writer is not None:
            _hit, v = self.writer.overlay_value(key, v)
        prefix = key + "."
        kids = {k[len(prefix):]: x for k, x in pending.items() if k.startswith(prefix) and "." not in k[len(prefix):]}
        if kids:
            v = dict(v) if isinstance(v, dict) else {}
            for k, x in kids.items():
                if x is None:
                    v.pop(k, None)
                else:
                    v[k] = x
        if v is None and default:
            return DEFAULTS[key] if key in DEFAULTS else core_default(key)
        return v

    # 改了要做什麼（設定畫面即時套用；lyrics-ui §1）
    DISPLAY_KEYS = (
        "overlay.reading_display", "overlay.translation_visible", "overlay.translation_track", "overlay.translation_fallback",
        "overlay.romaji", "overlay.simultaneous", "overlay.intro_countdown_ms", "overlay.cjk_default",
        "overlay.line_flow", "overlay.lines_shown",
        "overlay.interlude_gap_ms", "overlay.interlude_hint", "overlay.interlude_hint_text", "timing.stall_untagged_safe_render",
        # 演唱者的標示（singer-display §4）
        "overlay.singer_style", "overlay.singer_single", "overlay.singer_plates", "overlay.singer_chorus_color", "overlay.singer_colors",
        "overlay.sweep_colors",
    )

    def apply_settings(self, keys):
        """這幾個鍵的值變了（設定畫面裡改了、取消還原）：照各自的影響套用到畫面。"""
        keys = set(keys)
        if "overlay.skin" in keys:
            self.skin = self._load_skin()
            self._watch_skin()
            # 樣式包能設定的鍵都可能變了
            keys |= {"overlay.fonts", "overlay.opacity", "overlay.layout", "overlay.window_background", "overlay.align", "overlay.sweep_easing",
                     "overlay.line_flow", "overlay.part_style", "overlay.emphasis_style", "overlay.singer_chorus_color"}
        if any(k in self.DISPLAY_KEYS for k in keys):
            self.build_display()
        if any(k.startswith(("overlay.fonts", "overlay.script_font_map", "overlay.sweep_colors", "overlay.font_style")) for k in keys):
            self.apply_fonts()
            self.presenter.refresh()
        if "overlay.font_scale" in keys:
            self.overlay.set_scale(self._scale())
            self.presenter.refresh()
        if "overlay.offset_ms" in keys or any(k.startswith("overlay.player_offsets") for k in keys):
            self.presenter.set_offset(self.total_offset())
            self.update_status()
        if "overlay.click_through" in keys:
            self.overlay.set_click_through(self.conf("overlay.click_through") is not False)
        if "overlay.interactive_timeout_s" in keys:
            self.overlay.set_timeout(self.conf("overlay.interactive_timeout_s"))
        if any(k.startswith("overlay.when_") for k in keys) and self.display is None:
            self._view_for_state()
        if any(k.startswith("discovery.") for k in keys):
            self.finder.research()
        if "overlay.source" in keys:
            pinned = self.conf("overlay.source")
            self.source.pin(None if pinned in (None, "auto") else str(pinned))
        if any(k.startswith("overlay.mpris") for k in keys):
            self.source.follow_desktop(self.conf("overlay.mpris"), self.conf("overlay.mpris_browsers"))
        if any(k.startswith("overlay.hotkeys") for k in keys):
            self.apply_hotkeys()
        if "overlay.mode" in keys:
            self.overlay.set_mode(self._mode())
            self._sync_mode_actions()
            self.presenter.refresh()
        if keys & {"overlay.high_contrast", "overlay.align", "overlay.sweep_easing", "overlay.part_style", "overlay.emphasis_style"}:
            self.apply_style()
            if "overlay.high_contrast" in keys:
                # 演唱者的標示跟著換（高對比不用顏色，PV-358）
                self.build_display()
            self.presenter.refresh()
        if "overlay.opacity" in keys or "overlay.topmost" in keys or "overlay.window_background" in keys:
            self.overlay.set_window_style(opacity=self._opacity(), topmost=bool(self.conf("overlay.topmost")))
            self.apply_style()
            self._sync_mode_actions()
            self.presenter.refresh()
        if any(k.startswith("overlay.layout") for k in keys):
            self.overlay.moved_to = None
            self.overlay.screen = None
            self.overlay.place()

    # ── 模式

    def _mode(self):
        return "window" if self.conf("overlay.mode") == "window" else "ktv"

    def _opacity(self):
        v = self.conf("overlay.opacity")
        from karastella_qt.render.style import OPACITY_RANGE

        lo, hi = OPACITY_RANGE
        return int(v) if isinstance(v, int) and not isinstance(v, bool) and lo <= v <= hi else 100

    def set_mode(self, mode):
        """換模式（系統匣、控制面板、設定畫面）：不重啟，換完照目前的時間重新對時。"""
        mode = "window" if mode == "window" else "ktv"
        self.save("overlay.mode", mode)
        self.overlay.set_mode(mode)
        self._sync_mode_actions()
        self.presenter.refresh()

    def set_topmost(self, on):
        self.save("overlay.topmost", bool(on))
        self.overlay.set_window_style(topmost=bool(on))
        self._sync_mode_actions()
        # 換置頂會重建原生視窗：照目前的時間重新對時
        self.presenter.refresh()

    def _sync_mode_actions(self):
        """視窗樣式時：互動模式停用（視窗本來就能互動）、視窗置頂可以勾；透明 KTV 時反過來。"""
        reg = getattr(self, "reg", None)
        if reg is None:
            return
        window = self._mode() == "window"
        for id in ("lyrics.interactive", "lyrics.interactive.end"):
            a = reg.action(id)
            if a is not None:
                a.setEnabled(not window)
        a = reg.action(f"lyrics.mode.{self._mode()}")
        if a is not None:
            a.setChecked(True)
        top = reg.action("lyrics.mode.topmost")
        if top is not None:
            top.setEnabled(window)
            top.setChecked(bool(self.conf("overlay.topmost")))

    def _load_window_places(self):
        if self.settings is None:
            return {}
        try:
            state, _kept, _diags = self.settings.ui_state()
        except Exception:  # noqa: BLE001 — 介面狀態讀不到時照常（只是不記）
            return {}
        got = state.get("lyrics_window") if isinstance(state, dict) else None
        places = got.get("screens") if isinstance(got, dict) and got.get("v") == 1 else None
        return dict(places) if isinstance(places, dict) else {}

    def _remember_window(self, sid, x, y, w, h):
        """視窗樣式的位置與大小：停下來 0.5 秒後存（依螢幕）。"""
        self._win_pending = True
        self._win_save.start()

    def _save_window(self):
        if self.settings is None or not getattr(self, "_win_pending", False):
            return
        self._win_pending = False
        places = {"v": 1, "screens": dict(self.overlay.window_places)}
        self.writer.update_ui_state(lambda state: {**state, "lyrics_window": places})

    def _remember_position(self, sid, x, y):
        """互動模式拖移過的位置：停下來 0.5 秒後存（依螢幕；拖移中不每一步都寫檔）。"""
        self._pos_pending = (sid, int(x), int(y))
        self._pos_save.start()

    def _remember_width(self, sid, w):
        """互動模式拉過的寬度（依螢幕；None＝重設）：直接存（拉完才會收到，不是每一步）。"""
        if self.settings is None:
            return
        self.writer.put_paths([(["overlay", "layout", "widths", sid], w)])

    def _remember_screen(self, sid):
        self._mon_pending = sid
        self._mon_save.start()

    def _save_screen(self):
        sid, self._mon_pending = self._mon_pending, None
        if sid is not None:
            self.save("overlay.layout.monitor", sid)

    def _save_position(self):
        if self._pos_pending is None or self.settings is None:
            return
        sid, x, y = self._pos_pending
        self._pos_pending = None
        # 螢幕識別裡可能有「.」：用路徑寫（不經點分的鍵）
        self.writer.put_paths([(["overlay", "layout", "positions", sid], [x, y])])

    def set_screen(self, screen):
        """顯示在哪個螢幕（系統匣、控制面板）：依識別記住。"""
        from karastella_lyrics.overlay import screen_id

        self.save("overlay.layout.monitor", screen_id(screen))
        self.overlay.set_screen(screen)

    def apply_hotkeys(self, notify=False):
        """照 `[overlay.hotkeys]` 註冊全域熱鍵（lyrics-ui §3.5）；啟動時被佔用的提示一次。"""
        status = self.hotkeys.apply(self.conf("overlay.hotkeys"))
        bad = [n for n, s in status.items() if s not in ("ok", "none")]
        for n in bad:
            reason = {"taken": "in_use", "unsupported": "unsupported", "invalid": "invalid_key"}.get(status[n], "os_error")
            self.log("warning", "overlay.hotkey_failed", f"hotkey {n} could not be registered: {status[n]}", hotkey=n, reason=reason)
        if notify and bad:
            self.notify_once("overlay.hotkey_failed", translate("Lyrics", "部分熱鍵無法註冊（已被其他程式佔用或無法使用）。詳細資料請參閱「設定 ▸ 熱鍵」。"))
        return status

    def on_hotkey(self, name):
        """按下全域熱鍵：和 L1 的同名項目一樣。"""
        if name == "visible":
            self.set_visible(not self.overlay.visible)
        elif name == "interactive":
            self.reg.action("lyrics.interactive").trigger()
        elif name == "adjust_plus10":
            self.adjust(10)
        elif name == "adjust_minus10":
            self.adjust(-10)
        elif name == "adjust_reset":
            self.adjust(None)
        elif name == "align":
            # 熱鍵「對齊」（預設不綁鍵）：按下那一刻就是一句開始唱的時候，一次到位
            self.nudge.align_now()
        elif name == "menu":
            self.show_menu_at_cursor()

    def show_menu_at_cursor(self):
        """全域熱鍵「叫出桌面歌詞選單」：在滑鼠的位置叫出 L1（系統匣不在時——例：檔案總管當掉——一樣叫得出來，能結束桌面歌詞）；
        連 L1 都還沒建（啟動時就沒有系統匣）時打開控制面板。"""
        from PySide6.QtGui import QCursor

        menu = getattr(self, "l1", None)
        if menu is None:
            self.show_panel()
            return
        menu.popup(QCursor.pos())
        menu.activateWindow()

    def _view_for_state(self):
        """沒有歌詞時照目前的狀態與設定顯示（找不到歌詞、停止、關閉）。"""
        if self._active() is None:
            self.closed_view()
        elif self.play_state == "stop":
            self.stopped_view()

    def open_settings(self, page=None):
        """桌面歌詞設定（lyrics-ui §3）。開著時只有一個；`page`：頁的代號（允許清單＝設定的頁，最後一頁是「關於」）。"""
        from karastella_lyrics.settings_dialog import SettingsDialog

        dlg = getattr(self, "settings_dialog", None)
        if dlg is None or not dlg.isVisible():
            dlg = self.settings_dialog = SettingsDialog(self)
            dlg.show()
        if page in dlg.page_keys:
            dlg.show_page(page)
        dlg.raise_()
        dlg.activateWindow()
        return dlg

    def open_about(self):
        """關於：和 Studio 同一個對話框（`app="lyrics"`）；開著時只有一個，不擋系統匣與歌詞。"""
        from karastella_studio.about import AboutDialog

        dlg = getattr(self, "about_dialog", None)
        if dlg is None or not dlg.isVisible():
            handlers = {"licenses": self.open_licenses, "privacy": self.open_privacy}
            dlg = self.about_dialog = AboutDialog(None, app="lyrics", handlers=handlers)
            dlg.show()
        dlg.raise_()
        dlg.activateWindow()
        return dlg

    # 關於裡的兩個按鈕開的對話框（測試換成不顯示的）
    run_dialog = staticmethod(lambda d: d.exec())

    def open_licenses(self):
        """授權與第三方聲明：和 Studio 同一份（程式資料夾的 `licenses/`）。"""
        from karastella_studio.licenses import LicensesDialog, load

        base = self.program_dir
        return self.run_dialog(LicensesDialog(getattr(self, "about_dialog", None), load(None if base is None else Path(base) / "licenses")))

    def open_privacy(self):
        from karastella_qt import privacy
        from karastella_studio.helpmenu import TextDialog

        dlg = TextDialog(getattr(self, "about_dialog", None), "dialog.privacy", translate("Help", "隱私說明"), privacy.text())
        return self.run_dialog(dlg)

    # 另一個程式改了設定時重讀的範圍（不信任訊息裡的任何值，照設定模組重讀）
    ALL_KEYS = (
        *DISPLAY_KEYS, "overlay.fonts", "overlay.script_font_map", "overlay.sweep_colors", "overlay.font_scale", "overlay.offset_ms",
        "overlay.player_offsets", "overlay.interactive_timeout_s", "overlay.when_no_lyrics", "overlay.layout", "overlay.hotkeys",
        "overlay.source", "discovery.order",
    )

    def apply_appearance(self):
        """設定、控制面板的深淺色照共用的外觀設定（lyrics-ui §2；在 Studio 選項「外觀」改）；沒改就不動。"""
        value = self.settings.load().get("general.appearance") if self.settings is not None else None
        value = value if value in appearance.CHOICES else "system"
        if value != self._appearance:
            self._appearance = value
            appearance.apply(value)

    def reload_settings(self, what="config"):
        """`settings_changed`：重讀設定檔、紀錄或工作目錄。設定畫面開著時，畫面上改過的項目照畫面上的（只在記憶體）。"""
        if self.settings is not None:
            self.settings.generation += 1
        self._conf_gen = None
        if what == "config":
            dlg = getattr(self, "settings_dialog", None)
            if dlg is not None and dlg.isVisible():
                dlg.reread()
            self.apply_settings(self.ALL_KEYS)
            self.apply_appearance()
            self.check_language()
        elif what == "records":
            self.build_display()
            self.finder.research()
        elif what == "workdir":
            box = getattr(self, "workdir_box", None)
            if box is not None:
                box.reload()
            self.finder.research()

    def check_language(self):
        """介面語言改了：提示「重新啟動桌面歌詞後生效」並附「現在重新啟動」（各自重新啟動自己，lyrics-ui §8）。"""
        from karastella_qt import i18n

        now = i18n.resolve(self.conf("general.ui_language"))
        if self.language is None or now == self.language:
            return False
        self.language = now
        from PySide6.QtCore import Qt
        from PySide6.QtWidgets import QMessageBox

        box = QMessageBox()
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setIcon(QMessageBox.Icon.Question)
        box.setWindowTitle(translate("Lyrics", "介面語言"))
        box.setText(translate("Lyrics", "介面語言已變更，重新啟動桌面歌詞後生效。要立即重新啟動嗎？"))
        now_b = box.addButton(translate("Lyrics", "現在重新啟動(&R)"), QMessageBox.ButtonRole.AcceptRole)
        box.addButton(translate("Lyrics", "稍後(&L)"), QMessageBox.ButtonRole.RejectRole)
        box.setDefaultButton(now_b)
        box.exec()
        if box.clickedButton() is now_b:
            self.restart_requested = True
            QApplication.quit()
        return True

    def open_in_editor(self):
        """在編輯器開啟目前歌詞（lyrics-ui §8）：帶歌詞路徑與音檔路徑；內嵌歌詞改成匯入；Studio 沒在執行就先啟動。"""
        from karastella_qt import instance

        r = self.result
        song = self.song or {}
        audio = song.get("path") if isinstance(song.get("path"), str) and kotonoha_local(song) else None
        if r is None or r.candidate is None:
            return "none"
        c = r.candidate
        if c.get("layer") == "embedded":
            if not audio:
                return "none"
            res = instance.deliver("studio", "import_embedded", [f"--import-embedded={audio}"], audio=audio)
        else:
            fields = {"path": c["path"]}
            args = [c["path"]]
            if audio:
                fields["audio"] = audio
                args.append(f"--audio={audio}")
            res = instance.deliver("studio", "open", args, **fields)
        if res == instance.RUNNING_NO_CHANNEL:
            self.notify_tip(translate("Lyrics", "Studio 已在執行中；此平台尚無法從桌面歌詞將檔案交給 Studio。"))
        elif res not in ("sent", "launched"):
            self.notify_tip(translate("Lyrics", "無法啟動 Studio（{0}）。").format(res))
        return res

    def open_studio_options(self, page):
        """開 Studio 選項的那一頁（`workdir`＝變更工作目錄）；Studio 沒在執行就先啟動。"""
        from karastella_qt import instance

        res = instance.deliver("studio", "open_options", [f"--open-options={page}"], page=page)
        if res == instance.RUNNING_NO_CHANNEL:
            self.notify_tip(translate("Lyrics", "Studio 已在執行中；此平台尚無法從桌面歌詞開啟 Studio 的選項。"))
        elif res not in ("sent", "launched"):
            self.notify_tip(translate("Lyrics", "無法啟動 Studio（{0}）。").format(res))
        return res

    def save(self, key, value):
        """選單、系統匣、控制面板改的一個設定：畫面馬上照新值走，寫檔在背景排隊。"""
        if self.writer is None:
            return
        self.writer.put({key: value})

    def flush_settings(self):
        """直接寫設定檔之前（設定畫面的確定、取消）：先等背景的寫檔做完，免得舊的值晚一步蓋過去。"""
        if self.writer is not None:
            self.writer.flush()

    def _save_failed(self, _code):
        self.notify_once("settings.not_writable", translate("Lyrics", "無法寫入設定檔：設定僅在本次執行期間有效。"))

    def _slow_ui(self, what, ms):
        """畫面等了超過 200 ms（寫設定、打開選單）：只寫記錄檔，用來找選單卡住的原因。"""
        self.log("info", "overlay.slow_ui", f"{what} {ms:.0f} ms", what=what, ms=round(ms))

    def workdir_path(self):
        wd = self._workdir() if callable(self._workdir) else self._workdir
        return getattr(wd, "path", wd) if wd is not None and getattr(wd, "usable", True) else None

    def read_workdir(self):
        """找歌詞用的工作目錄：唯讀時照常在裡面找（lyrics-ui §5「工作目錄唯讀」；找歌詞本來就只讀）；沒設、不存在時 None。"""
        wd = self._workdir() if callable(self._workdir) else self._workdir
        if str(getattr(wd, "status", "")).startswith("read_only"):
            return wd.path
        return self.workdir_path()

    def _scale(self):
        try:
            return max(SCALE_MIN, min(SCALE_MAX, int(self.conf("overlay.font_scale"))))
        except (TypeError, ValueError):
            return 100

    def _countdown_ms(self):
        """前奏倒數的門檻（毫秒）；0、不合的值（不是數字、超過 600 秒）＝不顯示。"""
        v = self.conf("overlay.intro_countdown_ms")
        if isinstance(v, bool) or not isinstance(v, (int, float)) or not 0 < v <= COUNTDOWN_MAX_MS:
            return None
        return int(v)

    def apply_fonts(self, style=True):
        """照設定的「文字系統 → 字型」建字型表；你自己設但沒裝的字型、缺字各提示一次（lyrics-ui §5）。
        設定改了再呼叫一次，然後照目前的時刻重畫。`style=False`：只換字型表（字型管理庫變了；
        角色樣式、配色、位置都沒變，不重套——重套會把視窗樣式剛拖過、還沒存的位置放回記住的地方）。"""
        from karastella_qt.render.fonts import build_table
        from karastella_qt.texts import code_text

        self._apply_skin_fonts()
        skin = getattr(self, "skin", None)
        table = build_table(self.conf, lambda k: self.user_conf(k, default=False), skin.overlay if skin is not None else None,
                            self._font_library())
        for _code, name in table.missing_fonts:
            self.log("warning", "overlay.font_missing", f"font not installed: {name}", font=name)
        if table.missing_fonts:
            self.notify_once("overlay.font_missing", code_text("overlay.font_missing", {"font": table.missing_fonts[0][1]}))

        def glyph_missing(code, fams):
            self.log("warning", "overlay.glyph_missing", f"no font in the list has some {code} characters", script=code, font=", ".join(fams))
            self.notify_once(f"overlay.glyph_missing.{code}", code_text("overlay.glyph_missing", {"script": code}))
            # 設定的字型頁開著：標出這一種文字缺字（下一輪事件迴圈，這時正在排版）
            dlg = getattr(self, "settings_dialog", None)
            if dlg is not None:
                QTimer.singleShot(0, dlg, dlg.glyphs_changed)

        table.on_missing_glyph = glyph_missing
        self.fonts = table
        self.overlay.host.set_fonts(table)
        if style:
            self.apply_style()

    def _font_library(self):
        """第一次取到的那一個就一直用（之後不再拿自己的設定去換：已經關掉、還沒回收的舊物件收到「變了」時，
        不會把管理庫換回它的設定再掃一次）。"""
        from karastella_qt import fontlib

        lib = getattr(self, "_lib", None)
        if lib is None:
            lib = self._lib = fontlib.library(self.settings)
        return lib

    def _fonts_changed(self):
        self.apply_fonts(style=False)
        self.presenter.refresh()

    # ── 樣式包

    def _skin_log(self, code, args, severity="info"):
        self.log(severity, code, f"{code}: {args}", **args)

    def _load_skin(self):
        """照 `overlay.skin` 載入（核心驗證）。找不到用內建預設並提示（不改寫設定）；驗證不過時保留上一個可用的
        （熱重載、啟動掃描；lyrics-ui §3.6），沒有上一個就用內建預設。"""
        from karastella_qt import skinpack

        sid = self.user_conf("overlay.skin", default=False) or skinpack.DEFAULT_ID
        e = skinpack.load(sid, self.workdir_path(), self.skin_fonts.installed())
        if e.view is not None:
            for n in e.notes:
                self._skin_log(n.get("code", "skin.key_ignored"), {"skin": e.name, "key": n.get("what", "")})
            return e
        reason, detail = e.error
        if reason == "not_found":
            self._skin_notes.append(("skin.not_found", {"skin": sid}))
        else:
            self._skin_notes.append(("skin.rejected", {"skin": sid, "reason": reason}))
            self.log("warning", "skin.rejected", detail, skin=sid, reason=reason)
        prev = self.skin
        if prev is not None and prev.id == sid and prev.view is not None:
            return prev
        e = skinpack.load(skinpack.DEFAULT_ID, None, self.skin_fonts.installed())
        return e if e.view is not None else None

    def _apply_skin_fonts(self):
        from PySide6.QtGui import QFontDatabase

        ui = [QApplication.font().family(), QFontDatabase.systemFont(QFontDatabase.SystemFont.GeneralFont).family()]
        _fams, notes = self.skin_fonts.apply(self.skin, ui)
        self._skin_notes.extend(notes)
        self._flush_skin_notes()

    def _flush_skin_notes(self):
        """樣式包的提示（找不到、驗證不過、字型撞名…）：記錄檔＋提示一次。"""
        from karastella_qt.texts import code_text

        notes, self._skin_notes = self._skin_notes, []
        for code, args in notes:
            if code not in ("skin.not_found", "skin.rejected"):
                self._skin_log(code, args)
            if code in ("skin.not_found", "skin.rejected", "skin.asset_failed"):
                self.notify_once(f"{code}.{args.get('skin')}", code_text(code, args))

    def skin_list(self, fresh=False):
        """樣式包清單（內建＋工作目錄的 skins/；壞的也列）。右鍵選單用快取：打開選單時不掃磁碟（每個樣式包都要讀檔、
        驗證、列字型；磁碟忙時選單會卡住）。`skins/` 有變動、換工作目錄時重掃；設定畫面給 `fresh`。"""
        from karastella_qt import skinpack

        key = str(self.workdir_path())
        cache = getattr(self, "_skin_list_cache", None)
        if fresh or cache is None or cache[0] != key:
            cache = self._skin_list_cache = (key, skinpack.scan(self.workdir_path(), self.skin_fonts.installed()))
        return cache[1]

    def set_skin(self, sid):
        """換樣式包（系統匣、設定畫面）：存設定、重新套用，告訴 Studio 重讀（它的預覽也套用同一個）。"""
        self.save("overlay.skin", sid)
        self.apply_settings(["overlay.skin"])
        self._tell_studio_skin()

    def reload_skin(self):
        """熱重載（樣式包的檔改了）：重讀、重新套用；驗證不過時保留上一個可用的並提示。"""
        self.skin = self._load_skin()
        self.apply_settings(["overlay.fonts", "overlay.opacity", "overlay.layout", "overlay.window_background", "overlay.singer_chorus_color"])
        self._flush_skin_notes()
        self._watch_skin()
        self._tell_studio_skin()

    def _tell_studio_skin(self):
        from karastella_qt import instance

        instance.deliver("studio", "settings_changed", None, what="skin")

    def _watch_skin(self):
        """監看 `skins/` 與目前套用的那一個的每一層子資料夾（QFileSystemWatcher 不會遞迴）。"""
        from karastella_qt import skinpack
        from PySide6.QtCore import QFileSystemWatcher

        if self._skin_watch is not None:
            self._skin_watch.deleteLater()
            self._skin_watch = None
        paths = []
        d = skinpack.skins_dir(self.workdir_path())
        if d is not None and d.is_dir():
            paths.append(str(d))
        if self.skin is not None and not self.skin.builtin and self.skin.folder.is_dir():
            paths.append(str(self.skin.folder))
            try:
                paths.extend(str(p) for p in self.skin.folder.rglob("*") if p.is_dir() and not p.is_symlink())
            except OSError:
                pass
        if not paths:
            return
        w = self._skin_watch = QFileSystemWatcher(paths, self)
        w.directoryChanged.connect(self._skin_changed)
        w.fileChanged.connect(self._skin_changed)

    def _skin_changed(self, _path=""):
        self._skin_list_cache = None
        if getattr(self, "importing_skin", False):
            return
        self._skin_reload.start()

    def unwatch_skin(self):
        """刪除或取代樣式包之前：拿掉監看（Windows 上被監看的資料夾可能刪不掉）。"""
        if self._skin_watch is not None:
            self._skin_watch.deleteLater()
            self._skin_watch = None

    def high_contrast(self):
        """高對比開著嗎：`overlay.high_contrast`＝`system`（預設，跟著系統的高對比主題）／`on`／`off`。"""
        v = self.conf("overlay.high_contrast")
        if v == "on":
            return True
        if v == "off":
            return False
        from PySide6.QtCore import Qt
        from PySide6.QtGui import QGuiApplication

        hints = QGuiApplication.styleHints()
        acc = hints.accessibility() if hasattr(hints, "accessibility") else None
        return acc is not None and acc.contrastPreference() == Qt.ContrastPreference.HighContrast

    def apply_style(self):
        """角色樣式與掃光配色（`[overlay.fonts]`、`[overlay] sweep_colors`；style.py）。改了照目前的時刻重畫由呼叫端做。
        高對比時蓋過設定：未唱＝系統的文字色、已唱＝系統的醒目提示色、外框＝系統的視窗色，
        視窗樣式的背景＝系統的視窗色（不透明）；字的大小、字型照舊。"""
        from karastella_qt.render import credits
        from karastella_qt.render.style import ROLES, sweep_colors, unit_styles
        from PySide6.QtGui import QColor, QGuiApplication, QPalette

        fonts = self.conf("overlay.fonts")
        if self.high_contrast():
            pal = QGuiApplication.palette()
            unsung = pal.color(QPalette.ColorRole.WindowText).name()
            sung = pal.color(QPalette.ColorRole.Highlight).name()
            outline = pal.color(QPalette.ColorRole.Window).name()
            mine = fonts if isinstance(fonts, dict) else {}
            fonts = {r: {**{k: v for k, v in (mine.get(r) or {}).items() if k != "color"}, "outline": outline} for r in ROLES}
            self.overlay.set_window_style(opacity=100, background=None)
            # 名牌也照系統色（PV-358）
            self.overlay.host.set_plate_colors(
                pal.color(QPalette.ColorRole.Highlight), pal.color(QPalette.ColorRole.HighlightedText), pal.color(QPalette.ColorRole.WindowText)
            )
        else:
            unsung, sung = sweep_colors(self.conf("overlay.sweep_colors"))
            bg = self.conf("overlay.window_background")
            bg = QColor(bg) if isinstance(bg, str) and QColor(bg).isValid() else None
            self.overlay.set_window_style(opacity=self._opacity(), background=bg)
            self.overlay.host.set_plate_colors()
        self.overlay.host.set_style(QColor(0, 0, 0, 0), QColor(unsung), QColor(sung))
        self.overlay.host.set_credit_style(credits.style(self.conf) == "caption")
        # set_style 把底色設成透明（透明 KTV 的）：視窗樣式時換回視窗的背景
        self.overlay.refresh_background()
        self.overlay.host.set_role_styles(fonts)
        self.overlay.host.set_layout_style(self.conf("overlay.align"), self.conf("overlay.sweep_easing"))
        self.overlay.host.set_unit_styles(**unit_styles(self.conf, self.high_contrast()))
        self.overlay.place()

    def total_offset(self):
        """歌詞實際出現的時間要加的（正值＝延後）：全域＋播放器預設＋本首微調。"""
        player = PLAYER_OFFSETS.get(self.player, 0)
        mine = self.conf(f"overlay.player_offsets.{self.player}") if self.player else None
        if mine is not None:
            try:
                player = int(mine)
            except (TypeError, ValueError):
                pass
        try:
            glob = int(self.conf("overlay.offset_ms"))
        except (TypeError, ValueError):
            glob = 0
        return glob + player + self.adjust_ms

    # ── 指令（L1、L2 共用同一組 QAction）

    def _build_actions(self):
        reg = self.reg = Registry(texts(menus.l2(translate)), self)
        self.submenus = {}

        def act(id, slot, checkable=False):
            a = reg.register(Command(id, checkable=checkable))
            a.triggered.connect(slot)
            return a

        act("lyrics.visible", self.set_visible, True).setChecked(bool(self.conf("overlay.visible")))
        act("lyrics.interactive", lambda on: self.overlay.set_interactive(on, self._interactive_hint()), True)
        act("lyrics.interactive.end", lambda: self.overlay.set_interactive(False))
        modes = QActionGroup(self)
        for mode in ("ktv", "window"):
            a = act(f"lyrics.mode.{mode}", lambda _c=False, m=mode: self.set_mode(m), True)
            modes.addAction(a)
            a.setChecked(self._mode() == mode)
        act("lyrics.mode.topmost", self.set_topmost, True).setChecked(bool(self.conf("overlay.topmost")))
        self._sync_mode_actions()
        act("lyrics.translation", self.set_translation, True).setChecked(bool(self.conf("overlay.translation_visible")))
        group = QActionGroup(self)
        for mode in ("none", "ruby", "dual"):
            a = act(f"lyrics.reading.{mode}", lambda _c=False, m=mode: self.set_reading(m), True)
            group.addAction(a)
            a.setChecked(self.conf("overlay.reading_display") == mode)
        act("lyrics.fontSize.in", lambda: self.set_scale(self._scale() + SCALE_STEP))
        act("lyrics.fontSize.out", lambda: self.set_scale(self._scale() - SCALE_STEP))
        act("lyrics.fontSize.reset", lambda: self.set_scale(100))
        for id, ms in (("plus100", 100), ("minus100", -100), ("plus10", 10), ("minus10", -10)):
            act(f"lyrics.adjust.{id}", lambda _c=False, ms=ms: self.adjust(ms))
        act("lyrics.adjust.reset", lambda: self.adjust(None))
        # 時間微調：點一下對齊、記住這首、加到全域、說明（nudge.py；物件在後面才建，這裡用 lambda 找）
        act("lyrics.adjust.align", lambda: self.nudge.align_button())
        act("lyrics.adjust.remember", lambda on: self.nudge.set_remember(on), True)
        act("lyrics.adjust.toGlobal", lambda: self.nudge.to_global())
        act("lyrics.adjust.help", lambda: self.nudge.help())
        cjk = QActionGroup(self)
        for id, value in (("auto", "auto"), ("ja", "ja"), ("zhHant", "zh-Hant"), ("zhHans", "zh-Hans")):
            a = act(f"lyrics.cjk.{id}", lambda _c=False, v=value: self.set_song_cjk(v), True)
            cjk.addAction(a)
        reg.action("lyrics.cjk.auto").setChecked(True)
        gaps = QActionGroup(self)
        for id, ms in self.SONG_GAPS:
            a = act(f"lyrics.gap.{id}", lambda _c=False, v=ms: self.set_song_gap(v), True)
            gaps.addAction(a)
        reg.action("lyrics.gap.default").setChecked(True)
        act("lyrics.resetWidth", lambda: self.overlay.reset_width())
        act("lyrics.choose", self.choose_lyrics).setEnabled(False)
        act("lyrics.research", self.research)
        act("lyrics.settings", lambda: self.open_settings())
        act("lyrics.about", lambda: self.open_about())
        act("lyrics.openInEditor", self.open_in_editor)
        act("lyrics.panel", lambda: self.show_panel())
        act("lyrics.quit", QApplication.quit)

    def _build_tray(self):
        from karastella_qt import icons

        self.tray = QSystemTrayIcon(icons.tray_icon(), self)
        self.l1 = QMenu()
        fill_menu(self.l1, menus.l1(translate), self.reg, dynamic=DYNAMIC_MENUS, menus=self.submenus)
        self.tray.setContextMenu(self.l1)
        self.l1.aboutToShow.connect(self._fill_dynamic)
        # 左鍵按一下與連按兩下照設定；按一下在連按兩下有設動作時等連按間隔過了才做
        self.tray.activated.connect(self._tray_activated)
        self._tray_single = QTimer(self)
        self._tray_single.setSingleShot(True)
        self._tray_single.timeout.connect(lambda: self._tray_do(self._tray_click("left")))
        self._tray_double_at = 0.0
        # 工作列換淺色／深色時換剪影：程式的色彩配置一變、或叫出系統匣選單時重看一次（PV-119）
        QApplication.styleHints().colorSchemeChanged.connect(lambda *_: self._refresh_tray_icon())
        self.l1.aboutToShow.connect(self._refresh_tray_icon)

    def _tray_click(self, which):
        """系統匣圖示按一下（`left`）或連按兩下（`double`）要做什麼（`[overlay] tray_left_click`／`tray_double_click`）。"""
        if which == "left":
            v, default = self.conf("overlay.tray_left_click"), "toggle_visible"
        else:
            v, default = self.conf("overlay.tray_double_click"), "panel"
        return v if v in {a for a, _t in menus.tray_clicks(translate)} else default

    def _tray_activated(self, reason):
        import time

        R = QSystemTrayIcon.ActivationReason
        gap = QApplication.styleHints().mouseDoubleClickInterval()
        if reason == R.DoubleClick:
            self._tray_single.stop()
            self._tray_do(self._tray_click("double"))
            # 做完才記（第一次建控制面板可能比連按間隔還久，緊接著的「按一下」在那之後才處理）
            self._tray_double_at = time.monotonic()
        elif reason == R.Trigger:
            # 連按兩下的第二下放開時有的平台會再送一次「按一下」：不算
            if time.monotonic() - self._tray_double_at < gap / 1000:
                return
            if self._tray_click("double") == "none":
                self._tray_do(self._tray_click("left"))
            else:
                self._tray_single.start(gap)

    def _tray_do(self, what):
        """系統匣圖示被點了：做設定的那一件事（和選單項目同一組動作）。"""
        if what == "menu" and self.tray is not None:
            self.l1.popup(QCursor.pos())
        elif what == "panel":
            self.show_panel()
        elif what == "settings":
            self.open_settings()
        elif what in ("toggle_visible", "interactive"):
            a = self.reg.action("lyrics.visible" if what == "toggle_visible" else "lyrics.interactive")
            if a is not None and a.isEnabled():
                a.trigger()

    def _refresh_tray_icon(self):
        from karastella_qt import icons

        if self.tray is not None:
            self.tray.setIcon(icons.tray_icon())

    def _fill_dynamic(self, subs=None):
        """來源播放器、顯示在螢幕：每次打開選單時照目前的狀態填（動態清單不設助記符）。`subs`：哪一份選單的子選單
        （系統匣的，或控制面板「更多」彈出的那一份）。花了超過 200 ms 記一筆。"""
        import time

        from karastella_lyrics.writer import SLOW_MS

        t0 = time.perf_counter()
        try:
            self._fill_dynamic_now(subs)
        finally:
            ms = (time.perf_counter() - t0) * 1000.0
            if ms > SLOW_MS:
                self._slow_ui("menu", ms)

    def _fill_dynamic_now(self, subs=None):
        subs = self.submenus if subs is None else subs
        src = subs.get("menu.lyrics.source")
        if src is not None:
            src.clear()
            pinned = self.conf("overlay.source")
            auto = src.addAction(menus.source_auto(translate))
            auto.setCheckable(True)
            auto.setChecked(pinned in (None, "auto"))
            auto.triggered.connect(lambda: self.pin_source("auto"))
            seen = set()
            for s in self.source.list:
                name = player_name(s["player"])
                label = name if s.get("number", 1) <= 1 else f"{name} ({s['number']})"
                if s.get("conn") == self.source.active_conn:
                    label += translate("Lyrics", "（目前）")
                a = src.addAction(menu_text(isolate(label)))
                a.setCheckable(True)
                a.setChecked(pinned == s["player"])
                if s["player"] not in seen:
                    a.triggered.connect(lambda _c=False, p=s["player"]: self.pin_source(p))
                    seen.add(s["player"])
            # 協定版本不符、連不上的：寫哪一邊要更新（不能選）
            for p, older in self.source.outdated().items():
                why = translate("Lyrics", "（請更新外掛）") if older else translate("Lyrics", "（請更新桌面歌詞）")
                src.addAction(menu_text(isolate(player_name(p) + why))).setEnabled(False)
        sk = subs.get("menu.lyrics.skin")
        if sk is not None:
            sk.clear()
            group = QActionGroup(sk)
            group.setExclusive(True)
            current = self.skin.id if self.skin is not None else None
            for e in self.skin_list():
                label = isolate(e.name) if not e.builtin else e.name
                if e.view is None:
                    label += translate("Lyrics", "（無法使用）")
                a = sk.addAction(menu_text(label))
                a.setCheckable(True)
                group.addAction(a)
                a.setChecked(e.id == current)
                a.setEnabled(e.view is not None)
                a.triggered.connect(lambda _c=False, i=e.id: self.set_skin(i))
            # 清單最後：管理…（開設定的樣式包頁）
            sk.addSeparator()
            a = sk.addAction(menus.skin_manage(translate))
            a.setObjectName("lyrics.skin.manage")
            a.triggered.connect(lambda _c=False: self.open_settings("skins"))
        scr = subs.get("menu.lyrics.screen")
        if scr is not None:
            scr.clear()
            group = QActionGroup(scr)
            group.setExclusive(True)
            current = self.overlay.target_screen()
            for s in QApplication.screens():
                a = scr.addAction(menu_text(one_line(s.name())))
                a.setCheckable(True)
                group.addAction(a)
                a.setChecked(s is current)
                a.triggered.connect(lambda _c=False, s=s: self.set_screen(s))

    # ── 開始與結束

    def show_welcome(self):
        """第一次啟動的說明（lyrics-ui §7；之後從「設定 ▸ 播放器」再看）。"""
        from karastella_lyrics.welcome import Welcome

        w = getattr(self, "welcome", None)
        if w is None or not w.isVisible():
            w = self.welcome = Welcome(self)
            w.show()
        w.raise_()
        w.activateWindow()
        return w

    def show_panel(self, auto=False):
        """打開控制面板（lyrics-ui §4）。`auto`＝因為沒有系統匣自動打開的（系統匣出現時只收起這種）。"""
        from karastella_lyrics.panel import Panel

        if self.panel is None:
            self.panel = Panel(self)
        if not self.panel.isVisible():
            self.panel.auto_opened = bool(auto)
            self.panel.show()
        elif not auto:
            self.panel.auto_opened = False
        self.panel.raise_()
        self.panel.activateWindow()
        return self.panel

    def check_tray(self):
        """系統匣出現或消失：消失就開控制面板；出現時建好系統匣，只收起自動打開的控制面板。"""
        avail = QSystemTrayIcon.isSystemTrayAvailable()
        if avail and self.tray is None and self._want_tray:
            self._build_tray()
            self.tray.show()
            self.update_status()
            if self.panel is not None and self.panel.isVisible() and self.panel.auto_opened:
                self.panel.hide()
        elif not avail and self.tray is not None:
            self.tray.hide()
            self.tray = None
            self.show_panel(auto=True)
        elif not avail and self._want_tray and (self.panel is None or not self.panel.isVisible()) and not getattr(self, "_panel_dismissed", False):
            self.show_panel(auto=True)

    def start(self):
        if self._want_tray and self.tray is None:
            # 啟動時就沒有系統匣：開控制面板
            self.show_panel(auto=True)
        if not self.source.start():
            self.channel_busy = True
            self.log("error", "ipc.pipe_busy", "the player channel is taken by another program")
            self.notify_once("ipc.pipe_busy", translate("Lyrics", "無法接收播放器資訊：通道被其他程式佔用。"))
        pinned = self.conf("overlay.source")
        if pinned not in (None, "auto"):
            self.source.pin(str(pinned))
        self.source.follow_desktop(self.conf("overlay.mpris"), self.conf("overlay.mpris_browsers"))
        self.finder.rebuild_index()
        if self.tray is not None:
            self.tray.show()
        self._tick.start()
        self.idle_view()
        if self.conf("overlay.visible"):
            self.overlay.show()
        app = QGuiApplication.instance()
        app.screenAdded.connect(self._screens_changed)
        app.screenRemoved.connect(self._screens_changed)
        app.primaryScreenChanged.connect(self._screens_changed)
        self._watch_screens()
        self.update_status()

    def close(self):
        self._tick.stop()
        self._tray_check.stop()
        lib = getattr(self, "_lib", None)
        if lib is not None and getattr(self, "_lib_hooked", False):
            self._lib_hooked = False
            try:
                lib.changed.disconnect(self._fonts_changed)
            except (RuntimeError, TypeError):
                pass
        if self.panel is not None:
            self.panel.hide()
            self.panel.deleteLater()
            self.panel = None
        self.hotkeys.close()
        self.source.close()
        self.overlay.close()
        if self.tray is not None:
            self.tray.hide()
        # 最後的改動寫完才結束
        self._screens_settle.stop()
        self._save_screen()
        self._save_window()
        self._save_position()
        if self.writer is not None:
            self.writer.close()

    # ── 來源的事件

    def _active(self):
        return next((s for s in self.source.list if s.get("conn") == self.source.active_conn), None)

    def _sources_changed(self):
        a = self._active()
        self.player = a["player"] if a else None
        if a is None and not self.source.list:
            self._no_player()
        self.presenter.set_offset(self.total_offset())
        self.update_status()

    def _no_player(self):
        """沒有播放中的播放器（播放器關閉、斷線）：清掉目前的歌；記住是哪一首——重連後還是同一首時保留微調（offset-nudge §4.3）。"""
        self._gone_song = self.song or getattr(self, "_gone_song", None)
        self.song = None
        self.result = None
        self.display = None
        self.play_state = "stop"
        self.follower.reset()
        self.closed_view()

    def on_no_track(self):
        """換到的來源沒有曲目：正在播的播放器關掉了，別的播放器還連著、但沒在放歌。"""
        if self.song is None:
            return
        self._no_player()
        self.update_status()

    def on_track(self, np):
        same = bool(np.get("same_track")) and self.song is not None and self.song.get("path") == np.get("path")
        if same:
            return
        prev = self.song or getattr(self, "_gone_song", None)
        self._gone_song = None
        self.song = np
        self.slow_tries = 0
        # 換曲：微調歸零；這首記過微調時用記住的。還是同一首（單曲重複、重播）時保留（PV-480）
        rec = self.song_record() or {}
        same_song = prev is not None and prev.get("path") and prev.get("path") == np.get("path") and prev.get("subsong") == np.get("subsong")
        if not same_song:
            try:
                self.adjust_ms = int(rec.get("nudge_ms", 0))
            except (TypeError, ValueError):
                self.adjust_ms = 0
        self.reg.action("lyrics.adjust.remember").setChecked("nudge_ms" in rec)
        if getattr(self, "nudge", None) is not None:
            self.nudge.aligning = False
            self.nudge.refresh()
        self.result = None
        self.display = None
        self.reg.action("lyrics.choose").setEnabled(False)
        self._sync_cjk_checks()
        self._sync_gap_checks()
        now = karastella.mono_ms()
        self.follower.track(now)
        self.presenter.offset = self.total_offset()
        self.idle_view()
        self.finder.find(np)
        self.update_status()

    def on_state(self, state, mono):
        was = self.play_state
        self.play_state = state
        now = karastella.mono_ms()
        if state != "stop" and was == "stop" and self.display is not None and self.presenter.display is None:
            # 停止後再播放、播放器沒有再送曲目：把這首的歌詞放回來（停止時換成了曲名）
            self.presenter.set_display(self.display)
            self.presenter.offset = self.total_offset()
        self.presenter.apply(self.follower.set_state(state, now))
        if state == "stop":
            self.stopped_view()
        elif self.display is None:
            self.idle_view()
        self.update_status()

    def on_position(self, pos, mono, rate=None):
        """播放器的一則位置；`rate`：播放器的速率（VLC 調速、AIMP 的速度效果；沒帶＝None，照上一次的，follow.py）。"""
        self.presenter.apply(self.follower.position(pos, mono, karastella.mono_ms(), rate=rate))

    def on_seek(self, pos, mono):
        self.presenter.apply(self.follower.seek(pos, karastella.mono_ms()))

    def tick(self):
        self.presenter.apply(self.follower.tick(karastella.mono_ms()))

    def on_adapter_log(self, player, level, code, message):
        sev = level if level in ("error", "warning") else ("warning" if level == "warn" else "info")
        self.log(sev, "ipc.adapter_log", f"{code}: {message}", player=player)
        if sev in ("error", "warning"):
            import time
            from collections import deque

            q = self.adapter_errors.setdefault(player, deque(maxlen=100))
            q.append((time.strftime("%H:%M:%S"), sev, code, message))

    def on_rejected(self, reason, plugin_older):
        if reason == "version":
            side = "plugin_older" if plugin_older else "lyrics_older"
            self.log("warning", "ipc.version_mismatch", "protocol version mismatch", player="", side=side)
            text = (
                translate("Lyrics", "播放器外掛的版本過舊：請更新外掛。")
                if plugin_older
                else translate("Lyrics", "桌面歌詞的版本過舊：請更新桌面歌詞。")
            )
            self.notify_once(f"ipc.version_mismatch.{side}", text)
        self.update_status()

    def on_disconnected(self, conn, reason):
        if reason == "timeout":
            self.log("warning", "ipc.timeout", "a player plugin stopped responding", player="")
        self.update_status()

    def on_desktop(self, ok):
        """Linux：桌面環境的播放器資訊讀不到了——記錄、通知一次；連上之後不必說。"""
        if not ok:
            from karastella_qt.texts import code_text

            self.log("warning", "ipc.desktop_unavailable", "the session bus is not available")
            self.notify_once("ipc.desktop_unavailable", code_text("ipc.desktop_unavailable", {}))

    # ── 歌詞

    def on_loaded(self, r):
        self.result = r
        self._plugin_events()
        if r.session is not None:
            report = r.session.record_report()
            if report is not None and report[2]:
                # 這首記住的設定有對不回來的（程式更新、辨識設定改過之後；lyrics-ui §3.7、§5）：提示一次
                key = ("record_unmatched", (r.candidate or {}).get("path"))
                if key not in self.notified:
                    self.notified.add(key)
                    self.log("info", "overlay.record_unmatched", f"{report[2]} remembered items could not be restored", count=report[2])
                    self.notify_tip(translate("Lyrics", "此歌曲記住的還原項目中有 {0} 項無法對應，已略過。").format(report[2]))
        self.reg.action("lyrics.choose").setEnabled(len(r.candidates) > 1)
        if r.remembered_missing:
            self.notify_tip(translate("Lyrics", "找不到先前指定的歌詞檔，改依預設的搜尋順序尋找。"))
        if r.status == "not_found":
            self.display = None
            self.log("info", "overlay.lyrics_not_found", f"no lyrics found (searched: {[c['layer'] for c in r.candidates] or self.finder.order()})")
            self.no_lyrics_view(flash=True)
        elif r.status == "failed":
            self.display = None
            kind, code, _args = r.failure
            self.log("warning", code or "format.unknown", f"cannot read the lyrics ({kind})", path=(r.candidate or {}).get("path") or "")
            self.no_lyrics_view(flash=False)
            if code == "limit.timeout" and self.slow_tries < SLOW_RETRIES:
                self.slow_tries += 1
                song = self.song
                QTimer.singleShot(SLOW_RETRY_MS, self, lambda: self.finder.find(song) if self.song is song else None)
        else:
            if r.problems:
                self.log("info", "overlay.lyrics_problems", f"{r.problems} problems in the lyrics", count=r.problems)
            duration = (self.song or {}).get("duration_ms")
            beyond = r.session.beyond_audio(int(duration)) if isinstance(duration, (int, float)) and duration > 0 else None
            if beyond is not None:
                # 夾在音檔範圍內顯示，只記錄（lyrics-ui §5）
                self.log("info", "time.beyond_duration", "some times are beyond the audio length", time=beyond[0], count=beyond[1])
            if r.reload:
                self.reloaded_at = karastella.mono_ms()
            self.build_display()
        self.update_status()

    def on_index(self, idx):
        # 歌詞資料夾沒有數量上限：索引建好了就好，不另外提示
        del idx

    def _plugin_events(self):
        """擴充外掛的事件（載入失敗、暫停…）寫進記錄；連續出錯被暫停的通知一次（lyrics-ui §5）。"""
        plugins = self.finder.plugins
        if plugins is None:
            return
        import json

        for d in json.loads(plugins.take_diagnostics_json()):
            if self.logger is not None:
                self.logger.write(d)
            if d.get("code") == "plugin.suspended":
                name = str((d.get("args") or {}).get("plugin", ""))
                self.notify_once(
                    f"plugin.suspended.{name}",
                    translate("Lyrics", "擴充外掛〈{0}〉連續發生錯誤，本次執行期間暫停使用。您可以到 Studio 的「工具 ▸ 擴充外掛…」停用或重試。").format(isolate(plugin_name(name))),
                )

    def startup_notices(self, wd, run, settings_state):
        """啟動時要你處理的（lyrics-ui §5）：工作目錄不能用或唯讀、設定檔不能寫或損壞。每種通知一次。"""
        status = getattr(wd, "status", "unset") if wd is not None else "unset"
        if status.startswith("read_only"):
            self.notify_once("settings.workdir_unavailable", translate("Lyrics", "工作目錄為唯讀。歌詞搜尋不受影響，記錄檔暫停寫入。"))
        elif status not in ("ok", "unset"):
            self.notify_once("settings.workdir_unavailable", translate("Lyrics", "工作目錄無法使用：歌詞探索跳過工作目錄，記錄檔暫停。"))
        # 改名後的設定搬移（docs/design/branding.md §4）：複製成功是告知、失敗是警告；各一次
        notice = self.settings.migration_notice() if self.settings is not None else None
        if notice and self.settings.migration[0] == "copied":
            self.notified.add("settings.migrated")
            if self.tray is not None:
                self.tray.showMessage(brand.title("lyrics"), notice, QSystemTrayIcon.MessageIcon.Information)
        elif notice:
            self.notify_once("settings.migrated", notice)
        if settings_state == "corrupt":
            self.log("error", "settings.corrupt", "the settings file is corrupt; running with defaults")
            self.notify_once("settings.corrupt", translate("Lyrics", "設定檔已毀損。將以預設值執行，本次的變更不會儲存（毀損的檔案保持原狀）。"))
        elif run is None or not getattr(run, "detectable", False):
            self.notify_once("settings.not_writable", translate("Lyrics", "無法寫入設定檔：設定僅在本次執行期間有效。"))

    def on_reload_failed(self, r):
        _kind, code, _args = r.failure or ("", "", "")
        self.log("warning", "overlay.reload_failed", "reload failed; keeping the old lyrics", path=(r.candidate or {}).get("path") or "", cause=code or "")
        self.notify_tip(translate("Lyrics", "重新載入失敗，保留原本的歌詞：{0}").format(self._failure_text(r)))

    def build_display(self):
        """照目前的設定建顯示時間軸（背景），建好才換上、照目前的位置對時。"""
        r = self.result
        if r is None or r.session is None:
            return
        song = self.song or {}
        rec = self.settings.record("audio", audio_key(song)) if self.settings is not None and self.song else None
        song_cjk = rec.get("cjk") if isinstance(rec, dict) and rec.get("cjk") not in (None, "auto") else None
        from karastella_qt.render import credits, hints, singers
        from karastella_qt.render.style import line_flow

        kw = {
            "duration_ms": song.get("duration_ms"),
            "cap_ms": int(self.conf("timing.last_word_cap_ms") or 5000),
            "reading": self.conf("overlay.reading_display") if self.conf("overlay.reading_display") in ("none", "ruby", "dual") else "ruby",
            "simultaneous": bool(self.conf("overlay.simultaneous")),
            "romanization": bool(self.conf("overlay.romaji")),
            "translation_visible": bool(self.conf("overlay.translation_visible")),
            "translation_track": str(self.conf("overlay.translation_track")),
            "translation_fallback": str(self.conf("overlay.translation_fallback")),
            "song_cjk": song_cjk,
            "cjk_default": str(self.conf("overlay.cjk_default")),
            "safe_render": bool(self.conf("timing.stall_untagged_safe_render") if self.conf("timing.stall_untagged_safe_render") is not None else True),
            "stall_offset_ms": int(self.conf("timing.stall_autofill_offset_ms") or 75),
            "stall_sokuon": bool(self.conf("timing.stall_include_sokuon") or False),
            "countdown_ms": self._countdown_ms(),
            **line_flow(self.conf),
            **singers.options(self.conf, high_contrast=self.high_contrast()),
            **credits.options(self.conf),
            **hints.options(self.conf, one_line(song.get("title") or ""), one_line(song.get("artist") or ""),
                            rec.get("interlude_gap_ms") if isinstance(rec, dict) else None),
        }
        session = r.session
        if not (isinstance(rec, dict) and isinstance(rec.get("interlude_gap_ms"), int)):
            # 這一首的間奏門檻：右鍵選單依音檔記的優先；沒有時照 Studio 依歌詞檔記的
            song_gap = session.interlude_gap()
            if song_gap is not None:
                kw["interlude_gap_ms"] = int(song_gap)
        from karastella_qt import jobs

        token = object()
        self._build_token = token

        def done(d):
            if getattr(self, "_build_token", None) is not token or self.result is not r:
                return
            self.display = d
            if d.overflow:
                self.log("info", "overlay.simultaneous_overflow", "more simultaneous lines than reserved rows")
            if d.too_large:
                self.presenter.show_message(translate("Lyrics", "歌詞檔超過上限"))
                self.log("warning", "overlay.display_limit", "the lyrics exceed the display limits")
                self.update_status()
                return
            self.presenter.set_display(d)
            self.presenter.offset = self.total_offset()
            self._resync()
            if self.conf("overlay.visible") and self.play_state != "stop":
                self.overlay.show()
            self.update_status()

        jobs.run(lambda: session.display(**kw), done, lambda e: self.log("error", "overlay.display_failed", str(e)))

    def _resync(self):
        f = self.follower
        now = karastella.mono_ms()
        if f.shown is None:
            self.presenter.apply(Sync(f.hold, False, why="hold"))
        else:
            self.presenter.apply(Sync(f.displayed(now), bool(f.shown[3]), f.shown[2], why="reload", at=now))

    # ── 沒有歌詞時的樣子（lyrics-ui §5）

    def _title(self):
        """曲名（外部字串：收成一行；桌面上的字一律純文字）。"""
        s = self.song or {}
        return one_line(s.get("title") or "")

    def idle_view(self):
        """還沒有歌詞（找的途中、剛開始）：淡色顯示曲名一行，或空白。"""
        if self.display is None:
            self.presenter.show_message(self._title(), idle=True)

    def no_lyrics_view(self, flash):
        if self.conf("overlay.when_no_lyrics") == "blank":
            if flash:
                self.presenter.show_message(translate("Lyrics", "找不到歌詞"))
                self._flash.start(NOT_FOUND_FLASH_MS)
            else:
                self.presenter.show_message("")
        else:
            self.presenter.show_message(self._title(), idle=True)

    def _end_flash(self):
        if self.display is None:
            self.presenter.show_message("")

    def stopped_view(self):
        if self.conf("overlay.when_player_stopped") == "hide":
            self.presenter.show_message("")
        else:
            self.presenter.show_message(self._title(), idle=True)

    def closed_view(self):
        if self.conf("overlay.when_player_closed") == "idle":
            self.presenter.show_message("", idle=True)
        else:
            self.presenter.show_message("")

    # ── 指令

    def set_visible(self, on):
        self.save("overlay.visible", bool(on))
        if on:
            self.overlay.show()
        else:
            self.overlay.set_interactive(False)
            self.overlay.hide()
        self.reg.action("lyrics.visible").setChecked(bool(on))

    def set_translation(self, on):
        self.save("overlay.translation_visible", bool(on))
        self.build_display()

    def set_reading(self, mode):
        self.save("overlay.reading_display", mode)
        self.build_display()

    def set_scale(self, percent):
        percent = max(SCALE_MIN, min(SCALE_MAX, int(percent)))
        self.save("overlay.font_scale", percent)
        self.overlay.set_scale(percent)
        self.reg.action("lyrics.fontSize.in").setEnabled(percent < SCALE_MAX)
        self.reg.action("lyrics.fontSize.out").setEnabled(percent > SCALE_MIN)

    def adjust(self, ms, quiet=False):
        """本首微調（換曲歸零，lyrics-ui §3.4；可以記住這首）。quiet＝呼叫端自己寫提示。"""
        self.adjust_ms = 0 if ms is None else self.adjust_ms + ms
        self.presenter.set_offset(self.total_offset())
        self.update_status()
        nudge = getattr(self, "nudge", None)
        if nudge is not None:
            nudge.follow_remembered()
            if quiet:
                nudge.refresh()
            else:
                nudge.changed()

    def set_global_offset(self, ms):
        """全域時間偏移（`[overlay] offset_ms`；設定頁「時間」那一格同一個值）：時間微調「加到全域」用。"""
        self.save("overlay.offset_ms", int(ms))

    def song_record(self):
        """這首記住的設定（依音檔，§5.6；沒有歌或沒有設定資料夾時 None）。"""
        if self.settings is None or self.song is None:
            return None
        return self.settings.record("audio", audio_key(self.song)) or {}

    def save_song_record(self, rec):
        if self.settings is not None and self.song is not None:
            self.settings.remember("audio", audio_key(self.song), rec)

    def set_song_cjk(self, value):
        """這首的漢字當作（依音檔記住，§5.6）。"""
        if self.settings is not None and self.song is not None:
            key = audio_key(self.song)
            rec = self.settings.record("audio", key) or {}
            rec["cjk"] = value
            self.settings.remember("audio", key, rec)
        self.build_display()

    # 這首的間奏門檻（依音檔記住，和「這首的漢字當作」一樣）：(指令 ID 的尾巴, 毫秒；None＝照設定)
    SONG_GAPS = (("default", None), ("3", 3000), ("5", 5000), ("8", 8000), ("10", 10000), ("15", 15000), ("20", 20000))

    def set_song_gap(self, ms):
        if self.settings is not None and self.song is not None:
            key = audio_key(self.song)
            rec = self.settings.record("audio", key) or {}
            if ms is None:
                rec.pop("interlude_gap_ms", None)
            else:
                rec["interlude_gap_ms"] = int(ms)
            self.settings.remember("audio", key, rec)
        self.build_display()

    def _sync_gap_checks(self):
        value = None
        if self.settings is not None and self.song is not None:
            rec = self.settings.record("audio", audio_key(self.song))
            if isinstance(rec, dict) and isinstance(rec.get("interlude_gap_ms"), int):
                value = rec["interlude_gap_ms"]
        ids = {ms: id for id, ms in self.SONG_GAPS}
        self.reg.action(f"lyrics.gap.{ids.get(value, 'default')}").setChecked(True)

    def _sync_cjk_checks(self):
        value = "auto"
        if self.settings is not None and self.song is not None:
            rec = self.settings.record("audio", audio_key(self.song))
            if isinstance(rec, dict) and rec.get("cjk") in ("ja", "zh-Hant", "zh-Hans"):
                value = rec["cjk"]
        ids = {"auto": "auto", "ja": "ja", "zh-Hant": "zhHant", "zh-Hans": "zhHans"}
        self.reg.action(f"lyrics.cjk.{ids[value]}").setChecked(True)

    def pin_source(self, player):
        self.save("overlay.source", player)
        self.source.pin(None if player == "auto" else player)

    def research(self):
        self.finder.research()

    def choose_lyrics(self):
        """改選歌詞…：列出全部候選讓你選；記住這首用哪一份（§5.6）。"""
        r = self.result
        if r is None or len(r.candidates) < 2:
            return
        from PySide6.QtWidgets import QInputDialog

        labels = [self._candidate_label(c) for c in r.candidates]
        current = labels.index(self._candidate_label(r.candidate)) if r.candidate in r.candidates else 0
        text, ok = QInputDialog.getItem(None, translate("Lyrics", "改選歌詞"), translate("Lyrics", "此歌曲使用的歌詞："), labels, current, False)
        if ok and text in labels:
            chosen = r.candidates[labels.index(text)]
            self.finder.remember_choice(chosen)
            self.finder.find(self.song)

    @staticmethod
    def _candidate_label(c):
        layers = {
            "workdir": translate("Lyrics", "工作目錄"),
            "sidecar": translate("Lyrics", "音檔旁"),
            "folder": translate("Lyrics", "歌詞資料夾"),
            "embedded": translate("Lyrics", "內嵌歌詞"),
        }
        name = layers.get(c["layer"], c["layer"])
        if c.get("path"):
            name += "：" + visible_bidi(str(c["path"]))
        if c.get("fuzzy"):
            name += translate("Lyrics", "（模糊比對）")
        return name

    def _interactive_hint(self):
        """互動模式的說明：（有焦點時, 拿不到焦點時）；拿不到焦點就收不到 Esc（lyrics-ui §5）。"""
        return (
            translate("Lyrics", "互動模式：可拖移；按 Esc 或從系統匣結束"),
            translate("Lyrics", "互動模式：可拖移；按一下歌詞後再按 Esc，或從系統匣結束"),
        )

    def _watch_screens(self):
        """螢幕的可用範圍變了（換解析度、工作列換邊）也要重新擺。"""
        screens = QGuiApplication.screens()
        for s in screens:
            if s not in self._screens_watched:
                s.availableGeometryChanged.connect(self._screens_changed)
        self._screens_watched = screens

    def _screens_changed(self, *_args):
        """螢幕接上、拔掉或換大小：稍等各螢幕的範圍定下來再重新擺，提示跟著改。這一刻視窗換了螢幕多半是系統搬的：
        還沒存的「顯示在哪個螢幕」不存，視窗樣式的位置等重新擺好再存。"""
        self._mon_save.stop()
        self._mon_pending = None
        self._win_save.stop()
        self._watch_screens()
        self._screens_settle.start()

    def _screens_settled(self):
        # 等的這段時間視窗又被搬過（重新擺的通知晚到）：一樣不算你選的
        self._mon_save.stop()
        self._mon_pending = None
        self.overlay.display_changed()
        if getattr(self, "_win_pending", False):
            self._win_save.start()
        self.update_status()

    def _interactive_changed(self, on):
        self.reg.action("lyrics.interactive").setChecked(on)

    # ── 提示、通知、記錄

    def log(self, severity, code, message, **args):
        if self.logger is not None:
            self.logger.event(severity, code, message, **args)

    def notify_once(self, key, text):
        if key in self.notified:
            return
        self.notified.add(key)
        if self.tray is not None:
            self.tray.showMessage(brand.title("lyrics"), text, QSystemTrayIcon.MessageIcon.Warning)

    def notify_tip(self, text):
        """不必你處理、但要讓你知道的（只寫在提示裡）。"""
        self.extra_tip = text
        self.update_status()

    def status_lines(self):
        """系統匣的提示（lyrics-ui §5 的「系統匣」欄）。"""
        if self.channel_busy:
            return [translate("Lyrics", "無法接收播放器資訊：通道被其他程式佔用")]
        lines = []
        a = self._active()
        if a is None:
            outdated = self.source.outdated()
            if outdated:
                lines.append(translate("Lyrics", "請更新外掛") if any(outdated.values()) else translate("Lyrics", "請更新桌面歌詞"))
            lines.append(translate("Lyrics", "沒有播放中的播放器"))
            return lines
        player = a["player"]
        # 自動（跟著最近開始播放的）還是你指定的（lyrics-ui §4 的線框）
        source = translate("Lyrics", "來源：{0}（已連線；自動）") if self.conf("overlay.source") in (None, "auto") else translate("Lyrics", "來源：{0}（已連線；指定）")
        lines.append(source.format(isolate(player_name(player))))
        if self.song:
            lines.append(isolate(self._title() or translate("Lyrics", "（沒有曲名）")))
        if self.play_state == "pause":
            lines.append(translate("Lyrics", "暫停"))
        elif self.play_state == "stop":
            lines.append(translate("Lyrics", "已停止"))
        r = self.result
        if self.song is not None:
            if r is None:
                lines.append(translate("Lyrics", "找歌詞中…"))
            elif r.status == "not_found":
                lines.append(translate("Lyrics", "找不到歌詞"))
                if r.no_filename:
                    lines.append(translate("Lyrics", "此歌曲沒有可比對的檔名，已依演唱者與曲名搜尋歌詞資料夾"))
            elif r.status == "failed":
                lines.append(self._failure_text(r))
            else:
                c = r.candidate or {}
                name = visible_bidi((c.get("path") or "").replace("\\", "/").rsplit("/", 1)[-1]) or translate("Lyrics", "內嵌歌詞")
                lines.append(translate("Lyrics", "歌詞：{0}").format(name))
                if self.display is not None and self.display.too_large:
                    lines.append(translate("Lyrics", "歌詞檔超過上限"))
                if r.problems:
                    lines.append(translate("Lyrics", "歌詞有 {0} 個問題——在編輯器開啟可查看").format(r.problems))
                if self.reloaded_at is not None and karastella.mono_ms() - self.reloaded_at < 60_000:
                    lines.append(translate("Lyrics", "已重新載入"))
        if self.adjust_ms:
            lines.append(translate("Lyrics", "微調 {0:+d} ms").format(self.adjust_ms))
        if self.overlay.screen_missing():
            lines.append(translate("Lyrics", "記住的螢幕目前未連接，暫時顯示於主螢幕；重新連接後將恢復原來的位置。"))
        extra = getattr(self, "extra_tip", None)
        if extra:
            lines.append(extra)
        return lines

    def _failure_text(self, r):
        if r.status == "not_found":
            return translate("Lyrics", "找不到歌詞")
        _kind, code, args = r.failure or ("", "", "")
        if code == "format.plugin_required":
            return translate("Lyrics", "需要擴充外掛才能讀取：請至 Studio 的「工具 ▸ 擴充外掛…」設定")
        if code == "format.unknown":
            return translate("Lyrics", "無法辨識歌詞檔的格式")
        if code in ("plugin.invalid_output", "plugin.read_failed"):
            # 兩種分開寫，帶外掛的名稱與原因（lyrics-ui §5 表後）
            try:
                args = json.loads(args or "{}")
            except ValueError:
                args = {}
            from karastella_qt.texts import code_text

            return code_text(code, args if isinstance(args, dict) else {})
        if code == "limit.timeout":
            return translate("Lyrics", "解析逾時")
        if code.startswith("limit."):
            return translate("Lyrics", "歌詞檔超過上限")
        return translate("Lyrics", "無法讀取歌詞檔")

    def update_status(self):
        if self.panel is not None and self.panel.isVisible():
            self.panel.refresh()
        # 第一行是程式名稱（branding §3；Rust 版 tray::tooltip_text 同樣）
        text = "\n".join([brand.title("lyrics"), *self.status_lines()])
        if len(text) > TOOLTIP_MAX:
            text = text[: TOOLTIP_MAX - 1] + "…"
        self.status = text
        if self.tray is not None:
            self.tray.setToolTip(text)


def main(argv=None, config_dir=None, i18n_dir=None, program_dir=None, extra_plugin_dirs=()):
    """啟動順序同 Studio（design/dialogs §3.2）：先確認沒有已在執行的桌面歌詞（有就交給它、結束），才寫執行中記號。"""
    argv = sys.argv if argv is None else argv
    # 行程調成「高於標準」（Windows）：編譯、測試在跑時也先輪到桌面歌詞畫
    karastella.raise_priority()
    boot.prepare()
    app = boot.application(argv, APP_NAME, icon="lyrics")
    app.setQuitOnLastWindowClosed(False)
    from karastella_qt import i18n, instance
    from karastella_qt import plugins as plugin_loader
    from karastella_qt import workdir as wdmod
    from karastella_qt.logs import Logger
    from karastella_qt.settings import Settings

    # 命令列：`--open-settings[=<頁>]`（Studio 啟動桌面歌詞時把要求放在這裡）
    want_settings = None
    for a in argv[1:]:
        if a == "--open-settings":
            want_settings = ""
        elif a.startswith("--open-settings="):
            want_settings = a.split("=", 1)[1]
    msgs = None
    if want_settings is not None:
        msgs = [("open_settings", {"page": want_settings} if want_settings else {})]
    claim = instance.claim("lyrics", messages=msgs)
    if claim.handed_off:
        return 0
    path = config_dir if config_dir is not None else Settings.default_path()
    settings = Settings(path, default_location=config_dir is None) if path is not None else None
    instance.CONFIG_DIR = settings.path if settings is not None else None
    run = settings.start_running("lyrics", karastella.__version__) if settings else None
    language = i18n.resolve(settings.load().get("general.ui_language") if settings else None)
    i18n.install(app, language, i18n_dir)

    class WorkdirBox:
        """目前的工作目錄（Studio 變更之後經 settings_changed 重讀）。"""

        def __init__(self):
            self.wd = wdmod.current(settings) if settings is not None else None

        def reload(self):
            self.wd = wdmod.current(settings) if settings is not None else None
            logger.reopen(settings, self.wd)

    box = WorkdirBox()
    wd = box.wd
    lyrics_box = []
    logger = Logger("lyrics", on_failed=lambda detail: lyrics_box and lyrics_box[0].notify_tip(translate("Lyrics", "無法寫入記錄檔：{0}").format(detail)))
    logger.reopen(settings, wd)
    plugins, _problem = plugin_loader.load(settings, program_dir, extra_plugin_dirs, path)
    lyrics = Lyrics(settings, logger, plugins, path, workdir=lambda: box.wd)
    lyrics.workdir_box = box
    lyrics.language = language
    lyrics.program_dir = program_dir
    lyrics_box.append(lyrics)
    from karastella_qt import usage

    # 開發用統計（只在 alpha 的發行物作用）
    lyrics.usage = usage.install("lyrics", app, settings, lyrics.reg, logger, karastella.__version__)
    if settings is not None:
        for d in settings.load().diagnostics:
            logger.write(d)
    lyrics.startup_notices(wd, run, settings.load().state if settings is not None else None)
    listener = None
    if claim.server is not None:
        # 訊息：再次啟動＝叫出操作；開設定畫面；設定改了就重讀
        listener = instance.Listener(
            claim.server,
            handlers={
                "activate": lambda _a, _b: lyrics.show_panel(),
                "open_settings": lambda a, _b: lyrics.open_settings(a),
                "settings_changed": lambda a, _b: lyrics.reload_settings(a),
            },
        )

    def cleanup():
        lyrics.close()
        logger.close()
        if listener is not None:
            listener.close()
        if settings is not None and run is not None and run.detectable:
            settings.finish_running("lyrics")

    app.aboutToQuit.connect(cleanup)
    lyrics.start()
    from PySide6.QtCore import QTimer

    from karastella_lyrics.welcome import shown_before

    if not shown_before(settings):
        QTimer.singleShot(0, lyrics.show_welcome)
    if want_settings is not None:
        QTimer.singleShot(0, lambda: lyrics.open_settings(want_settings or None))
    code = app.exec()
    if lyrics.restart_requested:
        # 介面語言改了、你選了現在重新啟動：清理（單一執行個體的名稱已放出）之後才開新的
        instance.launch("lyrics", [])
    return code

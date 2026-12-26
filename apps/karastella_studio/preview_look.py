"""預覽的獨立外觀（studio-ergonomics §2、§5.1）。

- 沿用桌面歌詞設定對話框的欄位（同一套 `overlay.*` 鍵），在 Studio 行程裡開；讀寫的是 `[preview.custom]`。
- 只留「顯示」「字型與語系」「樣式包」三頁；拿掉和預覽無關、或預覽不照它畫的欄（模式、置頂、背景不透明度、高對比、
  讀音顯示、翻譯與羅馬字、同時歌詞、前奏倒數、中日漢字的判定、空格與標點的掃光、沒有歌詞／播放器停止／關閉時、整體縮放）：
  預覽的讀音、翻譯、同時歌詞照 Studio 自己的選單，大小在「檢視 ▸ 即時預覽 ▸ 字級」。
- 樣式包頁只留「套用」與「你的覆寫」（PL-1）：樣式包資料夾和桌面歌詞共用，匯入、刪除、開啟資料夾到桌面歌詞設定。
- 改了即時套用到預覽（只在記憶體：`LookTarget.pending` → `Preview.live_custom`），按「確定」才把整張 `[preview.custom]`
  寫進設定檔；「取消」回到開啟前的樣子。「從桌面歌詞複製外觀」也先只放進畫面，按「確定」才存。
"""

from karastella_lyrics.settings_dialog import SettingsDialog
from karastella_qt.i18n import translate
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QCheckBox, QComboBox, QHBoxLayout, QLabel, QLineEdit, QPushButton, QSpinBox, QWidget

from karastella_studio.preview import NOT_LOOK

# 預覽不照它畫、或不屬於外觀的欄（藏起來；欄後面的說明一起藏）
HIDDEN = (
    "overlay.mode", "overlay.opacity", "overlay.topmost", "overlay.high_contrast", "overlay.reading_display",
    "overlay.translation_visible", "overlay.translation_fallback", "overlay.romaji", "overlay.simultaneous",
    "conventions.recognize_prefix", "overlay.intro_countdown_ms", "timing.stall_untagged_safe_render",
    "overlay.when_no_lyrics", "overlay.when_player_stopped", "overlay.when_player_closed", "overlay.cjk_default",
    "overlay.font_scale",
)


def _lookup(table, path):
    v = table
    for part in path:
        if not isinstance(v, dict) or part not in v:
            return None
        v = v[part]
    return v


def _put(table, path, value):
    """在巢狀的表裡設一個值（None＝拿掉）。"""
    cur = table
    for part in path[:-1]:
        nxt = cur.get(part)
        if not isinstance(nxt, dict):
            if value is None:
                return
            nxt = cur[part] = {}
        else:
            nxt = cur[part] = dict(nxt)
        cur = nxt
    if value is None:
        cur.pop(path[-1], None)
    else:
        cur[path[-1]] = value


class _Quiet:
    """預覽沒有示範文字：照目前的文件畫。"""

    visible = True

    def set_demo(self, _scene):
        pass

    def show(self):
        pass

    def hide(self):
        pass


class LookTarget:
    """給桌面歌詞設定對話框用的「目標」：介面和 `Lyrics` 一樣（conf、user_conf、pending、apply_settings…），
    但 `overlay.X` 對到 `[preview.custom] X`，套用的對象是 Studio 的即時預覽。"""

    def __init__(self, preview):
        self.preview = preview
        self.settings = preview.settings
        self.pending = {}
        self.presenter = _Quiet()
        self.overlay = _Quiet()
        self.logger = None
        self._gen = object()
        self._loaded = None

    # ── 讀

    def _load(self):
        gen = getattr(self.settings, "generation", None)
        if self.settings is not None and (self._loaded is None or gen != self._gen):
            self._loaded = self.settings.load()
            self._gen = gen
        return self._loaded

    def stored(self):
        """設定檔裡的 `[preview.custom]`。"""
        loaded = self._load()
        v = loaded.get("preview.custom") if loaded is not None else None
        return dict(v) if isinstance(v, dict) else {}

    def merged(self, extra=None):
        """設定檔裡的那一份，疊上畫面上改了、還沒存的（照改的順序）。"""
        table = self.stored()
        for key, v in {**self.pending, **(extra or {})}.items():
            if key.startswith("overlay."):
                _put(table, key[len("overlay."):].split("."), v)
        return table

    def user_conf(self, key, default=True):
        from karastella_lyrics.app import DEFAULTS, core_default

        if key.startswith("overlay."):
            v = _lookup(self.merged(), key[len("overlay."):].split("."))
        else:
            loaded = self._load()
            v = loaded.get(key) if loaded is not None else None
        if v is None and default:
            return DEFAULTS[key] if key in DEFAULTS else core_default(key)
        return v

    def conf(self, key):
        from karastella_lyrics.app import DEFAULTS, core_default

        v = self.user_conf(key, default=False)
        skin = self.skin
        if skin is not None and key.startswith("overlay."):
            from karastella_qt import skinpack

            v = skinpack.layer(skin.overlay, key[len("overlay."):], v)
        if v is None:
            return DEFAULTS[key] if key in DEFAULTS else core_default(key)
        return v

    @property
    def skin(self):
        return getattr(self.preview, "skin", None)

    @property
    def fonts(self):
        return getattr(self.preview, "fonts", None)

    @property
    def skin_fonts(self):
        return self.preview.skin_fonts

    def workdir_path(self):
        wd = getattr(self.preview.win, "workdir", None)
        return getattr(wd, "path", None) if wd is not None and getattr(wd, "usable", True) else None

    def skin_list(self, fresh=False):
        from karastella_qt import skinpack

        return skinpack.scan(self.workdir_path(), self.skin_fonts.installed())

    # ── 寫、套用

    def flush_settings(self):
        pass

    def apply_settings(self, _keys):
        """畫面上改了（或取消、確定之後）：預覽照「設定檔＋還沒存的」重畫。"""
        p = self.preview
        p.live_custom = self.merged() if self.pending else None
        if p.host is None:
            return
        p.apply_fonts()
        p._apply_look()
        p._fit_free = True
        p.refresh()


class LookDialog(SettingsDialog):
    PAGES = ("display", "fonts", "skins")
    HIDDEN = HIDDEN
    MANAGE_SKINS = False
    WINDOW_KEY = "studio.previewLook"

    def __init__(self, preview):
        self.preview = preview
        super().__init__(LookTarget(preview))
        self.setParent(preview.win, self.windowFlags())
        self.setObjectName("dialog.previewLook")
        self.setWindowTitle(translate("PreviewLook", "預覽外觀（獨立設定）"))
        head = QWidget()
        row = QHBoxLayout(head)
        row.setContentsMargins(0, 0, 0, 0)
        note = QLabel(translate("PreviewLook", "這是 Studio 即時預覽專用的外觀，與桌面歌詞分開；變更會即時套用到預覽，按「確定」才會儲存。"))
        note.setWordWrap(True)
        note.setTextFormat(Qt.TextFormat.PlainText)
        row.addWidget(note, 1)
        self.copy_button = QPushButton(translate("PreviewLook", "從桌面歌詞複製外觀(&L)"))
        self.copy_button.setObjectName("previewLook.copy")
        self.copy_button.setAutoDefault(False)
        self.copy_button.clicked.connect(self.copy_from_lyrics)
        row.addWidget(self.copy_button)
        self.layout().insertWidget(0, head)
        if self.ok.isEnabled():
            self.message.setText(translate(
                "PreviewLook", "預覽的大小（符合預覽框／固定比例／和桌面歌詞同大）在「檢視 ▸ 即時預覽 ▸ 字級」或預覽的右鍵選單調。"))

    def _begin(self):
        self.was_hidden = False

    def _finish(self):
        pass

    def save_changes(self, _changes):
        """整張 `[preview.custom]` 一次寫（設定檔裡的那一份＋畫面上改的）。"""
        return self.lyr.settings.save({"preview.custom": self.lyr.merged()})

    def announce(self, _changes):
        """預覽自己已經照新的畫了；桌面歌詞不讀 `[preview.custom]`，不用通知。"""

    def copy_from_lyrics(self):
        """把桌面歌詞目前的外觀（`[overlay]` 裡和外觀有關的鍵）整組放進畫面（還沒存；取消就回去）。"""
        loaded = self.lyr._load()
        overlay = loaded.get("overlay") if loaded is not None else None
        overlay = overlay if isinstance(overlay, dict) else {}
        look = {k: v for k, v in overlay.items() if k not in NOT_LOOK}
        now = self.lyr.merged()
        for k in sorted(set(look) | set(now)):
            key = f"overlay.{k}"
            if key not in self.initial:
                self.initial[key] = self.mine(key)
            self.lyr.pending[key] = look.get(k)
        self.lyr.apply_settings(list(self.lyr.pending))
        self.reload_fields()

    def reload_fields(self):
        """值整批換過之後：畫面上的欄位照新的值重設（不觸發改值）。"""
        for key, w in self.widgets.items():
            v = self.value(key)
            w.blockSignals(True)
            try:
                if isinstance(w, QComboBox):
                    w.setCurrentIndex(max(w.findData(v), 0))
                elif isinstance(w, QCheckBox):
                    w.setChecked(bool(v))
                elif isinstance(w, QSpinBox) and isinstance(v, (int, float)) and not isinstance(v, bool):
                    w.setValue(round(v / 1000) if key.endswith("_ms") else int(v))
                elif isinstance(w, QLineEdit):
                    w.setText(str(v or ""))
            finally:
                w.blockSignals(False)
        self._refresh_after_skin()
        for f in (self._fill_styles, self._show_custom, self._fill_fonts, self._show_singer_colors, self._fill_skins):
            try:
                f()
            except AttributeError:
                pass

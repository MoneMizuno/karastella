"""樣式包（lyrics-ui §3.3、§3.6）：清單、載入、分層合併、系統色、字型。Studio 與桌面歌詞共用。

- **驗證與讀取在核心**（`karastella.skin_load`：唯讀、不跟隨連結、每個檔僅讀取一次）；這裡只排清單、合併、交字型給 Qt。
- **識別碼**：內建的是 `builtin:<名稱>`（在 `apps/karastella_qt/skins/<名稱>/`，唯讀）；你的就是 `skins/` 底下的資料夾名
  （在工作目錄，`overlay.skin` 存它）。預設 `builtin:ktv-classic`。
- **分層**（§6.6）：內建預設 ← 樣式包 ← 你的覆寫，逐鍵取最右邊有寫的那一層。[`layer`] 管「樣式包 ← 你的覆寫」，
  沒寫的由呼叫端回到內建預設。`fonts` 逐角色逐欄位合併；`sweep_colors`、`layout` 逐鍵；`script_font_map` 以一種文字
  為單位整串取代。同時歌詞的「跟著主歌詞」與各角色的大小比例在合併之後才算（style.py）。
- **系統色**：`system:window`／`system:text`／`system:highlight` 在取值時換成目前調色盤的顏色。
- **字型**（§6.2）：只用 `addApplicationFontFromData` 載入核心交回的位元組；和已安裝的字型或介面用到的字型同名就
  不載入（用已安裝的那一份，提示 `skin.font_shadowed`）；換樣式包時新的先載入、舊的下一幀之後才拿掉。
"""

import json
import unicodedata
from dataclasses import dataclass, field
from pathlib import Path

from karastella_qt.i18n import translate

BUILTIN_DIR = Path(__file__).resolve().parent / "skins"
BUILTIN_PREFIX = "builtin:"
DEFAULT_ID = "builtin:ktv-classic"
# 內建樣式包的資料夾名 → 顯示名稱（照介面語言翻譯；skin.toml 裡的 name 是繁中原文）
BUILTINS = ("ktv-classic", "minimal-window")


def builtin_names():
    return {
        "ktv-classic": translate("Skins", "KTV 經典"),
        "minimal-window": translate("Skins", "簡約視窗"),
    }


# 樣式包能設定的 [overlay] 鍵（核心 skin.rs 的 overlay_fields 是值域的唯一來源）；值是合併的深度
SKIN_KEYS = {
    "sweep_colors": 1,
    "align": 0,
    "sweep_easing": 0,
    "line_flow": 0,
    "part_style": 0,
    "emphasis_style": 0,
    "singer_chorus_color": 0,
    "singer_palette": 0,
    "window_background": 0,
    "opacity": 0,
    "fonts": 2,
    "script_font_map": 1,
    "layout": 1,
}
# 熱重載：改了等這麼久沒有新變化才重讀（暫定）
RELOAD_DELAY_MS = 500


def fold(s):
    """名稱比對的鍵（NFC＋大小寫折疊）。"""
    return unicodedata.normalize("NFC", s).casefold()


@dataclass
class Entry:
    """清單上的一個樣式包。`view`：核心驗證過的內容（名稱、作者、說明、overlay、字型、提示）；壞的是 None、`error`＝(原因, 細節)。"""

    id: str
    folder: Path
    builtin: bool
    view: dict | None = None
    error: tuple | None = None
    skin: object = None  # karastella.Skin（字型的位元組從它拿）
    mtime: float = 0.0
    notes: list = field(default_factory=list)

    @property
    def name(self):
        if self.builtin:
            return builtin_names().get(self.id[len(BUILTIN_PREFIX):], self.id)
        if self.view is not None:
            return self.view.get("name") or self.folder.name
        return self.folder.name

    @property
    def overlay(self):
        return (self.view or {}).get("overlay") or {}


def skins_dir(workdir):
    return None if workdir is None else Path(workdir) / "skins"


def folder_of(sid, workdir):
    """識別碼 → 資料夾；認不得（或工作目錄不能用）回 None。"""
    if not isinstance(sid, str) or not sid:
        return None
    if sid.startswith(BUILTIN_PREFIX):
        name = sid[len(BUILTIN_PREFIX):]
        return BUILTIN_DIR / name if name in BUILTINS else None
    d = skins_dir(workdir)
    if d is None or "/" in sid or "\\" in sid or sid in (".", "..") or sid.startswith("."):
        return None
    return d / sid


def folder_mtime(folder):
    """資料夾裡最新的修改時間（樣式包最多 3 層、64 個檔；Studio 比對用）。"""
    best = 0.0
    try:
        for p in folder.rglob("*"):
            try:
                best = max(best, p.stat().st_mtime)
            except OSError:
                pass
        best = max(best, folder.stat().st_mtime)
    except OSError:
        pass
    return best


def load(sid, workdir, installed=()):
    """載入一個樣式包（核心驗證）；找不到或驗證不過時 `view` 是 None、`error` 寫原因。"""
    import karastella

    folder = folder_of(sid, workdir)
    e = Entry(sid, folder or Path(), bool(isinstance(sid, str) and sid.startswith(BUILTIN_PREFIX)))
    if folder is None or not folder.is_dir():
        e.error = ("not_found", str(folder) if folder else str(sid))
        return e
    try:
        skin = karastella.skin_load(folder, list(installed))
    except karastella.SkinRejected as ex:
        reason, detail = (ex.args + ("", ""))[:2]
        e.error = (reason, detail)
        return e
    e.skin = skin
    e.view = json.loads(skin.view())
    e.notes = list(e.view.get("notes") or [])
    e.mtime = folder_mtime(folder)
    return e


def scan(workdir, installed=()):
    """清單：內建的在前，再來是工作目錄 `skins/` 的（照名稱排；略過暫存與點開頭的資料夾）。壞的也列（標無法使用）。"""
    out = [load(BUILTIN_PREFIX + b, workdir, installed) for b in BUILTINS]
    d = skins_dir(workdir)
    if d is not None and d.is_dir():
        try:
            names = sorted((p.name for p in d.iterdir() if p.is_dir() and not p.name.startswith(".")), key=fold)
        except OSError:
            names = []
        out.extend(load(n, workdir, installed) for n in names)
    return out


def clean(workdir, config_dir=None):
    """清掉上次匯入沒做完的暫存資料夾（啟動時；沒有工作目錄就什麼都不做）。"""
    import karastella

    if workdir is None or not (Path(workdir) / "skins").is_dir():
        return 0
    try:
        return karastella.skin_clean(Path(workdir), config_dir)
    except Exception:  # noqa: BLE001 — 清不掉就下次再清
        return 0


def folder_name(source_name):
    """匯入時的資料夾名（lyrics-ui §3.6：用來源資料夾名清理）：去掉路徑分隔與控制字元、開頭的點、結尾的點與空白，
    Windows 保留名稱前面加底線，最長 64 個字元。清完是空的回 `skin`。"""
    s = "".join(c for c in source_name if c not in '<>:"/\\|?*' and unicodedata.category(c)[0] != "C")
    s = s.strip().lstrip(".").rstrip(". ")[:64].rstrip(". ")
    stem = s.split(".")[0].upper()
    if stem in {"CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"} or (
        len(stem) == 4 and stem[:3] in ("COM", "LPT") and stem[3] in "123456789¹²³"
    ):
        s = "_" + s
    if "~" in s.split(".")[0]:
        s = s.replace("~", "-")
    return s or "skin"


# ── 分層


def lookup(tree, path):
    """照點分隔的路徑往樹裡找（`fonts.main.size`）；沒有回 None。"""
    cur = tree
    for part in path.split("."):
        if not isinstance(cur, dict) or part not in cur:
            return None
        cur = cur[part]
    return cur


def _merge(skin, mine, depth):
    """`mine`（你的覆寫）蓋在 `skin` 上：深度 0 整個取代；深度 n 逐鍵往下合併 n 層。"""
    if mine is None:
        return skin
    if skin is None or depth <= 0 or not isinstance(skin, dict) or not isinstance(mine, dict):
        return mine
    out = dict(skin)
    for k, v in mine.items():
        out[k] = _merge(skin.get(k), v, depth - 1)
    return out


def layer(skin_overlay, key, mine):
    """`[overlay]` 底下的一個鍵（不含 `overlay.`）：樣式包的值 ← 你的覆寫。樣式包不能設定的鍵直接回你的值。"""
    top = key.split(".")[0]
    if top not in SKIN_KEYS or not skin_overlay:
        return mine
    theirs = lookup(skin_overlay, key)
    depth = SKIN_KEYS[top] - (key.count("."))
    return resolve_colors(_merge(theirs, mine, max(0, depth)))


def is_skin_key(key):
    """這個 `overlay.` 底下的鍵是不是樣式包能設定的（有「沿用樣式包／已覆寫 ↺」標示的那些）。"""
    return key.split(".")[0] in SKIN_KEYS


def system_color(name):
    """`system:window`／`system:text`／`system:highlight` → 目前調色盤的 `#rrggbb`；不是系統色回 None。"""
    from PySide6.QtGui import QGuiApplication, QPalette

    role = {
        "system:window": QPalette.ColorRole.Window,
        "system:text": QPalette.ColorRole.WindowText,
        "system:highlight": QPalette.ColorRole.Highlight,
    }.get(name)
    if role is None:
        return None
    return QGuiApplication.palette().color(role).name()


def resolve_colors(v):
    """把值裡的系統色換成目前的顏色（字串、表格、清單都往下找）。"""
    if isinstance(v, str):
        return system_color(v) or v
    if isinstance(v, dict):
        return {k: resolve_colors(x) for k, x in v.items()}
    if isinstance(v, list):
        return [resolve_colors(x) for x in v]
    return v


# ── 字型


class SkinFonts:
    """目前套用的樣式包附的字型（行程共用的 Qt 字型資料庫；§6.2）。"""

    def __init__(self):
        self.ids = []
        self.families = []
        self.own = set()  # 我們自己加進去的家族名（判斷「已安裝」時不算）

    def installed(self):
        from PySide6.QtGui import QFontDatabase

        return [f for f in QFontDatabase.families() if f not in self.own]

    def apply(self, entry, ui_families=()):
        """載入 `entry` 附的字型；回 (載入的家族, 提示 [(代碼, 參數)])。舊的字型交給 `release` 晚一點拿掉。"""
        from PySide6.QtCore import QByteArray
        from PySide6.QtGui import QFontDatabase

        old = self.ids
        self.ids, self.families = [], []
        notes = []
        if entry is None or entry.skin is None:
            self.release(old)
            return [], notes
        taken = {fold(f) for f in self.installed()} | {fold(f) for f in ui_families}
        for f in (entry.view or {}).get("fonts") or []:
            fam = f.get("family") or ""
            if fold(fam) in taken:
                notes.append(("skin.font_shadowed", {"skin": entry.name, "family": fam}))
                continue
            data = entry.skin.font_bytes(f.get("file") or "")
            fid = QFontDatabase.addApplicationFontFromData(QByteArray(data)) if data is not None else -1
            if fid < 0:
                notes.append(("skin.asset_failed", {"skin": entry.name, "asset": f.get("file") or ""}))
                continue
            self.ids.append(fid)
            got = QFontDatabase.applicationFontFamilies(fid)
            self.families.extend(got)
            self.own.update(got)
        self.release(old)
        return list(self.families), notes

    def release(self, ids):
        """換樣式包後，舊的字型在下一幀之後才拿掉（畫面先換到新字型）。"""
        if not ids:
            return
        from PySide6.QtCore import QTimer
        from PySide6.QtGui import QFontDatabase

        def drop():
            for fid in ids:
                for fam in QFontDatabase.applicationFontFamilies(fid):
                    if fam not in self.families:
                        self.own.discard(fam)
                QFontDatabase.removeApplicationFont(fid)

        QTimer.singleShot(100, drop)

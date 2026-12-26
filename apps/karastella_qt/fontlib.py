"""字型管理庫的資料（docs/design/font-library.md）。

- 來源與優先順序（§1）：樣式包附的 ← 使用者字型資料夾（設定資料夾的 `fonts/`）← 額外指定的資料夾（`[fonts] extra_dirs`）←
  程式附的（安裝目錄的 `fonts/`）← 系統字型。同名的字型家族照這個順序，前面的蓋過後面的；`[fonts] prefer` 可以指定改用另一份。
- 掃描（§2）：交給核心（`karastella.font_scan`：僅讀取名稱表等幾個表、照上限略過、壞檔標無法讀取；讀檔經沙箱）；在背景執行緒做，
  掃完發 `changed`。結果照（路徑、大小、修改時間）快取在記憶體，下次只重讀有變的檔（核心那邊做）。
- 載入：只載入用得到的字型家族（`ensure_loaded`：字型表用到的、管理庫預覽選到的），經 `karastella.font_bytes` 讀進來交給
  `QFontDatabase.addApplicationFontFromData`；整個行程共用、載入一次。
- 停用（`[fonts] disabled`）：不列入字型選單、不載入；不刪檔。
- 系統字型照 Qt 的字型資料庫列（字重照樣式、文字系統照 Qt 的判斷）。
"""

import json
import os
from dataclasses import dataclass, field
from pathlib import Path

from PySide6.QtCore import QObject, QRunnable, QThreadPool, Signal

SOURCES = ("skin", "user", "extra", "program", "system")
# 檔案來源（核心掃描的；樣式包附的字型由 skinpack 管）
FILE_SOURCES = ("user", "extra", "program")
SCRIPTS = ("ja", "zh-Hant", "zh-Hans", "ko", "latin")
# 字型檔的上限（§2；核心照同一組值略過，這裡只拿來寫提示）
MAX_FILE_MB = 64
MAX_PER_DIR = 300
MAX_EXTRA_DIRS = 16
# 開發版沒有程式資料夾時，程式附的字型從這裡找（`cargo xtask studio` 設）
PROGRAM_FONTS_ENV = "KARASTELLA_PROGRAM_FONTS"
# 介面語言（QLocale 的語言碼，i18n.install 設的）→ 字型名稱要先找的語言（核心 names 的鍵）
_NAME_ORDER = {
    "zh_TW": ("zh-Hant", "zh-HK"),
    "zh_HK": ("zh-HK", "zh-Hant"),
    "zh_CN": ("zh-Hans",),
    "ja": ("ja",),
    "ko": ("ko",),
    "en": ("en",),
}


def ui_name_order():
    """目前介面語言要先找哪些語言的字型名稱。"""
    from PySide6.QtCore import QLocale

    loc = QLocale()
    name = loc.name()
    return _NAME_ORDER.get(name) or _NAME_ORDER.get(name.split("_")[0], ())


# Qt 的文字系統 → 代號
_WS = {"Japanese": "ja", "TraditionalChinese": "zh-Hant", "SimplifiedChinese": "zh-Hans", "Korean": "ko", "Latin": "latin"}


@dataclass
class Face:
    family: str
    local: str
    weights: tuple
    italic: bool
    scripts: frozenset
    path: str
    source: str
    variable: bool = False
    names: dict = field(default_factory=dict)  # 各語言的字型家族名稱（核心的 names：zh-Hant、zh-HK、ja、ko、zh-Hans、en）


@dataclass
class Row:
    """管理庫的一列：一個字型家族的一份（同名的另一份是另一列、標「被蓋過」），或一個略過的檔、找不到的資料夾。"""

    family: str
    local: str
    source: str
    weights: tuple = ()
    scripts: frozenset = frozenset()
    state: str = ""  # active／shadowed／disabled／skipped／unreadable／unsupported／missing
    detail: str = ""  # 被誰蓋過（來源）、略過的原因
    paths: list = field(default_factory=list)
    used_for: tuple = ()
    winner: bool = True
    variable: bool = False
    names: dict = field(default_factory=dict)

    @property
    def display(self):
        """給人看的名稱：照目前的介面語言挑字型自己的名稱（沒有就用核心挑的那一個，再沒有用字型家族名；PV-187）。"""
        for lang in ui_name_order():
            n = self.names.get(lang)
            if n:
                return n
        return self.local or self.family

    @property
    def usable(self):
        return self.state in ("", "active", "shadowed", "disabled")


def program_fonts_dir():
    """程式附的字型：開發版照 `KARASTELLA_PROGRAM_FONTS`，正式版是程式資料夾的 `fonts/`（核心決定；不存在＝None）。"""
    import karastella

    fn = getattr(karastella, "program_fonts_dir", None)
    if fn is not None:
        got = fn()
        return Path(got) if got is not None else None
    env = os.environ.get(PROGRAM_FONTS_ENV)
    return Path(env) if env and Path(env).is_dir() else None


_BS = chr(92)
_LONG = _BS * 2 + "?" + _BS
_LONG_UNC = _LONG + "UNC" + _BS


def _plain(path):
    """Windows 的長路徑前綴（核心給的路徑會帶 `//?/`，斜線是反斜線）拿掉，給人看、給檔案總管開用；
    網路路徑的 `//?/UNC/` 換回 `//`。"""
    if path.startswith(_LONG_UNC):
        return _BS * 2 + path[len(_LONG_UNC):]
    if path.startswith(_LONG):
        return path[len(_LONG):]
    return path


def user_fonts_dir(settings):
    if settings is None:
        return None
    fd = getattr(settings, "fonts_dir", None)
    if callable(fd):
        got = fd()
        if got is not None:
            return Path(_plain(str(got)))
    return Path(settings.path).parent / "fonts" if getattr(settings, "path", None) else None


def _fonts_conf(settings):
    """`[fonts]` 的三個鍵（設定模組讀回的是攤平的 `fonts.X`；也收整張表的寫法）。"""
    loaded = settings.load() if settings is not None else None
    if loaded is None:
        return {}
    table = loaded.get("fonts")
    out = dict(table) if isinstance(table, dict) else {}
    for k in ("extra_dirs", "disabled", "prefer"):
        v = loaded.get(f"fonts.{k}")
        if v is not None:
            out[k] = v
    return out


def extra_dirs(settings):
    v = _fonts_conf(settings).get("extra_dirs")
    out = []
    for p in v if isinstance(v, list) else []:
        if isinstance(p, str) and p.strip() and p not in out:
            out.append(p)
    return out[:MAX_EXTRA_DIRS]


def disabled(settings):
    v = _fonts_conf(settings).get("disabled")
    return {x for x in v if isinstance(x, str)} if isinstance(v, list) else set()


def preferred(settings):
    v = _fonts_conf(settings).get("prefer")
    return {k: x for k, x in v.items() if isinstance(k, str) and x in SOURCES} if isinstance(v, dict) else {}


def scan_dirs(settings):
    """要掃的資料夾：[(來源, 路徑)]（照優先順序）。"""
    out = []
    u = user_fonts_dir(settings)
    if u is not None:
        out.append(("user", str(u)))
    for p in extra_dirs(settings):
        base = Path(settings.path).parent if settings is not None and getattr(settings, "path", None) else Path.cwd()
        q = Path(p)
        out.append(("extra", str(q if q.is_absolute() else base / q)))
    pf = program_fonts_dir()
    if pf is not None:
        out.append(("program", str(pf)))
    return out


def core_scan(dirs):
    """核心的掃描（綁定還沒有時回 None：只列系統字型）。"""
    import karastella

    fn = getattr(karastella, "font_scan", None)
    if fn is None:
        return None
    return json.loads(fn([(str(src), str(path)) for src, path in dirs]))


def system_faces(exclude=()):
    """系統（與這個行程已載入的、不是我們加的）字型。"""
    from PySide6.QtGui import QFontDatabase

    out = []
    for fam in QFontDatabase.families():
        if fam.startswith("@") or fam in exclude or QFontDatabase.isPrivateFamily(fam) or not QFontDatabase.isSmoothlyScalable(fam):
            # 直排用的「@」家族、系統內部用的、點陣字型（§2：不支援）不列
            continue
        ws = {_WS[w.name] for w in QFontDatabase.writingSystems(fam) if w.name in _WS}
        weights = sorted({int(QFontDatabase.weight(fam, s)) for s in QFontDatabase.styles(fam)} - {-1})
        out.append(Face(fam, fam, tuple(weights), False, frozenset(ws), "", "system"))
    return out


def _weights(face):
    """(字重, 是不是可變字型)：核心回 [最小, 最大]；一樣＝固定字重。"""
    w = face.get("weight")
    if isinstance(w, list) and len(w) == 2:
        lo, hi = int(w[0]), int(w[1])
        return ((lo,), False) if lo == hi else ((lo, hi), True)
    return ((int(w),), False) if isinstance(w, (int, float)) and not isinstance(w, bool) else ((), False)


class _ScanJob(QRunnable):
    def __init__(self, dirs, done, gen):
        super().__init__()
        self.dirs = dirs
        self.done = done
        self.gen = gen

    def run(self):
        try:
            result = core_scan(self.dirs)
        except Exception as e:  # noqa: BLE001 — 掃描失敗不讓畫面崩；當作只有系統字型，原因寫在結果裡
            result = {"error": str(e)}
        try:
            self.done.emit((self.gen, result))
        except RuntimeError:
            # 管理庫已經不在了（程式結束中）：結果沒人要
            pass


class Library(QObject):
    """整個行程共用的字型管理庫。"""

    changed = Signal()
    _scanned = Signal(object)

    def __init__(self, settings=None):
        super().__init__()
        self.settings = settings
        self.result = None  # 核心掃描的結果（None＝還沒掃完或綁定沒有）
        self.scanning = False
        self.loaded = {}  # 路徑 → Qt 的字型 id
        self.own = set()  # 我們載入的字型家族（「系統」那一列不算它們）
        self._system = None  # 系統字型的快取（幾百個家族；重新掃描時重查）
        self._gen = 0  # 第幾次掃描（較早的背景掃描晚回來時丟掉）
        self._scanned.connect(self._on_scanned)

    # ── 掃描

    def rescan(self, background=True):
        dirs = scan_dirs(self.settings)
        self.scanning = True
        self._gen += 1
        if background:
            QThreadPool.globalInstance().start(_ScanJob(dirs, self._scanned, self._gen))
        else:
            try:
                result = core_scan(dirs)
            except Exception as e:  # noqa: BLE001
                result = {"error": str(e)}
            self._on_scanned((self._gen, result))

    def _on_scanned(self, done):
        gen, result = done
        if gen != self._gen:
            # 之後又重新掃描過（例如換了資料夾）：這一份已經過期
            return
        self.scanning = False
        self.result = result
        self._system = None
        self.changed.emit()

    def scanned_dirs(self):
        """核心掃描的結果（每個資料夾一項）。"""
        r = self.result
        if isinstance(r, list):
            return [d for d in r if isinstance(d, dict)]
        if isinstance(r, dict):
            return [d for d in r.get("dirs", []) if isinstance(d, dict)]
        return []

    def file_faces(self):
        out = []
        for d in self.scanned_dirs():
            for f in d.get("files", []):
                if f.get("status") != "ok":
                    continue
                for face in f.get("faces", []):
                    fam = face.get("family") or ""
                    if fam:
                        weights, variable = _weights(face)
                        names = face.get("names")
                        names = {k: v for k, v in names.items() if isinstance(k, str) and isinstance(v, str) and v}                             if isinstance(names, dict) else {}
                        out.append(Face(fam, face.get("local") or fam, weights, bool(face.get("italic")),
                                        frozenset(s for s in face.get("scripts", []) if s in SCRIPTS), f.get("path", ""),
                                        d.get("source", "user"), variable, names))
        return out

    # ── 列

    def rows(self, usage=None, skin_families=()):
        """管理庫的清單。`usage`：字型家族 → 用在哪些文字系統（目前的字型表）；`skin_families`：目前樣式包附的。"""
        usage = usage or {}
        off = disabled(self.settings)
        prefer = preferred(self.settings)
        groups = {}
        order = []

        def add(source, face):
            key = (face.family.casefold(), source)
            if key not in groups:
                groups[key] = Row(face.family, face.local, source)
                order.append(key)
            r = groups[key]
            r.weights = tuple(sorted(set(r.weights) | set(face.weights)))
            r.scripts = r.scripts | face.scripts
            r.variable = r.variable or face.variable
            for k, v in face.names.items():
                r.names.setdefault(k, v)
            if face.path and face.path not in r.paths:
                r.paths.append(face.path)

        for fam in skin_families:
            add("skin", Face(fam, fam, (), False, frozenset(), "", "skin"))
        for face in self.file_faces():
            add(face.source, face)
        # 系統的同名字型另列一份（照順序被檔案來源蓋過）；我們自己載入的、樣式包附的不算系統的
        if self._system is None:
            self._system = system_faces()
        skip = self.own | set(skin_families)
        for face in self._system:
            if face.family not in skip:
                add("system", face)
        # 同名的照順序決定誰用；prefer 指定的優先
        by_name = {}
        for key in order:
            by_name.setdefault(key[0], []).append(groups[key])
        groups_out = []
        for lst in by_name.values():
            lst.sort(key=lambda r: SOURCES.index(r.source))
            want = prefer.get(lst[0].family)
            win = next((r for r in lst if r.source == want), lst[0])
            for r in lst:
                r.winner = r is win
                if r.family in off:
                    r.state = "disabled"
                elif r is not win:
                    r.state, r.detail = "shadowed", win.source
                elif r.family in usage:
                    r.state, r.used_for = "active", tuple(usage[r.family])
            groups_out.append(lst)
        # 使用中的排最前面，其餘照來源的順序（同來源照掃到的順序；樣稿 bp-font-library）
        groups_out.sort(key=lambda lst: (not any(r.state == "active" for r in lst), SOURCES.index(lst[0].source)))
        rows = [r for lst in groups_out for r in lst]
        rows.extend(self.problem_rows())
        return rows

    def problem_rows(self):
        out = []
        for d in self.scanned_dirs():
            src = d.get("source", "user")
            if d.get("status") == "missing":
                # 使用者字型資料夾還沒建立（第一次「加入字型…」才建）不算問題
                if src != "user":
                    out.append(Row(d.get("path", ""), d.get("path", ""), src, state="missing"))
                continue
            for f in d.get("files", []):
                st = f.get("status")
                if st in (None, "ok"):
                    continue
                name = Path(f.get("path", "")).name
                state = {"unreadable": "unreadable", "unsupported": "unsupported"}.get(st, "skipped")
                out.append(Row(name, name, src, state=state, detail=st, paths=[f.get("path", "")]))
        return out

    def families(self):
        """字型選單用：可以選的字型家族（停用的不列）。"""
        off = disabled(self.settings)
        seen = []
        for r in self.rows():
            if r.usable and r.winner and r.family not in off and r.family not in seen:
                seen.append(r.family)
        return sorted(seen, key=str.casefold)

    # ── 載入

    def ensure_loaded(self, families):
        """這幾個字型家族的檔（贏的那一份；系統的不用）載入 Qt 的字型資料庫。回有沒有新載入的。"""
        import karastella
        from PySide6.QtCore import QByteArray
        from PySide6.QtGui import QFontDatabase

        reader = getattr(karastella, "font_bytes", None)
        if reader is None or not families:
            return False
        want = {f.casefold() for f in families}
        off = disabled(self.settings)
        prefer = preferred(self.settings)
        best = {}
        for face in self.file_faces():
            k = face.family.casefold()
            if k not in want or face.family in off:
                continue
            rank = -1 if prefer.get(face.family) == face.source else SOURCES.index(face.source)
            if k not in best or rank < best[k][0]:
                best[k] = (rank, face.source)
        if not best:
            return False
        new = False
        for face in self.file_faces():
            k = face.family.casefold()
            if k not in best or face.source != best[k][1] or face.path in self.loaded:
                continue
            try:
                data = reader(face.path)
            except Exception:  # noqa: BLE001 — 讀不到就當沒有（照後備順序顯示，§2）
                self.loaded[face.path] = -1
                continue
            fid = QFontDatabase.addApplicationFontFromData(QByteArray(data))
            self.loaded[face.path] = fid
            if fid >= 0:
                self.own.update(QFontDatabase.applicationFontFamilies(fid))
                new = True
        return new

    # ── 改設定

    def set_disabled(self, family, off):
        cur = sorted(disabled(self.settings) | {family} if off else disabled(self.settings) - {family})
        return self._save({"fonts.disabled": cur})

    def set_prefer(self, family, source):
        cur = dict(preferred(self.settings))
        cur[family] = source
        return self._save({"fonts.prefer": cur})

    def set_extra_dirs(self, dirs):
        return self._save({"fonts.extra_dirs": list(dirs)[:MAX_EXTRA_DIRS]})

    def _save(self, changes):
        if self.settings is None:
            return None
        saved = self.settings.save(changes)
        if saved.ok:
            self.changed.emit()
        return saved

    def add_files(self, paths):
        """「加入字型…」：複製進使用者字型資料夾（經設定模組；§3、FL-3）。回 ([加入的檔名], [(路徑, 原因)])。"""
        added, failed = [], []
        add = getattr(self.settings, "add_font", None) if self.settings is not None else None
        for p in paths:
            if add is None:
                failed.append((str(p), "unavailable"))
                continue
            ok, value = add(p)
            (added if ok else failed).append(value if ok else (str(p), value))
        return added, failed


_LIBRARY = None


def library(settings=None):
    """行程共用的那一個（第一次叫時給設定；之後給的不同就換上）。"""
    global _LIBRARY
    if _LIBRARY is None:
        _LIBRARY = Library(settings)
        _LIBRARY.rescan()
    elif settings is not None and _LIBRARY.settings is not settings:
        # 換了設定（正式程式一個行程只有一份；測試每項一份）：要掃的資料夾不同才重新掃描
        before = scan_dirs(_LIBRARY.settings)
        _LIBRARY.settings = settings
        if scan_dirs(settings) != before:
            _LIBRARY.rescan()
    return _LIBRARY

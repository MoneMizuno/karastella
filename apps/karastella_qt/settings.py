"""設定模組（sandbox-paths §7：Python 端只有這裡會寫程式設定資料夾；settings §2、§5、§6、§9）。

所有寫入都經核心（`karastella.ConfigStore`）：加鎖、重讀、只合併改動、暫存檔加改名。寫不進去時不丟例外給畫面，
回傳原因（診斷代碼），由畫面就地寫明（design/dialogs §9.2）。
"""

import json
from dataclasses import dataclass, field
from pathlib import Path

import karastella

NOT_WRITABLE = "settings.not_writable"


@dataclass
class Loaded:
    """`karastella.toml` 讀進來的樣子。state：ok、corrupt（設定畫面唯讀）、newer（不寫回）。"""

    state: str
    values: dict
    diagnostics: list = field(default_factory=list)

    def get(self, key, default=None):
        """「表格.鍵」。開放的表格（`[overlay]`、`[preview]`，settings §8）整張表是一個值，這裡照點往裡找
        （`overlay.player_offsets.fb2k`）。"""
        if key in self.values:
            return self.values[key]
        head, _, rest = key.partition(".")
        v = self.values.get(head)
        if not rest or not isinstance(v, dict):
            return default
        for part in rest.split("."):
            if not isinstance(v, dict) or part not in v:
                return default
            v = v[part]
        return v

    @property
    def writable(self):
        return self.state == "ok"


@dataclass
class Saved:
    """一次寫入的結果：ok 為 False 時 code 是診斷代碼（例：settings.not_writable）。"""

    ok: bool
    code: str = ""
    detail: str = ""


@dataclass
class RunStart:
    """寫「執行中」記號的結果（design/dialogs §3.2）。"""

    # 能不能偵測當機（記號寫不進去時為 False，畫面要寫明）
    detectable: bool
    # 上次是不是正常結束
    clean: bool = True
    # 上次的記號內容（pid、started_at、version），讀得懂時才有
    previous: dict | None = None
    code: str = ""


def _saved(fn, *args):
    try:
        fn(*args)
        return Saved(True)
    except karastella.SettingsNotSaved as e:
        code, detail = e.args if len(e.args) == 2 else (NOT_WRITABLE, str(e))
        return Saved(False, code, detail)


def _key(key):
    return json.dumps(key, ensure_ascii=False, sort_keys=True)


# Qt 自己的共用設定改寫到哪裡（None＝沒改；sandbox-paths §7 的具名例外）
_qt_settings_dir = None


def redirect_qt_settings(config_dir):
    """Qt 的檔案對話框關閉時會把最近的資料夾寫進 Qt 的共用設定（`QSettings(UserScope, "QtProject")`，原生格式）。
    只有 Linux 等 Unix 的原生格式是 INI 檔、改得了位置：改到程式設定資料夾的 `qt/` 底下（design/dialogs §1.1）。
    Windows（登錄檔）與 macOS（偏好設定 plist）改不了，
    回 None——那兩個平台不用 Qt 的檔案對話框（karastella_qt.filedlg）。實測：Windows 上 setDefaultFormat
    不影響 QFileDialog 用的那個建構式，照樣寫進登錄檔。"""
    global _qt_settings_dir
    import sys

    if not sys.platform.startswith("linux"):
        return None
    from PySide6.QtCore import QSettings

    d = Path(config_dir) / "qt"
    for fmt in (QSettings.Format.NativeFormat, QSettings.Format.IniFormat):
        for scope in (QSettings.Scope.UserScope, QSettings.Scope.SystemScope):
            QSettings.setPath(fmt, scope, str(d))
    _qt_settings_dir = d
    return d


def qt_settings_dir():
    """Qt 的共用設定被改到哪裡；None＝沒改（這時不能開 Qt 的檔案對話框）。"""
    return _qt_settings_dir


class Settings:
    """一個程式設定資料夾。只在主執行緒用。"""

    def __init__(self, path, default_location=False):
        # 改名後的設定搬移（docs/design/branding.md §4）：打開（會建立資料夾）之前做。`default_location`＝這是
        # 預設位置（Settings.default_path）：新的不在、舊的在時整個資料夾複製過來；其他（開發版、可攜版）
        # 只在資料夾裡把 kotonoha.toml 複製一份成 karastella.toml。結果由 migration_notice 提示一次。
        status, old, reason = karastella.ConfigStore.migrate_legacy(None if default_location else Path(path))
        self.migration = (status, None if old is None else Path(old), reason)
        self._store = karastella.ConfigStore.open(Path(path), True)
        redirect_qt_settings(self._store.path)
        # 設定世代：這個程式每寫一次 karastella.toml 加一（另一個程式寫入、通知重讀時也要加：invalidate）。
        # 常常要讀設定的地方（例：預覽每次重算）以它當快取的鍵，不必每次讀檔
        self.generation = 0

    def migration_notice(self):
        """設定搬移的提示（沒有搬就 None）；介面語言裝好之後再呼叫（句子要翻譯）。"""
        from karastella_qt.i18n import translate

        status, old, reason = self.migration
        if status == "copied":
            text = translate("Settings", "已將設定從舊的位置複製到新的位置。舊的資料夾仍保留：{0}").format(old)
            if reason:
                # 第三項是沒有複製的連結有幾個
                text += "\n" + translate("Settings", "其中 {0} 個項目是連結，未複製。").format(reason)
            return text
        if status == "failed":
            return translate("Settings", "無法從舊的位置複製設定（{0}）。目前使用新的設定；舊的資料夾沒有變更：{1}").format(reason, old)
        return None

    def invalidate(self):
        """設定檔被別的地方改過（例：桌面歌詞通知「設定已變更」）：讓快取失效。"""
        self.generation += 1

    @classmethod
    def default_path(cls):
        """這台電腦的程式設定資料夾（%LOCALAPPDATA%\\Karastella 等；可攜模式照標記）。"""
        p = karastella.ConfigStore.default_path()
        return None if p is None else Path(p)

    @property
    def path(self):
        return Path(self._store.path)

    @property
    def location_text(self):
        """設定存放位置（畫面上顯示）；可攜模式時標示。"""
        from karastella_qt.i18n import translate

        return translate("Options", "{0}（可攜模式）").format(self.path) if self._store.portable else str(self.path)

    @property
    def store(self):
        """核心的 `ConfigStore`：只交給要直接讀設定資料夾的核心呼叫（例：讀音自動推測的預覽查我的讀音表）。"""
        return self._store

    # ── karastella.toml（settings §3～§8）

    @staticmethod
    def defaults():
        """設定的預設值（settings §8）：{"表格.鍵": 值}；設定檔裡沒寫的鍵顯示這個。"""
        return json.loads(karastella.ConfigStore.defaults())

    @staticmethod
    def project_keys():
        """能被專案覆寫的鍵（settings §4）：["output.format", …]。"""
        return list(karastella.ConfigStore.project_keys())

    def load(self):
        state, values, diags = self._store.load_settings()
        return Loaded(state, json.loads(values), json.loads(diags))

    def save(self, changes):
        """`{"output.format": "srt", "editor.follow_playhead": None}`；None＝改回預設（刪掉那個鍵）。"""
        items = [(k.split("."), None if v is None else json.dumps(v, ensure_ascii=False)) for k, v in changes.items()]
        self.generation += 1
        return _saved(self._store.save_settings, items)

    # ── 使用者字型資料夾（docs/design/font-library.md §1、§3；FL-3）

    def fonts_dir(self):
        """設定資料夾裡的 `fonts/`（核心給；綁定還沒有時回 None，由呼叫端照設定檔的位置推）。"""
        fn = getattr(self._store, "fonts_dir", None)
        return Path(fn()) if fn is not None else None

    def add_font(self, src):
        """把一個字型檔複製進 `fonts/`（核心驗證、經設定資料夾的寫入能力）。回 (True, 新檔名) 或 (False, 原因代碼)。"""
        fn = getattr(self._store, "add_font", None)
        if fn is None:
            return False, "unavailable"
        try:
            return True, fn(Path(src))
        except (karastella.SettingsNotSaved, getattr(karastella, "SaveFailed", karastella.SettingsNotSaved)) as e:
            code = e.args[0] if e.args else NOT_WRITABLE
            # 核心不收的：第三項是為什麼（`too_large`、`too_many`、`unsupported`、`bad_font`）
            return False, e.args[2] if code == "font.rejected" and len(e.args) > 2 else code

    def profiles(self):
        """慣例 Profile：{名稱: {鍵: 值}}（`default` 是內建的、不列）。"""
        return json.loads(self._store.profiles())

    def sweep_temps(self, workdir, dirs):
        """在背景清掉上次寫到一半就中斷留下的暫存檔（sandbox-paths §3.2）；回那條執行緒。"""
        import threading

        t = threading.Thread(target=self._store.sweep_temps, args=(workdir, list(dirs)), name="sweep-temps", daemon=True)
        t.start()
        return t

    @staticmethod
    def read_profile_file(path):
        """匯入的 Profile 檔（驗證過、只取 Profile 的表）：{名稱: {鍵: 值}}；讀不到或太大時丟 OSError。"""
        return json.loads(karastella.ConfigStore.read_profile_file(Path(path)))

    def save_paths(self, changes):
        """鍵本身有「.」時用（例：`[shortcuts]` 的指令 ID）：`[(["shortcuts", "file.open"], ["Ctrl+O"]), …]`；None＝改回預設。"""
        items = [(list(path), None if v is None else json.dumps(v, ensure_ascii=False)) for path, v in changes]
        self.generation += 1
        return _saved(self._store.save_settings, items)

    @staticmethod
    def encode_paths(changes):
        """`save_paths` 的值先轉成核心要的樣子（畫面執行緒做；寫檔執行緒只呼叫 `write_items`）。"""
        return [(list(path), None if v is None else json.dumps(v, ensure_ascii=False)) for path, v in changes]

    def write_items(self, items):
        """桌面歌詞的寫檔執行緒用（`karastella_lyrics.writer`）：只寫檔、不動設定世代——寫完由畫面執行緒加。"""
        return _saved(self._store.save_settings, items)

    def reset_corrupt(self):
        """「改用預設值並把壞檔改名保留」；回傳 (Saved, 改名後的檔名)。"""
        try:
            return Saved(True), self._store.reset_corrupt_settings()
        except karastella.SettingsNotSaved as e:
            return Saved(False, *e.args), None

    def check_workdir(self, path, broad_confirmed=False):
        """選工作目錄之前的檢查（核心算；design/dialogs §3）。回 ok、missing、needs_confirm、read_only:… 等。"""
        return self._store.check_workdir(Path(path), broad_confirmed)

    # ── 記住的紀錄（settings §9.1）：kind 是 audio、lyrics、encoding

    def record(self, kind, key):
        v = self._store.record_get(kind, _key(key))
        return None if v is None else json.loads(v)

    def records(self, kind):
        """回 (筆的清單, 壞檔?, 診斷)。"""
        entries, corrupt, diags = self._store.records(kind)
        return json.loads(entries), corrupt, json.loads(diags)

    def remember(self, kind, key, value):
        return _saved(self._store.record_put, kind, _key(key), json.dumps(value, ensure_ascii=False))

    def forget(self, kind, key):
        return _saved(self._store.record_remove, kind, _key(key))

    def clear_records(self, kind):
        try:
            return Saved(True), self._store.records_clear(kind)
        except karastella.SettingsNotSaved as e:
            return Saved(False, *e.args), None

    # ── 我的讀音表（design/auto-reading §2.5；`dictionary/readings.json`）

    def readings(self):
        """回 (筆的清單, 壞檔?, 較新版本?, 診斷)；每筆 {surface, reading, how, songs, last}。"""
        entries, corrupt, newer, diags = self._store.readings()
        return json.loads(entries), corrupt, newer, json.loads(diags)

    @staticmethod
    def readings_check(surface, reading):
        """合格回 None，不合回原因代碼（bad_surface、empty、not_kana、same_as_surface、too_long）。"""
        return karastella.ConfigStore.readings_check(surface, reading)

    def readings_learn(self, surface, reading, how, song=None):
        """回 (Saved, 套用前那一筆〔復原用；原本沒有＝None〕)。"""
        try:
            return Saved(True), self._store.readings_learn(surface, reading, how, song)
        except karastella.SettingsNotSaved as e:
            return Saved(False, *e.args), None

    def readings_restore(self, surface, reading, before):
        return _saved(self._store.readings_restore, surface, reading, before)

    def readings_add(self, surface, reading):
        """回 (Saved, 新加了?)；False＝已經有同一組。"""
        try:
            return Saved(True), self._store.readings_add(surface, reading)
        except karastella.SettingsNotSaved as e:
            return Saved(False, *e.args), False

    def readings_replace(self, surface, old, new):
        """回 (Saved, 改到了?)；False＝那一筆已經不在了。"""
        try:
            return Saved(True), self._store.readings_replace(surface, old, new)
        except karastella.SettingsNotSaved as e:
            return Saved(False, *e.args), False

    def readings_remove(self, surface, reading):
        return _saved(self._store.readings_remove, surface, reading)

    def readings_clear(self):
        try:
            return Saved(True), self._store.readings_clear()
        except karastella.SettingsNotSaved as e:
            return Saved(False, *e.args), None

    def readings_export_tsv(self):
        return self._store.readings_export_tsv()

    @staticmethod
    def readings_read_tsv(path):
        """讀要匯入的 TSV（外部檔）：回 ([(寫法, 讀音), …], 不合的行號)；讀不到或太大時丟 OSError(代碼)。"""
        rows, bad = karastella.ConfigStore.readings_read_tsv(Path(path))
        return [tuple(r) for r in json.loads(rows)], list(bad)

    def readings_preview_import(self, rows):
        return self._store.readings_preview_import(json.dumps([list(r) for r in rows], ensure_ascii=False))

    def readings_import(self, rows):
        """回 (Saved, (新增, 已有, 滿了略過))。"""
        try:
            return Saved(True), self._store.readings_import(json.dumps([list(r) for r in rows], ensure_ascii=False))
        except karastella.SettingsNotSaved as e:
            return Saved(False, *e.args), (0, 0, 0)

    # ── 介面狀態（settings §9.2）

    def ui_state(self):
        """回 (內容, 改名保留的壞檔或 None, 診斷)；壞檔時內容是空的（回到內建配置並告知）。"""
        state, kept, diags = self._store.ui_state_load()
        return json.loads(state), kept, json.loads(diags)

    def save_ui_state(self, state):
        return _saved(self._store.ui_state_save, json.dumps(state, ensure_ascii=False))

    # ── 執行中記號（design/dialogs §3.2）：要在確認沒有別的執行個體之後才呼叫

    def start_running(self, app, version):
        try:
            clean, previous = self._store.mark_running(app, version)
        except karastella.SettingsNotSaved as e:
            return RunStart(False, code=e.args[0] if e.args else NOT_WRITABLE)
        return RunStart(True, clean, None if previous is None else json.loads(previous))

    def temporary_switches(self, crashed):
        """暫時的進階開關（settings §8.16；Studio 啟動時叫一次）：off、on、expired_time、expired_crashes。"""
        fn = getattr(self._store, "temporary_switches", None)
        return fn(bool(crashed)) if fn is not None else "off"

    def finish_running(self, app):
        return _saved(self._store.clear_running, app)

    # ── 自動存檔的待決清單

    def pending_autosaves(self):
        entries, diags = self._store.pending()
        return [{"path": p, "session_id": s, "added_at": t} for p, s, t in entries], json.loads(diags)

    def add_pending_autosave(self, path, session_id):
        return _saved(self._store.pending_add, str(path), session_id)

    def remove_pending_autosave(self, path):
        return _saved(self._store.pending_remove, str(path))

    # ── 用過的主機（docs/spec/project-format.md §2）

    def host_used(self, path):
        """使用者自己開了 `path`、或指定了它當音檔：在別台主機上時記住那台主機。"""
        return _saved(self._store.host_used, str(path))

    def may_look(self, path, file=None):
        """檔案 `file` 裡寫的 `path` 可不可以直接去看。在使用者沒有用過的主機上時不行：檔案可能是別人給的，看了就會連過去。"""
        return self._store.may_look(str(path), None if file is None else str(file))

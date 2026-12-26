"""歌詞探索、讀檔與重讀（lyrics-ui §5）。

- 換曲時照四層找（核心的 `karastella.discover`，歌詞資料夾只查索引），第一個候選就讀（同 Studio 的開檔：偵測、外掛、
  記住的編碼、辨識設定、這首記住的設定）。找與讀都在背景執行緒；換了曲，舊的結果丟掉（序號）。
- 依音檔記住的選擇（`records/audio.json`，§5.6）：記住的歌詞檔排第一；不存在了就照一般順序找、提示一次。
- 重讀：監看歌詞檔所在的資料夾與工作目錄（「寫暫存檔再改名」也看得到）；去抖動 300 ms 後重找——工作目錄出現順位
  更高的新檔就換、同一個檔改了就重讀。讀之前與讀完各取一次大小與修改時間，不一樣就再等；新版比舊版少很多行、
  最後一行又不完整時延後再讀一次。讀失敗保留舊版。
"""

import json
import os
from dataclasses import dataclass, field
from pathlib import Path

import karastella
from karastella_qt import jobs
from PySide6.QtCore import QFileSystemWatcher, QObject, QTimer, Signal

LAYERS = ("workdir", "sidecar", "folder", "embedded")
# 暫定，PV-77
DEBOUNCE_MS = 300
STABLE_TRIES = 3
SHRINK = 0.5


@dataclass
class Result:
    # ok、not_found、failed（讀不起來）、too_large（整首超過顯示的上限另外由 presenter 判斷）
    status: str
    song: dict
    candidates: list = field(default_factory=list)
    candidate: dict | None = None
    session: object = None
    # 讀檔失敗：OpenFailed 的（種類, 代碼, args）
    failure: tuple | None = None
    # 讀檔的問題數（錯誤與警告，不含編碼的提示）
    problems: int = 0
    # 這首沒有檔名可比對（網址、CUE 分軌）：只用演唱者與曲名找歌詞資料夾
    no_filename: bool = False
    # 記住的歌詞檔不在了
    remembered_missing: bool = False
    # 重讀的結果（不是換曲）
    reload: bool = False
    # 讀的時候的大小與修改時間（重讀用）
    stamp: tuple | None = None
    rows: int = 0


def audio_key(song):
    """`records/audio.json` 的鍵（§5.6）：有本機檔名時照路徑（＋分軌），沒有時照演唱者與曲名。"""
    path = song.get("path")
    if path and not path.lower().startswith(("http://", "https://")) and "://" not in path:
        key = {"path": os.path.normcase(os.path.normpath(path))}
        if song.get("subsong") is not None:
            key["subsong"] = int(song["subsong"])
        return key
    return {"artist": song.get("artist") or "", "title": song.get("title") or ""}


def _stamp(path):
    try:
        st = os.stat(path)
    except OSError:
        return None
    return (st.st_size, st.st_mtime_ns)


def _ends_cleanly(path):
    try:
        with open(path, "rb") as f:
            f.seek(-1, os.SEEK_END)
            return f.read(1) in (b"\n", b"\r")
    except OSError:
        return True


def _problems(session):
    reads, _rec, _notes = session.diagnostics_json()
    return sum(
        1
        for d in json.loads(reads)
        if d.get("severity") in ("error", "warning") and not str(d.get("code", "")).startswith("text.encoding_")
    )


class Finder(QObject):
    """找到、讀好就發 `loaded(Result)`；重讀失敗發 `reload_failed(Result)`（保留舊版）。"""

    loaded = Signal(object)
    reload_failed = Signal(object)
    index_ready = Signal(object)

    def __init__(self, settings, plugins=None, config_dir=None, workdir=None, parent=None):
        super().__init__(parent)
        self.settings = settings
        self.plugins = plugins
        self.config_dir = config_dir
        self.workdir = workdir
        self.index = None
        self.song = None
        self.current = None
        self._seq = 0
        self._busy = False
        self._again = False
        self._watch = QFileSystemWatcher(self)
        self._watch.directoryChanged.connect(self._changed)
        self._watch.fileChanged.connect(self._changed)
        self._debounce = QTimer(self)
        self._debounce.setSingleShot(True)
        self._debounce.setInterval(DEBOUNCE_MS)
        self._debounce.timeout.connect(self._refresh)

    # ── 設定

    def _get(self, key, default):
        # 桌面歌詞給了自己的讀法（含設定畫面上還沒按確定的值）時用它
        conf = getattr(self, "conf", None)
        if conf is not None:
            v = conf(key)
            return default if v is None else v
        if self.settings is None:
            return default
        v = self.settings.load().get(key)
        return default if v is None else v

    def order(self):
        o = self._get("discovery.order", list(LAYERS))
        return [x for x in o if x in LAYERS] if isinstance(o, list) else list(LAYERS)

    def folders(self):
        out = []
        for f in self._get("discovery.lyric_folders", []) or []:
            if isinstance(f, dict) and isinstance(f.get("path"), str):
                out.append((f["path"], bool(f.get("recursive", False))))
        return out

    def plugin_exts(self):
        return list(self.plugins.read_extensions()) if self.plugins is not None else []

    def rebuild_index(self):
        """歌詞資料夾的索引（啟動時、重新搜尋時；背景）。"""
        folders, exts = self.folders(), self.plugin_exts()

        def done(idx):
            self.index = idx
            self.index_ready.emit(idx)

        jobs.run(lambda: karastella.LyricsIndex(folders, exts), done, lambda e: self.index_ready.emit(None))

    # ── 換曲

    def find(self, song):
        """換曲（或重新搜尋）：找、讀。`song`：now_playing 的欄位。"""
        self.song = dict(song)
        self.current = None
        self._watch_off()
        self._start(reload=False)

    def research(self):
        """重新搜尋歌詞：重建索引再找。"""
        self.rebuild_index()
        if self.song is not None:
            self.find(self.song)

    def _start(self, reload):
        if self._busy:
            # 正在找：做完再照最新的狀態做一次
            self._again = True
            self._seq += 1
            return
        self._seq += 1
        seq = self._seq
        song = dict(self.song)
        args = self._snapshot()
        previous = self.current if reload else None
        self._busy = True
        jobs.run(
            lambda: self._work(song, args, previous),
            lambda r: self._done(seq, r),
            lambda e: self._done(seq, Result("failed", song, failure=("io", "io.failed", str(e)), reload=reload)),
        )

    def _snapshot(self):
        remembered = None
        if self.settings is not None and self.song is not None:
            rec = self.settings.record("audio", audio_key(self.song))
            if isinstance(rec, dict) and isinstance(rec.get("lyrics"), dict):
                remembered = rec["lyrics"]
        wd = self.workdir() if callable(self.workdir) else self.workdir
        return {
            "order": self.order(),
            "fuzzy": bool(self._get("discovery.fuzzy_match", True)),
            "workdir": str(wd) if wd is not None else None,
            "exts": self.plugin_exts(),
            "index": self.index,
            "remembered": remembered,
            "config_dir": None if self.config_dir is None else str(self.config_dir),
        }

    # 背景執行緒：不碰 Qt 的物件
    def _work(self, song, a, previous):
        # 路徑一律換成字串（核心回 pathlib.Path；Qt 的檔案監看只收字串）
        cands = [
            {**c, "path": None if c.get("path") is None else str(c["path"]), "audio": None if c.get("audio") is None else str(c["audio"])}
            for c in karastella.discover(song, a["order"], a["fuzzy"], a["workdir"], a["exts"], a["index"])
        ]
        no_filename = not kotonoha_local(song)
        missing = False
        rem = a["remembered"]
        if rem:
            p = rem.get("path")
            if rem.get("layer") == "embedded" and not p:
                hit = [c for c in cands if c["layer"] == "embedded"]
            else:
                hit = [c for c in cands if c.get("path") and p and os.path.normcase(c["path"]) == os.path.normcase(p)]
                if not hit and p and os.path.isfile(p):
                    hit = [{"layer": rem.get("layer", "folder"), "path": p, "audio": None, "fuzzy": False}]
                missing = not hit and bool(p)
            cands = hit + [c for c in cands if c not in hit]
        if not cands:
            return Result("not_found", song, cands, no_filename=no_filename, remembered_missing=missing)
        c = cands[0]
        r = self._open(song, c, a)
        r.candidates, r.no_filename, r.remembered_missing = cands, no_filename, missing
        if previous is not None:
            r.reload = True
            # 同一個檔、沒有改：不用重讀
            if (
                previous.candidate is not None
                and previous.candidate.get("path") == c.get("path")
                and previous.stamp is not None
                and previous.stamp == r.stamp
                and r.status == "ok"
            ):
                r.status = "unchanged"
            elif r.status == "ok" and previous.rows and r.rows < previous.rows * SHRINK and c.get("path") and not _ends_cleanly(c["path"]):
                # 新版短了很多、最後一行不完整：可能還在寫，延後再讀一次
                import time

                time.sleep(0.5)
                r2 = self._open(song, c, a)
                r2.candidates, r2.reload = cands, True
                return r2
        return r

    def _open(self, song, c, a):
        open_args = {
            "config_dir": a["config_dir"],
            "workdir": a["workdir"],
            "plugins": self.plugins,
            "records": True,
        }
        try:
            if c["layer"] == "embedded":
                audio = c.get("audio") or song.get("path")
                got = karastella.embedded_lyrics(audio)
                if got is None:
                    return Result("not_found", song, candidate=c)
                data, _lang = got
                s = karastella.Session.open(audio, data=data, **open_args)
                return Result("ok", song, candidate=c, session=s, problems=_problems(s), rows=s.row_count())
            path = c["path"]
            for _ in range(STABLE_TRIES):
                before = _stamp(path)
                s = karastella.Session.open(path, **open_args)
                after = _stamp(path)
                if before == after:
                    return Result("ok", song, candidate=c, session=s, problems=_problems(s), stamp=after, rows=s.row_count())
                # 讀的期間被改了：稍等再讀
                import time

                time.sleep(DEBOUNCE_MS / 1000)
            return Result("ok", song, candidate=c, session=s, problems=_problems(s), stamp=_stamp(path), rows=s.row_count())
        except karastella.OpenFailed as e:
            kind, code, args = (list(e.args) + ["", "", "{}"])[:3]
            return Result("failed", song, candidate=c, failure=(kind, code, args))

    def _done(self, seq, r):
        self._busy = False
        again, self._again = self._again, False
        if again:
            # 讀的期間又有要求（換曲、檔案變了）：還是同一首就先用剛讀好的這份（不白讀一次），
            # 再照最新的狀態重讀——沒變的話重讀回 unchanged、畫面不動；換了歌才丟掉
            if r.song == self.song:
                self._apply(r)
            self._start(reload=self.current is not None)
            return
        if seq != self._seq:
            return
        self._apply(r)

    def _apply(self, r):
        if r.status == "unchanged":
            self._watch_on(r)
            return
        if r.reload and r.status != "ok":
            # 重讀失敗：保留舊版
            self.reload_failed.emit(r)
            self._watch_on(self.current)
            return
        self.current = r if r.status == "ok" else None
        self._watch_on(r)
        self.loaded.emit(r)

    # ── 重讀

    def _watch_off(self):
        for lst in (self._watch.directories(), self._watch.files()):
            if lst:
                self._watch.removePaths(lst)

    def _watch_on(self, r):
        self._watch_off()
        dirs = []
        wd = self.workdir() if callable(self.workdir) else self.workdir
        if wd is not None and Path(wd).is_dir():
            dirs.append(str(wd))
        if r is not None and r.candidate is not None and r.candidate.get("path"):
            parent = str(Path(r.candidate["path"]).parent)
            if parent not in dirs:
                dirs.append(parent)
            self._watch.addPath(r.candidate["path"])
        if dirs:
            self._watch.addPaths(dirs)

    def _changed(self, _path):
        if self.song is not None:
            self._debounce.start()

    def _refresh(self):
        if self.song is not None:
            self._start(reload=self.current is not None)

    def remember_choice(self, candidate):
        """改選歌詞：記住這首用哪一份（§5.6）。"""
        if self.settings is None or self.song is None:
            return None
        key = audio_key(self.song)
        rec = self.settings.record("audio", key) or {}
        rec["lyrics"] = {"layer": candidate["layer"], **({"path": candidate["path"]} if candidate.get("path") else {})}
        return self.settings.remember("audio", key, rec)


def kotonoha_local(song):
    """這首有本機檔名可以比對（第 1、2 層用得到）。分軌（CUE 等）、網址都沒有。"""
    p = song.get("path")
    if not isinstance(p, str) or not p or song.get("subsong"):
        return False
    # 和核心的歌詞探索同一份規則（Windows 的磁碟與網路路徑；其他平台 / 開頭；PV-93）
    return karastella.local_path(p) is not None

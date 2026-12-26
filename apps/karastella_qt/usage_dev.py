"""開發用的使用計數器的實作（只在 alpha 的發行物裡放，PV-122）。入口是 `usage.py`。

- 只記次數：指令 ID（選單、快捷鍵、右鍵共用同一個 QAction）、對話框的物件名稱、記錄檔裡警告與錯誤的代碼、
  打點的次數。日期只到「天」。**不記歌詞文字、檔名、路徑、曲名**——這裡收到的都是程式自己定的 ID。
- 存在設定資料夾的介面狀態（settings §9.2）裡：鍵 `dev_usage_<程式>`；每 60 秒有變動才寫一次，結束時再寫一次。
  只經設定模組寫（sandbox：設定資料夾只有設定模組可寫）。不連網路。
- 作用的條件：同一個資料夾裡有 `channel.txt` 且內容是 `alpha`。這個檔只有 `tools/release.py` 在 alpha 的發行物裡放；
  開發樹與測試沒有它＝不作用。beta 以後的發行物閘門看到這個模組就不產出（tools/release.py）。
"""

import datetime

FORMAT = 1
KEEP_DAYS = 120  # 只留最近 120 天
FLUSH_MS = 60_000

class Counter:
    def __init__(self, app, settings, version, today=None):
        self.app = app
        self.settings = settings
        self.version = version
        self._today = today or (lambda: datetime.date.today().isoformat())
        self.data = self._load()
        self.dirty = False

    @property
    def key(self):
        return f"dev_usage_{self.app}"

    def _load(self):
        if self.settings is None:
            return self._empty()
        state, _kept, _diags = self.settings.ui_state()
        d = state.get(self.key) if isinstance(state, dict) else None
        if not isinstance(d, dict) or d.get("format") != FORMAT or not isinstance(d.get("days"), dict):
            return self._empty()
        return d

    def _empty(self):
        return {"format": FORMAT, "app": self.app, "days": {}}

    def bump(self, key, n=1):
        days = self.data["days"]
        day = days.setdefault(self._today(), {})
        day[key] = day.get(key, 0) + n
        self.dirty = True

    def flush(self):
        """有變動才寫；寫不進去就留著下次再試。回傳有沒有寫成功。"""
        if not self.dirty or self.settings is None:
            return False
        days = self.data["days"]
        for old in sorted(days)[:-KEEP_DAYS]:
            del days[old]
        self.data["version"] = self.version
        state, _kept, _diags = self.settings.ui_state()
        state = dict(state) if isinstance(state, dict) else {}
        state[self.key] = self.data
        saved = self.settings.save_ui_state(state)
        if saved.ok:
            self.dirty = False
        return saved.ok

    def reset(self):
        self.data = self._empty()
        self.dirty = True
        self.flush()

    def totals(self):
        out = {}
        for day in self.data["days"].values():
            for k, v in day.items():
                out[k] = out.get(k, 0) + v
        return dict(sorted(out.items(), key=lambda kv: (-kv[1], kv[0])))


def install(app_name, app, settings, registry, logger=None, version=""):
    """掛上指令、對話框、記錄檔的計數，定時寫回。回傳 Counter（作用的條件由 `usage.install` 判斷）。"""
    from PySide6.QtCore import QEvent, QObject, QTimer
    from PySide6.QtWidgets import QDialog

    c = Counter(app_name, settings, version)
    for cid in registry.ids():
        registry.action(cid).triggered.connect(lambda _checked=False, i=cid: c.bump(f"cmd:{i}"))

    class _Dialogs(QObject):
        def eventFilter(self, obj, ev):
            if ev.type() == QEvent.Type.Show and isinstance(obj, QDialog):
                c.bump(f"dialog:{obj.objectName() or type(obj).__name__}")
            return False

    c._filter = _Dialogs(app)
    app.installEventFilter(c._filter)
    if logger is not None:
        write = logger.write

        def counted(d):
            if isinstance(d, dict) and d.get("severity") in ("warning", "error"):
                c.bump(f"log.{d['severity']}:{d.get('code', '')}")
            return write(d)

        logger.write = counted
    c._timer = QTimer(app)
    c._timer.setInterval(FLUSH_MS)
    c._timer.timeout.connect(c.flush)
    c._timer.start()
    app.aboutToQuit.connect(c.flush)
    return c

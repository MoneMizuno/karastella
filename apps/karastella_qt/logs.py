"""記錄檔（diagnostics §1.6；settings §8.10）：寫在工作目錄的 `logs/<程式>.log`，經核心。

- `[logging] studio`（或 lyrics）關掉、還沒有工作目錄、工作目錄不能用時不寫。
- 寫不進去時只提示一次（`log.write_failed`；lyrics-ui §5），錯誤仍留在記憶體（最近 200 則）。
"""

import json
from collections import deque

import karastella

KEEP_IN_MEMORY = 200


def diagnostic(severity, code, message, **args):
    """組一則執行期記錄（diagnostics 的結構，沒有 `at`）。"""
    return {"severity": severity, "code": code, "message": message, "args": args}


class Logger:
    def __init__(self, app, on_failed=None):
        self.app = app
        self._file = None
        self._failed_once = False
        self._on_failed = on_failed
        self.recent = deque(maxlen=KEEP_IN_MEMORY)

    @property
    def folder(self):
        return None if self._file is None else self._file.folder

    def reopen(self, settings, wd):
        """依設定與工作目錄重開（啟動時、變更工作目錄或記錄檔設定之後）。"""
        self.close()
        loaded = settings.load() if settings is not None else None
        enabled = loaded.get(f"logging.{self.app}", True) if loaded is not None else False
        if not enabled or wd is None or not wd.usable:
            return
        max_mb = loaded.get("logging.max_mb", 10)
        keep = loaded.get("logging.keep_files", 5)
        try:
            self._file = karastella.LogFile(wd.path, self.app, max_mb, keep)
        except OSError as e:
            self._fail(e)

    def write(self, d):
        self.recent.append(d)
        if self._file is None:
            return
        try:
            self._file.write(json.dumps(d, ensure_ascii=False))
        except OSError as e:
            self._fail(e)

    def event(self, severity, code, message, **args):
        self.write(diagnostic(severity, code, message, **args))

    def _fail(self, e):
        self._file = None
        if not self._failed_once:
            self._failed_once = True
            detail = e.args[1] if len(e.args) > 1 else str(e)
            self.recent.append(diagnostic("warning", "log.write_failed", detail))
            if self._on_failed is not None:
                self._on_failed(detail)

    def close(self):
        if self._file is not None:
            try:
                self._file.flush()
            except OSError as e:
                self._fail(e)
        self._file = None

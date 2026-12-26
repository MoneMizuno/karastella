"""讀音自動推測的辭典（design/auto-reading §2.6）：第一次用到時在背景載入（核對雜湊、組辭典，約 60 MB），
整個行程共用一份。

- 位置：環境變數 `KARASTELLA_DICTIONARY` → 程式資料夾的 `dictionary/`（正式版）→ 開發版是工作區的
  `target/dictionary/`（`cargo xtask dict` 建）。開發版沒有程式資料夾，核心回的是 `python.exe` 所在的資料夾，
  所以要看裡面真的有辭典（`SHA256SUMS`）才算。
- `request(on_ready, on_failed)`：載好了馬上回；載入中排隊、只載一次；失敗過的下次要時重新載。
  失敗回 `(代碼, 細節)`：`missing`、`broken`、`cancelled`（核心的 `DictionaryFailed`）。畫面上一律說
  「辭典檔損壞或不完整，請重新安裝 {app}」（取消除外），細節進記錄檔——文字由用的那一方決定。
"""

import os
from pathlib import Path

import karastella

from karastella_qt import jobs

DICT_ENV = "KARASTELLA_DICTIONARY"


def dictionary_dir():
    env = os.environ.get(DICT_ENV)
    if env:
        return Path(env)
    dev = Path(__file__).resolve().parents[2] / "target" / "dictionary"
    pd = karastella.program_dir()
    own = Path(pd) / "dictionary" if pd is not None else dev
    if (own / "SHA256SUMS").is_file() or not (dev / "SHA256SUMS").is_file():
        return own
    return dev


class Dictionary:
    def __init__(self, path=None):
        self.path = path
        self.engine = None
        self.error = None
        self._job = None
        self._waiting = []

    @property
    def loading(self):
        return self._job is not None

    def progress(self):
        """0～1；沒在載也還沒載好＝0。"""
        if self.engine is not None:
            return 1.0
        return self._job.progress() if self._job is not None else 0.0

    def request(self, on_ready, on_failed):
        if self.engine is not None:
            on_ready(self.engine)
            return
        self._waiting.append((on_ready, on_failed))
        if self._job is not None:
            return
        job = karastella.ReadingEngineLoad(str(self.path or dictionary_dir()))
        self._job = job
        jobs.run(job.run, self._done, self._failed)

    def cancel(self):
        if self._job is not None:
            self._job.cancel()

    def _take(self):
        self._job = None
        waiting, self._waiting = self._waiting, []
        return waiting

    def _done(self, engine):
        self.engine = engine
        self.error = None
        for ok, _bad in self._take():
            ok(engine)

    def _failed(self, err):
        code, detail = "broken", str(err)
        if isinstance(err, karastella.DictionaryFailed) and len(err.args) == 2:
            code, detail = err.args
        self.error = (code, detail)
        for _ok, bad in self._take():
            bad(code, detail)


_shared = None


def shared():
    """這個行程共用的那一份。"""
    global _shared
    if _shared is None:
        _shared = Dictionary()
    return _shared

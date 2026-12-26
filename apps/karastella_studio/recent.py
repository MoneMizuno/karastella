"""檔案 ▸ 最近開啟（studio-ui §2.2；settings §9.2：介面狀態 `state/ui.json` 的 `recent`，最多 20 個）。

- 開檔成功、存檔（含另存）之後，把那個檔放到清單最前面（同一個檔只留一次；Windows 上不分大小寫）。
- 選單打開時才填內容：`&1`～`&9`、`1&0` 之後不帶助記符；檔名的 `&` 寫成 `&&`（studio-ui §1.6 的動態選單規則）；
  完整路徑放在提示。最後是「清除清單」。沒有的時候一列停用的「（沒有）」。
- 選了不存在的檔：狀態列寫明，並從清單拿掉。
- 沒有設定模組時（測試）只記在這次執行裡。
"""

import os
from pathlib import Path

from karastella_qt import plain
from karastella_qt.i18n import translate
from karastella_qt.texts import file_label, visible_bidi
from PySide6.QtCore import QObject
from PySide6.QtGui import QAction

LIMIT = 20


def same_path(a, b):
    return os.path.normcase(os.path.normpath(str(a))) == os.path.normcase(os.path.normpath(str(b)))


class Recent(QObject):
    def __init__(self, win, document, menu, settings=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.menu = menu
        self.settings = settings
        self._memory = []
        if menu is not None:
            menu.aboutToShow.connect(self.fill)
        document.sessionChanged.connect(self._opened)
        document.saved.connect(self._opened)

    # ------------------------------------------------------------------ 清單

    def paths(self):
        if self.settings is None:
            return list(self._memory)
        state, _kept, _diags = self.settings.ui_state()
        items = state.get("recent") if isinstance(state, dict) else None
        return [p for p in items if isinstance(p, str) and p][:LIMIT] if isinstance(items, list) else []

    def _store(self, items):
        items = items[:LIMIT]
        if self.settings is None:
            self._memory = items
            return
        state, _kept, _diags = self.settings.ui_state()
        state = dict(state) if isinstance(state, dict) else {}
        state["recent"] = items
        saved = self.settings.save_ui_state(state)
        if not saved.ok:
            self.win.statusBar().showMessage(translate("Recent", "最近開啟的清單未能儲存（{0}）。").format(saved.code), 5000)

    def add(self, path):
        p = str(path)
        self._store([p] + [x for x in self.paths() if not same_path(x, p)])

    def remove(self, path):
        self._store([x for x in self.paths() if not same_path(x, path)])

    def clear(self):
        self._store([])
        self.win.statusBar().showMessage(translate("Recent", "已清除最近開啟的清單。"), 4000)

    def _opened(self):
        s = self.doc.session
        if s is not None and s.path is not None and Path(s.path).exists():
            self.add(s.path)

    # ------------------------------------------------------------------ 選單

    def fill(self):
        m = self.menu
        m.clear()
        items = self.paths()
        if not items:
            a = QAction(translate("Recent", "（沒有）"), m)
            a.setObjectName("file.recent.none")
            a.setEnabled(False)
            m.addAction(a)
        for i, p in enumerate(items, 1):
            name = file_label(p).replace("&", "&&")
            text = f"&{i} {name}" if i < 10 else (f"1&0 {name}" if i == 10 else f"{i} {name}")
            a = QAction(text, m)
            a.setObjectName(f"file.recent.{i}")
            a.setToolTip(plain.tip(visible_bidi(p)))
            a.setStatusTip(visible_bidi(p))
            a.triggered.connect(lambda _c=False, path=p: self.open(path))
            m.addAction(a)
        m.addSeparator()
        c = QAction(translate("Recent", "清除清單(&C)"), m)
        c.setObjectName("file.recent.clear")
        c.setEnabled(bool(items))
        c.triggered.connect(self.clear)
        m.addAction(c)

    def open(self, path):
        if not Path(path).exists():
            self.remove(path)
            self.win.statusBar().showMessage(translate("Recent", "找不到 {0}，已從清單移除。").format(path), 6000)
            return
        self.doc.open_path(Path(path))

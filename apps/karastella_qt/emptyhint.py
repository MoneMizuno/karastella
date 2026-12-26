"""清單、表格沒有資料時的灰字（studio-ui §1.7）：即使理論上不會空，也要有空狀態，不要只剩表頭。和新版的 `KEmpty` 同一個樣子。

建立清單時包一層就好：`self.tree = hinted(QTreeWidget())`；沒給字時寫「（無資料）」。清單有列（含自己寫的說明列）時不顯示。
"""

from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QPalette
from PySide6.QtWidgets import QLabel

from karastella_qt.i18n import translate

MARGIN = 8


class EmptyHint(QLabel):
    """疊在清單內容區中間的一行灰字；滑鼠穿過去（右鍵選單、拖放照舊由清單收）。"""

    def __init__(self, view, text):
        super().__init__(text, view.viewport())
        self.setObjectName("emptyHint")
        self.setTextFormat(Qt.TextFormat.PlainText)
        self.setWordWrap(True)
        self.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.setForegroundRole(QPalette.ColorRole.PlaceholderText)
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
        self._view = view
        view.viewport().installEventFilter(self)
        model = view.model()
        for signal in (model.rowsInserted, model.rowsRemoved, model.modelReset, model.layoutChanged):
            signal.connect(self.sync)
        self.sync()

    def sync(self, *_a):
        empty = self._view.model().rowCount() == 0
        if empty:
            self._place()
        self.setVisible(empty)

    def _place(self):
        self.setGeometry(self._view.viewport().rect().adjusted(MARGIN, MARGIN, -MARGIN, -MARGIN))

    def eventFilter(self, _watched, e):
        if e.type() == QEvent.Type.Resize:
            self._place()
        return False


def hinted(view, text=None):
    """給清單加上空狀態的灰字，回傳同一個清單。模型要先設好（`QTreeWidget` 這一類自己就有）。"""
    view.empty_hint = EmptyHint(view, text or translate("Options", "（無資料）"))
    return view

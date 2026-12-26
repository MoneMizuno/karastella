"""說明 ▸ 授權與第三方聲明（design/dialogs §10；tech-stack §5）。

- 資料是建置時產生的 `licenses/licenses.json`（tools/third_party.py；開發版在 `target/studio/licenses/`，`cargo xtask studio`
  產生）：本程式、Rust 相依（各套件附的授權檔原文）、Python 執行環境、Qt for Python。
- 左邊清單（名稱、版本、授權），右邊是那一項的授權全文；可以複製。套件沒附授權檔時照實寫明，請看它的原始碼庫。
- Qt for Python 照 LGPLv3 使用：以資料夾形式發佈，這些程式庫可以替換；原始碼的取得方式寫在那一項。LGPLv3／GPLv3 全文
  在建置時從 `tools/licenses/gnu/` 收錄（官方原文，一字不改）。
- 對話框怎麼顯示可以換掉（測試用 `Licenses.run`）。
"""

import json
from pathlib import Path

from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction, QGuiApplication
from PySide6.QtWidgets import QHBoxLayout, QLabel, QListWidget, QListWidgetItem, QMenu, QPlainTextEdit, QPushButton, QSplitter, QVBoxLayout


def load(folder):
    """讀 `licenses.json`；沒有或看不懂時 None。"""
    if folder is None:
        return None
    p = Path(folder) / "licenses.json"
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return data if isinstance(data, dict) and data.get("v") == 1 and isinstance(data.get("entries"), list) else None


class LicensesDialog(Dialog):
    def __init__(self, parent, data):
        super().__init__(parent)
        self.data = data
        self.setObjectName("dialog.licenses")
        self.setWindowTitle(translate("Licenses", "授權與第三方聲明"))
        col = QVBoxLayout(self)
        head = QLabel(
            translate(
                "Licenses",
                "{app} 以 MIT 或 Apache-2.0 授權。Qt for Python（PySide6）依 LGPLv3 使用：程式以資料夾形式發佈，"
                "可替換為您自行建置的版本；原始碼的取得方式記載於該項目中。",
            )
        )
        head.setWordWrap(True)
        head.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(head)
        split = QSplitter()
        self.list = hinted(QListWidget())
        self.list.setObjectName("licenses.list")
        self.text = QPlainTextEdit()
        self.text.setObjectName("licenses.text")
        self.text.setReadOnly(True)
        self.text.setLineWrapMode(QPlainTextEdit.LineWrapMode.WidgetWidth)
        for w in (self.list, self.text):
            w.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
            w.customContextMenuRequested.connect(lambda pos, w=w: self.build_context_menu().exec(w.mapToGlobal(pos)))
        split.addWidget(self.list)
        split.addWidget(self.text)
        split.setStretchFactor(1, 3)
        col.addWidget(split, 1)
        row = QHBoxLayout()
        row.addStretch(1)
        copy = QPushButton(translate("Licenses", "複製(&C)"))
        copy.setObjectName("licenses.copy")
        copy.setAutoDefault(False)
        copy.clicked.connect(self.copy)
        close = QPushButton(translate("Licenses", "關閉"))
        close.setObjectName("licenses.close")
        close.clicked.connect(self.accept)
        row.addWidget(copy)
        row.addWidget(close)
        col.addLayout(row)
        if data is None:
            self.list.setEnabled(False)
            self.text.setPlainText(translate("Licenses", "授權清單尚未產生（開發版：請在工作區執行 cargo xtask studio）。"))
        else:
            for i, e in enumerate(data["entries"]):
                label = translate("Licenses", "{0} {1} — {2}").format(e.get("name", ""), e.get("version", ""), e.get("license", "") or "?").replace("  —", " —")
                item = QListWidgetItem(label)
                item.setData(Qt.ItemDataRole.UserRole, i)
                self.list.addItem(item)
            self.list.currentRowChanged.connect(self.show_entry)
            self.list.setCurrentRow(0)
        self.resize(900, 600)

    def entry_text(self, i):
        e = self.data["entries"][i]
        texts = self.data.get("texts", {})
        lines = [f"{e.get('name', '')} {e.get('version', '')}".strip(), translate("Licenses", "授權：{0}").format(e.get("license", "") or "?")]
        if e.get("source"):
            lines.append(translate("Licenses", "原始碼：{0}").format(e["source"]))
        note = e.get("note", "")
        if e.get("kind") == "self":
            lines.append(translate("Licenses", "本程式（核心、Studio、桌面歌詞）。"))
        elif note in ("lgpl", "lgpl_missing"):
            lines.append(
                translate(
                    "Licenses",
                    "依 LGPLv3 使用：以資料夾形式發佈，可將此程式庫替換為您自行建置的版本。對應版本的原始碼可從上方的網址取得。",
                )
            )
            if note == "lgpl_missing":
                lines.append(translate("Licenses", "LGPLv3 與 GPLv3 的全文待附（正式發佈前從官方取得後收錄）。"))
        lines.append("")
        files = e.get("texts", [])
        if not files and e.get("kind") == "rust":
            lines.append(translate("Licenses", "這個套件沒有附授權檔；授權全文請看它的原始碼庫。"))
        for f in files:
            lines.append(f"──── {f.get('file', '')} ────")
            lines.append(texts.get(f.get("text", ""), ""))
            lines.append("")
        return "\n".join(lines)

    def show_entry(self, row):
        if row >= 0:
            self.text.setPlainText(self.entry_text(row))

    def copy(self):
        QGuiApplication.clipboard().setText(self.text.toPlainText())

    def build_context_menu(self):
        menu = QMenu(self)
        a = QAction(translate("Licenses", "複製(&C)"), menu)
        a.setObjectName("licenses.menu.copy")
        a.triggered.connect(self.copy)
        menu.addAction(a)
        return menu


class Licenses(QObject):
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, registry):
        super().__init__(win)
        self.win = win
        registry.action("help.licenses").triggered.connect(self.open)

    def folder(self):
        base = getattr(self.win, "program_dir", None)
        return None if base is None else Path(base) / "licenses"

    def open(self):
        return self.run(LicensesDialog(self.win, load(self.folder())))

"""控制面板（design/lyrics-ui §4）：沒有系統匣時、再次啟動時、L1 的「顯示控制面板」打開的小視窗，提供和 L1 同一組操作。

- 按鈕都接到 L1 的同一組 `QAction`（文字、勾選、停用跟著動作）；「更多(O) ▾」彈出整份 L1；空白處按右鍵也是 L1。
- 上面三行是狀態（來源、歌曲、歌詞）與本首微調；系統匣的提示同一份（`Lyrics.status_lines`）。
- 關閉＝收起來（桌面歌詞照常執行）；這次執行第一次按關閉時說明怎麼找回、怎麼結束（PV-89）。
- 字級與時間微調的按鈕用短標籤（−、+、−100…），不設助記符，免得和上面的項目撞字母。
"""

from karastella_qt import plain
from karastella_qt.i18n import translate
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QHBoxLayout, QLabel, QMenu, QPushButton, QVBoxLayout, QWidget


class Panel(QWidget):
    def __init__(self, lyrics):
        super().__init__(None, Qt.WindowType.Window)
        self.lyr = lyrics
        self.setObjectName("lyrics.panel")
        self.setWindowTitle(translate("LyricsPanel", "桌面歌詞"))
        self.auto_opened = False
        self._explained = False
        col = QVBoxLayout(self)
        self.lines = QLabel()
        self.lines.setObjectName("panel.status")
        self.lines.setTextFormat(Qt.TextFormat.PlainText)
        self.lines.setWordWrap(True)
        col.addWidget(self.lines)
        reg = lyrics.reg
        self.buttons = {}

        def bind(id, text=None):
            a = reg.action(id)
            b = QPushButton(text if text is not None else a.text())
            b.setObjectName(f"panel.{id}")
            b.setAutoDefault(False)
            b.setCheckable(a.isCheckable())
            b.setChecked(a.isChecked())
            b.setEnabled(a.isEnabled())
            if text is not None:
                b.setAccessibleName(a.text().replace("&", ""))
            b.clicked.connect(lambda _c=False, a=a: a.trigger())
            a.changed.connect(lambda b=b, a=a: (b.setEnabled(a.isEnabled()), b.setChecked(a.isChecked())))
            if a.isCheckable():
                a.toggled.connect(b.setChecked)
            self.buttons[id] = b
            return b

        def row(*widgets):
            r = QHBoxLayout()
            for w in widgets:
                r.addWidget(w)
            r.addStretch(1)
            col.addLayout(r)

        row(bind("lyrics.visible"), bind("lyrics.interactive"))
        size = QLabel(translate("LyricsPanel", "字級"))
        self.adjust = QLabel()
        self.adjust.setObjectName("panel.adjust")
        row(size, bind("lyrics.fontSize.out", "−"), bind("lyrics.fontSize.in", "+"), bind("lyrics.fontSize.reset", translate("LyricsPanel", "重設")), self.adjust)
        row(
            QLabel(translate("LyricsPanel", "時間微調")),
            bind("lyrics.adjust.minus100", "−100"), bind("lyrics.adjust.minus10", "−10"),
            bind("lyrics.adjust.plus10", "+10"), bind("lyrics.adjust.plus100", "+100"),
            bind("lyrics.adjust.reset", translate("LyricsPanel", "歸零")),
        )
        row(bind("lyrics.research"), bind("lyrics.choose"), bind("lyrics.openInEditor"))
        more = QPushButton(translate("LyricsPanel", "更多(&O) ▾"))
        more.setObjectName("panel.more")
        more.setAutoDefault(False)
        more.clicked.connect(lambda: self.popup_l1(more.mapToGlobal(more.rect().bottomLeft())))
        quit_b = bind("lyrics.quit")
        r = QHBoxLayout()
        r.addWidget(more)
        r.addWidget(bind("lyrics.settings"))
        r.addStretch(1)
        r.addWidget(quit_b)
        col.addLayout(r)
        self.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.customContextMenuRequested.connect(lambda pos: self.popup_l1(self.mapToGlobal(pos)))
        self.refresh()

    def l1_menu(self):
        """整份 L1（同一組動作；動態子選單照目前的狀態填）。"""
        from karastella_qt.commands import fill_menu

        from karastella_lyrics import menus
        from karastella_lyrics.app import DYNAMIC_MENUS

        m = QMenu(self)
        subs = {}
        fill_menu(m, menus.l1(translate), self.lyr.reg, dynamic=DYNAMIC_MENUS, menus=subs)
        self.lyr._fill_dynamic(subs)
        return m

    def popup_l1(self, pos):
        m = self.l1_menu()
        m.popup(pos)
        return m

    def refresh(self):
        """狀態三行與本首微調（系統匣的提示同一份）。"""
        self.lines.setText("\n".join(self.lyr.status_lines()))
        ms = self.lyr.adjust_ms
        self.adjust.setText(translate("LyricsPanel", "微調 {0} ms").format(f"{ms:+d}"))

    def showEvent(self, e):
        self.lyr.reg.action("lyrics.panel").setEnabled(False)
        self.refresh()
        super().showEvent(e)

    def hideEvent(self, e):
        self.lyr.reg.action("lyrics.panel").setEnabled(True)
        super().hideEvent(e)

    def closeEvent(self, e):
        # 關閉＝收起來；這次執行第一次說明怎麼找回、怎麼結束。沒有系統匣時，你收起來的不再自動打開
        e.ignore()
        self.hide()
        self.lyr._panel_dismissed = True
        if not self._explained and self.lyr.explain_panel_close:
            self._explained = True
            plain.information(
                None,
                translate("LyricsPanel", "桌面歌詞"),
                translate("LyricsPanel", "控制面板已隱藏，桌面歌詞仍在執行中。若要再次顯示，請重新啟動桌面歌詞，或按一下系統匣圖示的「顯示控制面板」。若要結束，請按一下「結束桌面歌詞」。"),
            )

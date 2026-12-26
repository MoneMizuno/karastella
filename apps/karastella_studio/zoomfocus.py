"""放大／縮小／重設跟著焦點（studio-ergonomics §0 第 1 點）。

Ctrl+=（Ctrl++）、Ctrl+-、Ctrl+0 只登錄在 `view.zoom.in/out/reset` 這三個指令上，執行時看有焦點的是哪一區，
轉給那一區自己的指令：

- 時間軸（含縮放列）：放大、縮小、整首符合視窗（`view.timeline.*`）。
- 即時預覽（Tab 移到預覽外框時；點預覽不拿焦點，打點鍵照舊送到歌詞表或時間軸）：預覽字級（`view.preview.fontSize.*`）。
- 歌詞表、文字面板、翻譯面板：文字大小（`view.textSize.*`）。
- 其他地方（屬性面板、選單列…）：照以前的習慣作用在時間軸。

各區自己的選單項目照留、不另綁快捷鍵：同一個視窗裡同一組鍵登錄在兩個 QAction 上，Qt 會判成模稜兩可、全部不觸發。
"""

from PySide6.QtWidgets import QApplication

# 區 → (放大, 縮小, 重設) 的指令
TARGETS = {
    "timeline": ("view.timeline.in", "view.timeline.out", "view.timeline.fit"),
    "preview": ("view.preview.fontSize.in", "view.preview.fontSize.out", "view.preview.fontSize.reset"),
    "text": ("view.textSize.in", "view.textSize.out", "view.textSize.reset"),
}


class ZoomFocus:
    def __init__(self, win, registry):
        self.win = win
        self.reg = registry
        for i, cid in enumerate(("view.zoom.in", "view.zoom.out", "view.zoom.reset")):
            registry.action(cid).triggered.connect(lambda _c=False, n=i: self.run(n))

    def area(self, widget=None):
        """有焦點的元件屬於哪一區：timeline／preview／text（找不到時 timeline）。"""
        w = widget if widget is not None else QApplication.focusWidget()
        win = self.win
        roots = []
        tl = getattr(win, "timeline", None)
        if tl is not None:
            roots.append((tl, "timeline"))
        pv = getattr(win, "preview", None)
        if pv is not None and getattr(pv, "panel", None) is not None:
            roots.append((pv.panel, "preview"))
        doc = getattr(win, "document", None)
        if doc is not None and getattr(doc, "table", None) is not None:
            roots.append((doc.table, "text"))
        tp = getattr(win, "textpanel", None)
        if tp is not None:
            roots.append((tp.editor, "text"))
        tr = getattr(win, "translation_panel", None)
        if tr is not None:
            roots.append((tr.table, "text"))
        while w is not None:
            for root, name in roots:
                if w is root:
                    return name
            w = w.parentWidget()
        return "timeline"

    def run(self, which):
        cid = TARGETS[self.area()][which]
        if cid in self.reg.ids():
            self.reg.action(cid).trigger()

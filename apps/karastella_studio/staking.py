"""打樁模式（另一個獨立的模式，Ctrl+Shift+T，有自己的游標）。

- 游標：(軌, 行, 列〔"text" 原文／"reading" 讀音〕, 第幾個單位, 在第幾個字之前)。歌詞表在那個字前面畫一條直線。
- 按鍵（只在歌詞表有焦點時）：← → 移一個字（跨單位）、↑ ↓ 換行、Tab 換原文／讀音、打點鍵（F／J）或 Enter 在游標前面
  打樁（已經有就拿掉）、Esc 離開。Space 照常播放／暫停（邊聽邊打）。
- 原文：在單位的中間打樁＝分割單位；在單位的開頭（和前一個單位的交界）＝和前一個單位合併（照切分的規則，會丟時間時先預覽）。
- 讀音：核心 `toggle_reading_stake`——還沒分段的讀音記成樁（只存在專案檔；打點照樁切）；已經分段的讀音在段中間＝切開、
  在交界＝合併。
- 打點模式（Ctrl+T）和打樁模式一鍵來回：進一個就離開另一個，游標留在同一行。
"""

import karastella
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, QObject, Qt

from karastella_studio.tapping import is_tap_key

ACTION = "tag.stakeMode"


class Staking(QObject):
    def __init__(self, win, document, registry, editing, tapping, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.tapping = tapping
        self.segmenting = segmenting
        self.active = False
        # (軌, 行, 列, 單位, 字)
        self.cursor = None
        registry.action(ACTION).triggered.connect(self.toggle)
        registry.action("tag.tapMode").toggled.connect(lambda on: self.exit() if on and self.active else None)
        document.sessionChanged.connect(self.exit)
        document.table.installEventFilter(self)

    # ------------------------------------------------------------------ 進出

    def toggle(self):
        if self.active:
            self.exit()
        else:
            self.enter()

    def enter(self):
        s = self.doc.session
        if s is None or s.row_count() == 0:
            self.reg.action(ACTION).setChecked(False)
            self._say(translate("Staking", "沒有歌詞可以打樁。"))
            return
        if self.tapping is not None and self.tapping.active:
            # 一鍵來回：離開打點模式，游標留在同一行
            self.tapping.exit_mode()
        if not self.doc.settle():
            self.reg.action(ACTION).setChecked(False)
            return
        sel = s.selection
        if sel is None:
            r = s.rows(0, 1)[0]
            sel = (r[1], r[2], "head")
        row, unit, c = self._from_station(sel)
        if self.segmenting is not None:
            self.segmenting.apply_piece_rules()
        self.active = True
        self.reg.action(ACTION).setChecked(True)
        self._place(sel[0], sel[1], row, unit, c)
        self.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)

    def _from_station(self, sel):
        """選取（打點游標）→ 打樁游標的（列, 單位, 字）：單位那一格的開頭；照全假名打點的站落在那個假名前面
        （換模式不跳位置）。"""
        station = sel[2]
        if isinstance(station, int):
            return "text", station, 0
        if isinstance(station, tuple) and station[0] == "kana":
            got = self.doc.session.kana_stations(sel[0], sel[1])
            k = station[1]
            if got and 0 <= k < len(got[0]) and got[0][k][0] is not None:
                w = got[0][k][0]
                before = sum(len(text) for ww, text, _t, _u in got[0][:k] if ww == w)
                units = self._units(sel[0], sel[1])
                row = "reading" if 0 <= w < len(units) and units[w][4] else "text"
                return row, w, before
        return "text", 0, 0

    def _tap_station(self, cur, target):
        """打樁游標 → 打點游標要停的站：行頭；逐字是那個單位；照全假名打點是游標那個字所在的那一站。"""
        track, line, row, unit, c = cur
        if target == "line":
            return "head"
        if target == "kana":
            got = self.doc.session.kana_stations(track, line)
            units = self._units(track, line)
            plain = row == "reading" or not (0 <= unit < len(units) and units[unit][4])
            first, off = None, 0
            for k, (w, text, _t, _u) in enumerate(got[0] if got else []):
                if w != unit:
                    continue
                if first is None:
                    first = k
                    if not plain:
                        break
                if off + len(text) > c:
                    return ("kana", k)
                off += len(text)
            if first is not None:
                return ("kana", first)
        return unit

    def back_to_tap(self, target):
        """離開打樁、進打點模式並換成 `target`（打點模式進不去時——例：沒有音訊——留在打樁）。打點游標落在打樁游標
        所在的那個字。"""
        if self.tapping is None:
            return
        cur = self.cursor
        self.exit()
        self.tapping.enter_mode()
        if self.tapping.active:
            self.tapping.set_target(target)
            if cur is not None:
                self.tapping.click(cur[0], cur[1], self._tap_station(cur, target))
        else:
            self.enter()

    def exit(self):
        if not self.active:
            return
        self.active = False
        self.cursor = None
        self.reg.action(ACTION).setChecked(False)
        self.doc.table.model_.set_stake_cursor(None)
        self._say(translate("Staking", "離開打樁模式。"))

    # ------------------------------------------------------------------ 游標

    def _units(self, track, line):
        s = self.doc.session
        r = s.row_of(track, line)
        if r is None:
            return []
        return s.rows(r, r + 1)[0][7]

    def _place(self, track, line, row, unit, c):
        units = self._units(track, line)
        if not units:
            self.cursor = (track, line, "text", 0, 0)
        else:
            unit = max(0, min(unit, len(units) - 1))
            if row == "reading" and not units[unit][4]:
                row = "text"
            n = len(self._text_of(units, row, unit))
            self.cursor = (track, line, row, unit, max(0, min(c, max(0, n - 1))))
        self.doc.table.model_.set_stake_cursor(self.cursor)
        r = self.doc.session.row_of(track, line)
        if r is not None:
            self.doc.table.reveal(r, self.cursor[3] if self.cursor is not None else "head")
        self._hint()

    @staticmethod
    def _text_of(units, row, unit):
        u = units[unit]
        return (u[4] or "") if row == "reading" else u[1]

    def move(self, step):
        track, line, row, unit, c = self.cursor
        units = self._units(track, line)
        if not units:
            return
        c += step
        while True:
            n = len(self._text_of(units, row, unit))
            if 0 <= c < n:
                break
            nxt = unit + (1 if c >= n else -1)
            # 讀音列只走有讀音的單位
            while row == "reading" and 0 <= nxt < len(units) and not units[nxt][4]:
                nxt += 1 if c >= n else -1
            if not 0 <= nxt < len(units):
                c = max(0, min(c, n - 1))
                break
            if c >= n:
                c, unit = 0, nxt
            else:
                unit = nxt
                c = len(self._text_of(units, row, unit)) - 1
        self._place(track, line, row, unit, c)

    def line(self, step):
        track, line, row, unit, _c = self.cursor
        s = self.doc.session
        r = s.row_of(track, line)
        if r is None:
            return
        k = r + step
        while 0 <= k < s.row_count():
            row_v = s.rows(k, k + 1)[0]
            if row_v[0] != "reading" and row_v[7]:
                self._place(row_v[1], row_v[2], row, min(unit, len(row_v[7]) - 1), 0)
                return
            k += step

    def toggle_row(self):
        track, line, row, unit, _c = self.cursor
        units = self._units(track, line)
        if row == "text":
            # 換到讀音：這個單位沒有讀音時找最近一個有讀音的
            order = sorted(range(len(units)), key=lambda k: abs(k - unit))
            have = [k for k in order if units[k][4]]
            if not have:
                self._say(translate("Staking", "這一行沒有讀音。"))
                return
            self._place(track, line, "reading", have[0], 0)
        else:
            self._place(track, line, "text", unit, 0)

    # ------------------------------------------------------------------ 打樁

    def stake(self):
        track, line, row, unit, c = self.cursor
        s = self.doc.session
        units = self._units(track, line)
        if row == "reading":
            if c == 0:
                self._say(translate("Staking", "讀音的第一個字之前不需打樁。"))
                return
            try:
                cs, kind, lost = s.toggle_reading_stake(track, line, unit, 0, c)
            except karastella.EditRefused as e:
                self._say(translate("Staking", "此處無法打樁（{0}）。").format(e.args[0] if e.args else ""))
                return
            self.editing._apply(cs)
            self._place(track, line, row, unit, c)
            self._say(
                {
                    "added": translate("Staking", "讀音打了一根樁（只存在專案檔）。"),
                    "removed": translate("Staking", "已移除此樁。"),
                    "split": translate("Staking", "讀音的這一段切成兩段。"),
                    "merged": translate("Staking", "已與前一段合併（已移除後一段的時間，可按 Ctrl+Z 復原）。")
                    if lost
                    else translate("Staking", "已與前一段合併。"),
                }[kind]
            )
            return
        # 原文
        if c == 0:
            if unit == 0:
                self._say(translate("Staking", "行的開頭不需打樁。"))
                return
            prev_len = len(units[unit - 1][1])
            with self.editing.keep_selection():
                s.select(track, line, unit)
                self.segmenting.simple("merge_prev")
            self._place(track, line, "text", unit - 1, prev_len)
            return
        text = units[unit][1]
        cut = len(text[:c].encode("utf-8"))
        with self.editing.keep_selection():
            s.select(track, line, unit)
            self.segmenting.simple("split", at=[cut])
        self._place(track, line, "text", unit + 1, 0)

    # ------------------------------------------------------------------ 按鍵

    def eventFilter(self, obj, e):
        if not self.active or obj is not self.doc.table:
            return False
        t = e.type()
        if t not in (QEvent.Type.ShortcutOverride, QEvent.Type.KeyPress):
            return False
        key, mods = e.key(), e.modifiers() & ~Qt.KeyboardModifier.KeypadModifier
        plain = mods == Qt.KeyboardModifier.NoModifier
        handled = plain and key in (
            Qt.Key.Key_Left,
            Qt.Key.Key_Right,
            Qt.Key.Key_Up,
            Qt.Key.Key_Down,
            Qt.Key.Key_Tab,
            Qt.Key.Key_Return,
            Qt.Key.Key_Enter,
            Qt.Key.Key_Escape,
        )
        tap = is_tap_key(e)
        targets = {Qt.Key.Key_1: "line", Qt.Key.Key_2: "word", Qt.Key.Key_3: "reading", Qt.Key.Key_4: "kana"}
        back = plain and key in targets
        # Ctrl+T：回到打點模式（原來的打點對象），游標接在同一個字
        to_tap = mods == Qt.KeyboardModifier.ControlModifier and key == Qt.Key.Key_T and self.tapping is not None
        if not (handled or tap or back or to_tap):
            return False
        e.accept()
        if t == QEvent.Type.ShortcutOverride:
            return True
        if to_tap:
            self.back_to_tap(self.tapping.target)
            return True
        if back:
            # 1～4：回到打點模式的那一種對象（打點對象 5「樁」的另一頭）
            self.back_to_tap(targets[key])
            return True
        if tap or key in (Qt.Key.Key_Return, Qt.Key.Key_Enter):
            if not e.isAutoRepeat():
                self.stake()
        elif key == Qt.Key.Key_Left:
            self.move(-1)
        elif key == Qt.Key.Key_Right:
            self.move(1)
        elif key == Qt.Key.Key_Up:
            self.line(-1)
        elif key == Qt.Key.Key_Down:
            self.line(1)
        elif key == Qt.Key.Key_Tab:
            self.toggle_row()
        elif key == Qt.Key.Key_Escape:
            self.exit()
        return True

    # ------------------------------------------------------------------ 狀態列

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def _hint(self):
        self._say(
            translate(
                "Staking",
                "先打樁再蓋：← → 移動一個字、Tab 切換原文／讀音、F／J 或 Enter 在游標前打樁（再按一次即移除）、Esc 離開；Ctrl+T 或 1～4 返回打點（游標停在同一個字）。",
            )
        )

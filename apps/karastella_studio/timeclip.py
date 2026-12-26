"""複製時間、特殊貼上（只貼時間）（定稿：docs/design/time-clipboard.md）。

- 編輯 ▸ 複製時間（Ctrl+Shift+C）：選取範圍（沒有範圍時：選在單位上＝那一站；選在行頭、行尾＝那一整行）的時間記在
  這份文件的工作狀態（核心 `Session.copy_times`；不進系統剪貼簿、不存檔）。
- 編輯 ▸ 特殊貼上（只貼時間）…（Ctrl+Shift+V）：對話框選貼法（照相同的字／照順序）與平移方式（對齊選取的字、
  每一行對齊目標行原本的行頭、平移到播放頭、照原本的時間），按「試算…」開影響預覽，一步復原。
  兩組選項記住上次（同一次執行，PV-475）。
- 一個字都沒對上時不開預覽，直接說明並附「照順序貼」。
- 只複製了一站時不開對話框：照順序直接寫到選取的那一站，狀態列說明（PV-472）。
- 打點模式中按 Ctrl+Shift+V＝打點貼上：按下那一刻的有效時間＝複製來的第一個時間點，貼法照上次選的，直接寫（PV-471；
  時間由 `Tapping.heard_ms` 在按鍵的第一個動作讀）。
- 歌詞表的右鍵（行、單位、多選）也有。
"""

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QObject, Qt
from PySide6.QtWidgets import (
    QButtonGroup,
    QDialog,
    QDialogButtonBox,
    QGroupBox,
    QLabel,
    QMessageBox,
    QRadioButton,
    QVBoxLayout,
)

from karastella_studio.impact import MODIFIED, SKIPPED, ImpactPreview

IDS = ("edit.copyTimes", "edit.pasteTimes")
HOWS = ("same", "order")
MODES = ("target", "perline", "playhead", "original")
# 貼法與平移方式記住上次（同一次執行；PV-475）。打點貼上的貼法也照這裡（PV-471）。
LAST = {"how": "same", "mode": "target"}


def refusal_text(why):
    return {
        "no_selection": translate("TimeClip", "先選一段（單位或幾行）。"),
        "no_times_to_copy": translate("TimeClip", "選到的地方沒有任何時間可以複製。"),
        "no_time_clip": translate("TimeClip", "尚未複製時間：請先選取一段，再使用「編輯 ▸ 複製時間」（Ctrl+Shift+C）。"),
        "no_target_time": translate("TimeClip", "目標的第一個字沒有時間：請改用「平移到播放頭」，或先為該字打點。"),
        "negative_after_shift": translate("TimeClip", "平移後會早於 0 或晚於歌曲長度，貼不上。"),
        "paste_times_nomatch": translate("TimeClip", "沒有相同的字可以貼。"),
        "paste_times_segments": translate("TimeClip", "複製來的段數和目標選的段數不同。"),
        "paste_times_unchanged": translate("TimeClip", "無法對應任何一個字，或貼上後沒有變化。"),
        "stale_plan": translate("TimeClip", "文件已變更，請重新執行。"),
        "read_only": translate("TimeClip", "此文件僅供檢視，無法修改。"),
    }.get(why, why)


def _why(e):
    return e.args[0] if e.args else ""


def station_text(session, sel):
    """選取的那一站的名稱與它現在的時間：(「行頭」／「行尾」／「〈字〉」的開始, 毫秒或 None)；沒有選取時 (None, None)。"""
    if sel is None:
        return None, None
    _track, line, st = sel
    r = session.row_of_line(line)
    row = session.rows(r, r + 1)[0] if r is not None else None
    if st == "head":
        return translate("TimeClip", "行頭"), (row[5] if row else None)
    if st == "end":
        return translate("TimeClip", "行尾"), (row[10] if row else None)
    units = row[7] if row else []
    if isinstance(st, int) and 0 <= st < len(units):
        return translate("TimeClip", "「{0}」的開始").format(units[st][1]), units[st][2]
    return None, None


class ModeDialog(Dialog):
    """特殊貼上：貼法（照相同的字／照順序）與平移方式；預設照上次選的（沒有音訊時不能選播放頭）。"""

    def __init__(self, parent, info, target, playhead_ms, last=None):
        super().__init__(parent)
        last = last or LAST
        self.setObjectName("dialog.pasteTimes")
        self.setWindowTitle(translate("TimeClip", "特殊貼上（只貼時間）"))
        lay = QVBoxLayout(self)
        head = translate("TimeClip", "已複製 {0} 行、{1} 個單位的時間。").format(info["lines"], info["units"])
        if info.get("segments", 1) > 1:
            head += translate("TimeClip", "（{0} 段，逐段貼到選取的各段）").format(info["segments"])
        lay.addWidget(QLabel(head))

        how_box = QGroupBox(translate("TimeClip", "貼法"))
        how_lay = QVBoxLayout(how_box)
        self.how_group = QButtonGroup(self)
        how_texts = {
            "same": translate("TimeClip", "依相同的字(&W)：僅貼上相同的字，不同的字不變更"),
            "order": translate("TimeClip", "依順序(&Q)：不比對文字，逐站對應（行頭、每個字的開始、行尾）"),
        }
        self.how_buttons = {}
        for k in HOWS:
            b = QRadioButton(how_texts[k])
            b.setObjectName(f"pasteTimes.how.{k}")
            self.how_group.addButton(b)
            self.how_buttons[k] = b
            how_lay.addWidget(b)
        lay.addWidget(how_box)

        mode_box = QGroupBox(translate("TimeClip", "平移"))
        mode_lay = QVBoxLayout(mode_box)
        self.group = QButtonGroup(self)
        name, at = target
        texts = {
            "target": translate("TimeClip", "對齊選取的字原本的時間(&T)"),
            "perline": translate("TimeClip", "每一行對齊目標行原本的行頭(&L)"),
            "playhead": translate("TimeClip", "平移到播放頭(&P)"),
            "original": translate("TimeClip", "依原本的時間(&O)"),
        }
        notes = {
            "target": translate("TimeClip", "選取：{0} {1}").format(name, time_text(at) or translate("TimeClip", "（沒有時間）")) if name else "",
            "perline": translate("TimeClip", "沒有時間的行依上一行"),
            "playhead": time_text(playhead_ms) if playhead_ms is not None else translate("TimeClip", "（沒有載入音訊）"),
            "original": "",
        }
        self.buttons = {}
        for k in MODES:
            text = texts[k] + ("　　" + notes[k] if notes[k] else "")
            b = QRadioButton(text)
            b.setObjectName(f"pasteTimes.{k}")
            self.group.addButton(b)
            self.buttons[k] = b
            mode_lay.addWidget(b)
        lay.addWidget(mode_box)
        self.buttons["playhead"].setEnabled(playhead_ms is not None)

        mode = last.get("mode", "target")
        if not self.buttons.get(mode, self.buttons["target"]).isEnabled():
            mode = "target"
        self.buttons.get(mode, self.buttons["target"]).setChecked(True)
        self.how_buttons.get(last.get("how", "same"), self.how_buttons["same"]).setChecked(True)

        box = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        # 按了不直接寫：先開影響預覽（dialogs §1 的「試算→套用」）
        box.button(QDialogButtonBox.StandardButton.Ok).setText(translate("TimeClip", "試算…"))
        box.accepted.connect(self.accept)
        box.rejected.connect(self.reject)
        lay.addWidget(box)

    def mode(self):
        return next((k for k, b in self.buttons.items() if b.isChecked()), "target")

    def how(self):
        return next((k for k, b in self.how_buttons.items() if b.isChecked()), "same")


class TimeClipboard(QObject):
    def __init__(self, win, document, registry, editing, transport, segmenting):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.transport = transport
        self.segmenting = segmenting
        surfaces = [document.table]
        timeline = getattr(win, "timeline", None)
        if timeline is not None:
            surfaces.append(timeline.view)
        for cid in IDS:
            registry.surface(cid, *surfaces)
        registry.action("edit.copyTimes").triggered.connect(self.copy)
        registry.action("edit.pasteTimes").triggered.connect(self.paste)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        tapping = getattr(win, "tapping", None)
        if tapping is not None:
            tapping.pasteHeard.connect(self.tap_paste)
        document.sessionChanged.connect(self.update_enabled)
        self.update_enabled()

    def update_enabled(self):
        has = self.doc.session is not None
        tapping = self.reg.action("tag.tapMode").isChecked()
        self.reg.action("edit.copyTimes").setEnabled(has)
        # 打點中選單的特殊貼上停用：那時候同一個鍵是打點貼上（由打點模式在按鍵的第一個動作讀時間，PV-471）
        self.reg.action("edit.pasteTimes").setEnabled(has and not tapping)

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def copy(self):
        s = self.doc.session
        if s is None:
            return
        try:
            n = s.copy_times()
        except karastella.EditRefused as e:
            self._say(refusal_text(_why(e)))
            return
        self._say(translate("TimeClip", "已複製 {0} 個單位的時間；請選取目標的第一個字，再使用「特殊貼上」（Ctrl+Shift+V）。").format(n))

    @staticmethod
    def run(dlg):
        """對話框怎麼顯示可以換掉（測試用）。"""
        return dlg.exec()

    @staticmethod
    def ask(box):
        """一個字都沒對上時的說明：回傳按了「照順序貼」沒有（測試可以換掉）。"""
        box.exec()
        return box.clickedButton() is box.property("orderButton")

    def _playhead(self):
        return int(self.transport.position_ms()) if getattr(self.transport, "player", None) is not None else None

    def paste(self):
        s = self.doc.session
        if s is None:
            return
        info = s.time_clip_info(8)
        if info is None:
            self._say(refusal_text("no_time_clip"))
            return
        if info["single"]:
            self._paste_single(s)
            return
        playhead = self._playhead()
        dlg = ModeDialog(self.win, info, station_text(s, s.selection), playhead)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        how, mode = dlg.how(), dlg.mode()
        LAST.update(how=how, mode=mode)
        self._plan_and_preview(s, info, how, mode, playhead if mode == "playhead" else None)

    def _plan(self, s, mode, playhead, how):
        """試算（晚於歌曲長度的站不寫：先告訴核心音檔多長；§4）。"""
        data = getattr(getattr(self.win, "transport", None), "data", None)
        s.set_audio_length(int(data.duration_ms) if data is not None else None)
        return s.paste_times_plan(mode, playhead, how)

    def _plan_and_preview(self, s, info, how, mode, playhead):
        try:
            p = self._plan(s, mode, playhead, how)
        except karastella.EditRefused as e:
            why = _why(e)
            if why == "paste_times_nomatch" and how == "same":
                if self._offer_order(s, info):
                    self._plan_and_preview(s, info, "order", mode, playhead)
                return
            self._say(refusal_text(why))
            return
        labels = []
        rows = []
        for (line, text, matched, unmatched), (_delta, inherited, skipped, carried) in zip(p["items"], p["line_info"]):
            r = s.row_of_line(line)
            label = str(s.rows(r, r + 1)[0][3]) if r is not None else "?"
            labels.append((label, inherited))
            notes = []
            if inherited:
                notes.append(translate("TimeClip", "依上一行（此行沒有時間）"))
            if unmatched:
                notes.append(translate("TimeClip", "未對上：{0}").format("、".join(unmatched)))
            if skipped:
                notes.append(translate("TimeClip", "略過 {0} 站（早於 0 或會逆序）").format(skipped))
            if carried:
                notes.append(translate("TimeClip", "隨開始平移 {0} 個結束或讀音的時間").format(carried))
            rows.append(
                {
                    "line": label,
                    "where": text or "—",
                    "before": "—",
                    "after": translate("TimeClip", "貼了 {0} 個").format(matched),
                    # 一個都沒貼的行：「略過」，不寫「修改」
                    "result": MODIFIED if matched else SKIPPED,
                    "lost": "—",
                    "choice": "；".join(notes) if notes else translate("TimeClip", "全部對上"),
                }
            )
        dlg2 = ImpactPreview(self.win, translate("TimeClip", "特殊貼上（只貼時間）"))
        dlg2.setObjectName("dialog.pasteTimesPreview")
        dlg2.set_rows(rows, self._summary(p, how, mode, labels), 0, count=p["matched"])
        if self.segmenting.run(dlg2) != QDialog.DialogCode.Accepted:
            return
        self._commit(s, p["revision"])

    def _summary(self, p, how, mode, labels):
        how_text = {"same": translate("TimeClip", "依相同的字"), "order": translate("TimeClip", "依順序")}[how]
        mode_text = {
            "target": translate("TimeClip", "對齊選取的字"),
            "perline": translate("TimeClip", "每一行對齊目標行原本的行頭"),
            "playhead": translate("TimeClip", "平移到播放頭"),
            "original": translate("TimeClip", "依原本的時間"),
        }[mode]
        lo, hi = p["delta_range"]
        shift = f"{lo:+d} ms" if lo == hi else f"{lo:+d}～{hi:+d} ms"
        inherited = [lab for lab, inh in labels if inh]
        if inherited:
            shift += translate("TimeClip", "；第 {0} 行依上一行").format("、".join(inherited))
        line1 = translate("TimeClip", "貼法：{0}　平移：{1}（{2}）").format(how_text, mode_text, shift)
        line2 = translate("TimeClip", "已貼上 {0} 個、未對上 {1} 個（列於右側）；平移後早於 0、晚於歌曲長度或會造成時間逆序的不寫入。").format(
            p["matched"], p["clip_unmatched"]
        )
        if p["skipped"]:
            line2 += translate("TimeClip", "略過 {0} 站。").format(p["skipped"])
        # 複製來沒有、原本就有的時間也動了：一定要寫出來
        if p["carried"]:
            line2 += translate("TimeClip", "原有的 {0} 個結束或讀音的時間隨開始平移。").format(p["carried"])
        return line1 + "\n" + line2

    def _offer_order(self, s, info):
        """一個字都沒對上：說明複製來的與目標的開頭，問要不要照順序貼。"""
        name, _at = station_text(s, s.selection)
        sel = s.selection
        target = ""
        if sel is not None:
            r = s.row_of_line(sel[1])
            if r is not None:
                row = s.rows(r, r + 1)[0]
                text = "".join(u[1] for u in row[7])[:8]
                target = translate("TimeClip", "第 {0} 行「{1}…」").format(row[3], text)
        m = QMessageBox(self.win)
        m.setTextFormat(Qt.TextFormat.PlainText)
        m.setObjectName("dialog.pasteTimesNoMatch")
        m.setWindowTitle(translate("TimeClip", "特殊貼上（只貼時間）"))
        m.setIcon(QMessageBox.Icon.Information)
        m.setText(refusal_text("paste_times_nomatch"))
        m.setInformativeText(
            translate("TimeClip", "複製的內容為「{0}…」（{1} 行、{2} 個單位），\n目標自{3}起沒有相同的文字。\n\n要改為依順序貼上（不比對文字，逐站對應）嗎？").format(
                info["head"], info["lines"], info["units"], target or name or ""
            )
        )
        order = m.addButton(translate("TimeClip", "依順序貼上(&Q)"), QMessageBox.ButtonRole.AcceptRole)
        m.addButton(QMessageBox.StandardButton.Cancel)
        m.setDefaultButton(order)
        m.setProperty("orderButton", order)
        return self.ask(m)

    def _commit(self, s, revision):
        try:
            cs = s.paste_times_commit(revision)
        except karastella.EditRefused as e:
            self._say(refusal_text(_why(e)))
            return False
        self.editing._apply(cs)
        return True

    def _paste_single(self, s):
        """只複製了一站：照順序直接寫到選取的那一站，不開預覽；狀態列說明，一個復原步驟（PV-472）。"""
        try:
            p = self._plan(s, "original", None, "order")
        except karastella.EditRefused as e:
            self._say(refusal_text(_why(e)))
            return
        if not self._commit(s, p["revision"]):
            return
        name, at = station_text(s, s.selection)
        self._say(translate("TimeClip", "{0} ← {1}（Ctrl+Z 復原）").format(name or "", time_text(at)))

    def tap_paste(self, ms):
        """打點貼上（PV-471）：`ms`＝按下那一刻的有效時間＝複製來的第一個時間點；貼法照上次選的，直接寫。"""
        s = self.doc.session
        if s is None:
            return
        info = s.time_clip_info(8)
        if info is None:
            self._say(refusal_text("no_time_clip"))
            return
        how = LAST.get("how", "same")
        try:
            p = self._plan(s, "playhead", int(ms), how)
        except karastella.EditRefused as e:
            self._say(refusal_text(_why(e)))
            return
        if self._commit(s, p["revision"]):
            self._say(translate("TimeClip", "打點貼上：{0} 個時間，從 {1} 起（Ctrl+Z 復原）").format(p["matched"], time_text(ms)))

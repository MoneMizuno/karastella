"""切分（studio-ui §2.2「歌詞 ▸ 切分」、§3.2 S1／S2；design/tap-flow §5）。

- 合併單位（M）、與前一單位合併、分割單位…（S）、依規則重切本行…、依規則重切全曲…：都在核心試算，
  沒有丟失就直接套用；會丟時間或聲部不同時先開影響預覽（dialogs §2）。依規則重切一律先預覽（tap-flow §5.3）。
- 分割單位的對話框：字與字之間的分割點，←／→ 移動、Space 切換、Enter 套用、Esc 取消（tap-flow §5.2）；
  滑鼠點字與字之間也能切換。只有一個字的單位不能分割（選單項目停用）。
- 打點模式中這幾個指令停用（tap-flow §1.2：單鍵指令停用）。
- 切分規則照設定 `editor.segment_rules`、`editor.latin_split`（只影響之後新切的行，tap-flow §5.4）。
- 對話框怎麼顯示可以換掉（測試用 `Segmenting.run`），預設 `exec`。
"""

from itertools import pairwise

import karastella
from karastella_qt.appearance import line_color
from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QEvent, QObject, QPointF, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QFontMetricsF, QPainter, QPen
from PySide6.QtWidgets import (
    QCheckBox,
    QDialog,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)

from karastella_studio.editing import refusal_text
from karastella_studio.impact import CHOOSE, LOSES, MODIFIED, ImpactPreview
from karastella_studio.lyrics_table import track_name

IDS = ("lyric.seg.merge", "lyric.seg.mergePrev", "lyric.seg.split", "lyric.seg.resegLine", "lyric.seg.resegAll", "lyric.seg.kanaMerge")


def seg_refusal_text(why):
    return {
        "not_segmentable": translate("Segmenting", "翻譯、羅馬字軌的行不切分（整行一個單位）。"),
        "nothing_to_resegment": translate("Segmenting", "依目前的切分規則，沒有需要變更的行。"),
        "stale_plan": translate("Segmenting", "文件已變更，請重新執行。"),
        "no_units": translate("Segmenting", "這一行沒有單位。"),
        "has_readings": translate(
            "Segmenting",
            "讀音無法套用新的切分（跨越多個單位的讀音與其他讀音重疊，或讀音的第一個時間無處可放），本次未執行。",
        ),
        "no_unit_to_merge": translate("Segmenting", "沒有可合併的其他單位。"),
        "cannot_split": translate("Segmenting", "只有一個字的單位無法分割。"),
        "unchanged": translate("Segmenting", "切分沒有變更。"),
        "merge_range_across_lines": translate("Segmenting", "選取的單位跨越多行：合併單位僅限同一行；如需合併行，請使用「與下一行合併」。"),
        "no_anchor": translate("Segmenting", "範圍前後找不到有時間的錨點，或範圍內均已有時間。"),
        "reading_unchanged": translate("Segmenting", "同一份讀音中沒有可合併的其他段（尚未分段的讀音原本即為一份）。"),
        "reading_bad_split": translate("Segmenting", "分割點不得位於拗音、小寫的假名或組合字元之前。"),
    }.get(why) or refusal_text(why)


def readings_lost_texts(lost):
    """會丟的讀音：「讀音「かな」（時間 …）」。"""
    out = []
    for text, times in lost:
        if times:
            out.append(
                translate("Segmenting", "讀音「{0}」（時間 {1}）").format(text, translate("Segmenting", "、").join(time_text(t) for t in times))
            )
        else:
            out.append(translate("Segmenting", "讀音「{0}」").format(text))
    return out


def attr_text(text, part, emphasis):
    """「た」（伴唱、強調）：合併時選留哪一個單位的聲部與強調。"""
    from karastella_studio.panels import part_name

    names = [part_name(part) if part else translate("Segmenting", "無聲部")] + ([translate("Segmenting", "強調")] if emphasis else [])
    return translate("Segmenting", "「{0}」（{1}）").format(text, translate("Segmenting", "、").join(names))


def units_text(units):
    """［な 00:12.800］［っ —］"""
    return "".join(
        translate("Segmenting", "［{0} {1}］").format(text, time_text(ms) if ms is not None else "—") for text, ms, *_ in units
    )


# 撥音、長母音、雙母音併前的 Studio 預設（核心 segment::Rules 的預設是關；暫定 PV-160；例：もんだい → もん｜だい）
STUDIO_RULE_DEFAULTS = {"hatsuon": True, "vowel_long": True, "vowel_pair": True}


class SplitStrip(QWidget):
    """一個單位的字，字與字之間是分割點：┆ 可選、│ 已選；游標所在的分割點加框。"""

    changed = Signal()

    def __init__(self, text, points, parent=None):
        super().__init__(parent)
        self.setObjectName("split.strip")
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        self.text = text
        self.points = list(points)
        self.chosen = set()
        self.caret = 0
        self.setAccessibleName(translate("Segmenting", "分割點"))

    def _pieces(self):
        """（字, 寬）：以分割點切開的每個字。"""
        cuts = [0, *self.points, len(self.text.encode("utf-8"))]
        raw = self.text.encode("utf-8")
        return [raw[a:b].decode("utf-8") for a, b in pairwise(cuts)]

    def _layout(self):
        fm = QFontMetricsF(self.font())
        gap = fm.horizontalAdvance("M")
        x = gap / 2
        boxes, gaps = [], []
        for i, g in enumerate(self._pieces()):
            w = fm.horizontalAdvance(g)
            boxes.append((x, w, g))
            x += w
            if i < len(self.points):
                gaps.append(QRectF(x, 0, gap, self.height()))
                x += gap
        return boxes, gaps, x + gap / 2

    def sizeHint(self):
        fm = QFontMetricsF(self.font())
        return QSize(int(self._layout()[2]) + 8, int(fm.height() * 2.2))

    def paintEvent(self, _e):
        p = QPainter(self)
        pal = self.palette()
        fm = QFontMetricsF(self.font())
        base = (self.height() + fm.ascent() - fm.descent()) / 2
        boxes, gaps, _ = self._layout()
        p.setPen(pal.color(pal.ColorRole.WindowText))
        for x, _w, g in boxes:
            p.drawText(QPointF(x, base), g)
        for i, r in enumerate(gaps):
            chosen = self.points[i] in self.chosen
            pen = QPen(pal.color(pal.ColorRole.Highlight) if chosen else line_color(pal))
            pen.setWidthF(2 if chosen else 1)
            if not chosen:
                pen.setStyle(Qt.PenStyle.DotLine)
            p.setPen(pen)
            cx = r.center().x()
            p.drawLine(QPointF(cx, 4), QPointF(cx, self.height() - 4))
            if i == self.caret and self.hasFocus():
                p.setPen(QPen(pal.color(pal.ColorRole.Highlight), 1))
                p.drawRect(r.adjusted(1, 1, -1, -1))
        p.end()

    def toggle(self, i=None):
        i = self.caret if i is None else i
        if not self.points:
            return
        pt = self.points[i]
        self.chosen.symmetric_difference_update({pt})
        self.update()
        self.changed.emit()

    def event(self, e):
        # ←／→／Space 是這個元件自己的：不讓全域的快捷鍵（例：播放／暫停）先拿走
        if e.type() == QEvent.Type.ShortcutOverride and e.key() in (Qt.Key.Key_Left, Qt.Key.Key_Right, Qt.Key.Key_Space):
            e.accept()
            return True
        return super().event(e)

    def keyPressEvent(self, e):
        k = e.key()
        if k == Qt.Key.Key_Left and self.points:
            self.caret = max(0, self.caret - 1)
            self.update()
        elif k == Qt.Key.Key_Right and self.points:
            self.caret = min(len(self.points) - 1, self.caret + 1)
            self.update()
        elif k == Qt.Key.Key_Space:
            self.toggle()
        else:
            super().keyPressEvent(e)

    def mousePressEvent(self, e):
        _boxes, gaps, _ = self._layout()
        x = e.position().x()
        near = min(range(len(gaps)), key=lambda i: abs(gaps[i].center().x() - x), default=None)
        if near is not None:
            self.caret = near
            self.setFocus(Qt.FocusReason.MouseFocusReason)
            self.toggle(near)


def char_index(text, byte):
    """位元組位置 → 純量值位置。"""
    return len(text.encode("utf-8")[:byte].decode("utf-8", errors="ignore"))


class SplitDialog(Dialog):
    """分割單位（tap-flow §5.2）。單位有讀音時多一列讀音：選讀音的分割點，或「整份讀音跨兩段」（PV-45）。"""

    def __init__(self, win, where, text, points, existing, readings=None, shared=True, kana=False):
        """`kana`：分割的是一段讀音（照全假名打點的站），標題與說明改寫「讀音段」。"""
        super().__init__(win)
        self.setObjectName("dialog.split")
        self.setWindowTitle(translate("Segmenting", "分割讀音段") if kana else translate("Segmenting", "分割單位"))
        col = QVBoxLayout(self)
        if kana:
            head = (
                translate("Segmenting", "讀音段：「{0}」（{1}，已有時間 {2}）").format(text, where, time_text(existing))
                if existing is not None
                else translate("Segmenting", "讀音段：「{0}」（{1}）").format(text, where)
            )
        else:
            head = (
                translate("Segmenting", "單位：「{0}」（{1}，已有時間 {2}）").format(text, where, time_text(existing))
                if existing is not None
                else translate("Segmenting", "單位：「{0}」（{1}）").format(text, where)
            )
        info = QLabel(head)
        info.setObjectName("split.info")
        col.addWidget(info)
        self.strip = SplitStrip(text, points)
        col.addWidget(self.strip)
        self.result_label = QLabel()
        self.result_label.setObjectName("split.result")
        col.addWidget(self.result_label)
        # 讀音列（tap-flow §5.2）
        self.readings = list(readings or [])
        self.shared = shared
        self.whole = QCheckBox(translate("Segmenting", "整份讀音跨兩段（不切讀音）(&W)"))
        self.whole.setObjectName("split.wholeReading")
        self.whole.setChecked(True)
        self.reading_strip = None
        self.reading_note = QLabel()
        self.reading_note.setObjectName("split.readingNote")
        self.reading_note.setWordWrap(True)
        self.keep = QCheckBox(translate("Segmenting", "後段讀音第一個假名的時間：改為假名行時間獨立並保留(&K)"))
        self.keep.setObjectName("split.keepTimes")
        self.keep.setChecked(True)
        if self.readings:
            col.addWidget(self.whole)
            self.reading_strip = SplitStrip(self.readings[0][0], self._points_of(self.readings[0][0]))
            self.reading_strip.setObjectName("split.readingStrip")
            self.reading_strip.setAccessibleName(translate("Segmenting", "讀音的分割點"))
            col.addWidget(self.reading_strip)
            col.addWidget(self.keep)
            col.addWidget(self.reading_note)
            self.whole.toggled.connect(lambda _on: self._preview())
            self.reading_strip.changed.connect(self._preview)
        col.addWidget(QLabel(translate("Segmenting", "←／→ 移動　Space 切換分割點　Enter 套用　Esc 取消")))
        row = QHBoxLayout()
        row.addStretch(1)
        cancel = QPushButton(translate("Segmenting", "取消"))
        cancel.clicked.connect(self.reject)
        self.ok = QPushButton(translate("Segmenting", "套用(&A)"))
        self.ok.setObjectName("split.apply")
        self.ok.clicked.connect(self.accept)
        self.ok.setDefault(True)
        row.addWidget(cancel)
        row.addWidget(self.ok)
        col.addLayout(row)
        self.existing = existing
        self.strip.changed.connect(self._preview)
        self._preview()
        self.strip.setFocus()

    def chosen(self):
        return sorted(self.strip.chosen)

    @staticmethod
    def _points_of(text):
        """讀音每兩個字之間都可以切（位元組位置）。"""
        return [len(text[:k].encode("utf-8")) for k in range(1, len(text))]

    def _crossed(self):
        """選的分割點跨過的讀音：[(讀音, 跨到的分割點個數, 有時間的假名位置)]。"""
        cuts = [char_index(self.strip.text, p) for p in self.chosen()]
        out = []
        for text, a, b, timed in self.readings:
            n = sum(1 for c in cuts if a < c < b)
            if n:
                out.append((text, n, timed))
        return out

    def reading_cut(self):
        """(讀音的分割點（純量值）或 None＝整份跨兩段, 後段的時間改成獨立留著)。"""
        if self.reading_strip is None or self.whole.isChecked():
            return None, True
        text = self.reading_strip.text
        return [char_index(text, p) for p in sorted(self.reading_strip.chosen)], self.keep.isChecked()

    def _reading_ok(self):
        """讀音列的狀態：可以套用嗎（並寫明原因）。"""
        if self.reading_strip is None:
            return True
        crossed = self._crossed()
        many = len(crossed) > 1
        self.whole.setEnabled(bool(crossed) and not many)
        if many:
            self.whole.setChecked(True)
        cutting = bool(crossed) and not self.whole.isChecked()
        self.reading_strip.setVisible(cutting)
        if not crossed:
            self.reading_note.setText("")
            self.keep.setVisible(False)
            return True
        if many:
            self.reading_note.setText(translate("Segmenting", "多份讀音跨越分割點：目前版本僅能整份跨兩段。"))
            self.keep.setVisible(False)
            return True
        if not cutting:
            self.reading_note.setText("")
            self.keep.setVisible(False)
            return True
        text, need, timed = crossed[0]
        if self.reading_strip.text != text:
            # 跨過分割點的是另一份讀音：分割條換成它
            self.reading_strip.text = text
            self.reading_strip.points = self._points_of(text)
            self.reading_strip.chosen = set()
            self.reading_strip.caret = 0
            self.reading_strip.update()
        cuts, _keep = self.reading_cut()
        stranded = self.shared and any(c in timed for c in cuts)
        self.keep.setVisible(stranded)
        if len(cuts) != need:
            self.reading_note.setText(translate("Segmenting", "讀音也必須選取 {0} 個分割點（目前 {1} 個）。").format(need, len(cuts)))
            return False
        self.reading_note.setText(
            translate("Segmenting", "後段讀音的第一個假名有時間，與主行共用時無處可放：未勾選即捨棄（套用前會列出）。")
            if stranded
            else ""
        )
        return True

    def _preview(self):
        pts = self.chosen()
        self.ok.setEnabled(bool(pts) and self._reading_ok())
        if not pts:
            self.result_label.setText(translate("Segmenting", "結果：（尚未選取分割點）"))
            return
        pieces = []
        raw = self.strip.text.encode("utf-8")
        cuts = [0, *pts, len(raw)]
        for k, (a, b) in enumerate(pairwise(cuts)):
            pieces.append((raw[a:b].decode("utf-8"), self.existing if k == 0 else None))
        self.result_label.setText(translate("Segmenting", "結果：{0}").format(units_text(pieces)))


class Segmenting(QObject):
    # 測試換掉對話框的顯示方式：run(dialog) → 回傳 exec 的結果
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry, editing, settings=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.settings = settings
        surfaces = [document.table]
        timeline = getattr(win, "timeline", None)
        if timeline is not None:
            surfaces.append(timeline.view)
        # M、S 是指令面的單鍵指令（studio-ui §4.3）
        registry.surface("lyric.seg.merge", *surfaces)
        registry.surface("lyric.seg.split", *surfaces)
        registry.action("lyric.seg.merge").triggered.connect(lambda: self.simple("merge"))
        registry.action("lyric.seg.mergePrev").triggered.connect(lambda: self.simple("merge_prev"))
        registry.action("lyric.seg.split").triggered.connect(self.split)
        registry.action("lyric.seg.resegLine").triggered.connect(lambda: self.resegment(False))
        registry.action("lyric.seg.resegAll").triggered.connect(lambda: self.resegment(True))
        registry.action("lyric.seg.kanaMerge").triggered.connect(self.kana_merge)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        editing.applied.connect(lambda _cs: self.update_enabled())
        document.sessionChanged.connect(self.update_enabled)
        self.update_enabled()

    # ------------------------------------------------------------------ 狀態

    def rules(self):
        from karastella_studio.projsettings import effective

        # 全域疊上這份專案的覆寫（切分規則與拉丁字分詞可以只用在本專案，settings §4）
        values = effective(self.settings, self.doc.session)
        table = values.get("editor.segment_rules")
        latin = values.get("editor.latin_split")
        # Studio 的產品預設：撥音、長母音、雙母音併前開著（核心的預設關；暫定 PV-160），你設過的照你的
        rules = dict(STUDIO_RULE_DEFAULTS)
        if isinstance(table, dict):
            rules.update({str(k): bool(v) for k, v in table.items()})
        return rules, (latin if isinstance(latin, str) else None)

    def apply_piece_rules(self):
        """讀音切成一拍一拍時也照切分規則（打點對象 3、4 的站序、打樁；PV-160）：交給核心。"""
        s = self.doc.session
        if s is not None:
            s.set_segment_rules(*self.rules())

    def update_enabled(self):
        tapping = self.reg.action("tag.tapMode").isChecked()
        s = self.doc.session
        has_doc = s is not None
        for cid in IDS:
            self.reg.action(cid).setEnabled(has_doc and not tapping)
        if has_doc and not tapping:
            got = s.split_points()
            self.reg.action("lyric.seg.split").setEnabled(bool(got and got[1]) or self.kana_segment() is not None)

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    def _refused(self, e):
        self._say(seg_refusal_text(e.args[0] if e.args else ""))

    def _where(self, track, line, unit=None):
        s = self.doc.session
        r = s.row_of(track, line)
        if r is None:
            return "", ""
        row = s.rows(r, r + 1)[0]
        number = str(row[3]) if row[4] is None else translate("LyricsTable", "〈{0}〉 #{1}").format(track_name(row[4]), row[3])
        where = translate("Segmenting", "第 {0} 個單位").format(unit + 1) if unit is not None else ""
        return number, where

    # ------------------------------------------------------------------ 指令

    def simple(self, kind, **kw):
        s = self.doc.session
        rules, latin = self.rules()
        # 選到的是一段讀音（點歌詞表的讀音、時間軸的讀音列）：合併讀音段
        sel = s.selection
        if kind in ("merge", "merge_prev") and sel is not None and isinstance(sel[2], tuple) and sel[2][0] == "kana":
            try:
                cs, lost = s.reading_merge(prev=kind == "merge_prev")
            except karastella.EditRefused as e:
                self._refused(e)
                return
            self.editing._apply(cs)
            msg = translate("Segmenting", "合併了讀音段。")
            if lost:
                msg = translate("Segmenting", "已合併讀音段，並移除後段的時間（可按 Ctrl+Z 復原）。")
            self._say(msg)
            return
        # 合併單位（M）：選了好幾個單位時合成一個（S3）
        if kind == "merge" and s.selection_range() is not None:
            kind = "merge_range"
        try:
            got, payload = s.seg_apply(kind, rules=rules, latin_split=latin, **kw)
        except karastella.EditRefused as e:
            self._refused(e)
            return
        if got == "applied":
            self.editing._apply(payload)
            return
        title = {
            "merge": translate("Segmenting", "合併單位"),
            "merge_prev": translate("Segmenting", "與前一單位合併"),
            "merge_range": translate("Segmenting", "合併單位"),
        }.get(kind, translate("Segmenting", "切分"))
        self.preview(title, payload)

    def kana_segment(self):
        """選到的是一段可以分割的讀音（兩個字以上）時：(軌, 行, 站序, 文字, 有效時間)；其餘 None。"""
        s = self.doc.session
        sel = s.selection if s is not None else None
        if sel is None or not (isinstance(sel[2], tuple) and sel[2][0] == "kana"):
            return None
        got = s.kana_stations(sel[0], sel[1])
        k = sel[2][1]
        if not got or not (0 <= k < len(got[0])):
            return None
        text, at = got[0][k][1], got[0][k][2]
        if len(text) < 2:
            return None
        return sel[0], sel[1], k, text, at

    def split_kana(self, seg):
        """分割讀音段（合併讀音段的反操作）：選分割點 → 核心 `reading_split`，前段留時間、後段沒有時間。
        選了好幾個分割點時從後面往前切（每一刀一個復原步驟；暫定 PV-365）。"""
        s = self.doc.session
        track, line, _k, text, at = seg
        number, _ = self._where(track, line)
        where = translate("Segmenting", "第 {0} 行").format(number)
        dlg = SplitDialog(self.win, where, text, SplitDialog._points_of(text), at, kana=True)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        cuts = sorted((char_index(text, p) for p in dlg.chosen()), reverse=True)
        done = 0
        for c in cuts:
            try:
                cs = s.reading_split(c)
            except karastella.EditRefused as e:
                self._refused(e)
                break
            self.editing._apply(cs)
            done += 1
        if done:
            self._say(
                translate("Segmenting", "分割了讀音段：後段沒有時間，等打點（Ctrl+Z 復原）。")
                if done == 1
                else translate("Segmenting", "分割了讀音段（{0} 刀）：後段沒有時間，等打點（每一刀 Ctrl+Z 復原一次）。").format(done)
            )

    def split(self):
        s = self.doc.session
        # 選到的是一段讀音：分割讀音段
        seg = self.kana_segment()
        if seg is not None:
            self.split_kana(seg)
            return
        got = s.split_points()
        if not got or not got[1]:
            self._say(seg_refusal_text("cannot_split"))
            return
        text, points = got
        sel = s.selection
        unit = sel[2] if isinstance(sel[2], int) else 0
        number, _ = self._where(sel[0], sel[1])
        existing = self.editing.station_time() if isinstance(sel[2], int) else None
        where = translate("Segmenting", "第 {0} 行第 {1} 個").format(number, unit + 1)
        shared, readings = s.split_readings() or (True, [])
        dlg = SplitDialog(self.win, where, text, points, existing, readings=readings, shared=shared)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        cuts, keep = dlg.reading_cut()
        if cuts is None:
            self.simple("split", at=dlg.chosen())
        else:
            self.simple("split", at=dlg.chosen(), reading_cuts=cuts, keep_reading_times=keep)

    def resegment(self, everything):
        s = self.doc.session
        rules, latin = self.rules()
        kind = "reseg_all" if everything else "reseg_line"
        box = QCheckBox(translate("Segmenting", "手動調整過的行也重切(&M)"))
        box.setObjectName("reseg.includeManual")

        def plan():
            return s.seg_plan(kind, include_manual=box.isChecked(), rules=rules, latin_split=latin)

        try:
            payload = plan()
        except karastella.EditRefused as e:
            if not (e.args and e.args[0] == "nothing_to_resegment"):
                self._refused(e)
                return
            # 只有手動調整過的行會變：照樣開預覽（清單是空的），讓你勾「一併重切」
            try:
                s.seg_plan(kind, include_manual=True, rules=rules, latin_split=latin)
            except karastella.EditRefused:
                self._refused(e)
                return
            payload = None
        title = translate("Segmenting", "依規則重切全曲") if everything else translate("Segmenting", "依規則重切本行")
        self.preview(title, payload, options=box, replan=plan)

    def kana_merge(self):
        """合併 ん 與拉長的母音、雙母音：範圍裡的每一行（沒有範圍時目前這一行），只併「後一個單位只有
        一個字、照切分規則該併進前一拍」的；被併掉的單位的開始丟掉，先開影響預覽，一步復原。"""
        s = self.doc.session
        rules, latin = self.rules()
        try:
            payload = s.seg_plan("kana_merge", rules=rules, latin_split=latin)
        except karastella.EditRefused as e:
            if e.args and e.args[0] == "nothing_to_resegment":
                self.win.statusBar().showMessage(translate("Segmenting", "沒有可合併的 ん 或拉長的母音（請參閱選項「編輯」頁的切分規則）。"), 5000)
                return
            self._refused(e)
            return
        self.preview(translate("Segmenting", "合併 ん 與拉長的母音"), payload)

    def preview(self, title, plan, options=None, replan=None, on_check=None):
        """影響預覽；`replan` 重新試算（選項或勾選改了）；`on_check(鍵, 勾著沒)` 先記下勾選再呼叫 `replan`。"""
        dlg = ImpactPreview(self.win, title, jump=self._jump, options=options, on_check=None)
        state = {"plan": plan}

        def fill(p):
            state["plan"] = p
            if p is None:
                dlg.set_rows([], translate("Segmenting", "沒有需要變更的行（手動調整過的行需勾選上方的選項才會重切）。"), 0)
                return
            rows, losses = self.rows(p)
            dlg.set_rows(rows, self.summary(p, losses), losses)

        def refill():
            try:
                fill(replan())
            except karastella.EditRefused:
                fill(None)

        if options is not None and replan is not None:
            options.toggled.connect(lambda _on: refill())

        def checked(key, value):
            if isinstance(key, tuple) and key[0] == "attr":
                # 留哪一個的聲部與強調：記在核心的試算裡（重算時照舊），畫面照新的選擇
                if self.doc.session.seg_choose(key[1], value):
                    for c in state["plan"]["lines"]:
                        c["attr_choices"] = [(w, o, value if w == key[1] else k) for w, o, k in c.get("attr_choices", [])]
                    fill(state["plan"])
            elif on_check is not None and replan is not None:
                on_check(key, value)
                refill()

        dlg._on_check = checked
        fill(plan)
        if self.run(dlg) != QDialog.DialogCode.Accepted or state["plan"] is None:
            # 取消：選過留哪一個的聲部與強調不留到下一次預覽
            self.doc.session.seg_forget()
            return
        try:
            cs = self.doc.session.seg_commit(state["plan"]["revision"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)

    def rows(self, plan):
        rows, losses = [], 0
        for c in plan["lines"]:
            before, after = c["before"], c["after"]
            first = next((k for k, (a, b) in enumerate(zip(before, after)) if a != b), min(len(before), len(after)))
            number, where = self._where(c["track"], c["line"], first)
            lost = "、".join(
                [
                    (translate("Segmenting", "結束 {0}") if end else translate("Segmenting", "時間 {0}")).format(time_text(ms))
                    for _t, end, ms in c["losses"]
                ]
                + readings_lost_texts(c.get("readings_lost", []))
            )
            losses += len(c["losses"]) + sum(len(times) for _text, times in c.get("readings_lost", []))
            choices = c.get("attr_choices", [])
            readings = c.get("readings_changed", [])
            # 只改到讀音的行：文字那一列沒有東西可看，只列讀音
            if not readings or before != after or lost:
                rows.append(
                    {
                        "line": number,
                        "where": where,
                        "before": units_text(before),
                        "after": units_text(after),
                        "result": LOSES if c["losses"] or c.get("readings_lost") else MODIFIED,
                        "lost": lost or "—",
                        "choice": "—",
                        "readings": len(c.get("readings_lost", [])),
                        "jump": (c["track"], c["line"], first if first < len(after) else 0),
                    }
                )
            # 合成一個的單位聲部或強調不同：一項一列，選留哪一個的（tap-flow §5.1；預設起點字那一個）
            for word, options, chosen in choices:
                new = next((u for u in after if u[2] == word), None)
                rows.append(
                    {
                        "line": number,
                        "where": where,
                        "before": "＋".join(attr_text(*o) for o in options),
                        "after": units_text([new]) if new else "—",
                        "result": CHOOSE,
                        "lost": translate("Segmenting", "聲部與強調"),
                        "choice": "",
                        "options": [(k, attr_text(*o), True) for k, o in enumerate(options)],
                        "option": chosen,
                        "key": ("attr", word),
                        "jump": (c["track"], c["line"], first if first < len(after) else 0),
                    }
                )
            # 取代時改到的讀音：一份一列
            for old, new, times, unit in readings:
                losses += len(times)
                rows.append(
                    {
                        "line": number,
                        "where": self._where(c["track"], c["line"], unit)[1] if unit is not None else translate("Segmenting", "整行假名"),
                        "before": translate("Segmenting", "讀音「{0}」").format(old),
                        "after": translate("Segmenting", "讀音「{0}」").format(new) if new else "—",
                        "result": LOSES if times or not new else MODIFIED,
                        "lost": "、".join(translate("Segmenting", "時間 {0}").format(time_text(ms)) for ms in times) or "—",
                        "choice": "—",
                        "readings": 0 if new else 1,
                        "jump": (c["track"], c["line"], unit or 0),
                    }
                )
            # 換掉起點字、預設保留時間的單位：一項一列（tap-flow §6.1 第 4 點）
            for word, text, ms, keep in c.get("choices", []):
                new = next((u for u in after if u[2] == word), None)
                rows.append(
                    {
                        "line": number,
                        "where": where,
                        "before": units_text([(text, ms)]),
                        "after": units_text([(new[0], ms if keep else None)]) if new else "—",
                        "result": CHOOSE,
                        "lost": "—" if keep else translate("Segmenting", "時間 {0}").format(time_text(ms)),
                        "choice": translate("Segmenting", "保留這個時間"),
                        "check": (word, keep),
                        "jump": (c["track"], c["line"], first if first < len(after) else 0),
                    }
                )
        return rows, losses

    def summary(self, plan, losses):
        parts = [translate("Segmenting", "影響 {0} 行").format(len(plan["lines"]))]
        parts.append(translate("Segmenting", "將捨棄 {0} 個時間").format(losses) if losses else translate("Segmenting", "沒有將捨棄的時間"))
        keeps = sum(len(c.get("choices", [])) for c in plan["lines"])
        if keeps:
            parts.append(translate("Segmenting", "{0} 處變更了單位的第一個字（預設保留時間）").format(keeps))
        dropped = sum(len(c.get("readings_lost", [])) for c in plan["lines"])
        if dropped:
            parts.append(translate("Segmenting", "{0} 份讀音的親文字已變更，將會捨棄").format(dropped))
        changed = sum(len(c.get("readings_changed", [])) for c in plan["lines"])
        if changed:
            parts.append(translate("Segmenting", "變更 {0} 份讀音").format(changed))
        conflicts = sum(len(c.get("attr_choices", [])) for c in plan["lines"])
        if conflicts:
            parts.append(translate("Segmenting", "{0} 處聲部或強調不同，請選擇保留哪一個").format(conflicts))
        if plan["skipped_manual"]:
            parts.append(translate("Segmenting", "略過 {0} 行手動調整過的").format(plan["skipped_manual"]))
        if plan["skipped_readings"]:
            parts.append(translate("Segmenting", "略過 {0} 行（讀音無法套用新的切分）").format(plan["skipped_readings"]))
        return translate("Segmenting", "；").join(parts)

    def _jump(self, target):
        track, line, unit = target
        self.editing.on_click(track, line, unit)

"""「時間標籤」選單的整理工具（design/dialogs §8；studio-ui §2.2、§2.4）。

- 行頭對齊第一個單位…、修正零間隔重複標籤…、修復逆序…、停留字元補完 ▸ 套用到全曲…：核心試算、列出每一處
  （影響預覽，dialogs §2），逐項勾選或選修法，改一項就重算（前面的選擇會影響後面能不能修）；套用一步就能復原。
- 修復逆序每一處四選一：改這一個／改前一個（都改成前後兩個的中點）／清除這個時間／不處理；不能用的那一種停用，
  兩種都不能用時預設不處理（「無法自動修」）。不排序。
- 停留字元補完 ▸ 套用到選取：不開預覽，直接補（只補完全沒有標籤的；既有一律不動），狀態列寫補了幾處。
- 全曲偏移（@Offset）…：只改偏移、不動任何標籤；一律用「正值＝延後」顯示，旁邊寫這個檔實際的寫法。
- 停留字元補完的設定照 `[timing] stall_*`（「補完設定…」是選項頁「時間與補完」）；`offset_ms` 也是
  修正零間隔回推的量（metadata-and-info-block §4）。
- 打點模式中都停用。對話框怎麼顯示可以換掉（測試用 `Tidying.run`），預設 `exec`。
"""

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QObject
from PySide6.QtWidgets import QDialog, QFormLayout, QHBoxLayout, QLabel, QPushButton, QSpinBox, QVBoxLayout

from karastella_studio.impact import CHOOSE, LOSES, MODIFIED, SKIPPED, ImpactPreview
from karastella_studio.lyrics_table import track_name

IDS = ("tag.alignLineHead", "tag.fixDupZero", "tag.fixOrder", "tag.fixEndOverlap", "tag.fill.all", "tag.fill.selection", "tag.offset")
KINDS = {
    "tag.alignLineHead": "align_heads",
    "tag.fixDupZero": "zero_gap",
    "tag.fixOrder": "order",
    "tag.fixEndOverlap": "end_overlap",
    "tag.fill.all": "stall_fill",
}
# 驗證面板的快速修正（studio-ui §3.2 S14）
QUICK_FIX = {
    "time.zero_gap": "tag.fixDupZero",
    "time.non_monotonic": "tag.fixOrder",
    "line.head_after_first_word": "tag.alignLineHead",
    # 行尾蓋到下一行
    "track.overlap": "tag.fixEndOverlap",
    "stall.untagged": "tag.fill.all",
    "meta.title_mismatch": "lyric.meta.syncTitle",
    "meta.missing_artist_album": "lyric.meta.fillArtistAlbum",
    "text.legacy_marker": "lyric.meta.clearLegacy",
}


# 行尾對齊下一行的行頭：重疊在這以內的預設勾（核心 END_OVERLAP_MAX_MS；PV-165）——只用在說明
END_OVERLAP_MAX_MS = 300


def title_text(kind):
    return {
        "align_heads": translate("Tidy", "行頭對齊第一個單位"),
        "zero_gap": translate("Tidy", "修正零間隔重複標籤"),
        "order": translate("Tidy", "修復逆序"),
        "stall_fill": translate("Tidy", "停留字元補完（全曲）"),
        "end_overlap": translate("Tidy", "行尾對齊下一行的行頭"),
    }[kind]


def refusal_text(why):
    return {
        "nothing_to_tidy": translate("Tidy", "沒有需要整理之處。"),
        "offset_out_of_range": translate("Tidy", "偏移超出範圍（±24 小時）。"),
        "no_selection": translate("Tidy", "先選一行或一段。"),
        "stale_plan": translate("Tidy", "文件已變更，請重新執行。"),
        "read_only": translate("Tidy", "此文件僅供檢視，無法修改。"),
    }.get(why, why)


def reason_text(why):
    return {
        "not_later": translate("Tidy", "回推後不晚於前一個標籤：跳過"),
        "resolved": translate("Tidy", "前面的修正已經解決"),
        "unfixable": translate("Tidy", "無法自動修正（缺少前後的時間、前後本身為逆序，或中點將成為零間隔）"),
        "too_close": translate("Tidy", "前後間隔過小，無法補上：略過"),
        "reading": translate("Tidy", "讀音涵蓋此處（目前版本不補）"),
        "explicit_end": translate("Tidy", "這個單位有明寫的結束：不動"),
        "not_line_end": translate("Tidy", "此行的結束並非明確寫出的行尾（推算或依配對的行）：不變更"),
    }.get(why, why or "—")


def visible(text):
    """停留字元段的顯示：空白看得見（只是顯示輔助，不寫進檔案；editor-design §3）。"""
    return text.replace(" ", "␣").replace("　", "□")


def stall_options(settings, session=None):
    """`[timing] stall_*` 的值（全域疊上這份專案的覆寫；沒有設定模組或沒寫時用預設）。"""
    from karastella_studio.projsettings import effective

    get = effective(settings, session).get

    return {
        "offset_ms": int(get("timing.stall_autofill_offset_ms", 75)),
        "space": int(bool(get("timing.stall_autofill_include_space", True))),
        "symbol": int(bool(get("timing.stall_autofill_include_symbol", True))),
        "sokuon": int(bool(get("timing.stall_include_sokuon", False))),
        "detect_gap_ms": int(get("timing.stall_autofill_detect_gap_ms", 200)),
    }


class OffsetDialog(Dialog):
    """全曲偏移（@Offset）（dialogs §8）。"""

    def __init__(self, win, session, audio_ms):
        super().__init__(win)
        self.s = session
        self.audio_ms = audio_ms
        self.setObjectName("dialog.offset")
        self.setWindowTitle(translate("Tidy", "全曲偏移（@Offset）"))
        col = QVBoxLayout(self)
        old = session.offset_preview(0, audio_ms)[0]
        self.old = old
        form = QFormLayout()
        current = QLabel(translate("Tidy", "{0} ms").format(f"{old:+d}" if old else "0"))
        current.setObjectName("offset.current")
        form.addRow(translate("Tidy", "目前值："), current)
        self.value = QSpinBox()
        self.value.setObjectName("offset.value")
        self.value.setRange(-86_400_000, 86_400_000)
        self.value.setSingleStep(10)
        self.value.setSuffix(translate("Tidy", " ms"))
        self.value.setValue(old)
        form.addRow(translate("Tidy", "新值（正值＝歌詞延後）(&N)："), self.value)
        col.addLayout(form)
        self.written = QLabel()
        self.written.setObjectName("offset.written")
        col.addWidget(self.written)
        self.warn = QLabel()
        self.warn.setObjectName("offset.warn")
        self.warn.setWordWrap(True)
        col.addWidget(self.warn)
        note = QLabel(
            translate(
                "Tidy",
                "僅變更偏移值，不變更任何時間標籤；畫面顯示、輸入與打點的時間一律為套用偏移後的時間（即您聽到的時間）。"
                "是否將偏移寫入標籤，為匯出時的選項。設為 0 即移除偏移。",
            )
        )
        note.setWordWrap(True)
        col.addWidget(note)
        col.addWidget(QLabel(translate("Tidy", "套用後可用 Ctrl+Z 復原")))
        buttons = QHBoxLayout()
        buttons.addStretch(1)
        self.cancel = QPushButton(translate("Tidy", "取消"))
        self.cancel.setObjectName("offset.cancel")
        self.cancel.clicked.connect(self.reject)
        self.apply = QPushButton(translate("Tidy", "套用(&A)"))
        self.apply.setObjectName("offset.apply")
        self.apply.clicked.connect(self.accept)
        self.apply.setAutoDefault(False)
        self.cancel.setDefault(True)
        buttons.addWidget(self.cancel)
        buttons.addWidget(self.apply)
        col.addLayout(buttons)
        self.value.valueChanged.connect(lambda _v: self.refresh())
        self.refresh()

    def refresh(self):
        v = self.value.value()
        _old, _new, written, negative, beyond = self.s.offset_preview(v, self.audio_ms)
        self.apply.setEnabled(v != self.old)
        if v == 0:
            self.written.setText(translate("Tidy", "檔案裡：不寫偏移標籤"))
        elif written is None:
            self.written.setText(translate("Tidy", "此格式沒有偏移標籤：匯出時僅能換算至時間"))
        else:
            self.written.setText(translate("Tidy", "檔案裡寫成 {0}").format(written))
        warn = []
        if negative:
            warn.append(translate("Tidy", "⚠ {0} 個時間套用偏移後是負值").format(negative))
        if beyond:
            warn.append(translate("Tidy", "⚠ {0} 個時間套用偏移後超出音檔的長度").format(beyond))
        self.warn.setText(translate("Tidy", "；").join(warn))


class Tidying(QObject):
    # 測試換掉對話框的顯示方式：run(dialog) → exec 的結果
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry, editing, transport=None, settings=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.transport = transport
        self.settings = settings
        for cid, kind in KINDS.items():
            registry.action(cid).triggered.connect(lambda _=False, k=kind: self.open(k))
        registry.action("tag.fill.selection").triggered.connect(self.fill_selection)
        registry.action("tag.offset").triggered.connect(self.offset)
        registry.action("tag.tapMode").toggled.connect(lambda _on: self.update_enabled())
        editing.applied.connect(lambda _cs: self.update_enabled())
        document.sessionChanged.connect(self.update_enabled)
        self.update_enabled()

    def update_enabled(self):
        tapping = self.reg.action("tag.tapMode").isChecked()
        s = self.doc.session
        for cid in IDS:
            self.reg.action(cid).setEnabled(s is not None and not tapping)
        if s is not None and not tapping:
            self.reg.action("tag.fill.selection").setEnabled(s.selection is not None)

    def audio_ms(self):
        tr = self.transport
        data = getattr(tr, "data", None) if tr is not None else None
        return data.duration_ms if data is not None else None

    def options(self):
        o = stall_options(self.settings, self.doc.session)
        o.pop("detect_gap_ms")
        return o

    def fillable_here(self):
        """選取的單位後面接著能補的停留字元（S2 的「停留字元補完 ▸」只在這時出現）。"""
        s = self.doc.session
        return s is not None and s.stall_fillable(self.options()) > 0

    def _say(self, text):
        self.win.statusBar().showMessage(text, 5000)

    # ------------------------------------------------------------------ 預覽

    def _number(self, it):
        if it["number"] is None:
            return "—"
        if it["label"] is None:
            return str(it["number"])
        return translate("LyricsTable", "〈{0}〉 #{1}").format(track_name(it["label"]), it["number"])

    def _where(self, kind, it):
        word = it["word"]
        if kind == "align_heads":
            return translate("Tidy", "行頭")
        if kind == "end_overlap":
            return translate("Tidy", "行尾")
        if kind == "stall_fill":
            return translate("Tidy", "第 {0} 個單位後的「{1}」").format(word + 1, visible(it["text"]))
        if word is None:
            return translate("Tidy", "讀音") if it["reading"] else translate("Tidy", "行頭或行尾")
        text = translate("Tidy", "第 {0} 個單位「{1}」").format(word + 1, it["text"])
        if it["reading"]:
            text = translate("Tidy", "{0}的讀音").format(text)
        if it["head"]:
            text = translate("Tidy", "{0}（連同行頭）").format(text)
        return text

    def rows(self, kind, plan):
        rows = []
        for k, it in enumerate(plan["items"]):
            t = time_text
            jump = (it["track"], it["line"], it["word"] or 0)
            row = {
                "line": self._number(it),
                "where": self._where(kind, it),
                "jump": jump,
                "lost": "—",
            }
            if kind == "order":
                options = [
                    ("this", translate("Tidy", "修改此時間 → {0}").format(t(it["this_to"])) if it["this_to"] is not None else translate("Tidy", "修改此時間（無法使用）"), it["this_to"] is not None),
                    ("prev", translate("Tidy", "修改前一個時間 → {0}").format(t(it["prev_to"])) if it["prev_to"] is not None else translate("Tidy", "修改前一個時間（無法使用）"), it["prev_to"] is not None),
                    ("clear", translate("Tidy", "清除此時間"), True),
                    ("skip", translate("Tidy", "不處理"), True),
                ]
                around = translate("Tidy", "前 {0}／這個 {1}／後 {2}").format(
                    t(it["before1"]) if it["before1"] is not None else "—",
                    t(it["time"]) if it["time"] is not None else "—",
                    t(it["after1"]) if it["after1"] is not None else "—",
                )
                after = {
                    "this": t(it["to"]) if it["to"] is not None else "—",
                    "prev": translate("Tidy", "前一個 → {0}").format(t(it["to"])) if it["to"] is not None else "—",
                    "clear": translate("Tidy", "（沒有時間）"),
                    "skip": "—",
                }[it["choice"]]
                row.update(
                    before=around,
                    after=after,
                    result=SKIPPED if it["reason"] in ("resolved",) else (LOSES if it["choice"] == "clear" else CHOOSE),
                    lost=translate("Tidy", "時間 {0}").format(t(it["time"])) if it["choice"] == "clear" and it["time"] is not None else "—",
                    choice=reason_text(it["reason"]) if it["reason"] else "",
                    options=None if it["reason"] == "resolved" else options,
                    option=it["choice"],
                    key=k,
                )
            else:
                before = translate("Tidy", "（沒有）") if it["time"] is None else t(it["time"])
                if kind == "stall_fill":
                    before = translate("Tidy", "（沒有）；前 {0}／後 {1}").format(
                        t(it["before1"]) if it["before1"] is not None else "—", t(it["after1"])
                    )
                elif kind == "zero_gap":
                    before = translate("Tidy", "{0}（和下一個同值）").format(t(it["time"]))
                if it["reason"]:
                    row.update(before=before, after="—", result=SKIPPED, choice=reason_text(it["reason"]))
                else:
                    on = it["choice"] == "apply"
                    target = it["to"]
                    if target is None and kind == "align_heads":
                        target = it["after1"]
                    row.update(
                        before=before,
                        after=t(target) if (on and target is not None) else "—",
                        result=MODIFIED if on else SKIPPED,
                        choice=translate("Tidy", "套用"),
                        check=(k, on),
                    )
            rows.append(row)
        return rows

    def summary(self, kind, plan):
        items = plan["items"]
        parts = [translate("Tidy", "找到 {0} 處").format(len(items)), translate("Tidy", "會改 {0} 處").format(plan["changes"])]
        skipped = sum(1 for it in items if it["reason"])
        if skipped:
            parts.append(translate("Tidy", "{0} 處無法自動處理").format(skipped))
        if kind == "zero_gap":
            parts.append(translate("Tidy", "前一個回推 {0} ms").format(self.options()["offset_ms"]))
        if kind == "stall_fill":
            parts.append(translate("Tidy", "補在下一個字前 {0} ms；既有的時間一律不動").format(self.options()["offset_ms"]))
        if kind == "align_heads":
            parts.append(translate("Tidy", "行頭早於第一個單位的可能是刻意的，預設不勾"))
        if kind == "end_overlap":
            parts.append(translate("Tidy", "僅變更明確標記的行尾；重疊超過 {0} ms 者可能為刻意安排，預設不勾選").format(END_OVERLAP_MAX_MS))
        if plan["issues"]:
            parts.append(translate("Tidy", "⚠ 變更後將新增 {0} 處時間問題").format(len(plan["issues"])))
        return translate("Tidy", "；").join(parts)

    def open(self, kind, scope="all", quiet=False):
        """`scope`：`all`（全曲）或 `tapped`（這一次打點蓋過的行，離開打點時；space-pullback §7.1 P-2 的 B）；
        `quiet`＝沒有要整理的地方時不說。"""
        s = self.doc.session
        if s is None:
            return
        try:
            plan = s.tidy_plan(kind, scope=scope, choices=None, stall=self.options(), audio_ms=self.audio_ms())
        except karastella.EditRefused as e:
            if not (quiet and (e.args[0] if e.args else "") == "nothing_to_tidy"):
                self._say(refusal_text(e.args[0] if e.args else ""))
            return
        if quiet and plan["changes"] == 0:
            return
        desired = [it["choice"] for it in plan["items"]]
        dlg = ImpactPreview(self.win, title_text(kind), jump=self._jump)
        dlg.setObjectName(f"dialog.tidy.{kind}")
        state = {"plan": plan}

        def fill(p):
            state["plan"] = p
            dlg.set_rows(self.rows(kind, p), self.summary(kind, p), sum(1 for it in p["items"] if it["choice"] == "clear"), count=p["changes"])

        def changed(key, value):
            if isinstance(value, bool):
                value = "apply" if value else "skip"
            desired[key] = value
            try:
                fill(s.tidy_plan(kind, scope=scope, choices=desired, stall=self.options(), audio_ms=self.audio_ms()))
            except karastella.EditRefused as e:
                self._say(refusal_text(e.args[0] if e.args else ""))

        dlg._on_check = changed
        fill(plan)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        self._commit(state["plan"])

    def _commit(self, plan):
        try:
            cs = self.doc.session.tidy_commit(plan["revision"])
        except karastella.EditRefused as e:
            self._say(refusal_text(e.args[0] if e.args else ""))
            return False
        self.editing._apply(cs)
        return True

    def _jump(self, target):
        track, line, unit = target
        self.editing.on_click(track, line, unit)

    # ------------------------------------------------------------------ 直接做的

    def fill_selection(self):
        s = self.doc.session
        if s is None:
            return
        try:
            plan = s.tidy_plan("stall_fill", scope="selection", stall=self.options(), audio_ms=self.audio_ms())
        except karastella.EditRefused as e:
            self._say(refusal_text(e.args[0] if e.args else ""))
            return
        if plan["changes"] == 0:
            self._say(translate("Tidy", "選取範圍內沒有可補的停留字元（{0} 處間隔過小或無法變更）。").format(len(plan["items"])))
            return
        if self._commit(plan):
            self._say(translate("Tidy", "補了 {0} 處停留字元的時間（Ctrl+Z 復原）").format(plan["changes"]))

    def offset(self):
        s = self.doc.session
        if s is None:
            return
        dlg = OffsetDialog(self.win, s, self.audio_ms())
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        try:
            cs = s.set_offset(dlg.value.value())
        except karastella.EditRefused as e:
            self._say(refusal_text(e.args[0] if e.args else ""))
            return
        self.editing._apply(cs)

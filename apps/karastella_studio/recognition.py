"""開檔時的辨識結果（design/dialogs §9.3；studio-ui §1.7、§1.9）。

- 「工具 ▸ 慣例 Profile ▸ 開檔時的辨識結果…」與提示列的「檢視…」：照分區列出開檔時辨識做了什麼；有改動的項目各有一個「還原」
  勾選——勾著的就是還原著的。分區標題有整區勾選（三態），「分到哪條軌的行」再依目標軌分小區；沒有內容的區不顯示。
- 碰到同一行（或同一欄）的項目一起還原：勾一項，同一組的一起勾上，寫「連帶還原」（PV-50）。附帶的項目（丟的時間、拿掉的讀音、
  改成 independent、改錨、原本的配對）列在自己的分區、跟著同一組還原；只是提示的（建議、認不出、整組不分、沒處理完、可能分錯、
  沒有原文的假名行）只列出、可以跳至位置。之後被改過的項目停用並寫原因——復原那次編輯後恢復可用。
- 已經還原的項目取消勾選＝照開檔時算好的結果重新套用。「套用（還原 N 項、重新套用 M 項）」一次一個復原步驟。
- 「工具 ▸ 慣例 Profile ▸ 還原開檔時的辨識」與提示列的「還原」：一鍵還原，還能還原的全部還原，之後被改過的略過。
  核心只還原「和辨識剛做完時一樣」的部分，不會丟開檔後的編輯，所以不必先開影響預覽。
- 沒有辨識結果時（新文件、專案裡沒有存、重跑的辨識和專案存的對不上）不停用，按了在狀態列寫原因。
- 這首記住的設定（settings §9.1 `records/lyrics.json`）：辨識結果按「套用」時照目前的狀態整份重寫（沒有要記的就拿掉那一筆）；
  復原、重做那一步時跟著改。一鍵還原不寫。對話框的「這首不自動分軌」：勾了，自動分軌的項目全部還原並停用，套用時一起還原、
  記住之後這首不跑自動分軌；取消勾選只是不再記住。開檔時照紀錄做的寫在提示列（`document.record_text`），對不回的附「從紀錄中移除」。
- 「工具 ▸ 慣例 Profile ▸ 依慣例辨識目前歌詞…」：在目前文件的複本上跑辨識（只分主軌上的行，既有的翻譯、羅馬字軌當作成立的欄），
  預覽用同一種清單（`preview`：勾著的是「套用」，預設全部勾），取消勾選的不套用；一個復原步驟。不改開檔時的辨識結果、不寫紀錄。
  認不出的成對行逐項選分類（留在主軌、各條翻譯／羅馬字／同時歌詞軌或新的軌、假名行；PV-55），和勾選一起套用。
- 對話框怎麼顯示可以換掉（測試用 `Recognition.run`）。
"""

import json

import karastella
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import translate
from PySide6.QtCore import QEvent, QObject, Qt
from PySide6.QtGui import QAction, QGuiApplication
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDialog,
    QHBoxLayout,
    QLabel,
    QMenu,
    QPushButton,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
)

from karastella_studio.lyrics_table import track_name

CHECK = 0
COLUMNS = 4

# 分區的順序（dialogs §9.3；效果疊層排在最前面——它在所有辨識之前跑）
SECTIONS = (
    "layers",
    "moved",
    "reading_ab",
    "reading_c",
    "reading_same",
    "unaligned",
    "suggested",
    "unclassified",
    "too_big",
    "incomplete",
    "reordered",
    "lost_times",
    "readings_removed",
    "independent",
    "reanchored",
    "no_raw",
    "doubts",
    "neutral_first",
    "all_neutral",
    "repaired",
    "info",
    "title_display",
    "credits",
    "end_mark",
    "prefix",
    "singers",
)


def section_text(key):
    return {
        "layers": translate("Recognition", "效果疊層（ASS）"),
        "moved": translate("Recognition", "分到哪條軌的行"),
        "reading_ab": translate("Recognition", "變成讀音的行（有依據 (a) 或 (b)）"),
        "reading_c": translate("Recognition", "變成讀音的行（只靠 (c) 或雙行檔）"),
        "reading_same": translate("Recognition", "變成讀音的行（和主行文字相同）"),
        "unaligned": translate("Recognition", "未對齊的整行假名"),
        "suggested": translate("Recognition", "建議改為同時歌詞軌的行"),
        "unclassified": translate("Recognition", "無法辨識的"),
        "too_big": translate("Recognition", "未分軌的同時間行組（組過大）"),
        "incomplete": translate("Recognition", "未處理完成"),
        "reordered": translate("Recognition", "多時間行的重新排列"),
        "lost_times": translate("Recognition", "捨棄的時間"),
        "readings_removed": translate("Recognition", "移動行時移除的讀音"),
        "independent": translate("Recognition", "改為 independent 的行"),
        "reanchored": translate("Recognition", "變更錨點的檔頭標籤"),
        "no_raw": translate("Recognition", "無原文可保持原樣寫出的假名行"),
        "doubts": translate("Recognition", "可能分軌錯誤的提示"),
        "neutral_first": translate("Recognition", "第一行為中性、整組未分軌的同時間行組"),
        "all_neutral": translate("Recognition", "整組皆為中性、未分軌的同時間行組"),
        "repaired": translate("Recognition", "辨識移動之行的原有配對"),
        "info": translate("Recognition", "資訊行"),
        "title_display": translate("Recognition", "顯示標題"),
        "credits": translate("Recognition", "補上的製作資訊"),
        "end_mark": translate("Recognition", "結尾標記"),
        "prefix": translate("Recognition", "演唱者前綴"),
        "singers": translate("Recognition", "新增的演唱者"),
    }[key]


def section_of(entry, data):
    """這一項放在哪一區；cue 內的一行併進它去處的那一列（不另列）時回 None。"""
    kind = entry["item"]
    if kind == "reading":
        basis = data.get("basis")
        if basis in ("a_or_b", "a_and_b"):
            return "reading_ab"
        if basis == "same":
            return "reading_same"
        return "reading_c"
    if kind == "group_skipped":
        return {"too_big": "too_big", "neutral_first": "neutral_first"}.get(data.get("why"), "all_neutral")
    return {
        "layer_copy": "layers",
        "moved": "moved",
        "unaligned": "unaligned",
        "incomplete": "incomplete",
        "reordered": "reordered",
        "lost_times": "lost_times",
        "readings_removed": "readings_removed",
        "made_independent": "independent",
        "reanchored": "reanchored",
        "no_raw": "no_raw",
        "maybe_wrong": "doubts",
        "repaired": "repaired",
        "info_line": "info",
        "title_display": "title_display",
        "credit_added": "credits",
        "end_mark": "end_mark",
        "prefix": "prefix",
        "continued": "prefix",
        "singer_added": "singers",
        "singer_reading": "singers",
    }.get(kind)


def credit_role_text(role):
    from karastella_studio.metainfo import role_text

    try:
        return role_text(role)
    except KeyError:
        return role or ""


def describe(entry, data):
    """「說明」欄（這一項做了什麼）。"""
    kind = entry["item"]
    host = entry.get("host") or "—"
    if kind == "moved":
        return translate("Recognition", "分到「{0}」").format(track_name(entry["track"])) if entry.get("track") else ""
    if kind == "reading":
        # 部分對齊（authoring-conventions §6.6 第 5 步）：對得上的標了讀音，列出沒對上的那幾段
        if data.get("unresolved"):
            return translate("Recognition", "併入「{0}」的讀音（部分對齊，未對上：{1}）").format(host, "、".join(data["unresolved"]))
        return translate("Recognition", "併入「{0}」的讀音").format(host)
    if kind == "unaligned":
        return translate("Recognition", "放入「{0}」的未對齊整行假名").format(host)
    if kind == "group_skipped":
        return translate("Recognition", "{0} 行同時開始，整組未分軌").format(len(data.get("lines", [])))
    if kind == "reordered":
        return translate("Recognition", "{0} 行已變更位置").format(len(data.get("lines", [])))
    if kind == "lost_times":
        return translate("Recognition", "{0} 個時間無法保存").format(data.get("count", 0))
    if kind == "readings_removed":
        return translate("Recognition", "移除 {0} 個讀音").format(data.get("count", 0))
    if kind == "made_independent":
        return translate("Recognition", "原有的讀音改為獨立的時間")
    if kind == "reanchored":
        return translate("Recognition", "檔頭標籤的錨點改至此行")
    if kind == "no_raw":
        return translate("Recognition", "寫出時無原文可保持原樣")
    if kind == "maybe_wrong":
        what = (
            translate("Recognition", "可能主客對調")
            if data.get("kind") == "swapped"
            else translate("Recognition", "可能是讀音")
        )
        if entry.get("track"):
            what = translate("Recognition", "{0}（{1}）").format(what, track_name(entry["track"]))
        return translate("Recognition", "{0}：可使用「移到軌」或還原").format(what)
    if kind == "repaired":
        return translate("Recognition", "配對已改至另一行")
    if kind == "incomplete":
        return translate("Recognition", "自動分軌超過上限，本次整首未分軌")
    if kind == "layer_copy":
        return translate("Recognition", "{0} 層改為原樣行").format(len(data.get("copies", [])))
    if kind == "info_line":
        return translate("Recognition", "標記為資訊行")
    if kind == "title_display":
        return translate("Recognition", "填入顯示標題")
    if kind == "credit_added":
        return translate("Recognition", "補入製作資訊（{0}）").format(credit_role_text(data.get("role")))
    if kind == "end_mark":
        return translate("Recognition", "標成結尾標記")
    if kind == "prefix":
        return translate("Recognition", "移除前綴「{0}」，設為此行的演唱者").format(data.get("prefix", ""))
    if kind == "continued":
        return translate("Recognition", "沿用前一行的演唱者")
    if kind == "singer_added":
        return translate("Recognition", "新增演唱者")
    if kind == "singer_reading":
        return translate("Recognition", "前綴的讀音填進演唱者的讀音")
    return ""


def refusal_text(why, status=None):
    if why == "no_recognition":
        if status == "mismatch":
            return translate(
                "Recognition",
                "專案儲存的辨識結果與目前的辨識設定或程式版本不一致，無法逐項還原。",
            )
        return translate("Recognition", "此文件沒有開檔時的辨識結果（新文件，或專案中未儲存）。")
    return {
        "nothing_to_revert": translate("Recognition", "沒有可還原的辨識（均已還原，或之後已被修改）。"),
        "stale_plan": translate("Recognition", "文件已變更，請重新執行。"),
        "read_only": translate("Recognition", "此文件僅供檢視，無法修改。"),
    }.get(why, why)


class ResultsDialog(Dialog):
    """`entries`：`recognition_items` 加上 `section`、`number`（歌詞表上的行號）、`notes`（診斷來的提示）；
    `units`：`recognition_units`。`jump(target)`：跳至位置。勾著的組在 `self.want`（組的索引 → 還原著沒）。"""

    def __init__(self, win, entries, units, jump=None, no_split=None, preview=False, choice_options=None):
        """`no_split`：「這首不自動分軌」目前的值；None＝記不了（沒有設定資料夾、或這份文件沒有紀錄的鍵），不顯示。
        `preview`：依慣例辨識的預覽——勾著的是「套用」，預設全部勾。`choice_options`：認不出的成對行可以選的分類
        `[(文字, 值)]`（值是 None＝留在主軌，或 (分類, 值)，見 `Session.convention_plan`）。"""
        super().__init__(win)
        self.preview = preview
        self.choice_options = choice_options or []
        # 認不出的那一行（行 id）→ 選的分類（None＝留在主軌）
        self.choices = {}
        self.setObjectName("dialog.convention" if preview else "dialog.recognition")
        self.setWindowTitle(
            translate("Recognition", "依慣例辨識目前歌詞（預覽）") if preview else translate("Recognition", "開檔時的辨識結果")
        )
        self._jump = jump
        self._filling = False
        self.entries = entries
        self.units = units
        # 組 → 還原著沒（一開始照目前的狀態）
        self.want = {u: preview or state == "reverted" for u, (_items, state) in enumerate(units)}
        self._initial = dict(self.want)
        # 自動分軌的組（「這首不自動分軌」勾了就全部還原、停用）
        self.split_units = {e["unit"] for e in entries if e.get("family") == "split" and e["role"] == "change" and e.get("unit") is not None}
        col = QVBoxLayout(self)
        self.summary = QLabel(
            translate(
                "Recognition",
                "勾選的項目即為已還原：勾選＝還原為讀入時的狀態，取消勾選已還原的項目＝依開檔時的結果重新套用。"
                "涉及同一行的項目將一併還原。之後已修改的項目無法還原。",
            )
        )
        if preview:
            self.summary.setText(
                translate(
                    "Recognition",
                    "勾選的項目將會套用：取消勾選的項目不套用（涉及同一行的項目一併處理）。既有的翻譯、羅馬字軌視為成立的欄。",
                )
            )
        self.summary.setObjectName("recognition.summary")
        self.summary.setWordWrap(True)
        col.addWidget(self.summary)
        if not entries:
            self.summary.setText(translate("Recognition", "開檔時的辨識未做任何變更（此曲依記住的設定不自動分軌）。"))
        self.tree = hinted(QTreeWidget())
        self.tree.setObjectName("recognition.list")
        self.tree.setUniformRowHeights(True)
        self.tree.setHeaderLabels(
            [
                translate("Recognition", "行"),
                translate("Recognition", "文字"),
                translate("Recognition", "說明"),
                translate("Recognition", "狀態"),
            ]
        )
        self.tree.itemDoubleClicked.connect(lambda *_: self.jump_current())
        self.tree.itemChanged.connect(self._changed)
        self.tree.installEventFilter(self)
        self.tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.tree.customContextMenuRequested.connect(self._menu)
        col.addWidget(self.tree, 1)
        hint = QLabel(translate("Recognition", "↑↓ 移動　Enter 跳至位置　Space 切換勾選　Menu 鍵：更多\n套用後可用 Ctrl+Z 復原"))
        hint.setObjectName("recognition.hint")
        col.addWidget(hint)
        buttons = QHBoxLayout()
        self.no_split_start = no_split
        self.no_split = QCheckBox(translate("Recognition", "此曲不自動分軌(&N)"))
        self.no_split.setObjectName("recognition.noSplit")
        self.no_split.setToolTip(
            translate("Recognition", "勾選時：自動分軌的項目全部還原，並記住此曲之後不執行自動分軌（其他辨識照常）。取消勾選僅表示不再記住。")
        )
        self.no_split.setChecked(bool(no_split))
        self.no_split.setVisible(no_split is not None and not preview)
        self.no_split.toggled.connect(self._no_split_toggled)
        buttons.addWidget(self.no_split)
        buttons.addStretch(1)
        self.close_button = QPushButton(translate("Recognition", "關閉"))
        self.close_button.setObjectName("recognition.close")
        self.close_button.clicked.connect(self.reject)
        self.apply_button = QPushButton()
        self.apply_button.setObjectName("recognition.apply")
        self.apply_button.clicked.connect(self.accept)
        self.apply_button.setAutoDefault(False)
        self.close_button.setDefault(True)
        buttons.addWidget(self.close_button)
        buttons.addWidget(self.apply_button)
        col.addLayout(buttons)
        self._build()
        self.resize(860, 480)

    # ------------------------------------------------------------------ 內容

    def _build(self):
        self._filling = True
        self.tree.clear()
        self.sections = {}
        by_section = {}
        for e in self.entries:
            if e["section"] is not None:
                by_section.setdefault(e["section"], []).append(e)
        for key in SECTIONS:
            rows = by_section.get(key)
            if not rows:
                continue
            top = QTreeWidgetItem([translate("Recognition", "{0}（{1}）").format(section_text(key), len(rows)), "", "", ""])
            top.setData(0, Qt.ItemDataRole.UserRole, {"section": key})
            top.setFlags(top.flags() & ~Qt.ItemFlag.ItemIsUserCheckable)
            self.tree.addTopLevelItem(top)
            self.sections[key] = top
            if key == "moved":
                # 依目標軌分小區
                subs = {}
                for e in rows:
                    label = track_name(e["track"]) if e.get("track") else "—"
                    if label not in subs:
                        sub = QTreeWidgetItem([translate("Recognition", "分到「{0}」").format(label), "", "", ""])
                        sub.setData(0, Qt.ItemDataRole.UserRole, {"section": key, "sub": label})
                        sub.setFlags(sub.flags() & ~Qt.ItemFlag.ItemIsUserCheckable)
                        top.addChild(sub)
                        subs[label] = sub
                    self._add_row(subs[label], e)
            else:
                for e in rows:
                    self._add_row(top, e)
            top.setExpanded(True)
            for i in range(top.childCount()):
                top.child(i).setExpanded(True)
        self._filling = False
        self._sync()
        for i in range(COLUMNS):
            self.tree.resizeColumnToContents(i)
        if self.tree.topLevelItemCount():
            self.tree.setCurrentItem(self.tree.topLevelItem(0))

    def _add_row(self, parent, e):
        item = QTreeWidgetItem([e.get("number") or "—", e.get("text") or e.get("singer") or "—", e.get("describe") or "", ""])
        item.setData(0, Qt.ItemDataRole.UserRole, e)
        item.setFlags(item.flags() & ~Qt.ItemFlag.ItemIsUserCheckable)
        parent.addChild(item)
        line = e.get("choice_line")
        if line is not None and self.choice_options:
            box = QComboBox()
            box.setObjectName("recognition.choice")
            for text, value in self.choice_options:
                box.addItem(text, value)
            self.choices.setdefault(line, None)
            box.activated.connect(lambda i, b=box, ln=line: self.set_choice(ln, b.itemData(i)))
            self.tree.setItemWidget(item, 3, box)

    def focus_line(self, line):
        """選到講這一行的那一列、捲到看得見（驗證面板的「依慣例辨識目前歌詞…」）。"""
        for it, e in self._rows():
            if line in (e.get("choice_line"), e.get("line_id"), (e.get("jump") or (None, None))[1]):
                self.tree.setCurrentItem(it)
                self.tree.scrollToItem(it)
                self.tree.setFocus(Qt.FocusReason.OtherFocusReason)
                return True
        return False

    def _unit_state(self, u):
        return self.units[u][1] if u is not None and 0 <= u < len(self.units) else None

    def _linked(self, u):
        """同一組裡有改動的項目有幾項。"""
        return sum(1 for e in self.entries if e.get("unit") == u and e["role"] == "change" and e["section"] is not None)

    def _rows(self):
        stack = [self.tree.topLevelItem(i) for i in range(self.tree.topLevelItemCount())]
        while stack:
            it = stack.pop()
            e = it.data(0, Qt.ItemDataRole.UserRole)
            if "index" in e or "note" in e:
                yield it, e
            stack.extend(it.child(i) for i in range(it.childCount()))

    def _sync(self):
        """勾選、狀態欄與分區的三態照 `want` 重畫；套用按鈕照差多少寫。"""
        self._filling = True
        forced = self.no_split.isChecked()
        for it, e in self._rows():
            u = e.get("unit")
            state = self._unit_state(u)
            checkable = e["role"] == "change" and state in ("recognized", "reverted") and not (forced and u in self.split_units)
            flags = it.flags()
            if e["role"] == "change" and state is not None:
                it.setFlags(flags | Qt.ItemFlag.ItemIsUserCheckable if checkable else flags & ~Qt.ItemFlag.ItemIsUserCheckable)
                it.setCheckState(CHECK, Qt.CheckState.Checked if self.want.get(u) else Qt.CheckState.Unchecked)
                it.setDisabled(not checkable)
            if state == "edited":
                status = translate("Recognition", "之後已被修改，無法還原（復原該次編輯後即可還原）")
            elif forced and u in self.split_units and e["role"] == "change":
                status = translate("Recognition", "這首歌不自動分軌，將一併還原")
            elif e["role"] == "change" and state is not None and self.preview:
                status = translate("Recognition", "套用") if self.want.get(u) else translate("Recognition", "不套用")
                n = self._linked(u)
                if n > 1:
                    status = translate("Recognition", "{0}；同組 {1} 項一併處理").format(status, n)
            elif e["role"] == "change" and state is not None:
                status = (
                    translate("Recognition", "已還原")
                    if self.want.get(u)
                    else translate("Recognition", "依辨識結果")
                )
                n = self._linked(u)
                if n > 1:
                    status = translate("Recognition", "{0}；連帶還原同組 {1} 項").format(status, n)
            elif e["role"] == "dependent" and state is not None:
                status = (
                    translate("Recognition", "已隨同組還原")
                    if self.want.get(u)
                    else translate("Recognition", "隨同組還原")
                )
            elif e.get("choice_line") is not None and self.choice_options:
                status = ""
            else:
                status = translate("Recognition", "僅列出")
            it.setText(3, status)
        for top in self.sections.values():
            self._tri(top)
        self._filling = False
        back, again = self.counts()
        if self.preview:
            n = back + sum(1 for v in self.choices.values() if v is not None)
            self.apply_button.setText(translate("Recognition", "套用（{0} 項）(&A)").format(n))
            self.apply_button.setEnabled(n > 0)
            return
        self.apply_button.setText(translate("Recognition", "套用（還原 {0} 項、重新套用 {1} 項）(&A)").format(back, again))
        self.apply_button.setEnabled(bool(back or again) or self.no_split_changed())

    def no_split_changed(self):
        return self.no_split_start is not None and self.no_split.isChecked() != bool(self.no_split_start)

    def _no_split_toggled(self, on):
        for u in self.split_units:
            if self._unit_state(u) not in ("recognized", "reverted"):
                continue
            # 勾了：全部還原；取消：回到打開對話框時的樣子（這次的狀態不變）
            self.want[u] = True if on else self._initial.get(u, False)
        self._sync()

    def _tri(self, node):
        """分區（與小區）的三態：看底下能勾的列。"""
        states = []
        for i in range(node.childCount()):
            c = node.child(i)
            e = c.data(0, Qt.ItemDataRole.UserRole)
            if "sub" in e:
                s = self._tri(c)
                if s is not None:
                    states.append(s)
            elif c.flags() & Qt.ItemFlag.ItemIsUserCheckable:
                states.append(c.checkState(CHECK))
        if not states:
            return None
        if all(s == Qt.CheckState.Checked for s in states):
            st = Qt.CheckState.Checked
        elif all(s == Qt.CheckState.Unchecked for s in states):
            st = Qt.CheckState.Unchecked
        else:
            st = Qt.CheckState.PartiallyChecked
        node.setFlags(node.flags() | Qt.ItemFlag.ItemIsUserCheckable)
        node.setCheckState(CHECK, st)
        return st

    def counts(self):
        """（要還原的項數, 要重新套用的項數）：有改動的項目才算。"""
        back = again = 0
        for e in self.entries:
            u = e.get("unit")
            if e["role"] != "change" or e["section"] is None or u is None:
                continue
            state = self._unit_state(u)
            if state == "recognized" and self.want.get(u):
                back += 1
            elif state == "reverted" and not self.want.get(u):
                again += 1
        return back, again

    def set_choice(self, line, value):
        """認不出的那一行選的分類（None＝留在主軌）。"""
        self.choices[line] = value
        self._sync()

    def line_choices(self):
        """`Session.convention_plan` 的 choices：`[(行 id, 分類, 值)]`（留在主軌的不列）。"""
        return [(line, v[0], v[1]) for line, v in self.choices.items() if v is not None]

    def skipped(self):
        """預覽：取消勾選的項目（整組的索引）。"""
        out = []
        for u, (items, _state) in enumerate(self.units):
            if not self.want.get(u):
                out.extend(items)
        return out

    def chosen(self):
        """（要還原的項目, 要重新套用的項目）：整組的索引。"""
        back, again = [], []
        for u, (items, state) in enumerate(self.units):
            if state == "recognized" and self.want.get(u):
                back.extend(items)
            elif state == "reverted" and not self.want.get(u):
                again.extend(items)
        return back, again

    # ------------------------------------------------------------------ 勾選

    def set_unit(self, u, on):
        if u is None or self._unit_state(u) not in ("recognized", "reverted"):
            return
        self.want[u] = on
        self._sync()

    def set_section(self, node, on):
        stack = [node]
        while stack:
            n = stack.pop()
            for i in range(n.childCount()):
                c = n.child(i)
                e = c.data(0, Qt.ItemDataRole.UserRole)
                if "sub" in e:
                    stack.append(c)
                elif c.flags() & Qt.ItemFlag.ItemIsUserCheckable:
                    self.want[e["unit"]] = on
        self._sync()

    def _changed(self, item, column):
        if self._filling or column != CHECK:
            return
        e = item.data(0, Qt.ItemDataRole.UserRole)
        on = item.checkState(CHECK) != Qt.CheckState.Unchecked
        if "index" in e:
            self.set_unit(e.get("unit"), on)
        else:
            self.set_section(item, item.checkState(CHECK) == Qt.CheckState.Checked)

    def toggle_current(self):
        item = self.tree.currentItem()
        if item is None or not (item.flags() & Qt.ItemFlag.ItemIsUserCheckable):
            return
        e = item.data(0, Qt.ItemDataRole.UserRole)
        if "index" in e:
            self.set_unit(e.get("unit"), not self.want.get(e.get("unit")))
        else:
            self.set_section(item, item.checkState(CHECK) != Qt.CheckState.Checked)

    def _section_node(self):
        item = self.tree.currentItem()
        while item is not None and item.parent() is not None:
            item = item.parent()
        return item

    # ------------------------------------------------------------------ 其他動作

    def jump_current(self):
        item = self.tree.currentItem()
        if item is None or self._jump is None:
            return
        target = item.data(0, Qt.ItemDataRole.UserRole).get("jump")
        if target is not None:
            self._jump(target)

    def copy_list(self):
        lines = []
        for i in range(self.tree.topLevelItemCount()):
            top = self.tree.topLevelItem(i)
            lines.append(top.text(0))
            stack = [(top.child(k), 1) for k in reversed(range(top.childCount()))]
            while stack:
                it, depth = stack.pop()
                lines.append("\t" * depth + "\t".join(it.text(c) for c in range(COLUMNS) if it.text(c)))
                stack.extend((it.child(k), depth + 1) for k in reversed(range(it.childCount())))
        QGuiApplication.clipboard().setText("\n".join(lines))

    def build_context_menu(self):
        """D1：跳至位置 ― 還原 ☑ ― 整區勾選／整區取消 ― 收合這一區／展開這一區 ― 複製清單。"""
        menu = QMenu(self)
        item = self.tree.currentItem()
        e = item.data(0, Qt.ItemDataRole.UserRole) if item is not None else {}

        def act(name, text, slot, enabled=True):
            a = QAction(text, menu)
            a.setObjectName(name)
            a.setEnabled(enabled)
            a.triggered.connect(slot)
            menu.addAction(a)
            return a

        act("recognition.jump", translate("Recognition", "跳至位置(&J)"), self.jump_current, e.get("jump") is not None)
        menu.addSeparator()
        if "index" in e and item.flags() & Qt.ItemFlag.ItemIsUserCheckable:
            a = act(
                "recognition.toggle",
                translate("Recognition", "套用(&P)") if self.preview else translate("Recognition", "還原(&R)"),
                self.toggle_current,
            )
            a.setCheckable(True)
            a.setChecked(bool(self.want.get(e.get("unit"))))
            menu.addSeparator()
        top = self._section_node()
        if top is not None and top.flags() & Qt.ItemFlag.ItemIsUserCheckable:
            act("recognition.checkSection", translate("Recognition", "整區勾選(&A)"), lambda: self.set_section(top, True))
            act("recognition.uncheckSection", translate("Recognition", "整區取消(&N)"), lambda: self.set_section(top, False))
            menu.addSeparator()
        if top is not None:
            if top.isExpanded():
                act("recognition.collapse", translate("Recognition", "收合這一區(&O)"), lambda: self._collapse(top))
            else:
                act("recognition.expand", translate("Recognition", "展開這一區(&E)"), lambda: top.setExpanded(True))
            menu.addSeparator()
        act("recognition.copy", translate("Recognition", "複製清單(&C)"), self.copy_list)
        return menu

    def _collapse(self, top):
        top.setExpanded(False)
        self.tree.setCurrentItem(top)

    def _menu(self, pos):
        self.build_context_menu().exec(self.tree.viewport().mapToGlobal(pos))

    def eventFilter(self, obj, e):
        if (
            obj is self.tree
            and e.type() == QEvent.Type.ShortcutOverride
            and e.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter, Qt.Key.Key_Space)
        ):
            # 清單自己的鍵：不讓主視窗的快捷鍵（例：Space 播放／暫停）先拿走
            e.accept()
            return True
        if obj is self.tree and e.type() == QEvent.Type.KeyPress and e.key() in (Qt.Key.Key_Return, Qt.Key.Key_Enter):
            # Enter 在清單上是「跳至位置」，不按到套用（dialogs §2）
            self.jump_current()
            return True
        if obj is self.tree and e.type() == QEvent.Type.KeyPress and e.key() == Qt.Key.Key_Space:
            self.toggle_current()
            return True
        return super().eventFilter(obj, e)


class Recognition(QObject):
    """辨識結果的指令：`tools.conventions.openResults`、`tools.conventions.revert`，與提示列的「檢視…」「還原」。"""

    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, document, registry, editing, settings=None):
        super().__init__(win)
        self.win = win
        self.doc = document
        self.reg = registry
        self.editing = editing
        self.settings = settings
        registry.action("tools.conventions.openResults").triggered.connect(self.open_results)
        registry.action("tools.conventions.revert").triggered.connect(self.revert_all)
        registry.action("tools.conventions.recognize").triggered.connect(self.recognize_by_convention)
        registry.action("tools.conventions.roles").triggered.connect(self.assign_roles)
        document.prompt_view.clicked.connect(self.open_results)
        document.prompt_revert.clicked.connect(self.revert_all)
        document.prompt_forget.clicked.connect(self.forget_unmatched)
        document.prompt_roles.clicked.connect(self.assign_roles)
        self._labels = (None, None)
        editing.applied.connect(self._applied)
        document.sessionChanged.connect(self._reset_labels)

    # ------------------------------------------------------------------ 這首記住的設定

    def _reset_labels(self):
        self._labels = (None, None)

    def _record_key(self):
        s = self.doc.session
        if self.settings is None or s is None:
            return None
        key = s.song_record_key()
        return None if key is None else json.loads(key)

    def remember(self):
        """照目前的狀態整份重寫這首的紀錄（沒有要記的就拿掉那一筆）。寫不進去時在狀態列寫明。"""
        key = self._record_key()
        if key is None:
            return
        value = json.loads(self.doc.session.song_record())
        from karastella_studio.interlude import record_has_content

        if record_has_content(value):
            saved = self.settings.remember("lyrics", key, value)
        else:
            saved = self.settings.forget("lyrics", key)
        if not saved.ok:
            self._say(translate("Recognition", "這首記住的設定未能儲存（{0}）。").format(saved.code))
            return
        # 桌面歌詞開著同一首時照新的紀錄（dialogs §9.3；沒在執行就略過）
        from karastella_studio.messages import notify_lyrics

        notify_lyrics("records")

    def forget_unmatched(self):
        """提示列的「從紀錄中移除」：對不回的項目從紀錄拿掉（照目前的狀態重寫）。"""
        self.remember()
        self.doc.prompt_forget.hide()
        self._say(translate("Recognition", "無法對應的項目已從此曲記住的設定中移除。"))

    def _applied(self, cs):
        # 套用、復原、重做辨識結果的套用那一步時，紀錄跟著改（照目前的狀態重寫；一鍵還原那一步不寫）。
        # 只在復原與重做的那兩步換了的時候看——移動選取也會送變更集，那時不寫。
        labels = (cs.get("undo"), cs.get("redo"))
        if labels == self._labels:
            return
        self._labels = labels
        if any(label is not None and label[0] in ("recognition_apply", "recognize_roles") for label in labels):
            self.remember()

    def _say(self, text):
        self.win.statusBar().showMessage(text, 8000)

    def _refused(self, e):
        why = e.args[0] if e.args else ""
        s = self.doc.session
        self._say(refusal_text(why, s.recognition_status() if s is not None else None))

    def entries(self, convention=False):
        """清單的每一列：辨識結果逐項，加上辨識的建議與認不出的（開檔時的診斷，只列出）。`convention`：依慣例辨識的預覽。"""
        s = self.doc.session
        items = s.convention_items() if convention else s.recognition_items()
        out = []
        cue_rows = {}
        for e in items:
            data = json.loads(e["data"]) if e.get("data") else {}
            if e["item"] == "cue_line":
                cue_rows[data.get("line")] = e
        for e in items:
            data = json.loads(e["data"]) if e.get("data") else {}
            e = dict(e)
            e["section"] = section_of(e, data)
            e["describe"] = describe(e, data)
            if data.get("line") in cue_rows and e["item"] in ("moved", "reading", "unaligned"):
                e["describe"] = translate("Recognition", "{0}（cue 內的一行）").format(e["describe"])
            e["number"] = self._number(e.get("jump"))
            out.append(e)
        try:
            diags = [] if convention else json.loads(s.diagnostics_json()[1])
        except (ValueError, IndexError):
            diags = []
        if convention:
            # 依慣例辨識：認不出的成對行逐項選分類
            for _track, line in s.convention_unclassified():
                diags.append({"code": "recognize.unclassified", "at": {"line": line}, "choice": True})
        for d in diags:
            key = {"recognize.suggest_simultaneous": "suggested", "recognize.unclassified": "unclassified"}.get(d.get("code"))
            if key is None:
                continue
            line = (d.get("at") or {}).get("line")
            r = s.row_of_line(line) if line is not None else None
            row = s.rows(r, r + 1)[0] if r is not None else None
            jump = (row[1], row[2]) if row is not None else None
            out.append(
                {
                    "note": True,
                    "section": key,
                    "role": "note",
                    "unit": None,
                    "text": "".join(u[1] for u in row[7]) if row is not None else None,
                    "describe": translate("Recognition", "保留在主軌；可使用「移到軌」") if key == "suggested" else translate("Recognition", "無法區分是翻譯、讀音或另一部；保留在主軌"),
                    "number": self._number(jump),
                    "jump": jump,
                    "choice_line": line if d.get("choice") else None,
                }
            )
        return out

    def choice_options(self):
        """認不出的成對行可以選的分類：留在主軌、各條翻譯／羅馬字／同時歌詞軌與新的軌、假名行。"""
        s = self.doc.session
        opts = [(translate("Recognition", "留在主軌"), None)]
        kinds = (
            ("translation", translate("Recognition", "翻譯")),
            ("romanization", translate("Recognition", "羅馬字")),
            ("simultaneous", translate("Recognition", "同時歌詞")),
        )
        tracks = s.track_list()
        for role, name in kinds:
            for track, r, label in tracks:
                if r == role:
                    opts.append((translate("Recognition", "{0}：{1}").format(name, track_name(label)), ("track", str(track))))
            opts.append((translate("Recognition", "{0}：新的軌").format(name), ("new", role)))
        opts.append((translate("Recognition", "假名行"), ("kana", None)))
        return opts

    def _number(self, jump):
        s = self.doc.session
        if jump is None:
            return None
        r = s.row_of(jump[0], jump[1])
        return str(s.rows(r, r + 1)[0][3]) if r is not None else None

    def _check_ready(self):
        s = self.doc.session
        if s is None:
            return False
        status = s.recognition_status()
        if status != "ready":
            self._say(refusal_text("no_recognition", status))
            return False
        return True

    def open_results(self):
        if not self._check_ready():
            return
        s = self.doc.session
        entries = self.entries()
        # 照紀錄不自動分軌、其他辨識也沒做事時，對話框還是要開——「這首不自動分軌」要能取消
        if not entries and not (s.no_split() and self._record_key() is not None):
            self._say(translate("Recognition", "開檔時的辨識未做任何變更。"))
            return
        writable = self._record_key() is not None
        dlg = ResultsDialog(self.win, entries, s.recognition_units(), jump=self._jump, no_split=s.no_split() if writable else None)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        back, again = dlg.chosen()
        if writable:
            s.set_no_split(dlg.no_split.isChecked())
        if not back and not again:
            # 只改了「這首不自動分軌」：只寫紀錄
            if dlg.no_split_changed():
                self.remember()
                self._say(translate("Recognition", "已更新這首記住的設定。"))
            return
        try:
            p = s.recognition_plan(back, again)
            cs = s.recognition_commit(p["revision"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)
        self._say(
            translate("Recognition", "還原 {0} 項、重新套用 {1} 項。").format(
                self._changes(p["reverted"]), self._changes(p["reapplied"])
            )
        )

    def _changes(self, indices):
        """有改動的項目有幾項（附帶的、cue 內的一行不另算）。"""
        items = {e["index"]: e for e in self.doc.session.recognition_items()}
        return sum(1 for i in indices if items.get(i, {}).get("role") == "change" and items[i]["item"] != "cue_line")

    def revert_all(self):
        """一鍵還原：還能還原的全部，之後被改過的略過。"""
        if not self._check_ready():
            return
        s = self.doc.session
        units = s.recognition_units()
        skipped = sum(
            self._changes(items) for items, state in units if state == "edited"
        )
        try:
            p = s.revert_all_plan()
        except karastella.EditRefused as e:
            self._refused(e)
            return
        try:
            cs = s.recognition_commit(p["revision"])
        except karastella.EditRefused as e:
            self._refused(e)
            return
        self.editing._apply(cs)
        text = translate("Recognition", "已還原 {0} 項、略過 {1} 項（之後已被修改）。").format(self._changes(p["reverted"]), skipped)
        self._say(text)
        # 提示列也寫上，附「檢視…」
        self.doc.show_prompt(text, view=True, revert=False)

    def recognize_by_convention(self, _checked=False, line=None):
        """依慣例辨識目前歌詞：預覽、取消勾選的不套用；一個復原步驟。`line`：先定位到這一行（驗證面板的快速修正）。"""
        s = self.doc.session
        if s is None:
            return
        try:
            s.convention_run(config_dir=self.doc.config_dir)
        except karastella.EditRefused as e:
            why = e.args[0] if e.args else ""
            self._say(
                translate("Recognition", "依慣例辨識未找到需要變更之處。")
                if why == "nothing_to_recognize"
                else refusal_text(why)
            )
            return
        entries = [e for e in self.entries(convention=True) if e["section"] is not None]
        dlg = ResultsDialog(self.win, entries, s.convention_units(), jump=self._jump, preview=True, choice_options=self.choice_options())
        if line is not None:
            dlg.focus_line(line)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            return
        try:
            p = s.convention_plan(dlg.skipped(), dlg.line_choices())
            cs = s.convention_commit(p["revision"])
        except karastella.EditRefused as e:
            self._say(self._choice_refusal(e))
            return
        self.editing._apply(cs)
        applied = {i for i in p["applied"]}
        n = sum(1 for e in entries if e["role"] == "change" and e.get("index") in applied and e["item"] != "cue_line")
        n += len(dlg.line_choices())
        self._say(translate("Recognition", "依慣例辨識：套用了 {0} 項。").format(n))

    def assign_roles(self):
        """指定每組的角色：先還原開檔時的辨識，再照對話框選的角色整首重新分軌；取消時退回還原那一步。"""
        from karastella_studio import roles

        s = self.doc.session
        if s is None:
            return
        reverted = False
        if s.recognition_status() == "ready":
            try:
                p = s.revert_all_plan()
                cs = s.recognition_commit(p["revision"])
            except karastella.EditRefused:
                cs = None
            if cs is not None:
                self.editing._apply(cs)
                reverted = True
        groups = roles.groups_of(s)
        if not groups:
            if reverted:
                self.reg.action("edit.undo").trigger()
            self._say(translate("Recognition", "主軌中沒有同時開始的行，不需指定角色。"))
            return
        dlg = roles.RolesDialog(self.win, groups)
        if self.run(dlg) != QDialog.DialogCode.Accepted:
            if reverted:
                self.reg.action("edit.undo").trigger()
            return
        chosen = dlg.roles()
        changed = roles.changed_lines(groups, chosen)
        if not changed:
            self._say(translate("Recognition", "每一行均留在主軌，無需變更。"))
            return
        try:
            p = s.roles_plan(chosen)
            cs = s.convention_commit(p["revision"])
        except karastella.EditRefused as e:
            self._say(self._choice_refusal(e))
            return
        self.editing._apply(cs)
        # 指定的角色記進這首記住的設定（下次開同一首照它重新分軌）
        self.remember()
        self.doc.prompt.hide()
        self._say(translate("Recognition", "已依指定的角色重新分軌：{0} 組、{1} 行。").format(len(groups), changed))

    def _choice_refusal(self, e):
        why = e.args[0] if e.args else ""
        if why == "none_chosen":
            return translate("Recognition", "已全部取消勾選，未套用。")
        line = e.args[1] if len(e.args) > 1 else None
        number = self._number_of_line(line)
        text = {
            "kana_has_reading": translate("Recognition", "第 {0} 行的主行已有讀音或假名行，無法再作為假名行；未套用。"),
            "kana_no_host": translate("Recognition", "第 {0} 行之前找不到同時開始的主行，無法作為假名行；未套用。"),
            "move_failed": translate("Recognition", "第 {0} 行無法移至選取的軌；未套用。"),
            "not_found": translate("Recognition", "第 {0} 行已不存在；未套用。"),
        }.get(why)
        return text.format(number or "—") if text else refusal_text(why)

    def _number_of_line(self, line):
        s = self.doc.session
        if line is None:
            return None
        r = s.row_of_line(line)
        return str(s.rows(r, r + 1)[0][3]) if r is not None else None

    def _jump(self, target):
        if target is not None:
            self.editing.on_click(target[0], target[1], "head")

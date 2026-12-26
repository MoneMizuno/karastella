"""工具 ▸ 批次整理曲目資訊…（design/dialogs §9；metadata-and-info-block §3；右鍵 D15）。

- 和批次轉換同一個骨架（`batch.BatchDialog`）：來源唯讀讀取、一次一個在背景、打點中暫停、停止時正在處理的不留、
  同名的處理。輸出到工作目錄的子資料夾（預設「批次整理」），**檔名與格式照原檔**；原檔永不改。
- 正規化（核心 `Session.normalize_meta`）：`[ti]` 的大小寫、演唱者分隔符，資訊區塊製作資訊行的冒號與標籤頭；
  其他歌詞行與時間一律不動，會丟時間的那一行不改、在結果寫明。
- 選一個檔時在下面預覽會改什麼（逐檔影響預覽）。沒有要整理的檔略過、不寫。
- 這首記住的設定不轉到另存的檔（dialogs §9.3：批次整理另存的檔不轉）。
"""

import karastella
from karastella_qt import jobs
from karastella_qt.i18n import translate
from karastella_qt.settings import Settings
from PySide6.QtWidgets import QCheckBox, QComboBox, QPlainTextEdit

from karastella_studio.batch import Batch, BatchDialog


def item_text(what, before, after, lost):
    name = {
        "title": translate("MetaBatch", "標題"),
        "artist": translate("MetaBatch", "演唱者"),
        "info_line": translate("MetaBatch", "製作資訊行"),
    }.get(what, what)
    if lost:
        return translate("MetaBatch", "{0}：{1}（將捨棄 {2} 個時間，未變更）").format(name, before, lost)
    return translate("MetaBatch", "{0}：{1} → {2}").format(name, before, after)


class MetaBatchDialog(BatchDialog):
    def __init__(self, owner):
        super().__init__(owner)
        self.setObjectName("dialog.batchMeta")
        self.setWindowTitle(translate("MetaBatch", "批次整理曲目資訊"))
        self.preview = QPlainTextEdit()
        self.preview.setObjectName("batchMeta.preview")
        self.preview.setReadOnly(True)
        self.preview.setMaximumHeight(120)
        self.preview.setPlaceholderText(translate("MetaBatch", "選取一個檔案後，此處將列出變更內容。"))
        self.layout().insertWidget(2, self.preview)
        self.tree.currentItemChanged.connect(lambda *_: self.preview_current())
        self._preview_gen = 0

    def default_folder(self):
        return translate("MetaBatch", "批次整理")

    def _build_options(self, form):
        from karastella_studio.projsettings import effective

        values = effective(self.owner.settings, None)
        self.colon_box = QComboBox()
        self.colon_box.setObjectName("batchMeta.colon")
        for v, text in (
            ("fullwidth", translate("MetaBatch", "全形（：）")),
            ("halfwidth", translate("MetaBatch", "半形（ : ）")),
            ("keep", translate("MetaBatch", "保持原樣")),
        ):
            self.colon_box.addItem(text, v)
        self.colon_box.setCurrentIndex(max(0, self.colon_box.findData(values.get("metadata.normalize_colon", "fullwidth"))))
        form.addRow(translate("MetaBatch", "冒號(&L)："), self.colon_box)
        self.case_box = QComboBox()
        self.case_box.setObjectName("batchMeta.titleCase")
        for v, text in (
            ("keep", translate("MetaBatch", "保持原樣")),
            ("as_display", translate("MetaBatch", "依顯示標題")),
            ("lower", translate("MetaBatch", "小寫")),
            ("title", translate("MetaBatch", "字首大寫")),
        ):
            self.case_box.addItem(text, v)
        self.case_box.setCurrentIndex(max(0, self.case_box.findData(values.get("metadata.normalize_title_case", "keep"))))
        form.addRow(translate("MetaBatch", "[ti] 大小寫(&I)："), self.case_box)
        self.labels_box = QCheckBox(translate("MetaBatch", "製作資訊的標籤頭統一（作詞、作曲、編曲、歌）(&H)"))
        self.labels_box.setObjectName("batchMeta.labels")
        self.labels_box.setChecked(True)
        form.addRow("", self.labels_box)
        self.artists_box = QCheckBox(translate("MetaBatch", "演唱者的分隔符統一(&A)"))
        self.artists_box.setObjectName("batchMeta.artists")
        self.artists_box.setChecked(True)
        form.addRow("", self.artists_box)
        for w in (self.colon_box, self.case_box):
            w.currentIndexChanged.connect(lambda _i: self.preview_current())
        for w in (self.labels_box, self.artists_box):
            w.toggled.connect(lambda _on: self.preview_current())

    def _build_records(self, form):
        self.records_box = None

    def option_widgets(self):
        return [self.colon_box, self.case_box, self.labels_box, self.artists_box]

    def output_ext(self, item):
        return item.path.suffix.lstrip(".") or "txt"

    def options(self):
        from karastella_studio.projsettings import effective

        values = effective(self.owner.settings, None)
        seps = []
        if self.artists_box.isChecked():
            # 設定檔沒寫時用設定的預設值（settings §8；不然「分隔符統一」什麼都不拆）
            seps = values.get("metadata.artist_separators")
            if seps is None:
                seps = Settings.defaults().get("metadata.artist_separators") or []
        return {
            "colon": self.colon_box.currentData(),
            "title_case": self.case_box.currentData(),
            "label_profile": values.get("metadata.credit_label_profile", "ja") if self.labels_box.isChecked() else None,
            "separators": [x for x in (seps or []) if isinstance(x, str)],
            "join": values.get("metadata.artist_join_separator", "、") if self.artists_box.isChecked() else "",
        }

    def work_for(self, item):
        owner, opts = self.owner, self.options()

        def work():
            s = karastella.Session.open(str(item.path), config_dir=owner.config_dir, encoding=item.forced_encoding, plugins=owner.plugins, records=False)
            items, _cs = s.normalize_meta(apply=True, **opts)
            if not any(lost == 0 for _w, _b, _a, lost in items):
                return s, None
            out = s.export(None, plugins=owner.plugins, config_dir=owner.config_dir)
            out["normalized"] = items
            return s, out

        return work

    def nothing_text(self):
        return translate("MetaBatch", "沒有需要整理之處")

    def result_notes(self, session, out, path):
        items = out.get("normalized", [])
        done = sum(1 for _w, _b, _a, lost in items if lost == 0)
        kept = sum(1 for _w, _b, _a, lost in items if lost)
        notes = [translate("MetaBatch", "整理了 %n 處", None, done)]
        if kept:
            notes.append(translate("MetaBatch", "%n 行將捨棄時間，未變更", None, kept))
        return notes

    # ------------------------------------------------------------------ 逐檔預覽

    def preview_current(self):
        sel = self.selected()
        if len(sel) != 1 or sel[0].format is None:
            self.preview.setPlainText("")
            return
        item, owner, opts = sel[0], self.owner, self.options()
        self._preview_gen += 1
        gen = self._preview_gen
        self.preview.setPlainText(translate("MetaBatch", "計算中…"))

        def work():
            s = karastella.Session.open(str(item.path), config_dir=owner.config_dir, encoding=item.forced_encoding, plugins=owner.plugins, records=False)
            return s.normalize_meta(apply=False, **opts)[0]

        def done(items):
            if gen == self._preview_gen:
                self.preview.setPlainText("\n".join(item_text(*x) for x in items) or translate("MetaBatch", "沒有需要整理之處"))

        def failed(e):
            if gen == self._preview_gen:
                self.preview.setPlainText(str(e))

        jobs.run(work, done, failed)

    def build_context_menu(self):
        """D15：移除 ― 開啟來源所在資料夾／開啟輸出所在資料夾 ― 複製結果。"""
        menu = super().build_context_menu()
        for a in list(menu.actions()):
            if a.objectName() in ("batch.menu.retry", "batch.menu.encoding"):
                menu.removeAction(a)
        # 連續的分隔線收成一條
        prev_sep = True
        for a in list(menu.actions()):
            if a.isSeparator():
                if prev_sep:
                    menu.removeAction(a)
                prev_sep = True
            else:
                prev_sep = False
        return menu


class MetaBatch(Batch):
    COMMAND = "tools.batchMeta"
    DIALOG = MetaBatchDialog

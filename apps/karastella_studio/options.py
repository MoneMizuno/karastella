"""工具 ▸ 選項…（design/dialogs §9.2；settings §8）與「工具 ▸ 重設所有提醒」。

- 14 頁，左邊清單、右邊內容：一般、外觀、輸出、編輯、打點、時間與補完、提醒、音訊、慣例、曲目資訊、歌詞探索、外掛、隱私、
  桌面歌詞。欄位照 settings §8 的鍵（宣告在 `PAGES`）；顯示的是目前的值（設定檔沒寫的用預設值，`Settings.defaults`）。
- 確定／取消／套用：只寫你動過的欄位（明確設過的值即使等於預設也寫，settings Y-4）；「照格式／照來源」一類的選項是拿掉那個鍵。
  外觀與文字大小馬上套用；其他在下次用到時照新的值（例：下次匯出、下次開檔）。
- 設定檔壞了或是較新版本存的：整頁唯讀並寫明原因；壞檔可以「改用預設值並把壞檔改名保留」。寫入失敗：就地寫明、不關閉。
- 「只用在本專案」（dialogs §9.2「範圍」；settings §4）：能被專案覆寫的欄位旁有「全域／本專案」的按鈕；選本專案時
  那個欄位改的是這份專案（核心 `Session.set_project_settings`，一個復原步驟、算未存變更），改回全域時拿掉覆寫。
  沒有開著文件或文件唯讀時停用。
- 左下角「還原這一頁的預設值」「全部還原…」：都是回到出廠預設值，
  按了先問；問完只改在畫面上，按「確定」或「套用」才存（拿掉那些鍵），按「取消」就當沒按。只用在本專案的欄位與
  不是欄位的（工作目錄、校正、記住的紀錄）不動。
- 對話框怎麼顯示可以換掉（測試用 `Options.run`）。
"""

import json
import sys

import karastella
from karastella_qt import winpos
from karastella_qt.dialogs import Dialog
from karastella_qt.emptyhint import hinted
from karastella_qt.i18n import language, translate
from PySide6.QtCore import QObject, Qt
from PySide6.QtGui import QAction, QKeySequence, QShortcut
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDoubleSpinBox,
    QFormLayout,
    QFrame,
    QGroupBox,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QListWidget,
    QMenu,
    QMessageBox,
    QPlainTextEdit,
    QPushButton,
    QScrollArea,
    QSizePolicy,
    QSpinBox,
    QStackedWidget,
    QToolButton,
    QTreeWidget,
    QTreeWidgetItem,
    QVBoxLayout,
    QWidget,
)

from karastella_studio.export import ENCODINGS
from karastella_studio.plugin_options import PluginOptions

# segment.rs 的 Rules::default（editor.segment_rules 沒寫的規則）
SEGMENT_RULE_DEFAULTS = {"sokuon": True, "youon": True, "small_vowel": True, "long_vowel": True, "hangul_word": False, "hatsuon": True, "vowel_long": True, "vowel_pair": True}
NONE = "__none__"  # 「照格式／照來源」：拿掉那個鍵


def F(key, label, kind, **kw):
    return dict(key=key, label=label, kind=kind, **kw)


def enum(*pairs):
    return [(v, lab) for v, lab in pairs]


def pages():
    """（頁的代號, 頁名, [欄位]）；欄位是 F(...)，或 ("button", 文字, 指令 ID)、("note", 文字)、("custom", 代號)。"""
    yes_no_auto = enum(("auto", translate("Options", "自動")), (True, translate("Options", "是")), (False, translate("Options", "否")))
    return [
        (
            "general",
            translate("Options", "一般"),
            [
                F(
                    "general.ui_language",
                    translate("Options", "介面語言(&L)："),
                    "enum",
                    choices=enum(("system", translate("Options", "跟隨系統")), ("zh-Hant-TW", "繁體中文"), ("ja", "日本語"), ("en", "English"), ("ko", "한국어")),
                    note=translate("Options", "重新啟動後生效（與桌面歌詞共用）"),
                ),
                ("custom", "workdir"),
                ("custom", "location"),
                F("general.autosave_minutes", translate("Options", "自動存檔間隔(&V)："), "int", min=1, max=60, suffix=translate("Options", " 分鐘")),
                F("logging.studio", translate("Options", "寫記錄檔（Studio）(&G)"), "bool", note=translate("Options", "寫在工作目錄，有大小上限與輪替")),
                ("custom", "startup_workspace"),
            ],
        ),
        (
            "appearance",
            translate("Options", "外觀"),
            [
                F(
                    "general.appearance",
                    translate("Options", "外觀(&P)："),
                    "enum",
                    choices=enum(("system", translate("Options", "跟隨系統")), ("light", translate("Options", "淺色")), ("dark", translate("Options", "深色"))),
                ),
                # 文字大小改成三區各自縮放、記在介面狀態（studio-ergonomics §3）：在畫面上調（Ctrl＋滾輪、狀態列）；
                # 歌詞表的字型、基準字級與密度在「編輯」頁
                # 即時預覽（studio-ergonomics §2）
                F(
                    "preview.position",
                    translate("Options", "預覽的位置(&R)："),
                    "enum",
                    choices=enum(
                        ("right", translate("Options", "右側")),
                        ("top", translate("Options", "上方（橫跨歌詞表與右欄）")),
                        ("hidden", translate("Options", "收起")),
                    ),
                ),
                F(
                    "preview.look",
                    translate("Options", "預覽的外觀(&K)："),
                    "enum",
                    choices=enum(
                        ("follow", translate("Options", "跟隨桌面歌詞")),
                        ("custom", translate("Options", "獨立設定")),
                        ("compact", translate("Options", "精簡條（目前這一行與下一行）")),
                    ),
                ),
                ("button", translate("Options", "從桌面歌詞複製外觀(&Y)"), "view.preview.look.copy"),
                F(
                    "preview.size",
                    translate("Options", "預覽的大小(&S)："),
                    "enum",
                    choices=enum(
                        ("fit", translate("Options", "符合預覽框")),
                        ("fixed", translate("Options", "固定比例")),
                        ("overlay", translate("Options", "和桌面歌詞同大")),
                    ),
                    note=translate("Options", "預覽上 Ctrl＋滾輪也能調（會切成固定比例）"),
                ),
                F("preview.font_scale", translate("Options", "固定比例(&X)："), "int", min=50, max=200, step=10, suffix=" %"),
                # 時間軸（studio-ergonomics §1、§5 E-2）
                F(
                    "editor.timeline_wheel",
                    translate("Options", "時間軸的滾輪（不加修飾鍵）(&W)："),
                    "enum",
                    choices=enum(
                        ("vertical", translate("Options", "上下捲動")),
                        ("horizontal", translate("Options", "左右捲動")),
                        ("zoom", translate("Options", "縮放時間刻度")),
                    ),
                    note=translate("Options", "Shift＋滾輪左右捲動、Ctrl＋滾輪縮放，不受這一項影響"),
                ),
                F(
                    "editor.timeline_follow",
                    translate("Options", "時間軸跟隨播放頭(&F)："),
                    "enum",
                    choices=enum(
                        ("page", translate("Options", "翻頁")),
                        ("center", translate("Options", "置中")),
                        ("off", translate("Options", "不跟隨")),
                    ),
                    note=translate("Options", "手動捲動後暫停跟隨，開始播放或 3 秒未捲動後恢復"),
                ),
                (
                    "note",
                    translate(
                        "Options",
                        "亦可直接在畫面上調整：Ctrl＋滾輪縮放游標所在的區域；鍵盤 Ctrl+=／Ctrl+-／Ctrl+0 作用於有焦點的區域。",
                    ),
                ),
            ],
        ),
        (
            "output",
            translate("Options", "輸出"),
            [
                (
                    "note",
                    translate(
                        "Options",
                        "此頁為「慣用輸出設定」，即匯出時的起點（此專案上次匯出的選擇與原檔的寫法優先）。"
                        "它不是程式的出廠預設值；若要恢復出廠值，請按左下角的「還原這一頁的預設值」。",
                    ),
                ),
                ("custom", "format"),
                F(
                    "output.reading_output",
                    translate("Options", "讀音輸出(&R)："),
                    "enum",
                    choices=enum(
                        ("ruby", translate("Options", "ルビ")),
                        ("dual_line", translate("Options", "雙行（假名行）")),
                        ("both", translate("Options", "兩種都寫")),
                        ("none", translate("Options", "不寫")),
                    ),
                ),
                F("output.reading_bracket", translate("Options", "字幕格式：讀音以括號內嵌(&K)"), "bool", note=translate("Options", "SRT 固定開")),
                F("output.dual_fold", translate("Options", "雙行冗餘摺疊(&D)"), "bool"),
                F(
                    "output.translation",
                    translate("Options", "翻譯輸出(&T)："),
                    "enum",
                    choices=enum(
                        ("inline", translate("Options", "寫在同一個檔案")),
                        ("separate", translate("Options", "另存為一個檔案")),
                        ("none", translate("Options", "不寫")),
                    ),
                ),
                F(
                    "output.subtitle_layout",
                    translate("Options", "字幕格式的翻譯與假名行(&U)："),
                    "enum",
                    choices=enum(
                        (NONE, translate("Options", "依格式（SRT、WebVTT 為同一個 cue；ASS 各為一個事件）")),
                        ("same", translate("Options", "同一個 cue")),
                        ("separate", translate("Options", "各自獨立")),
                    ),
                ),
                F(
                    "output.simultaneous",
                    translate("Options", "同時歌詞軌(&M)："),
                    "enum",
                    choices=enum(("insert", translate("Options", "寫入")), ("none", translate("Options", "不寫"))),
                ),
                F(
                    "output.singer_prefix",
                    translate("Options", "演唱者前綴(&I)："),
                    "enum",
                    choices=enum(
                        ("keep", translate("Options", "保持原樣")), ("rebuild", translate("Options", "依演唱者重寫")), ("none", translate("Options", "不寫"))
                    ),
                ),
                F("output.emphasis_bold", translate("Options", "強調輸出成粗體(&B)"), "bool"),
                F(
                    "output.offset",
                    translate("Options", "全曲偏移(&O)："),
                    "enum",
                    choices=enum(("keep_tag", translate("Options", "保留為標籤")), ("apply", translate("Options", "換算至時間"))),
                ),
                F(
                    "output.decimals",
                    translate("Options", "小數位數(&C)："),
                    "enum",
                    choices=enum(("auto", translate("Options", "自動")), (0, "0"), (1, "1"), (2, "2"), (3, "3")),
                ),
                F(
                    "output.decimals_dot",
                    translate("Options", "點毫秒寫法的位數(&H)："),
                    "enum",
                    choices=enum(("auto", translate("Options", "自動")), (1, "1"), (2, "2"), (3, "3")),
                ),
                F("output.encoding", translate("Options", "編碼(&E)："), "enum", choices=[(e, e.upper().replace("SHIFT_JIS", "Shift_JIS")) for e in ENCODINGS]),
                F("output.bom", translate("Options", "BOM(&Y)："), "enum", choices=yes_no_auto, note=translate("Options", "自動：ASS 帶、其他不帶")),
                F("output.newline", translate("Options", "換行(&N)："), "enum", choices=enum(("lf", "LF"), ("crlf", "CRLF"), ("cr", "CR"))),
                F("output.line_end_guard_space", translate("Options", "行尾結尾標籤後加空格(&G)"), "bool"),
                F(
                    "output.line_trailing_space",
                    translate("Options", "行尾空白(&W)："),
                    "enum",
                    choices=enum(("keep", translate("Options", "保持原樣")), ("add", translate("Options", "加上")), ("strip", translate("Options", "移除"))),
                ),
                F("output.fix_player", translate("Options", "修正播放器無法讀取的寫法(&P)"), "bool"),
                F("output.lang_tags", translate("Options", "寫出語言標記（WebVTT）(&V)"), "bool"),
                F(
                    "output.ass_styles",
                    translate("Options", "ASS 樣式(&S)："),
                    "enum",
                    choices=enum(
                        (NONE, translate("Options", "依來源（ASS 來源保留，其他使用本工具的樣式組）")),
                        ("keep", translate("Options", "保留來源的")),
                        ("tool", translate("Options", "本工具的樣式組")),
                    ),
                ),
                F(
                    "output.ass_karaoke",
                    translate("Options", "ASS 卡拉 OK 效果(&L)："),
                    "enum",
                    choices=enum(
                        (NONE, translate("Options", "依來源（ASS 來源保留，其他使用 kf）")),
                        ("keep", translate("Options", "保留來源的")),
                        ("kf", "kf"),
                        ("k", "k"),
                        ("ko", "ko"),
                    ),
                ),
                ("note", translate("Options", "有讀入來源時，匯出預設沿用原檔的寫法；此處為新文件的預設值。")),
            ],
        ),
        (
            "editor",
            translate("Options", "編輯"),
            [
                # 歌詞表的字型、基準字級與密度（studio-ergonomics §3；密度預設標準）
                ("custom", "table_font"),
                F(
                    "editor.table_density",
                    translate("Options", "歌詞表的密度(&E)："),
                    "enum",
                    choices=enum(
                        ("compact", translate("Options", "精簡")),
                        ("standard", translate("Options", "標準")),
                        ("loose", translate("Options", "寬鬆")),
                    ),
                    note=translate("Options", "僅變更間距，不變更字級；長時間打點時建議選擇精簡，可顯示較多行"),
                ),
                F("editor.show_whitespace", translate("Options", "空白可視化(&W)"), "bool"),
                F("editor.drag_audition", translate("Options", "停止時在時間軸上拖曳，播放該位置的聲音(&D)"), "bool"),
                F("editor.seek_step_ms", translate("Options", "倒退／前進（，．）的步距(&J)："), "int", min=100, max=60000, step=100, suffix=" ms"),
                F("editor.seek_step_shift_ms", translate("Options", "按著 Shift 時(&I)："), "int", min=100, max=60000, step=100, suffix=" ms"),
                F("editor.seek_step_ctrl_ms", translate("Options", "按著 Ctrl 時(&O)："), "int", min=100, max=60000, step=100, suffix=" ms"),
                F("editor.seek_step_alt_ms", translate("Options", "按著 Alt 時(&T)："), "int", min=100, max=60000, step=100, suffix=" ms"),
                F(
                    "editor.whitespace_style",
                    translate("Options", "空白的樣式(&S)："),
                    "enum",
                    choices=enum(
                        ("dot", translate("Options", "點")),
                        ("box", translate("Options", "方框")),
                        ("underline", translate("Options", "底線")),
                        ("none", translate("Options", "不畫")),
                    ),
                ),
                F(
                    "editor.latin_split",
                    translate("Options", "拉丁字分詞(&L)："),
                    "enum",
                    choices=enum(("word", translate("Options", "以單字為單位")), ("letter", translate("Options", "以字母為單位"))),
                ),
                F(
                    "editor.segment_rules",
                    translate("Options", "切分規則（只影響之後新切的行）："),
                    "booltable",
                    rules=[
                        ("sokuon", translate("Options", "促音併入前一個字(&K)")),
                        ("youon", translate("Options", "拗音併入前一個字(&Y)")),
                        ("small_vowel", translate("Options", "小寫母音併入前一個字（外來語）(&V)")),
                        ("long_vowel", translate("Options", "長音併入前一個字(&N)")),
                        ("hatsuon", translate("Options", "撥音（ん）併入前一個字(&M)")),
                        ("vowel_long", translate("Options", "拉長的母音併入前一個字（そう、せい）(&U)")),
                        ("vowel_pair", translate("Options", "雙母音併入前一個字（だい、ない）(&P)")),
                        ("hangul_word", translate("Options", "諺文以空白分詞(&H)")),
                    ],
                ),
                # 讀音自動推測（design/auto-reading §2.5；藍圖 bp-auto-reading-options；選項沒有「讀音」頁）
                ("custom", "auto_reading"),
            ],
        ),
        (
            "tap",
            translate("Options", "打點"),
            [
                F("tap.preroll_s", translate("Options", "預捲秒數(&P)："), "float", min=0.0, max=5.0, step=0.5, suffix=translate("Options", " 秒")),
                F("tap.word_line_end_stop", translate("Options", "逐字打點時行尾多一站(&E)"), "bool"),
                # 觸控打點鈕（design/tablet-adaptation §2）
                F(
                    "editor.tap_pad",
                    translate("Options", "觸控打點鈕(&T)："),
                    "enum",
                    choices=enum(
                        ("bottom", translate("Options", "視窗底部（左右兩塊）")),
                        ("toolbar", translate("Options", "控制列（一個大按鈕）")),
                    ),
                    note=translate("Options", "僅於打點模式開啟時顯示；顯示與否由「檢視 ▸ 面板 ▸ 打點區」切換"),
                ),
                F(
                    "timing.kana_whole_reading",
                    translate("Options", "讀音尚未分段時一份一站(&R)"),
                    "bool",
                    note=translate("Options", "依全假名或讀音行打點時適用；關閉時依切分規則切成一拍一拍"),
                ),
                ("button", translate("Options", "打點鍵…(&K)"), "tools.shortcuts"),
                # 遊戲手把（design/quick-tap §3）：目前只有 Windows 讀得到
                *([("custom", "gamepad")] if sys.platform == "win32" else []),
            ],
        ),
        (
            "timing",
            translate("Options", "時間與補完"),
            [
                F(
                    "timing.stall_autofill_write",
                    translate("Options", "打點時自動補停留字元(&W)："),
                    "enum",
                    choices=enum(
                        ("off", translate("Options", "關（預設）")),
                        ("tap", translate("Options", "每蓋一次章即補上剛經過的那一段")),
                        ("exit", translate("Options", "離開打點模式時列出，勾選後套用")),
                    ),
                    note=translate("Options", "只補上完全沒有時間的空格與標點；您已標記的時間一律不變更"),
                ),
                F(
                    "timing.stall_autofill_offset_ms",
                    translate("Options", "補完的提前量(&O)："),
                    "int",
                    min=0,
                    max=1000,
                    suffix=" ms",
                    note=translate("Options", "停留字元的時間寫成下一個字的時間往前這麼多"),
                ),
                F(
                    "timing.stall_autofill_detect_gap_ms",
                    translate("Options", "偵測的間隔(&G)："),
                    "int",
                    min=0,
                    max=10000,
                    suffix=" ms",
                    note=translate("Options", "前後兩個時間的間隔達到此值，且其間有未標記的停留字元時提醒"),
                ),
                F("timing.stall_autofill_include_space", translate("Options", "空白也補(&S)"), "bool", note=translate("Options", "僅影響寫入檔案的補完；顯示時一律處理空白")),
                F("timing.stall_autofill_include_symbol", translate("Options", "符號也補(&Y)"), "bool", note=translate("Options", "僅影響寫入檔案的補完；顯示時一律處理標點與符號")),
                F(
                    "timing.stall_untagged_safe_render",
                    translate("Options", "渲染期安全呈現(&R)"),
                    "bool",
                    note=translate("Options", "停留字元未標記時間時，掃光停在前一個字，最後才通過；不變更檔案。與桌面歌詞共用"),
                ),
                F("timing.stall_include_sokuon", translate("Options", "促音算停留字元(&K)"), "bool", note=translate("Options", "寫入補完與顯示均依此項；強制補上促音有時不自然。與桌面歌詞共用")),
                F(
                    "timing.last_word_cap_ms",
                    translate("Options", "最後一個字的上限(&L)："),
                    "int",
                    min=1000,
                    max=60000,
                    step=500,
                    suffix=" ms",
                    note=translate("Options", "沒有行尾時間的行，最後一個字最多唱這麼久。與桌面歌詞共用"),
                ),
            ],
        ),
        ("reminders", translate("Options", "提醒"), [("custom", "reminders")]),
        ("audio", translate("Options", "音訊"), [("custom", "audio")]),
        (
            "conventions",
            translate("Options", "慣例"),
            [
                ("custom", "profile"),
                F("conventions.recognize_info", translate("Options", "辨識資訊行、結尾標記與資訊區塊(&I)"), "bool"),
                F("conventions.recognize_prefix", translate("Options", "辨識演唱者前綴(&P)"), "bool"),
                F("conventions.recognize_split", translate("Options", "自動分軌(&S)"), "bool"),
                F("conventions.recognize_position_fill", translate("Options", "自動分軌時，依位置補判無法辨識的行(&O)"), "bool"),
                F("conventions.recognize_layers", translate("Options", "ASS 的效果疊層(&L)"), "bool"),
                ("note", translate("Options", "辨識選項與桌面歌詞共用，只有全域值。這首記住的設定可在桌面歌詞設定的「一般」頁清除。")),
                F("legacy.strip_on_import", translate("Options", "開啟歌詞檔時，清除舊檔的臨時記號(&T)"), "bool"),
                ("note", translate("Options", "臨時記號是舊歌詞檔中用來標示空格或切分位置的符號（預設為 ◆、■、➡）。清除時會在 ➡ 的位置切開單位；可用 Ctrl+Z 復原。")),
                ("custom", "lyrics_clear"),
            ],
        ),
        (
            "metadata",
            translate("Options", "曲目資訊"),
            [
                ("custom", "info_state"),
                ("goto", translate("Options", "前往「慣例」頁(&G)"), "conventions"),
                ("note", translate("Options", "下列兩項為「批次整理曲目資訊…」的初始選擇。")),
                F(
                    "metadata.normalize_colon",
                    translate("Options", "冒號(&C)："),
                    "enum",
                    choices=enum(
                        ("fullwidth", translate("Options", "全形")), ("halfwidth", translate("Options", "半形")), ("keep", translate("Options", "保持原樣"))
                    ),
                ),
                F(
                    "metadata.normalize_title_case",
                    translate("Options", "[ti] 大小寫(&T)："),
                    "enum",
                    choices=enum(
                        ("keep", translate("Options", "保持原樣")),
                        ("as_display", translate("Options", "依顯示標題")),
                        ("lower", translate("Options", "小寫")),
                        ("title", translate("Options", "字首大寫")),
                    ),
                ),
                F("metadata.artist_separators", translate("Options", "拆開演唱者用的分隔符（一行一個）(&S)："), "list", max_items=16, max_chars=16),
                F("metadata.artist_join_separator", translate("Options", "接起來用的分隔符(&J)："), "str", max_chars=16),
            ],
        ),
        ("discovery", translate("Options", "歌詞探索"), [("custom", "discovery")]),
        ("plugins", translate("Options", "外掛"), [("custom", "plugins")]),
        (
            "privacy",
            translate("Options", "隱私"),
            [
                (
                    "note",
                    translate("Options", "{app} 沒有遙測功能，預設離線，不會上傳任何資料（此頁僅供說明，無法變更）。作業系統的檔案對話框會自行記住最近使用的位置。"),
                )
            ],
        ),
        ("lyrics", translate("Options", "桌面歌詞"), [("note", translate("Options", "桌面歌詞的設定位於桌面歌詞的設定畫面（變更會即時套用至桌面歌詞與此處的即時預覽）。")), ("custom", "lyrics")]),
    ]


class OptionsDialog(Dialog):
    def __init__(self, owner):
        super().__init__(owner.win)
        self.owner = owner
        self.setObjectName("dialog.options")
        self.setWindowTitle(translate("Options", "選項"))
        self.loaded = owner.settings.load() if owner.settings is not None else None
        self.defaults = owner.defaults()
        # [preview] 是開放的表，核心沒有預設值：固定比例沒寫時是 100%
        self.defaults.setdefault("preview.font_scale", 100)
        from karastella_studio.projsettings import overrides, project_keys

        doc = getattr(owner.win, "document", None)
        self.session = doc.session if doc is not None else None
        self.proj_keys = project_keys()
        self.proj = overrides(self.session)
        self.proj_allowed = self.session is not None and self.session.read_only is None
        # 鍵 → "project"（只用在本專案）；沒列的是全域
        self.scope = {k: "project" for k in self.proj}
        self.scope_buttons = {}
        self.global_shown = {}
        self.widgets = {}
        self.fields = {}
        self.extra = {}
        self.extra_changed = False
        # 頁的代號 → 這一頁的欄位鍵（還原用）；還原後畫面上的值（確定時拿掉這些鍵）
        self.page_fields = {}
        self._building = None
        self.reset_shown = {}
        # 「打點」頁的遊戲手把一組（沒有這一組時 None）；看著手把有沒有接上
        self.pad_name = None
        self._watching = False
        col = QVBoxLayout(self)
        body = QHBoxLayout()
        self.list = QListWidget()
        self.list.setObjectName("options.pages")
        self.list.setFixedWidth(160)
        self.stack = QStackedWidget()
        body.addWidget(self.list)
        body.addWidget(self.stack, 1)
        col.addLayout(body, 1)
        self.message = QLabel()
        self.message.setObjectName("options.message")
        self.message.setWordWrap(True)
        self.message.setTextFormat(Qt.TextFormat.PlainText)
        col.addWidget(self.message)
        self.page_keys = []
        for key, name, fields in pages():
            self.page_keys.append(key)
            self.list.addItem(name)
            # 每頁可以捲：整個對話框的最小高度不跟著最高的那一頁，小螢幕上「確定」才不會跑到畫面外
            scroll = QScrollArea()
            scroll.setObjectName(f"options.scroll.{key}")
            scroll.setWidgetResizable(True)
            scroll.setFrameShape(QFrame.Shape.NoFrame)
            scroll.setWidget(self._page(key, fields))
            self.stack.addWidget(scroll)
        self._building = None
        self.list.currentRowChanged.connect(self.stack.setCurrentIndex)
        self.list.currentRowChanged.connect(lambda i: self._watch_pad(0 <= i < len(self.page_keys) and self.page_keys[i] == "tap"))
        self.list.setCurrentRow(0)
        # 分頁切換（lyrics-ui §1，和桌面歌詞設定一樣）
        for seq, step in (("Ctrl+Tab", 1), ("Ctrl+PgDown", 1), ("Ctrl+Shift+Tab", -1), ("Ctrl+PgUp", -1)):
            QShortcut(QKeySequence(seq), self, activated=lambda s=step: self.list.setCurrentRow((self.list.currentRow() + s) % self.list.count()))
        buttons = QHBoxLayout()
        # 還原：各頁的字母不同，這兩顆不設助記符（Tab 到得了；PV-412）
        self.reset_page_button = QPushButton(translate("Options", "還原這一頁的預設值"))
        self.reset_page_button.setObjectName("options.resetPage")
        self.reset_page_button.clicked.connect(self.reset_page)
        self.reset_all_button = QPushButton(translate("Options", "全部還原…"))
        self.reset_all_button.setObjectName("options.resetAll")
        self.reset_all_button.clicked.connect(self.reset_all)
        for b in (self.reset_page_button, self.reset_all_button):
            b.setAutoDefault(False)
            buttons.addWidget(b)
        self.reset_corrupt = QPushButton(translate("Options", "改用預設值，並將毀損的檔案重新命名保留(&B)"))
        self.reset_corrupt.setObjectName("options.resetCorrupt")
        self.reset_corrupt.clicked.connect(self._reset_corrupt)
        self.reset_corrupt.hide()
        buttons.addWidget(self.reset_corrupt)
        buttons.addStretch(1)
        self.ok = QPushButton(translate("Options", "確定"))
        self.ok.setObjectName("options.ok")
        self.ok.clicked.connect(self._ok)
        self.ok.setDefault(True)
        cancel = QPushButton(translate("Options", "取消"))
        cancel.setObjectName("options.cancel")
        cancel.clicked.connect(self.reject)
        self.apply_button = QPushButton(translate("Options", "套用(&A)"))
        self.apply_button.setObjectName("options.apply")
        self.apply_button.clicked.connect(self.apply)
        for b in (self.ok, cancel, self.apply_button):
            b.setAutoDefault(False)
            buttons.addWidget(b)
        col.addLayout(buttons)
        self._remember_initial()
        self._check_writable()
        if self.proj and not self.message.text():
            self.message.setText(translate("Options", "此專案有 {0} 項僅用於本專案的設定（標示為「本專案」）；變更全域設定不影響這些項目。").format(len(self.proj)))
        self.resize(860, 600)
        winpos.widen(self, [(self.stack.widget(i), self.stack) for i in range(self.stack.count())])

    # ------------------------------------------------------------------ 值

    def value(self, key):
        """全域的值（設定檔沒寫時用預設值）。"""
        if self.loaded is not None and key in self.loaded.values:
            return self.loaded.values[key]
        if self.loaded is not None and key.startswith("preview."):
            # 開放的表（[preview]）整張表是一個值：照點往裡找
            v = self.loaded.get(key)
            if v is not None:
                return v
        if key == "editor.timeline_follow":
            # 新鍵沒寫時照舊的 follow_playhead（布林）
            from karastella_studio.timeline import follow_mode

            return follow_mode(self.loaded)
        return self.defaults.get(key)

    def shown(self, key):
        """畫面上一開始顯示的值：本專案的欄位是專案的值，其他是全域的值。"""
        if self.scope.get(key) == "project" and key in self.proj:
            return self.proj[key]
        return self.value(key)

    def show_page(self, key):
        self.list.setCurrentRow(self.page_keys.index(key))

    # ------------------------------------------------------------------ 頁

    def _page(self, page, fields):
        self._building = page
        self.page_fields.setdefault(page, [])
        w = QWidget()
        w.setObjectName(f"options.page.{page}")
        form = QFormLayout(w)
        for f in fields:
            if isinstance(f, tuple):
                kind = f[0]
                if kind == "note":
                    lab = QLabel(f[1])
                    lab.setWordWrap(True)
                    lab.setTextFormat(Qt.TextFormat.PlainText)
                    form.addRow(lab)
                elif kind == "button":
                    b = QPushButton(f[1])
                    b.setObjectName(f"options.button.{f[2]}")
                    b.setAutoDefault(False)
                    ok = f[2] in self.owner.reg.ids()
                    b.setEnabled(ok)
                    b.clicked.connect(lambda _c=False, cid=f[2]: self.owner.reg.action(cid).trigger())
                    form.addRow(b)
                elif kind == "goto":
                    b = QPushButton(f[1])
                    b.setObjectName(f"options.goto.{f[2]}")
                    b.setAutoDefault(False)
                    b.clicked.connect(lambda _c=False, page=f[2]: self.show_page(page))
                    form.addRow(b)
                elif kind == "custom":
                    getattr(self, f"_custom_{f[1]}")(form)
                continue
            self._add_field(form, f)
        return w

    def _add_field(self, form, f):
        key = f["key"]
        self.fields[key] = f
        widget = self._widget(f)
        self.widgets[key] = widget
        field = widget
        if key in self.proj_keys:
            field = QWidget()
            row = QHBoxLayout(field)
            row.setContentsMargins(0, 0, 0, 0)
            row.addWidget(widget, 1)
            row.addWidget(self._scope_button(key))
        if f["kind"] == "bool":
            form.addRow(field)
        else:
            lab = QLabel(f["label"])
            lab.setBuddy(widget)
            form.addRow(lab, field)
        if f.get("note"):
            n = QLabel(f["note"])
            n.setWordWrap(True)
            n.setTextFormat(Qt.TextFormat.PlainText)
            form.addRow("", n)
        return widget

    def _scope_button(self, key):
        """「全域／本專案」（dialogs §9.2「範圍」）。"""
        b = QToolButton()
        b.setObjectName(f"options.scope.{key}")
        b.setPopupMode(QToolButton.ToolButtonPopupMode.InstantPopup)
        b.setAutoRaise(True)
        menu = QMenu(b)
        g = QAction(translate("Options", "全域設定(&G)"), menu)
        g.setObjectName(f"options.scope.{key}.global")
        g.setCheckable(True)
        pr = QAction(translate("Options", "只用在本專案(&P)"), menu)
        pr.setObjectName(f"options.scope.{key}.project")
        pr.setCheckable(True)
        g.triggered.connect(lambda _c=False, k=key: self.set_scope(k, "global"))
        pr.triggered.connect(lambda _c=False, k=key: self.set_scope(k, "project"))
        menu.addAction(g)
        menu.addAction(pr)
        b.setMenu(menu)
        b.scope_actions = (g, pr)
        if not self.proj_allowed:
            b.setEnabled(False)
            b.setToolTip(translate("Options", "未開啟可編輯的文件：只能變更全域設定。"))
        self.scope_buttons[key] = b
        self._show_scope(key)
        return b

    def _show_scope(self, key):
        b = self.scope_buttons.get(key)
        if b is None:
            return
        project = self.scope.get(key) == "project"
        b.setText(translate("Options", "本專案") if project else translate("Options", "全域"))
        g, pr = b.scope_actions
        g.setChecked(not project)
        pr.setChecked(project)

    def set_scope(self, key, scope):
        """改這個欄位的範圍：本專案時保留目前畫面上的值；改回全域時顯示全域的值。"""
        if scope == self.scope.get(key, "global"):
            self._show_scope(key)
            return
        if scope == "project":
            self.scope[key] = "project"
        else:
            self.scope.pop(key, None)
            self._set(key, self.value(key))
            self.global_shown[key] = self.current(key)
        self._show_scope(key)

    def _widget(self, f):
        key, kind = f["key"], f["kind"]
        if kind == "bool":
            w = QCheckBox(f["label"])
        elif kind == "enum":
            w = QComboBox()
            for val, lab in f["choices"]:
                w.addItem(lab, val)
        elif kind == "int":
            w = QSpinBox()
            w.setRange(f["min"], f["max"])
            w.setSingleStep(f.get("step", 1))
            w.setSuffix(f.get("suffix", ""))
        elif kind == "float":
            w = QDoubleSpinBox()
            w.setRange(f["min"], f["max"])
            w.setSingleStep(f.get("step", 0.1))
            w.setDecimals(1)
            w.setSuffix(f.get("suffix", ""))
        elif kind == "booltable":
            w = QWidget()
            col = QVBoxLayout(w)
            col.setContentsMargins(0, 0, 0, 0)
            w.boxes = {}
            for rule, label in f["rules"]:
                cb = QCheckBox(label)
                cb.setObjectName(f"options.{key}.{rule}")
                col.addWidget(cb)
                w.boxes[rule] = cb
        elif kind == "list":
            w = QPlainTextEdit()
            w.setTabChangesFocus(True)
            w.setFixedHeight(w.fontMetrics().lineSpacing() * 5 + 12)
            # 高度固定的欄位不算「會長高」：不然整頁多的高度會攤到每一列，標題和欄位對不齊
            w.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        else:
            w = QLineEdit()
            w.setMaxLength(f.get("max_chars", 1024))
        w.setObjectName("options." + key)
        self.fields[key] = f
        self.widgets[key] = w
        if self._building is not None and key not in self.page_fields[self._building]:
            self.page_fields[self._building].append(key)
        self._set(key, self.shown(key))
        return w

    def _set(self, key, v):
        f, w = self.fields[key], self.widgets[key]
        kind = f["kind"]
        if kind == "bool":
            w.setChecked(bool(v))
        elif kind == "enum":
            vals = [val for val, _l in f["choices"]]
            cur = NONE if v is None else v
            # 認不得的值顯示程式實際會用的預設值（例：刪掉的自訂工作區 → 打點）
            if cur not in vals:
                cur = self.defaults.get(key)
            w.setCurrentIndex(vals.index(cur) if cur in vals else 0)
        elif kind == "int":
            ok = isinstance(v, (int, float)) and not isinstance(v, bool) and f["min"] <= v <= f["max"]
            w.setValue(int(v) if ok else int(self.defaults.get(key, f["min"])))
        elif kind == "float":
            ok = isinstance(v, (int, float)) and not isinstance(v, bool)
            w.setValue(float(v) if ok else float(self.defaults.get(key, 0)))
        elif kind == "booltable":
            # 表（規則 → 布林）：沒寫的規則照內建預設（segment.rs 的 Rules::default）
            stored = v if isinstance(v, dict) else {}
            for rule, cb in w.boxes.items():
                cb.setChecked(bool(stored.get(rule, SEGMENT_RULE_DEFAULTS.get(rule, False))))
        elif kind == "list":
            w.setPlainText("\n".join(x for x in (v or []) if isinstance(x, str)))
        else:
            w.setText("" if v is None else str(v))

    def current(self, key):
        f, w = self.fields[key], self.widgets[key]
        kind = f["kind"]
        if kind == "bool":
            return w.isChecked()
        if kind == "enum":
            return w.currentData()
        if kind == "int":
            return w.value()
        if kind == "float":
            return round(w.value(), 1)
        if kind == "booltable":
            return {rule: cb.isChecked() for rule, cb in w.boxes.items()}
        if kind == "list":
            return [x.strip() for x in w.toPlainText().splitlines() if x.strip()][: f.get("max_items", 64)]
        return w.text()

    # ------------------------------------------------------------------ 自訂的欄

    def _custom_workdir(self, form):
        wd = getattr(self.owner.win, "workdir", None)
        path = str(wd.path) if wd is not None and getattr(wd, "path", None) is not None else translate("Options", "（尚未選取）")
        lab = QLabel(path)
        lab.setObjectName("options.workdir")
        lab.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        b = QPushButton(translate("Options", "變更…(&W)"))
        b.setObjectName("options.button.file.workdir.change")
        b.setAutoDefault(False)
        b.setEnabled("file.workdir.change" in self.owner.reg.ids())
        b.clicked.connect(lambda: self.owner.reg.action("file.workdir.change").trigger())
        row = QHBoxLayout()
        row.addWidget(lab, 1)
        row.addWidget(b)
        form.addRow(translate("Options", "工作目錄："), row)

    def _custom_location(self, form):
        s = self.owner.settings
        lab = QLabel(getattr(s, "location_text", None) or translate("Options", "（沒有程式設定資料夾）"))
        lab.setObjectName("options.location")
        lab.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        lab.setWordWrap(True)
        form.addRow(translate("Options", "設定存放位置："), lab)

    def _custom_startup_workspace(self, form):
        ws = getattr(self.owner.win, "workspaces", None)
        entries = ws.entries() if ws is not None else []
        f = F(
            "general.startup_workspace",
            translate("Options", "啟動時的工作區(&S)："),
            "enum",
            choices=[(k, name) for k, name, _c in entries] or [("tap", translate("Options", "打點"))],
        )
        self._add_field(form, f)

    def _custom_table_font(self, form):
        """歌詞表的字型（下拉：系統預設＋這台電腦的字型家族）與基準字級（100% 時的字級）。"""
        from PySide6.QtGui import QFontDatabase
        from PySide6.QtWidgets import QApplication

        families = [(fam, fam) for fam in QFontDatabase.families() if not QFontDatabase.isPrivateFamily(fam)]
        self._add_field(
            form,
            F("editor.table_font", translate("Options", "歌詞表的字型(&F)："), "enum", choices=[("", translate("Options", "系統預設"))] + families),
        )
        # 沒設時顯示系統預設的字級（不寫進設定檔）
        self.defaults.setdefault("editor.table_font_size", max(6, min(72, round(QApplication.font().pointSizeF()))))
        self._add_field(
            form,
            F(
                "editor.table_font_size",
                translate("Options", "歌詞表的基準字級(&G)："),
                "int",
                min=6,
                max=72,
                suffix=" pt",
                note=translate("Options", "縮放 100% 時的字級；Ctrl＋滾輪與狀態列的比例依此放大縮小"),
            ),
        )

    def _custom_format(self, form):
        from karastella_studio.export import format_names

        ui = getattr(self.owner.win, "plugins_ui", None)
        names = format_names(ui.plugins if ui is not None else None)
        f = F("output.format", translate("Options", "新文件的預設格式(&F)："), "enum", choices=[(fid, name) for fid, name, _e in names])
        self._add_field(form, f)

    def _custom_gamepad(self, form):
        """遊戲手把一組：用不用、接著哪一支、按鍵、延遲校正。按鍵與校正在自己的對話框按確定就存，和這一頁的「確定」分開。"""
        title = QLabel(translate("Options", "遊戲手把"))
        title.setObjectName("options.gamepad.title")
        f = title.font()
        f.setBold(True)
        title.setFont(f)
        form.addRow(title)
        self._add_field(form, F("tap.gamepad", translate("Options", "使用遊戲手把打點（打點模式與快速打點）(&G)"), "bool"))

        def row(name, label, button, do):
            text = QLabel()
            text.setObjectName(f"options.gamepad.{name}")
            text.setTextFormat(Qt.TextFormat.PlainText)
            b = QPushButton(button)
            b.setObjectName(f"options.button.gamepad.{name}")
            b.setAutoDefault(False)
            b.clicked.connect(do)
            w = QWidget()
            line = QHBoxLayout(w)
            line.setContentsMargins(0, 0, 0, 0)
            line.addWidget(text)
            line.addWidget(b)
            line.addStretch(1)
            form.addRow(label, w)
            return text, b

        self.pad_name, self.pad_keys = row("keys", translate("Options", "手把："), translate("Options", "手把按鍵…(&Y)"), self._edit_pad_keys)
        self.pad_delay, self.pad_calibrate = row(
            "calibrate", translate("Options", "手把的延遲校正："), translate("Options", "校正…(&B)"), self._calibrate_pad
        )
        note = QLabel(translate("Options", "手把從按下到程式收到的時間與鍵盤不同，因此分開校正，並依手把的型號記住。"))
        note.setWordWrap(True)
        note.setTextFormat(Qt.TextFormat.PlainText)
        form.addRow("", note)
        pad = getattr(self.owner.win, "gamepad", None)
        if pad is not None:
            pad.connectionChanged.connect(self.refresh_pad)
        self.refresh_pad()

    def _watch_pad(self, on):
        """看著「打點」頁時才問手把有沒有接上。"""
        pad = getattr(self.owner.win, "gamepad", None)
        if pad is not None and self.pad_name is not None and on != self._watching:
            self._watching = on
            pad.watch(on)
            self.refresh_pad()

    def refresh_pad(self):
        from karastella_studio import gamepad as gp

        pad = getattr(self.owner.win, "gamepad", None)
        first = pad.first() if pad is not None else None
        self.pad_name.setText(translate("Options", "{0}（已連線）").format(gp.pad_name(first[1])) if first is not None else translate("Options", "未連接"))
        off = gp.offset_ms(self.owner.settings, first[0]) if first is not None else None
        self.pad_delay.setText(translate("Options", "尚未校正") if off is None else f"{off:+.0f} ms".replace("-", "−"))
        self.pad_keys.setEnabled(pad is not None)
        self.pad_calibrate.setEnabled(first is not None and self.owner.settings is not None)

    def _edit_pad_keys(self):
        from karastella_studio import gamepad as gp

        gp.edit_keys(self.owner.win, self.owner.win.gamepad)

    def _calibrate_pad(self):
        from karastella_studio import calibration

        calibration.open_dialog(self.owner.win, self.owner.win.transport, self.owner.settings, self.owner.win.gamepad)
        self.refresh_pad()

    def done(self, code):
        self._watch_pad(False)
        pad = getattr(self.owner.win, "gamepad", None)
        if pad is not None and self.pad_name is not None:
            pad.connectionChanged.disconnect(self.refresh_pad)
        super().done(code)

    def _custom_auto_reading(self, form):
        """讀音自動推測一組（藍圖 bp-auto-reading-options）：標題、辭典、我的讀音表的筆數與「我的讀音表…」。
        筆數在打開這一頁時讀，按鈕開的對話框關掉後重讀。"""
        for name, text in (
            ("title", translate("Options", "讀音自動推測（歌詞 ▸ 讀音 ▸ 自動推測讀音…）：")),
            ("dictionary", translate("Options", "辭典：內建（IPADIC 2.7.0）。目前版本僅提供此辭典；日後提供選配辭典時，可在此處選擇。")),
        ):
            lab = QLabel(text)
            lab.setObjectName(f"options.autoReading.{name}")
            lab.setWordWrap(True)
            lab.setTextFormat(Qt.TextFormat.PlainText)
            form.addRow(lab)
        self.reading_count = QLabel()
        self.reading_count.setObjectName("options.autoReading.table")
        self.reading_count.setWordWrap(True)
        self.reading_count.setTextFormat(Qt.TextFormat.PlainText)
        form.addRow(self.reading_count)
        self.refresh_reading_count()
        b = QPushButton(translate("Options", "我的讀音表…(&R)"))
        b.setObjectName("options.button.lyric.reading.table")
        b.setAutoDefault(False)
        b.setEnabled("lyric.reading.table" in self.owner.reg.ids())

        def open_table():
            self.owner.reg.action("lyric.reading.table").trigger()
            self.refresh_reading_count()

        b.clicked.connect(open_table)
        form.addRow(b)

    def refresh_reading_count(self):
        s = self.owner.settings
        tail = translate(
            "Options", "您在預覽中修改過的讀音，或從候選中選取第一個以外的讀音，會記錄於此；在其他歌曲中會排在候選第一位，預設不勾選。"
        )
        if s is None:
            text = translate("Options", "我的讀音表：所有歌共用。{0}").format(tail)
        else:
            entries, corrupt, _newer, _diags = s.readings()
            if corrupt:
                text = translate("Options", "「我的讀音表」檔案已毀損，已停止學習與修改。可在「我的讀音表…」中清除。")
            else:
                text = translate("Options", "我的讀音表：{0} 筆，所有歌共用。{1}").format(f"{len(entries):,}", tail)
        self.reading_count.setText(text)

    def _custom_reminders(self, form):
        names = sorted(
            {"stall_autofill", "auto_reading"} | {k.split(".", 1)[1] for k in (self.loaded.values if self.loaded else {}) if k.startswith("reminders.")}
        )
        labels = {
            "stall_autofill": translate("Options", "停留字元補完：沒有時間的停留字元"),
            # 第一次進打點模式時的說明視窗（space-pullback §7.1）；勾過「不再提醒」才在設定檔裡
            "stall_autofill_intro": translate("Options", "停留字元補完：第一次進入打點模式時的說明"),
            # 讀音自動推測的提示列（design/auto-reading §2.4）
            "auto_reading": translate("Options", "讀音自動推測：開檔時詢問是否推測"),
        }
        for n in names:
            f = F(
                f"reminders.{n}",
                labels.get(n, n) + translate("Options", "："),
                "enum",
                choices=enum(("ask", translate("Options", "詢問")), ("never", translate("Options", "不再顯示"))),
            )
            w = self._add_field(form, f)
            if self.value(f["key"]) is None:
                w.setCurrentIndex(0)
            w.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
            w.customContextMenuRequested.connect(lambda pos, w=w: self.reminder_menu(w).exec(w.mapToGlobal(pos)))
        b = QPushButton(translate("Options", "全部重設為「詢問」(&R)"))
        b.setObjectName("options.resetReminders")
        b.setAutoDefault(False)
        b.clicked.connect(self.reset_reminders)
        form.addRow(b)

    def reminder_menu(self, box):
        """D9：詢問／不再顯示 ― 全部重設。"""
        menu = QMenu(self)
        for value, text, name in (("ask", translate("Options", "詢問(&A)"), "ask"), ("never", translate("Options", "不再顯示(&N)"), "never")):
            a = QAction(text, menu)
            a.setObjectName(f"options.menu.reminder.{name}")
            a.setCheckable(True)
            a.setChecked(box.currentData() == value)
            a.triggered.connect(lambda _c=False, v=value: box.setCurrentIndex(box.findData(v)))
            menu.addAction(a)
        menu.addSeparator()
        r = QAction(translate("Options", "全部重設(&R)"), menu)
        r.setObjectName("options.menu.reminder.resetAll")
        r.triggered.connect(self.reset_reminders)
        menu.addAction(r)
        return menu

    def reset_reminders(self):
        for key, w in self.widgets.items():
            if key.startswith("reminders."):
                w.setCurrentIndex(0)

    def _custom_audio(self, form):
        tr = getattr(self.owner.win, "transport", None)
        shown = tr.device_label.text() if tr is not None and hasattr(tr, "device_label") else ""
        lab = QLabel(shown or translate("Options", "系統預設（載入音訊後顯示實際的裝置）"))
        lab.setTextFormat(Qt.TextFormat.PlainText)
        lab.setObjectName("options.device")
        form.addRow(translate("Options", "輸出裝置："), lab)
        self.calib = hinted(QTreeWidget())
        self.calib.setObjectName("options.calibration")
        self.calib.setRootIsDecorated(False)
        self.calib.setHeaderLabels(
            [
                translate("Options", "裝置"),
                translate("Options", "校正量"),
                translate("Options", "抖動"),
                translate("Options", "量測用的鍵盤"),
                translate("Options", "日期"),
            ]
        )
        self.calib.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        self.calib.customContextMenuRequested.connect(lambda pos: self.calibration_menu().exec(self.calib.viewport().mapToGlobal(pos)))
        self.extra["audio.calibration"] = self._calibration_entries()
        self._fill_calibration()
        form.addRow(QLabel(translate("Options", "各裝置的校正值：")))
        form.addRow(self.calib)
        row = QHBoxLayout()
        again = QPushButton(translate("Options", "重測…(&M)"))
        again.setObjectName("options.calibrate")
        again.setAutoDefault(False)
        again.setEnabled("play.calibrate" in self.owner.reg.ids())
        again.clicked.connect(self.remeasure)
        remove = QPushButton(translate("Options", "刪除(&D)"))
        remove.setObjectName("options.calibration.delete")
        remove.setAutoDefault(False)
        remove.clicked.connect(self.delete_calibration)
        row.addWidget(again)
        row.addWidget(remove)
        row.addStretch(1)
        form.addRow(row)

    def _calibration_entries(self):
        v = self.value("audio.calibration")
        return [dict(e) for e in v if isinstance(e, dict)] if isinstance(v, list) else []

    def _fill_calibration(self):
        self.calib.clear()
        for e in self.extra["audio.calibration"]:
            off = e.get("offset_ms")
            jit = e.get("jitter_ms")
            self.calib.addTopLevelItem(
                QTreeWidgetItem(
                    [
                        str(e.get("device", "")),
                        translate("Options", "{0} ms").format(round(off, 1)) if isinstance(off, (int, float)) else "—",
                        translate("Options", "{0} ms").format(round(jit, 1)) if isinstance(jit, (int, float)) else "—",
                        str(e.get("keyboard", "") or "—"),
                        str(e.get("date", "") or "—"),
                    ]
                )
            )

    def delete_calibration(self):
        row = self.calib.indexOfTopLevelItem(self.calib.currentItem()) if self.calib.currentItem() else -1
        if row < 0:
            return
        del self.extra["audio.calibration"][row]
        self.extra_changed = True
        self._fill_calibration()

    def remeasure(self):
        """開延遲校正；量完以後照設定檔重排清單（這裡還沒套用的刪除會跟著放掉）。"""
        self.owner.reg.action("play.calibrate").trigger()
        if self.owner.settings is not None:
            self.loaded = self.owner.settings.load()
            self.extra["audio.calibration"] = self._calibration_entries()
            self.extra_changed = False
            self._fill_calibration()

    def calibration_menu(self):
        """D8：重測 ― 刪除。"""
        menu = QMenu(self)
        a = QAction(translate("Options", "重測…(&M)"), menu)
        a.setObjectName("options.menu.calibrate")
        a.setEnabled("play.calibrate" in self.owner.reg.ids())
        a.triggered.connect(self.remeasure)
        menu.addAction(a)
        menu.addSeparator()
        d = QAction(translate("Options", "刪除(&D)"), menu)
        d.setObjectName("options.menu.calibration.delete")
        d.setEnabled(self.calib.currentItem() is not None)
        d.triggered.connect(self.delete_calibration)
        menu.addAction(d)
        return menu

    def _custom_profile(self, form):
        lab = QLabel(str(self.value("conventions.profile") or "default"))
        lab.setObjectName("options.profile")
        form.addRow(translate("Options", "目前的慣例 Profile："), lab)

    def _readonly_list(self, form, name, rows, columns, empty=None):
        tree = hinted(QTreeWidget(), empty)
        tree.setObjectName(name)
        tree.setRootIsDecorated(False)
        tree.setHeaderLabels(columns)
        for r in rows:
            tree.addTopLevelItem(QTreeWidgetItem([str(x) for x in r]))
        for c in range(len(columns) - 1) if rows else ():
            tree.resizeColumnToContents(c)
        # D17：複製
        tree.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        tree.customContextMenuRequested.connect(lambda pos: self.readonly_menu(tree).exec(tree.viewport().mapToGlobal(pos)))
        form.addRow(tree)
        return tree

    def readonly_menu(self, tree):
        """D17：只顯示的清單（歌詞探索、外掛）的「複製」。"""
        m = QMenu(tree)
        a = QAction(translate("Options", "複製(&C)"), m)
        a.setObjectName(tree.objectName() + ".copy")
        a.setEnabled(tree.topLevelItemCount() > 0)
        a.triggered.connect(lambda: self._copy_tree(tree))
        m.addAction(a)
        return m

    def _copy_tree(self, tree):
        from PySide6.QtGui import QGuiApplication

        lines = ["\t".join(tree.topLevelItem(i).text(c) for c in range(tree.columnCount())) for i in range(tree.topLevelItemCount())]
        QGuiApplication.clipboard().setText("\n".join(lines))

    def _custom_info_state(self, form):
        """辨識資訊區塊現在是開是關（開關在「慣例」頁；在那一頁改了這裡跟著變）。"""
        lab = QLabel()
        lab.setObjectName("options.infoState")
        lab.setWordWrap(True)
        box = self.widgets.get("conventions.recognize_info")

        def show():
            on = box.isChecked() if box is not None else self.value("conventions.recognize_info") is not False
            lab.setText(
                translate("Options", "辨識資訊區塊：開（開關在「慣例」頁）") if on else translate("Options", "辨識資訊區塊：關（開關在「慣例」頁）")
            )

        if box is not None:
            box.toggled.connect(lambda _on: show())
        show()
        form.addRow(lab)

    def _custom_discovery(self, form):
        names = {
            "workdir": translate("LyricsSettings", "工作目錄"),
            "sidecar": translate("LyricsSettings", "音檔旁（同名）"),
            "folder": translate("LyricsSettings", "歌詞資料夾"),
            "embedded": translate("LyricsSettings", "內嵌歌詞"),
        }
        order = self.value("discovery.order")
        order = [names[x] for x in (order if isinstance(order, list) else names) if x in names]
        folders = self.value("discovery.lyric_folders")
        rows = []
        for i, f in enumerate(folders if isinstance(folders, list) else []):
            path, deep = (f.get("path", ""), f.get("recursive") is True) if isinstance(f, dict) else (f, False)
            rows.append((i + 1, path, translate("Options", "是") if deep else translate("Options", "否")))
        lab = QLabel(translate("Options", "歌詞探索的順序：{0}").format(" → ".join(order) or translate("Options", "（全部關著）")))
        lab.setObjectName("options.discoveryOrder")
        lab.setTextFormat(Qt.TextFormat.PlainText)
        lab.setWordWrap(True)
        form.addRow(lab)
        self._readonly_list(
            form,
            "options.discovery",
            rows,
            [translate("Options", "順序"), translate("Options", "資料夾"), translate("LyricsSettings", "含子資料夾")],
            translate("Options", "（沒有設定歌詞資料夾）"),
        )
        b = QPushButton(translate("Options", "在桌面歌詞設定變更…(&Y)"))
        b.setObjectName("options.button.lyricsDiscovery")
        b.setAutoDefault(False)
        b.clicked.connect(lambda: self._open_lyrics("discovery"))
        form.addRow(b)

    def _custom_lyrics_clear(self, form):
        b = QPushButton(translate("Options", "在桌面歌詞設定清除…(&Y)"))
        b.setObjectName("options.button.lyricsClear")
        b.setAutoDefault(False)
        b.clicked.connect(lambda: self._open_lyrics("general"))
        form.addRow(b)

    def _custom_lyrics(self, form):
        b = QPushButton(translate("Options", "開啟桌面歌詞設定…(&Y)"))
        b.setObjectName("options.button.lyricsSettings")
        b.setAutoDefault(False)
        b.clicked.connect(lambda: self._open_lyrics(None))
        form.addRow(b)

    def _open_lyrics(self, page):
        """桌面歌詞沒在執行就先啟動，再開到那一頁（lyrics-ui §8）。"""
        from karastella_studio.app import report_delivery
        from karastella_studio.messages import open_lyrics_settings

        report_delivery(self.owner.win, open_lyrics_settings(page))

    def _custom_plugins(self, form):
        ui = getattr(self.owner.win, "plugins_ui", None)
        rows = []
        if ui is not None:
            from karastella_studio.pluginsdlg import state_text

            rows = [(d.get("name") or d.get("id", ""), d.get("version", "") or "", state_text(d)) for d in ui.details()]
        self._readonly_list(
            form,
            "options.plugins",
            rows,
            [translate("Options", "名稱"), translate("Options", "版本"), translate("Options", "狀態")],
            translate("Options", "（沒有外掛）"),
        )
        b = QPushButton(translate("Options", "擴充外掛…(&X)"))
        b.setObjectName("options.button.tools.plugins")
        b.setAutoDefault(False)
        b.setEnabled("tools.plugins" in self.owner.reg.ids())
        b.clicked.connect(lambda: self.owner.reg.action("tools.plugins").trigger())
        form.addRow(b)
        # 每種外掛格式的讀寫選項一開始的值（`[plugins.options]`；extension-and-abi §2.2）
        doc = getattr(self.owner.win, "document", None)
        plugins = doc.plugins if doc is not None else None
        self.plugin_defaults = {}
        for fid, name in plugins.formats_with_options() if plugins is not None else []:
            for direction, title in (
                ("read", translate("Options", "{0}：讀取時的預設")), ("write", translate("Options", "{0}：寫出時的預設"))):
                rows = plugins.format_options(fid, direction, language(), doc.config_dir)
                if not rows:
                    continue
                box = QGroupBox(title.format(name).replace("&", "&&"))
                box.setObjectName(f"options.plugin.{fid}.{direction}")
                w = PluginOptions(f"options.plugin.{fid}.{direction}")
                w.fill(rows)
                QVBoxLayout(box).addWidget(w)
                form.addRow(box)
                self.plugin_defaults[(fid, direction)] = (w, w.values())

    def _plugin_changes(self):
        """外掛選項的預設改過的：[(鍵的路徑, 值)]。"""
        out = []
        for (fid, direction), (w, before) in getattr(self, "plugin_defaults", {}).items():
            for key, text in w.values().items():
                if text != before[key]:
                    kind = w.fields[key]
                    value = text == "true" if isinstance(kind, QCheckBox) else int(text) if isinstance(kind, QSpinBox) else text
                    out.append((["plugins", "options", fid, direction, key], value))
        return out

    # ------------------------------------------------------------------ 寫入

    def _check_writable(self):
        if self.owner.settings is None:
            self.message.setText(translate("Options", "找不到程式設定資料夾：此處的變更不會儲存。"))
            self._set_readonly(True)
            return
        if self.loaded is not None and not self.loaded.writable:
            if self.loaded.state == "corrupt":
                self.message.setText(translate("Options", "設定檔已毀損，無法解析；此處僅供檢視：{0}").format(self.owner.settings.path))
                self.reset_corrupt.show()
            else:
                self.message.setText(translate("Options", "此設定由較新版本的程式儲存，此處為唯讀。"))
            self._set_readonly(True)

    def _set_readonly(self, ro):
        for w in self.widgets.values():
            w.setEnabled(not ro)
        self.ok.setEnabled(not ro)
        self.apply_button.setEnabled(not ro)
        self.reset_page_button.setEnabled(not ro)
        self.reset_all_button.setEnabled(not ro)

    # ------------------------------------------------------------------ 還原

    def _resettable(self, page):
        """這一頁要改回出廠值的欄位：全域的、目前和出廠值不同的。"""
        out = []
        for key in self.page_fields.get(page, []):
            if self.scope.get(key) == "project":
                continue
            before = self.current(key)
            self._set(key, self.defaults.get(key))
            after = self.current(key)
            self._set_value(key, before)
            if after != before:
                out.append(key)
        return out

    def _set_value(self, key, shown):
        """把畫面上的值放回去（`current` 取到的形狀）。"""
        self._set(key, None if shown == NONE else shown)

    def _ask(self, box):
        """問一次（測試換掉）：按了「還原」回 True。"""
        box.exec()
        return box.clickedButton() is getattr(box, "go", None)

    def _confirm(self, title, text, info):
        box = QMessageBox(QMessageBox.Icon.Question, title, text, QMessageBox.StandardButton.Cancel, self)
        box.setObjectName("options.resetConfirm")
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setInformativeText(info)
        box.go = box.addButton(translate("Options", "還原(&R)"), QMessageBox.ButtonRole.AcceptRole)
        box.setDefaultButton(QMessageBox.StandardButton.Cancel)
        return self._ask(box)

    def _reset(self, keys):
        for key in keys:
            self._set(key, self.defaults.get(key))
            self.reset_shown[key] = self.current(key)

    def reset_page(self):
        """還原這一頁的預設值：先問；只改在畫面上，按「確定」或「套用」才存。"""
        page = self.page_keys[self.list.currentRow()]
        name = self.list.currentItem().text()
        keys = self._resettable(page)
        if not keys:
            self.message.setText(translate("Options", "「{0}」頁已是出廠預設值。").format(name))
            return
        if not self._confirm(
            translate("Options", "還原這一頁的預設值"),
            translate("Options", "將「{0}」頁的 {1} 個項目還原為出廠預設值。").format(name, len(keys)),
            translate("Options", "變更會先顯示在畫面上，按「確定」或「套用」後才會儲存；按「取消」則不會變更。其他頁面與「只用在本專案」的設定不受影響。"),
        ):
            return
        self._reset(keys)
        self.message.setText(translate("Options", "「{0}」頁已還原為出廠預設值（尚未儲存：請按「確定」或「套用」）。").format(name))

    def reset_all(self):
        """全部還原：列出會動到的頁，先問。"""
        names = [self.list.item(i).text() for i in range(self.list.count())]
        todo = [(names[i], self._resettable(page)) for i, page in enumerate(self.page_keys)]
        todo = [(n, k) for n, k in todo if k]
        if not todo:
            self.message.setText(translate("Options", "所有頁面都已是出廠預設值。"))
            return
        if not self._confirm(
            translate("Options", "全部還原"),
            translate("Options", "將所有頁面還原為出廠預設值。"),
            translate("Options", "將變更的頁面：{0}").format(translate("Options", "、").join(n for n, _k in todo))
            + "\n\n"
            + translate(
                "Options",
                "變更會先顯示在畫面上，按「確定」或「套用」後才會儲存；按「取消」則不會變更。工作目錄、校正值、記住的紀錄等非設定欄位不受影響；「只用在本專案」的設定也不受影響。",
            ),
        ):
            return
        for _n, keys in todo:
            self._reset(keys)
        self.message.setText(translate("Options", "已還原為出廠預設值（尚未儲存：請按「確定」或「套用」）。"))

    def _reset_corrupt(self):
        saved, renamed = self.owner.settings.reset_corrupt()
        if not saved.ok:
            self.message.setText(translate("Options", "無法變更（{0}）。").format(saved.code))
            return
        self.owner.win.statusBar().showMessage(translate("Options", "毀損的設定檔已重新命名並保留：{0}").format(renamed), 8000)
        self.accept()

    def changes(self):
        """全域這邊動過的欄位（和打開時顯示的不同）：{"表格.鍵": 新值或 None（拿掉）}。

        和「打開時顯示的」比、不和設定檔裡的比：設定檔裡的值認不得（例：刪掉的自訂工作區）時畫面顯示預設值，
        沒動就不寫，不會悄悄換掉。從本專案改回全域的欄位，和改回時顯示的全域值比。
        """
        out = {}
        for key in self.widgets:
            if self.scope.get(key) == "project":
                continue
            new = self.current(key)
            if key in self.reset_shown and new == self.reset_shown[key]:
                # 還原成出廠值：拿掉這個鍵（以後出廠值改了也跟著；設定檔本來就沒寫的不用動）
                # （`preview.*` 在整張表裡，要用 `get` 找）
                if self.loaded is not None and self.loaded.get(key) is not None:
                    out[key] = None
                continue
            if new != self.global_shown.get(key, self.initial.get(key)):
                out[key] = None if new == NONE else new
        if self.extra_changed:
            out["audio.calibration"] = self.extra["audio.calibration"]
        return out

    def project_changes(self):
        """這份專案的覆寫要改的：{"表格.鍵": 值（只用在本專案）或 None（改回跟隨全域）}。"""
        out = {}
        for key in self.widgets:
            now, was = self.scope.get(key, "global"), self.initial_scope.get(key, "global")
            if now == "project":
                new = self.current(key)
                if was != "project" or new != self.initial.get(key):
                    out[key] = None if new == NONE else new
            elif was == "project":
                out[key] = None
        return out

    def _remember_initial(self):
        self.initial = {k: self.current(k) for k in self.widgets}
        self.initial_scope = dict(self.scope)
        self.global_shown = {}
        self.reset_shown = {}

    def apply(self):
        ch, pch, plugin = self.changes(), self.project_changes(), self._plugin_changes()
        if not ch and not pch and not plugin:
            return True
        if (ch or plugin) and not self.owner.write(ch, self):
            return False
        if pch and not self.owner.write_project(pch, self):
            return False
        # 寫好了：之後的比較以新的值為準
        if self.owner.settings is not None:
            self.loaded = self.owner.settings.load()
        from karastella_studio.projsettings import overrides

        self.proj = overrides(self.session)
        self.extra_changed = False
        self.plugin_defaults = {k: (w, w.values()) for k, (w, _before) in getattr(self, "plugin_defaults", {}).items()}
        self._remember_initial()
        self.message.setText(translate("Options", "已套用。"))
        return True

    def _ok(self):
        if self.apply():
            self.accept()


class Options(QObject):
    run = staticmethod(lambda d: d.exec())

    def __init__(self, win, registry, settings=None):
        super().__init__(win)
        self.win = win
        self.reg = registry
        self.settings = settings
        registry.action("tools.options").triggered.connect(self.open)
        registry.action("tools.resetReminders").triggered.connect(self.reset_reminders)
        # 「切分規則設定…」「補完設定…」開選項的那一頁（design/dialogs §9 的表）
        registry.action("lyric.seg.rules").triggered.connect(lambda: self.open("editor"))
        registry.action("tag.fill.settings").triggered.connect(lambda: self.open("timing"))

    def defaults(self):
        from karastella_qt.settings import Settings

        return Settings.defaults()

    def open(self, page=None):
        self.language_changed = False
        dlg = OptionsDialog(self)
        if page:
            dlg.show_page(page)
        self.run(dlg)
        if self.language_changed:
            # 對話框關掉之後才問（對話框還開著時不重開； 使用者沒找到語言切換）
            from karastella_studio.app import offer_restart

            offer_restart(self.win)

    def write(self, changes, dlg=None):
        saved = self.settings.save(changes)
        plugin = dlg._plugin_changes() if dlg is not None else []
        if saved.ok and plugin:
            saved = self.settings.save_paths(plugin)
        if not saved.ok:
            text = translate("Options", "設定未能儲存（{0}）。").format(saved.code)
            if dlg is not None:
                dlg.message.setText(text)
            else:
                self.win.statusBar().showMessage(text, 6000)
            return False
        # 馬上套用的：外觀、文字大小、空白可視化
        vp = getattr(self.win, "viewprefs", None)
        if vp is not None:
            # 還原成預設值時是 None（拿掉那個鍵）：畫面馬上照預設值
            if "general.appearance" in changes:
                vp.set_appearance(changes["general.appearance"] or self.defaults().get("general.appearance"))
            if any(k in changes for k in ("editor.table_font", "editor.table_font_size", "editor.table_density")):
                vp.apply_table_prefs()
        if "editor.show_whitespace" in changes and "view.whitespace" in self.reg.ids():
            shown = changes["editor.show_whitespace"]
            self.reg.action("view.whitespace").setChecked(bool(self.defaults().get("editor.show_whitespace") if shown is None else shown))
        tl = getattr(self.win, "timeline", None)
        if tl is not None and any(k in changes for k in ("editor.timeline_wheel", "editor.timeline_follow")):
            tl.reload_settings()
        pv = getattr(self.win, "preview", None)
        if pv is not None and any(k.startswith("preview.") for k in changes):
            pv.reload()
        if "editor.whitespace_style" in changes and "view.whitespace" in self.reg.ids():
            # 歌詞表的空白記號換樣式（文字面板是 Qt 內建的點，不分樣式）
            tp = getattr(self.win, "textpanel", None)
            if tp is not None:
                tp._show_whitespace(self.reg.action("view.whitespace").isChecked())
        if "editor.tap_pad" in changes and getattr(self.win, "tap_pad", None) is not None:
            self.win.tap_pad.reload_settings()
        if any(k.startswith("editor.seek_step") for k in changes) and getattr(self.win, "transport", None) is not None:
            # 傳輸列與快速打點的「−5 秒」照新的步距寫
            self.win.transport.refresh_tips()
            self.win.quick_tap.refresh_tips()
        if "tap.gamepad" in changes and getattr(self.win, "gamepad", None) is not None:
            self.win.gamepad.reload()
        if "general.autosave_minutes" in changes and getattr(self.win, "autosave", None) is not None:
            self.win.autosave.apply_interval()
        if "audio.calibration" in changes:
            tapping = getattr(self.win, "tapping", None)
            if tapping is not None:
                tapping.forget_calibration()
            tr = getattr(self.win, "transport", None)
            if tr is not None:
                tr._refresh()
        if any(k.startswith("reminders.") for k in changes):
            v = getattr(self.win, "validation", None)
            if v is not None:
                v.refresh()
        if "general.ui_language" in changes:
            self.language_changed = True
            self.win.statusBar().showMessage(translate("Options", "介面語言重新啟動 Studio 後生效。"), 6000)
            # 自己改的不用再問一次（另一邊也會照設定重讀、問它自己的）
            msgs = getattr(self.win, "messages", None)
            if msgs is not None:
                from karastella_qt import i18n

                msgs.language = i18n.resolve(changes["general.ui_language"])
        # 告訴桌面歌詞重讀（沒在執行就略過）
        from karastella_studio.messages import notify_lyrics

        notify_lyrics("config")
        return True

    def write_project(self, changes, dlg=None):
        """改這份專案的覆寫（一個復原步驟、算未存變更）。"""
        doc = getattr(self.win, "document", None)
        session = doc.session if doc is not None else None
        if session is None:
            return False
        items = [(k.split(".", 1)[0], k.split(".", 1)[1], None if v is None else json.dumps(v, ensure_ascii=False)) for k, v in changes.items()]
        try:
            cs = session.set_project_settings(items)
        except karastella.EditRefused as e:
            code = e.args[0] if e.args else ""
            if code == "unchanged":
                return True
            text = translate("Options", "無法變更本專案的設定（{0}）。").format(code)
            if dlg is not None:
                dlg.message.setText(text)
            return False
        editing = getattr(self.win, "editing", None)
        if editing is not None:
            editing._apply(cs)
        return True

    def reset_reminders(self):
        """工具 ▸ 重設所有提醒：`[reminders]` 全部拿掉（回到「詢問」）。"""
        if self.settings is None:
            return
        loaded = self.settings.load()
        keys = [k for k in loaded.values if k.startswith("reminders.")]
        if not keys:
            self.win.statusBar().showMessage(translate("Options", "沒有需要重設的提醒。"), 4000)
            return
        saved = self.settings.save({k: None for k in keys})
        v = getattr(self.win, "validation", None)
        if saved.ok and v is not None:
            v.refresh()
        self.win.statusBar().showMessage(
            translate("Options", "已重設 {0} 個提醒。").format(len(keys)) if saved.ok else translate("Options", "設定未能儲存（{0}）。").format(saved.code),
            5000,
        )

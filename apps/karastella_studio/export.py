"""匯出歌詞與快速匯出（design/dialogs §3、§3.1、§9.3）。

- 寫出在核心（`Session.export`）：預設沿用原檔的寫法（格式、編碼、BOM、換行、偏移…；ir-reference §9 的優先順序），
  沒編輯過又照原檔的寫法時輸出和原檔位元組一致。對話框只改幾樣最常改的；其餘照原檔與設定。
- 對話框一開就先試寫一次，列出會失去的與提示；被擋下（負值、超出格式範圍）時寫明原因、不給匯出。
- 只寫工作目錄（沙箱；先寫暫存檔再改名）。檔案已存在先問是否取代（列出兩邊的修改時間；預設按鈕是取消）。
- **這首記住的設定跟著轉**（dialogs §9.3）：寫出前，把原檔那一份紀錄複製一份給新檔的鍵——新鍵的格式與編碼照
  「下次開這個檔時會採用的」（對寫出的位元組跑偵測）；認不出格式時不轉並寫明；走原檔位元組捷徑時新鍵就是原鍵。
- **快速匯出**：記住上次匯出的路徑（相對於工作目錄）、格式與選項、時間戳與 SHA-256（專案的工作狀態，不算未存變更）；
  第一次、檔案之後被改過、或路徑失效時改開「匯出歌詞」並說明原因。
- **三層起點**：對話框一開始帶入第一個有的——①這個專案上次匯出的
  選擇（`work.last_export`，每次匯出自動記，像 GIMP 記住這張圖上次匯出勾的）②原檔的寫法 ③慣用輸出設定（選項「輸出」頁；
  出廠預設值是它的初始值）。預設組下拉的「慣用輸出設定」＝載入預設值（只換對話框裡的值）；「儲存為慣用設定…」＝儲存預設值
  （先列出會改的項目，按「存起來」才寫進設定；只存這個格式用得到的）。
"""

import datetime
import hashlib
import json
import re
from pathlib import Path

import karastella
from karastella_qt import filedlg, plain, winpos
from karastella_qt.dialogs import ConfirmGuard, Dialog
from karastella_qt.i18n import language, translate
from karastella_qt.texts import FORMATS, code_label, code_text, file_label
from PySide6.QtCore import QSize, Qt
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDialogButtonBox,
    QFormLayout,
    QFrame,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QMessageBox,
    QPlainTextEdit,
    QPushButton,
    QScrollArea,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)

from karastella_studio.plugin_options import PluginOptions, carried

# 作業系統分開記「匯出歌詞」對話框的位置
EXPORT_GUID = 0x6B6F746F_6E6F_6861_0006_000000000001
BUILTIN = FORMATS
ENCODINGS = ("utf-8", "utf-16le", "utf-16be", "shift_jis", "euc-jp", "gb18030", "gbk", "big5", "euc-kr", "windows-1252")
NEWLINES = (("lf", "LF"), ("crlf", "CRLF"), ("cr", "CR"))


def format_names(plugins):
    out = [(fid, name, ext) for fid, name, ext in BUILTIN]
    if plugins is not None:
        for fid, name, ext in plugins.write_formats():
            out.append((fid, name or fid, ext or None))
    return out


def ext_of(fmt, plugins):
    for fid, _name, ext in format_names(plugins):
        if fid == fmt and ext:
            return ext
    return "txt"


# 比對「之後有沒有被改過」時最多讀多大：寫出的歌詞檔到不了，超過的一定不是上次寫的那一份
STAMP_MAX = 64 * 1024 * 1024


def file_stamp(path):
    """(修改時間, SHA-256)；讀不到、不是一般檔或大過 `STAMP_MAX` 時雜湊是空字串——和記住的一定不同，當作之後被改過。"""
    p = Path(path)
    try:
        st = p.stat()
        if not p.is_file() or st.st_size > STAMP_MAX:
            return st.st_mtime_ns, ""
        return st.st_mtime_ns, hashlib.sha256(p.read_bytes()).hexdigest()
    except OSError:
        return 0, ""


def side_name(path, f):
    """另存的翻譯檔：主檔名加「.後綴」（lrc-family §7.5）。"""
    p = Path(path)
    return p.with_name(f"{p.stem}.{f['suffix'] or 'translation'}.{f['ext']}")


def output_paths(path, result):
    """這次會寫出的位置：主檔，之後是另存的翻譯檔。"""
    return [Path(path)] + [side_name(path, f) for f in result["files"][1:]]


def same_stamp(now, state):
    """檔案還是上次匯出的那一份。讀不到的雜湊是空的：記住的剛好也是空的時不算，一律先問再取代。"""
    return bool(now[1]) and tuple(now) == (state.get("mtime_ns"), state.get("sha256"))


def foreign_sides(paths, state):
    """已經存在、而且不是上次快速匯出寫的翻譯檔（`paths` 照 `output_paths`；`state` 是記住的那一次）。"""
    mine = state.get("side")
    if not isinstance(mine, dict):  # 專案檔裡的紀錄可能壞了
        mine = {}

    def ours(p):
        # 讀不到的雜湊是空的：記住的剛好也是空的時不算同一份，一律當成別人的（取代前要問）
        now = file_stamp(p)[1]
        return bool(now) and now == mine.get(p.name)

    return [p for p in paths[1:] if p.exists() and not ours(p)]


# 可以把樁寫成暫存標籤的格式（逐字的 LRC）
STAKE_FORMATS = ("a2", "dot", "spec")
# 寫得了逐字時間的格式
WORD_FORMATS = (*STAKE_FORMATS, "vtt", "ass")
# 小數位數只在 A2、Simple LRC、點毫秒；行尾守護空格只在 LRC 系列（formats/README §8.2）
DECIMAL_FORMATS = ("a2", "simple", "dot")
LRC_FORMATS = ("a2", "spec", "dot", "simple")
SUBTITLE_FORMATS = ("srt", "vtt", "ass")
# 匯出後的狀態列、批次的清單最多寫幾類失去的資訊
LOST_NAMES = 3
# 對話框裡的選項（design/dialogs §3.1）：鍵＝核心匯出的參數名
OPTION_KEYS = ("reading", "translation", "tracks", "decimals", "prefix")
# 預設組（PV-169）：名稱 → (格式, 選項)。新文件不預選
PRESETS = {
    "three_line": ("dot", {"decimals": "3", "reading": "dual_line", "translation": "inline"}),
}


def preset_text(name):
    return {
        "three_line": translate("Export", "三行式（點毫秒、雙行假名、行內翻譯）"),
    }.get(name, name)


def preset_short(name):
    """狀態列用的短名。"""
    return {"three_line": translate("Export", "三行式")}.get(name, name)


def preset_of(fmt, choice):
    """這組格式與選項符合哪一個預設組（都不符合時 None）。"""
    for name, (pf, opts) in PRESETS.items():
        if fmt == pf and all(choice.get(k) == v for k, v in opts.items()):
            return name
    return None


# 預設組下拉裡「慣用輸出設定」那一項的資料（不是 PRESETS 的名稱）
HABIT = "__habit__"
# 對話框的選項 → 設定的鍵（選項「輸出」頁；settings §8.2）。小數位數另外看格式（點毫秒有自己的鍵）
HABIT_KEYS = {
    "reading": "output.reading_output",
    "translation": "output.translation",
    "prefix": "output.singer_prefix",
    "encoding": "output.encoding",
    "bom": "output.bom",
    "newline": "output.newline",
    "offset": "output.offset",
    "guard_space": "output.line_end_guard_space",
    "trailing_space": "output.line_trailing_space",
    "reading_bracket": "output.reading_bracket",
    "dual_fold": "output.dual_fold",
    "simultaneous": "output.simultaneous",
    "subtitle_layout": "output.subtitle_layout",
    "fix_player": "output.fix_player",
    "emphasis_bold": "output.emphasis_bold",
    "lang_tags": "output.lang_tags",
    "ass_styles": "output.ass_styles",
    "ass_karaoke": "output.ass_karaoke",
}
# 上次匯出的選擇不記的：「把樁寫成暫存標籤」每次都從不勾開始
NOT_REMEMBERED = ("stake_tags",)


def habit_key(key, fmt):
    if key == "decimals":
        return "output.decimals_dot" if fmt == "dot" else "output.decimals"
    return HABIT_KEYS.get(key)


def map_reading(value, fmt, computed=None):
    """算出的讀音預設換到這個格式（design/dialogs §3.1）：SRT 的ルビ → 不輸出、兩者 → 雙行；
    ASS 的ルビ、兩者 → 雙行（讀入來源是有振假名語法的 ASS 時照原檔：`computed` 是核心算出的、本來就是ルビ或兩者）。"""
    if fmt == "srt":
        return {"ruby": "none", "both": "dual_line"}.get(value, value)
    if fmt == "ass" and value in ("ruby", "both") and computed not in ("ruby", "both"):
        return "dual_line"
    return value


def habit_values(win):
    """慣用輸出設定（全域設定；沒寫的鍵用出廠預設值）：{"output.x": 值}。"""
    from karastella_qt.settings import Settings

    vals = Settings.defaults()
    store = getattr(win, "settings_store", None)
    if store is not None:
        loaded = store.load()
        vals.update({k: v for k, v in loaded.values.items() if k.startswith("output.")})
    return vals


def habit_options(vals, fmt, computed):
    """慣用輸出設定換成對話框的選項（照這個格式）。`computed` 是核心算出的預設（「照來源」一類沒寫時用它）。"""
    o = {}
    for key, skey in HABIT_KEYS.items():
        v = vals.get(skey)
        if key == "bom":
            v = fmt == "ass" if v in (None, "auto") else bool(v)
        elif key == "subtitle_layout" and v is None:
            v = "separate" if fmt == "ass" else "same"
        elif key in ("ass_styles", "ass_karaoke") and v is None:
            v = computed.get(key) or ("tool" if key == "ass_styles" else "kf")
        elif key == "reading":
            v = map_reading(v or "ruby", fmt, computed.get("reading"))
        if v is not None:
            o[key] = v
    o["decimals"] = str(vals.get(habit_key("decimals", fmt), "auto"))
    return o


def to_setting(key, value):
    """對話框的值 → 設定檔裡的值。"""
    if key == "decimals":
        return "auto" if value in (None, "auto") else int(value)
    return value


def carry_last(last, fmt, computed, before=None):
    """這個專案上次匯出的選擇用在這個格式：同一種格式照用；別種格式只帶使用者改過的（和 `before`＝那種格式的預設不同的），
    讀音照樣對映（dialogs §3.1）。不然只是 ASS 的預設「雙行」會讓之後的 LRC 每一行寫兩次，SRT 的「不輸出」會讓讀音不見。"""
    opts = {k: v for k, v in (last.get("options") or {}).items() if k not in NOT_REMEMBERED}
    if last.get("format") == fmt:
        return opts
    # 那種格式只有一種做法的，不算改過的選項：字幕沒有偏移標籤（一律換算進時間）、WebVTT 只有 UTF-8
    forced = {"offset"} if last.get("format") in SUBTITLE_FORMATS else set()
    if last.get("format") == "vtt":
        forced |= {"encoding", "bom"}
    opts = {k: v for k, v in opts.items() if k not in forced and (k not in (before or {}) or str(before[k]) != str(v))}
    if "reading" in opts:
        opts["reading"] = map_reading(opts["reading"], fmt, computed.get("reading"))
    return opts


def plain_label(text):
    """欄名去掉助記符與冒號（確認框裡列的項目用）。"""
    return re.sub(r"\(&\w\)|&", "", text).rstrip("：:").strip()


def main_output(document):
    """主要輸出：專案工作狀態裡記的那一份（dict：path、format、options、preset…）；沒有時 None。"""
    s = document.session
    raw = s.quick_export if s is not None else None
    try:
        return json.loads(raw) if raw else None
    except ValueError:
        return None


def main_output_text(document):
    """狀態列那一欄：「輸出：song.lrc・三行式」；還沒設定時「尚未設定輸出」。"""
    state = main_output(document)
    if state is None:
        return translate("Export", "尚未設定輸出")
    name = file_label(state["path"])
    preset = state.get("preset")
    if preset:
        return translate("Export", "輸出：{0}・{1}").format(name, preset_short(preset))
    return translate("Export", "輸出：{0}").format(name)


class Exporter:
    """匯出的流程（對話框與快速匯出共用）。"""

    def __init__(self, win, document):
        self.win = win
        self.doc = document

    @property
    def workdir(self):
        wd = getattr(self.win, "workdir", None)
        return wd.path if wd is not None and wd.usable else None

    def run(self, fmt, choice):
        """試寫：回傳 export 的結果；擋下時丟 ExportBlocked。"""
        return self.doc.session.export(fmt, plugins=self.doc.plugins, config_dir=self.doc.config_dir, **choice)

    def audio_name(self):
        """音檔的檔名（沒有音檔時 None）。"""
        ref = self.doc.session.audio()
        name = (ref or {}).get("file_name") or ""
        return name or None

    def default_path(self, fmt):
        """預設檔名＝音檔的主檔名（桌面歌詞照它找歌詞；studio-ui §2.5）；沒有音檔時用原檔名。"""
        s = self.doc.session
        audio = self.audio_name()
        if audio:
            stem = Path(audio).stem
        else:
            stem = Path(s.path).stem if s.path is not None else translate("Export", "未命名")
        return Path(self.workdir) / f"{stem}.{ext_of(fmt, self.doc.plugins)}" if self.workdir else None

    def lyrics_hint(self, path):
        """「桌面歌詞會找到」（dialogs §3.1）：和歌詞探索同一套比對（核心 `discovery_match`）。回一句話。"""
        audio = self.audio_name()
        if not audio:
            return translate("Export", "桌面歌詞依音檔的檔名尋找歌詞：此專案尚無音檔，無法判斷。")
        p = Path(path)
        wd = self.workdir
        if wd is None or p.parent != Path(wd):
            return translate("Export", "桌面歌詞不會在此處找到它：工作目錄僅搜尋最上層。")
        exts = list(self.doc.plugins.read_extensions()) if self.doc.plugins is not None else []
        m = karastella.discovery_match(audio, p.name, exts)
        if m == "ext":
            return translate("Export", "桌面歌詞不會找到它：這個副檔名不是桌面歌詞讀的歌詞格式。")
        if m == "name":
            return translate("Export", "桌面歌詞不會找到它：主檔名和音檔（{0}）不同。").format(Path(audio).stem)
        settings = getattr(self.win, "settings_store", None)
        order = settings.load().get("discovery.order") if settings is not None else None
        order = order if isinstance(order, list) else ["workdir", "sidecar", "folder", "embedded"]
        fuzzy = settings.load().get("discovery.fuzzy_match") if settings is not None else None
        if m == "fuzzy" and fuzzy is False:
            return translate("Export", "桌面歌詞將找不到此檔案：主檔名僅符合模糊比對，而模糊比對已關閉。")
        if "workdir" not in order:
            return translate("Export", "桌面歌詞不會找到它：歌詞探索已停用工作目錄。")
        rank = order.index("workdir") + 1
        if rank == 1:
            return translate("Export", "桌面歌詞播這首（{0}）時會找到它。").format(audio)
        return translate("Export", "桌面歌詞會找到它，但工作目錄排在第 {0} 順位：順位較前的來源有舊檔時，將優先使用該檔案。").format(rank)

    def write(self, path, result):
        """寫進工作目錄（含另存的翻譯檔）；之前先轉記住的紀錄。回傳寫出的路徑。"""
        files = [(str(path), result["files"][0]["bytes"])]
        for f in result["files"][1:]:
            files.append((str(side_name(path, f)), f["bytes"]))
        note = self.transfer_records(path, result)
        links = karastella.write_files(str(self.workdir), files, self.doc.config_dir)
        if links:
            # 原本是連結的：連結指到的檔不動，這裡變成一般檔案（sandbox-paths §3.2）
            names = translate("LyricsTable", "、").join(file_label(p) for p in links)
            note = " ".join(x for x in (note, translate("Export", "原本是連結，儲存後改為一般檔案：{0}").format(names)) if x)
        # 紀錄先寫好、再寫歌詞檔、最後告訴桌面歌詞重讀（dialogs §9.3；沒在執行就略過）
        from karastella_studio.messages import notify_lyrics

        notify_lyrics("records")
        return [Path(p) for p, _b in files], note

    def transfer_records(self, path, result):
        """這首記住的設定複製一份給新檔的鍵（dialogs §9.3）；回傳要寫在狀態列的說明（沒有時空字串）。"""
        settings = getattr(self.win, "settings_store", None)
        key = self.doc.session.source_key
        if settings is None or key is None:
            return ""
        sha, fmt, enc = key
        old = {"sha256": sha, "format": fmt, "encoding": enc}
        record = settings.record("lyrics", old)
        # 這一首的間奏設定、演唱者的顏色照目前的（空白行的時間照寫出的檔；singer-display §3.4）
        current = json.loads(self.doc.session.song_record(export=True))
        record = dict(record) if isinstance(record, dict) else {}
        from karastella_studio.interlude import LIVE_KEYS, record_has_content

        for k in LIVE_KEYS:
            if current.get(k):
                record[k] = current[k]
            else:
                record.pop(k, None)
        if not record_has_content(record) or result["shortcut"]:
            return ""
        data = result["files"][0]["bytes"]
        found = karastella.detect_bytes(data, Path(path).suffix.lstrip("."), self.doc.plugins)
        if found is None:
            return translate("Export", "無法辨識寫出檔案的格式，此曲記住的設定未隨之轉換。")
        new = {"sha256": hashlib.sha256(data).hexdigest(), "format": found[0], "encoding": found[1]}
        saved = settings.remember("lyrics", new, record)
        return "" if saved.ok else code_text(saved.code, {})

    def last(self):
        """這個專案上次匯出的選擇（dict：format、options）；沒有時 None。"""
        raw = self.doc.session.last_export
        try:
            v = json.loads(raw) if raw else None
        except ValueError:
            return None
        return v if isinstance(v, dict) and isinstance(v.get("format"), str) else None

    def agreed(self, fmt):
        """這份歌詞用這種格式匯出、逐字時間不會保留時，已經問過：不再問。"""
        for raw in (self.doc.session.last_export, self.doc.session.quick_export):
            try:
                v = json.loads(raw) if raw else None
            except ValueError:
                continue
            if isinstance(v, dict) and v.get("format") == fmt and v.get("word_time_lost") is True:
                return True
        return False

    def remember_choice(self, fmt, choice, lost=False):
        """每次匯出都記（第一層；不算未存變更，存專案時一併寫入）。`lost`＝逐字時間沒有保留，已經問過。"""
        options = {k: v for k, v in choice.items() if k not in NOT_REMEMBERED}
        self.doc.session.set_last_export(json.dumps({"format": fmt, "options": options, **({"word_time_lost": True} if lost else {})}, ensure_ascii=False))

    def remember(self, paths, fmt, choice, lost=False):
        """記住這次匯出（快速匯出用）：`paths` 是寫出的檔，第一個是主檔。`lost` 同上。"""
        path = paths[0]
        try:
            rel = Path(path).resolve().relative_to(Path(self.workdir).resolve())
        except ValueError:
            return
        mtime, sha = file_stamp(path)
        state = {"path": rel.as_posix(), "format": fmt, "options": choice, "mtime_ns": mtime, "sha256": sha, "preset": preset_of(fmt, choice)}
        if paths[1:]:
            state["side"] = {p.name: file_stamp(p)[1] for p in paths[1:]}
        if lost:
            state["word_time_lost"] = True
        self.doc.session.set_quick_export(json.dumps(state))
        # 狀態列的「輸出：…」跟著
        label = getattr(self.win, "output_label", None)
        if label is not None:
            label.setText(main_output_text(self.doc))

    def summary(self, result, path=""):
        """會失去的與提示（一行一項）。`path`＝要寫到的位置：提示裡寫的檔名照它（還沒有位置時寫「未命名」）。"""
        names = [p.name for p in output_paths(path or translate("Export", "未命名") + "." + result["files"][0]["ext"], result)]
        lines = []
        for loss in result["losses"]:
            lines.append(translate("Export", "會失去：{0}（{1} 處）").format(code_text(loss["code"], {"count": loss["count"]}), loss["count"]))
            where = places_line(loss.get("positions") or [], loss["count"])
            if where:
                lines.append("　" + where)
        try:
            notices = json.loads(result["notices"])
        except ValueError:
            notices = []
        for n in notices:
            args = dict(n.get("args") or {})
            # 第幾個輸出檔換成它的檔名
            at = args.get("file")
            if isinstance(at, int) and 0 <= at < len(names):
                args["file"] = names[at]
            lines.append(code_text(n.get("code", ""), args))
        if result["shortcut"]:
            lines.insert(0, translate("Export", "未經編輯，且沿用原檔的寫法：寫出的內容與原檔完全相同。"))
        return lines

    def report(self, paths, result, note=""):
        # 失去了什麼寫出來（dialogs §3.1；快速匯出不開對話框，只看得到這一行）
        text = translate("Export", "已匯出到 {0}").format(file_label(paths[0]))
        if result["losses"]:
            text += translate("Export", "（會失去：{0}）").format(lost_names(result["losses"]))
        if note:
            text += " " + note
        self.win.statusBar().showMessage(text, 8000)


def word_times_lost(fmt, result):
    """匯出前要先問的（dialogs §3.1）：（有幾處逐字時間不會寫出去, 是不是只有翻譯、羅馬字的）。

    - A2、點毫秒、仕様書寫得了逐字時間，它們列的 `loss.word_time` 只來自行首、行尾的空白單位（時間其實還在檔裡）：不算。
    - 翻譯、羅馬字行中間的時間寫不出時，`loss.pair_time` 的位置記到單位（lrc-family §7.5）；只有行頭、行尾的不算。
      這種格式寫得了逐字時間時，另存翻譯檔就留得住；寫不了的（Simple LRC、SRT、外掛格式）建議換格式。
    """
    count = {x["code"]: x["count"] for x in result["losses"]}
    main = 0 if fmt in STAKE_FORMATS else count.get("loss.word_time", 0)
    if main:
        return main, False
    inner = any(p.get("word") is not None for x in result["losses"] if x["code"] == "loss.pair_time" for p in x.get("positions") or [])
    return (count["loss.pair_time"], fmt in WORD_FORMATS) if inner else (0, False)


def chars_lost(result):
    """匯出前要先問的（dialogs §3.1）：有幾處的字元以這次寫出的編碼寫不出來、會變成「?」（一行算一處）。UTF-8、UTF-16 什麼字都寫得出。"""
    if str(result["options"].get("encoding") or "utf-8").lower().startswith("utf"):
        return 0
    return next((x["count"] for x in result["losses"] if x["code"] == "loss.encoding"), 0)


def lost_names(losses):
    """失去的資訊是哪幾類：「讀音的逐字時間、聲部」；太多時列前幾類與總數。"""
    names = [code_label(x["code"]) for x in losses]
    text = translate("LyricsTable", "、").join(names[:LOST_NAMES])
    return text if len(names) <= LOST_NAMES else translate("Export", "{0}…，共 {1} 類").format(text, len(names))


def places_line(places, count):
    """位置寫成一行：「第 3 行第 2 個、第 5 行…」；沒列完的寫總數。"""
    from karastella_studio.validation import place_text

    names = [x for x in map(place_text, places) if x]
    if not names:
        return ""
    line = translate("LyricsTable", "、").join(names)
    return line if count <= len(places) else translate("Export", "{0}…（共 {1} 處）").format(line, count)


def blocked_places(e):
    """擋下匯出的那些位置（`Session.place` 的 dict）。"""
    return e.args[4] if len(e.args) > 4 else []


def blocked_text(e):
    code, args, count, _msg = e.args[:4] if len(e.args) >= 4 else ("write.failed", "{}", 0, str(e))
    try:
        parsed = json.loads(args)
    except ValueError:
        parsed = {}
    return translate("Export", "{0}（{1} 處）").format(code_text(code, parsed), count)


class FieldsArea(QScrollArea):
    """欄位那一塊：平常整塊看得到（不佔更多），視窗放不下時才捲。"""

    def __init__(self, fields):
        super().__init__()
        self.setObjectName("export.fields")
        self.setWidgetResizable(True)
        self.setFrameShape(QFrame.Shape.NoFrame)
        self.setWidget(fields)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Maximum)

    def sizeHint(self):
        # QScrollArea 自己的上限是 24 行字高；自動換行的說明要照實際的寬算高
        w = self.widget()
        h = w.heightForWidth(self.width()) if w.hasHeightForWidth() and self.width() > 0 else -1
        return QSize(w.sizeHint().width(), max(h, w.sizeHint().height()))


class Summary(QPlainTextEdit):
    """會寫出什麼、會失去什麼：至少三行，視窗拉高時多出來的高度都給它。"""

    def sizeHint(self):
        return QSize(super().sizeHint().width(), self.minimumHeight())


class ExportDialog(Dialog):
    def __init__(self, win, document, reason="", set_main=None):
        """`set_main`：「設為主要輸出」預設勾不勾（None＝還沒有主要輸出時勾）。"""
        super().__init__(win)
        self.setObjectName("dialog.export")
        self.setWindowTitle(translate("Export", "匯出歌詞"))
        self.ex = Exporter(win, document)
        self.document = document
        self.outcome = None
        s = document.session
        col = QVBoxLayout(self)
        if reason:
            note = QPlainTextEdit(reason)
            note.setReadOnly(True)
            note.setMaximumHeight(48)
            note.setObjectName("export.reason")
            col.addWidget(note)
        form = QFormLayout()
        # 預設組：選了就把格式與選項照它設好；新文件不預選
        self.preset_box = QComboBox()
        self.preset_box.setObjectName("export.preset")
        self.preset_box.addItem(translate("Export", "（不套用）"), None)
        # 「慣用輸出設定」＝ GIMP 的「載入預設值」：只換對話框裡的值，按「匯出」才算數
        self.preset_box.addItem(translate("Export", "慣用輸出設定（工具 ▸ 選項 ▸ 輸出）"), HABIT)
        self.preset_box.insertSeparator(2)
        for name in PRESETS:
            self.preset_box.addItem(preset_text(name), name)
        preset_row = QWidget()
        line = QHBoxLayout(preset_row)
        line.setContentsMargins(0, 0, 0, 0)
        line.addWidget(self.preset_box, 1)
        # 「儲存為慣用設定…」＝「儲存預設值」；26 個字母已用完，不設助記符（Tab 到得了；PV-412）
        self.store_button = QPushButton(translate("Export", "儲存為慣用設定…"))
        self.store_button.setObjectName("export.storeHabit")
        self.store_button.setAutoDefault(False)
        self.store_button.clicked.connect(self.store_habit)
        line.addWidget(self.store_button)
        preset_label = QLabel(translate("Export", "預設組(&L)："))
        preset_label.setBuddy(self.preset_box)
        form.addRow(preset_label, preset_row)
        self.layers_note = QLabel(
            translate(
                "Export",
                "預設帶入順序：這個專案上次匯出的選擇 ＞ 原檔的寫法 ＞ 慣用輸出設定。變更只會記在這個專案；若要設為慣用，請按「儲存為慣用設定…」。",
            )
        )
        self.layers_note.setObjectName("export.layersNote")
        self.layers_note.setWordWrap(True)
        self.layers_note.setTextFormat(Qt.TextFormat.PlainText)
        form.addRow("", self.layers_note)
        self.format_box = QComboBox()
        self.format_box.setObjectName("export.format")
        for fid, name, _ext in format_names(document.plugins):
            self.format_box.addItem(name, fid)
        # 讀入時的格式；新文件照設定的預設格式（全域疊上這份專案的覆寫）
        self.format_box.setCurrentIndex(max(0, self.format_box.findData(s.default_export_format(document.config_dir))))
        # 這個專案上次匯出的是哪一種格式就從它開始（第一層）
        last = self.ex.last()
        if last is not None and self.format_box.findData(last["format"]) >= 0:
            self.format_box.setCurrentIndex(self.format_box.findData(last["format"]))
        form.addRow(translate("Export", "格式(&F)："), self.format_box)
        row = QHBoxLayout()
        row.setContentsMargins(0, 0, 0, 0)
        self.path_edit = QLineEdit()
        self.path_edit.setObjectName("export.path")
        browse = QPushButton(translate("Export", "瀏覽…(&B)"))
        browse.clicked.connect(self.browse)
        row.addWidget(self.path_edit, 1)
        row.addWidget(browse)
        holder = QWidget()
        holder.setLayout(row)
        form.addRow(translate("Export", "檔案(&I)："), holder)
        # 讀音、翻譯、要輸出的軌、小數位數、演唱者前綴（之前只能去選項改）
        self.reading_box = self._combo(
            "export.reading",
            (
                ("ruby", translate("Export", "ルビ")),
                ("dual_line", translate("Export", "雙行")),
                ("both", translate("Export", "ルビ＋雙行")),
                ("none", translate("Export", "不輸出")),
            ),
        )
        form.addRow(translate("Export", "讀音(&R)："), self.reading_box)
        self.translation_box = self._combo(
            "export.translation",
            (
                ("inline", translate("Export", "雙語行內")),
                ("separate", translate("Export", "另存翻譯檔")),
                ("none", translate("Export", "不輸出")),
            ),
        )
        form.addRow(translate("Export", "翻譯(&T)："), self.translation_box)
        self.tracks_box = self._combo(
            "export.tracks",
            (
                ("auto", translate("Export", "自動（第一條翻譯軌與羅馬字軌）")),
                ("all", translate("Export", "全部的翻譯與羅馬字軌")),
            ),
        )
        # 有兩條以上的翻譯軌：可以只輸出其中一條（dialogs §3.1「翻譯」）
        session = self.ex.doc.session
        tr = [(tid, label) for tid, role, label in session.track_list() if role == "translation"] if session is not None else []
        if len(tr) > 1:
            from karastella_studio.lyrics_table import track_name

            for tid, label in tr:
                self.tracks_box.addItem(translate("Export", "只有「{0}」與羅馬字軌").format(track_name(label)), f"track:{tid}")
        form.addRow(translate("Export", "要輸出的軌(&K)："), self.tracks_box)
        self.decimals_box = self._combo(
            "export.decimals",
            (("auto", translate("Export", "自動")), ("0", "0"), ("1", "1"), ("2", "2"), ("3", "3")),
        )
        form.addRow(translate("Export", "小數位數(&D)："), self.decimals_box)
        self.prefix_box = self._combo(
            "export.prefix",
            (
                ("keep", translate("Export", "保留原前綴")),
                ("rebuild", translate("Export", "依目前演唱者重建")),
                ("none", translate("Export", "不輸出")),
            ),
        )
        form.addRow(translate("Export", "演唱者前綴(&S)："), self.prefix_box)
        self._extra_options(form)
        self.encoding_box = QComboBox()
        self.encoding_box.setObjectName("export.encoding")
        for e in ENCODINGS:
            self.encoding_box.addItem(e, e)
        form.addRow(translate("Export", "編碼(&C)："), self.encoding_box)
        self.bom_box = QCheckBox(translate("Export", "加 BOM(&M)"))
        self.bom_box.setObjectName("export.bom")
        form.addRow("", self.bom_box)
        self.newline_box = QComboBox()
        self.newline_box.setObjectName("export.newline")
        for k, label in NEWLINES:
            self.newline_box.addItem(label, k)
        form.addRow(translate("Export", "換行(&N)："), self.newline_box)
        self.guard_box = QCheckBox(translate("Export", "行尾結尾標籤後加空格（相容某些外部編輯器）(&G)"))
        self.guard_box.setObjectName("export.guardSpace")
        form.addRow("", self.guard_box)
        self.offset_box = QComboBox()
        self.offset_box.setObjectName("export.offset")
        self.offset_box.addItem(translate("Export", "保留為偏移標籤"), "keep_tag")
        self.offset_box.addItem(translate("Export", "換算至時間"), "apply")
        self.offset_label = translate("Export", "全曲偏移(&O)：")
        form.addRow(self.offset_label, self.offset_box)
        # 把樁寫成暫存標籤（暫定，PV-141）：只在逐字的 LRC，預設關
        self.stake_box = QCheckBox(translate("Export", "把樁寫成暫存標籤（施工中，99:59.99）(&U)"))
        self.stake_box.setObjectName("export.stakeTags")
        self.stake_box.setToolTip(
            translate("Export", "沒有時間的單位與讀音的樁將寫成 99:59.99；以 {app} 重新開啟時會辨識為樁。其他播放器會將其視為實際的時間。")
        )
        form.addRow("", self.stake_box)
        self.offset_box.setEnabled(s.offset_ms is not None)
        # 設為主要輸出：還沒有主要輸出時預設勾
        self.main_box = QCheckBox(translate("Export", "設為主要輸出（「匯出」Ctrl+E 寫入此處）(&A)"))
        self.main_box.setObjectName("export.setMain")
        self.main_box.setChecked(main_output(document) is None if set_main is None else bool(set_main))
        form.addRow("", self.main_box)
        # 欄位那一塊可以捲：小螢幕上「匯出」才不會跑到畫面外、每一列也不會被壓扁
        fields = QWidget()
        form.setContentsMargins(0, 0, 0, 0)
        fields.setLayout(form)
        self.fields_area = FieldsArea(fields)
        col.addWidget(self.fields_area)
        self.summary = Summary()
        self.summary.setObjectName("export.summary")
        self.summary.setReadOnly(True)
        self.summary.setMinimumHeight(self.summary.fontMetrics().lineSpacing() * 3 + 12)
        col.addWidget(self.summary, 1)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Cancel)
        self.ok = buttons.addButton(translate("Export", "匯出(&X)"), QDialogButtonBox.ButtonRole.AcceptRole)
        self.ok.setObjectName("export.ok")
        # 擋下時才出現：關掉對話框、選到第一個有問題的位置
        self.blocked_at = None
        self.jump = buttons.addButton(translate("Export", "跳至問題位置"), QDialogButtonBox.ButtonRole.ActionRole)
        self.jump.setObjectName("export.jump")
        self.jump.setVisible(False)
        self.jump.clicked.connect(self.jump_to_blocked)
        # 沒有能用的工作目錄時才出現
        self.wd_button = buttons.addButton(translate("Export", "變更工作目錄…"), QDialogButtonBox.ButtonRole.ActionRole)
        self.wd_button.setObjectName("export.workdir")
        self.wd_button.setVisible(False)
        self.wd_button.clicked.connect(self.change_workdir)
        buttons.rejected.connect(self.reject)
        self.ok.clicked.connect(self.accept_export)
        col.addWidget(buttons)
        self._loading = True
        self._apply_defaults()
        self._loading = False
        for w in (self.encoding_box, self.newline_box, self.offset_box, *self._option_boxes()):
            w.currentIndexChanged.connect(self.refresh)
        self.translation_box.currentIndexChanged.connect(self._sync_tracks)
        for w in (self.reading_box, self.translation_box, self.extra["subtitle_layout"]):
            w.currentIndexChanged.connect(lambda _i: self._sync_extra())
        for w in self.extra.values():
            (w.toggled if isinstance(w, QCheckBox) else w.currentIndexChanged).connect(self.refresh)
        self.preset_box.currentIndexChanged.connect(self._apply_preset)
        self.bom_box.toggled.connect(self.refresh)
        self.guard_box.toggled.connect(self.refresh)
        self.stake_box.toggled.connect(self.refresh)
        self.format_box.currentIndexChanged.connect(self._format_changed)
        # 檔名改了：「桌面歌詞會找到」的提示跟著重算
        self.path_edit.editingFinished.connect(self.refresh)
        self.refresh()
        # 一開就看得到每一列；螢幕放不下時縮到放得下
        self.fields_area.resize(620, self.fields_area.height())
        self.fields_area.updateGeometry()
        self.resize(640, max(600, col.sizeHint().height()))
        winpos.widen(self, [(self.fields_area, self.fields_area)])
        winpos.fit(self)

    def _extra_options(self, form):
        """隨格式出現的選項（design/dialogs §3.1、formats/README §8.2；暫定 PV-359）。不適用的整列藏起來，也不送給核心。"""
        self.extra = {}
        self.extra_rows = {}

        def check(key, text, tip=None):
            box = QCheckBox(text)
            box.setObjectName(f"export.{key}")
            if tip:
                box.setToolTip(tip)
            form.addRow("", box)
            self.extra[key] = box
            self.extra_rows[key] = box

        def combo(key, label, items):
            box = self._combo(f"export.{key}", items)
            form.addRow(label, box)
            self.extra[key] = box
            self.extra_rows[key] = box

        check("reading_bracket", translate("Export", "讀音以括號內嵌（讀不回來）(&H)"),
              translate("Export", "讀音輸出的「ルビ」將改寫為括號；SRT 不支援ルビ，固定採用此寫法。"))
        check("dual_fold", translate("Export", "雙行冗餘摺疊(&Z)"),
              translate("Export", "假名行與主行相同的部分不重複寫入（輸出雙行讀音時）。"))
        combo("simultaneous", translate("Export", "同時歌詞軌(&J)："), (
            ("insert", translate("Export", "插成獨立的行")), ("none", translate("Export", "不輸出"))))
        combo("subtitle_layout", translate("Export", "翻譯與假名行(&Q)："), (
            ("same", translate("Export", "同一個 cue")), ("separate", translate("Export", "各自一個 cue"))))
        check("fix_player", translate("Export", "修正播放器無法讀取的寫法（播放器讀到的時間會改變）(&V)"))
        check("emphasis_bold", translate("Export", "強調輸出成粗體(&E)"),
              translate("Export", "不是每個播放器都認（例：YouTube 不認任何標記）。"))
        # 只有 WebVTT、預設不勾：26 個字母已用完，這一項不設助記符（Tab 到得了；PV-359）
        check("lang_tags", translate("Export", "寫出語言標記"),
              translate("Export", "每個 cue 包語言標記，瀏覽器靠它選字型。"))
        combo("ass_styles", translate("Export", "樣式(&Y)："), (
            ("keep", translate("Export", "沿用原檔")), ("tool", translate("Export", "本工具的樣式組"))))
        combo("ass_karaoke", translate("Export", "卡拉 OK 效果(&P)："), (
            ("keep", translate("Export", "沿用")), ("kf", translate("Export", "全部 kf")), ("k", translate("Export", "全部 k")),
            ("ko", translate("Export", "全部 ko"))))
        combo("trailing_space", translate("Export", "行尾空白(&W)："), (
            ("keep", translate("Export", "保留")), ("strip", translate("Export", "去掉")), ("add", translate("Export", "加上"))))
        # 雙行冗餘摺疊固定勾著時，原本選的（None＝沒有固定）
        self._own_fold = None
        # 外掛格式自己的寫選項（extension-and-abi §2.2）
        self.plugin_options = PluginOptions("export.plugin")
        self.plugin_options.changed.connect(self.refresh)
        form.addRow(self.plugin_options)
        self._form = form

    def _extra_applies(self, key):
        """這個選項在目前的格式（與文件）有沒有作用。"""
        f = self.fmt()
        if key == "reading_bracket":
            return f in SUBTITLE_FORMATS
        if key == "dual_fold":
            return True
        if key == "simultaneous":
            s = self.document.session
            return any(role == "simultaneous" for _id, role, _label in s.track_list()) if s is not None else False
        if key in ("subtitle_layout", "fix_player", "emphasis_bold"):
            return f in SUBTITLE_FORMATS
        if key == "lang_tags":
            return f == "vtt"
        if key in ("ass_styles", "ass_karaoke"):
            return f == "ass"
        if key == "trailing_space":
            return f in LRC_FORMATS
        return False

    def _sync_extra(self):
        """照格式藏起不適用的選項；SRT 的括號內嵌固定勾；雙行冗餘摺疊只在輸出雙行時能改（字幕格式排在同一個 cue 時一律摺）；
        「翻譯與假名行」在行內翻譯或雙行讀音時才有作用。"""
        f = self.fmt()
        for key, w in self.extra.items():
            self._form.setRowVisible(w, self._extra_applies(key))
        self._sync_plugin_options()
        # 同一件事在各格式的叫法（ASS 叫事件；SRT 的ルビ是括號內嵌；偏移標籤各有名字）
        layout = self.extra["subtitle_layout"]
        ass = f == "ass"
        layout.setItemText(layout.findData("same"), translate("Export", "同一個事件") if ass else translate("Export", "同一個 cue"))
        layout.setItemText(layout.findData("separate"), translate("Export", "各自一個事件") if ass else translate("Export", "各自一個 cue"))
        dual = self.reading_box.currentData() in ("dual_line", "both")
        layout.setEnabled(dual or self.translation_box.currentData() == "inline")
        self.reading_box.setItemText(
            self.reading_box.findData("ruby"), translate("Export", "ルビ（括號內嵌）") if f == "srt" else translate("Export", "ルビ")
        )
        tag = {"spec": "@Offset"}.get(f, "[offset:]")
        self.offset_box.setItemText(self.offset_box.findData("keep_tag"), translate("Export", "保留為偏移標籤（{0}）").format(tag))
        br = self.extra["reading_bracket"]
        if self.fmt() == "srt":
            br.setChecked(True)
            br.setEnabled(False)
        else:
            br.setEnabled(True)
        fold = self.extra["dual_fold"]
        always = f in SUBTITLE_FORMATS and layout.currentData() == "same"
        fold.setText(translate("Export", "雙行冗餘摺疊（同一個 cue 時一律摺疊）(&Z)") if always else translate("Export", "雙行冗餘摺疊(&Z)"))
        if always:
            if self._own_fold is None:
                self._own_fold = fold.isChecked()
            fold.setChecked(True)
        elif self._own_fold is not None:
            # 不再固定：放回你選的
            fold.setChecked(self._own_fold)
            self._own_fold = None
        fold.setEnabled(dual and not always)

    def _sync_plugin_options(self, habit=False):
        """換了格式：外掛格式的寫選項（沒有選項的格式整列藏起來）。這個專案上次匯出的是同一種格式時照上次選的；
        `habit`（預設組「慣用輸出設定」）：照選項「外掛」頁的預設。"""
        f, plugins = self.fmt(), self.document.plugins
        if getattr(self, "_plugin_format", None) == f and not habit:
            return
        self._plugin_format = f
        s = self.document.session
        rows = s.plugin_write_options(f, plugins, language(), self.document.config_dir) if s is not None and plugins is not None and f else []
        last = None if habit else self.ex.last()
        if last is not None and last["format"] == f:
            rows = carried(rows, (last.get("options") or {}).get("plugin"))
        self.plugin_options.fill(rows)
        self._form.setRowVisible(self.plugin_options, bool(rows))

    def _extra_choice(self, c):
        values = self.plugin_options.values()
        if values:
            c["plugin"] = values
        for key, w in self.extra.items():
            if not self._extra_applies(key) or not w.isEnabled():
                continue
            c[key] = w.isChecked() if isinstance(w, QCheckBox) else w.currentData()

    def _extra_defaults(self, o):
        self._own_fold = None
        for key, w in self.extra.items():
            if key not in o:
                continue
            if isinstance(w, QCheckBox):
                w.setChecked(bool(o[key]))
            else:
                w.setCurrentIndex(max(0, w.findData(str(o[key]))))

    @staticmethod
    def _combo(name, items):
        box = QComboBox()
        box.setObjectName(name)
        for key, label in items:
            box.addItem(label, key)
        return box

    def _option_boxes(self):
        return (self.reading_box, self.translation_box, self.tracks_box, self.decimals_box, self.prefix_box)

    def _apply_preset(self):
        """選了預設組：格式與那幾個選項照它。"""
        name = self.preset_box.currentData()
        if name == HABIT:
            self.load_habit()
            return
        if name is None or name not in PRESETS:
            return
        fmt, opts = PRESETS[name]
        i = self.format_box.findData(fmt)
        if i >= 0 and i != self.format_box.currentIndex():
            self.format_box.setCurrentIndex(i)
        self._loading = True
        for key, box in zip(OPTION_KEYS, self._option_boxes(), strict=True):
            if key in opts:
                box.setCurrentIndex(max(0, box.findData(opts[key])))
        self._loading = False
        self.refresh()

    def _sync_tracks(self):
        """翻譯不輸出時，要輸出的軌不能選。"""
        self.tracks_box.setEnabled(self.translation_box.currentData() != "none")

    def fmt(self):
        return self.format_box.currentData()

    def choice(self):
        c = {"encoding": self.encoding_box.currentData(), "bom": self.bom_box.isChecked(), "newline": self.newline_box.currentData()}
        if self.offset_box.isEnabled() or self.fmt() in SUBTITLE_FORMATS:
            c["offset"] = self.offset_box.currentData()
        if self.stake_box.isEnabled() and self.stake_box.isChecked():
            c["stake_tags"] = True
        for key, box in zip(OPTION_KEYS, self._option_boxes(), strict=True):
            if box.isEnabled():
                c[key] = box.currentData()
        if self.guard_box.isEnabled():
            c["guard_space"] = self.guard_box.isChecked()
        self._extra_choice(c)
        return c

    def _computed(self):
        """核心算出的這個格式的預設（原檔的寫法 ＞ 本專案覆寫 ＞ 設定 ＞ 內建）。"""
        try:
            return dict(self.ex.run(self.fmt(), {})["options"])
        except karastella.ExportBlocked:
            return {"encoding": "utf-8", "bom": False, "newline": "lf", "offset": "keep_tag"}

    def _defaults_of(self, fmt):
        """別種格式的預設（看上次的選擇哪些是使用者改的）；算不出來（那種外掛已經移除）時是空的。"""
        try:
            return dict(self.ex.run(fmt, {})["options"])
        except (karastella.ExportBlocked, TypeError, ValueError):
            return {}

    def _apply_defaults(self):
        """選項照這個格式的預設：這個專案上次匯出的選擇 ＞ 原檔的寫法 ＞ 本專案覆寫 ＞ 慣用輸出設定（dialogs §3.1）。"""
        computed = self._computed()
        o = dict(computed)
        last = self.ex.last()
        if last is not None:
            before = {} if last["format"] == self.fmt() else self._defaults_of(last["format"])
            o.update(carry_last(last, self.fmt(), computed, before))
        self._fill(o)

    def _fill(self, o):
        """把選項填進對話框（沒給的照內建）；再照格式停用、藏起用不到的。"""
        o = {
            "reading": "ruby",
            "translation": "inline",
            "tracks": "auto",
            "decimals": "auto",
            "prefix": "keep",
            "guard_space": False,
            **o,
        }
        if self.encoding_box.findData(o["encoding"]) < 0:
            self.encoding_box.addItem(o["encoding"], o["encoding"])
        self.encoding_box.setCurrentIndex(self.encoding_box.findData(o["encoding"]))
        self.bom_box.setChecked(bool(o["bom"]))
        self.newline_box.setCurrentIndex(max(0, self.newline_box.findData(o["newline"])))
        self.offset_box.setCurrentIndex(max(0, self.offset_box.findData(o["offset"])))
        for key, box in zip(OPTION_KEYS, self._option_boxes(), strict=True):
            box.setCurrentIndex(max(0, box.findData(str(o[key]))))
        self.guard_box.setChecked(bool(o["guard_space"]))
        self._extra_defaults(o)
        self._sync_extra()
        # 只在這個格式有作用的選項才能選
        self.decimals_box.setEnabled(self.fmt() in DECIMAL_FORMATS)
        # 點毫秒沒有「0」位
        zero = self.decimals_box.findData("0")
        self.decimals_box.model().item(zero).setEnabled(self.fmt() != "dot")
        if self.fmt() == "dot" and self.decimals_box.currentIndex() == zero:
            self.decimals_box.setCurrentIndex(self.decimals_box.findData("auto"))
        # WebVTT 只有 UTF-8（formats/webvtt §6.1）
        if self.fmt() == "vtt":
            self.encoding_box.setCurrentIndex(self.encoding_box.findData("utf-8"))
        self.encoding_box.setEnabled(self.fmt() != "vtt")
        # 字幕格式沒有偏移標籤：只能換算進時間
        sub = self.fmt() in SUBTITLE_FORMATS
        if sub:
            self.offset_box.setCurrentIndex(self.offset_box.findData("apply"))
        self.offset_box.setEnabled(self.document.session.offset_ms is not None and not sub)
        self.guard_box.setEnabled(self.fmt() in LRC_FORMATS)
        self._sync_tracks()
        p = self.ex.default_path(self.fmt())
        if p is not None:
            self.path_edit.setText(str(p))
        # 自動帶入的檔名（你改過就不再動它）
        self.auto_path = self.path_edit.text()
        # 暫存標籤只在逐字的 LRC 有意義
        self.stake_box.setEnabled(self.fmt() in STAKE_FORMATS)
        self.stake_box.setChecked(False)

    def _widget_of(self, key):
        boxes = dict(zip(OPTION_KEYS, self._option_boxes(), strict=True))
        boxes.update({"encoding": self.encoding_box, "bom": self.bom_box, "newline": self.newline_box, "offset": self.offset_box, "guard_space": self.guard_box})
        boxes.update(self.extra)
        return boxes.get(key)

    def _label_of(self, key):
        w = self._widget_of(key)
        if isinstance(w, QCheckBox):
            return plain_label(w.text())
        for form in (self._form,):
            lab = form.labelForField(w)
            if lab is not None:
                return plain_label(lab.text())
        return key

    def _value_text(self, key, value):
        w = self._widget_of(key)
        if isinstance(w, QCheckBox):
            return translate("Export", "勾選") if value else translate("Export", "不勾選")
        if isinstance(w, QComboBox):
            i = w.findData(str(value) if key == "decimals" else value)
            if i >= 0:
                return w.itemText(i)
        return str(value)

    def load_habit(self):
        """預設組選「慣用輸出設定」：格式與選項換成選項「輸出」頁的值（只換對話框裡的值）。"""
        vals = habit_values(self.ex.win)
        i = self.format_box.findData(vals.get("output.format"))
        if i >= 0 and i != self.format_box.currentIndex():
            self.format_box.setCurrentIndex(i)
        self._loading = True
        self._fill({**self._computed(), **habit_options(vals, self.fmt(), self._computed())})
        self._sync_plugin_options(habit=True)
        self._loading = False
        self.refresh()

    def habit_changes(self):
        """「存成慣用設定」會改的：({"output.x": 新值}, ["名稱：舊 → 新", …])。只看這個格式用得到的選項。"""
        vals = habit_values(self.ex.win)
        fmt = self.fmt()
        habit = habit_options(vals, fmt, self._computed())
        changes, lines = {}, []
        if vals.get("output.format") != fmt:
            changes["output.format"] = fmt
            old = self.format_box.findData(vals.get("output.format"))
            old_text = self.format_box.itemText(old) if old >= 0 else str(vals.get("output.format"))
            lines.append(translate("Export", "{0}：{1} → {2}").format(plain_label(translate("Export", "格式(&F)：")), old_text, self.format_box.currentText()))
        for key, value in self.choice().items():
            skey = habit_key(key, fmt)
            if skey is None or habit.get(key) == value:
                continue
            changes[skey] = to_setting(key, value)
            lines.append(translate("Export", "{0}：{1} → {2}").format(self._label_of(key), self._value_text(key, habit.get(key)), self._value_text(key, value)))
        return changes, lines

    def _ask(self, box):
        """問一次（測試換掉）：按了「存起來」回 True。"""
        box.exec()
        return box.clickedButton() is getattr(box, "store", None)

    def store_habit(self):
        """「儲存為慣用設定…」：列出會改的項目，按「存起來」才寫進設定。"""
        win = self.ex.win
        changes, lines = self.habit_changes()
        if not changes:
            self.summary.appendPlainText(translate("Export", "慣用輸出設定已與目前相同，不需儲存。"))
            return
        box = QMessageBox(QMessageBox.Icon.Question, translate("Export", "儲存為慣用設定"),
                          translate("Export", "將這次的選擇儲存為慣用輸出設定（工具 ▸ 選項 ▸ 輸出）。之後新開的歌曲，以及沒有上次匯出紀錄的專案，都會以此為起點。"),
                          QMessageBox.StandardButton.Cancel, self)
        box.setObjectName("export.storeConfirm")
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setInformativeText(
            translate("Export", "將變更的項目：") + "\n" + "\n".join("　" + x for x in lines) + "\n\n"
            + translate("Export", "僅儲存此格式使用的項目；其他格式專用的設定不變。已記住上次匯出選擇的專案不受影響。")
        )
        box.store = box.addButton(translate("Export", "儲存(&S)"), QMessageBox.ButtonRole.AcceptRole)
        box.setDefaultButton(QMessageBox.StandardButton.Cancel)
        if not self._ask(box):
            return
        options = getattr(win, "options", None)
        if options is not None and getattr(options, "settings", None) is not None:
            ok = options.write(changes)
        else:
            settings = getattr(win, "settings_store", None)
            ok = settings is not None and settings.save(changes).ok
        if ok:
            self.summary.appendPlainText(translate("Export", "已儲存為慣用輸出設定（{0} 項）。").format(len(changes)))
        else:
            self.summary.appendPlainText(translate("Export", "慣用輸出設定未能儲存。"))

    def _format_changed(self):
        self._loading = True
        self._apply_defaults()
        self._loading = False
        self.refresh()
        # 有的格式多幾列選項，字可能更長
        winpos.widen(self, [(self.fields_area, self.fields_area)])
        winpos.fit(self)

    def change_workdir(self):
        """當場變更工作目錄；換好之後照新的位置帶入檔名。"""
        self.ex.win.commands.action("file.workdir.change").trigger()
        p = self.ex.default_path(self.fmt())
        if p is not None:
            self.path_edit.setText(str(p))
            self.auto_path = self.path_edit.text()
        self.refresh()

    def _suggest_ext(self, lines):
        """仕様書的副檔名（lrc-family §7.10）：卡拉 OK 型 `.kra`、行頭型 `.lrc`。帶入的檔名跟著換；你自己取的照你的，
        行頭型取成 `.kra` 時提示。"""
        if self.fmt() != "spec":
            return
        want = "." + self.outcome["files"][0]["ext"]
        text = self.path_edit.text().strip()
        if not text:
            return
        p = Path(text)
        if text == self.auto_path:
            if p.suffix != want:
                self.auto_path = str(p.with_suffix(want))
                self.path_edit.setText(self.auto_path)
        elif p.suffix.lower() == ".kra" and want != ".kra":
            lines.append(code_text("export.extension_mismatch", {"suggested": want, "chosen": p.suffix}))

    def jump_to_blocked(self):
        p = self.blocked_at
        self.reject()
        if p is not None:
            word = p.get("word")
            self.ex.win.editing.on_click(p["track_id"], p["line_id"], word if word is not None else "head")
            self.ex.doc.table.setFocus(Qt.FocusReason.OtherFocusReason)

    def refresh(self):
        if self._loading:
            return
        try:
            self.outcome = self.ex.run(self.fmt(), self.choice())
        except karastella.ExportBlocked as e:
            # 不寫檔：逐項列出位置、可以跳過去，並說明怎麼改（dialogs §3.2）
            self.outcome = None
            self.blocked_at = next((p for p in blocked_places(e) if p.get("line_id") is not None), None)
            lines = [translate("Export", "無法匯出：") + blocked_text(e)]
            where = places_line(blocked_places(e), e.args[2] if len(e.args) > 2 else 0)
            if where:
                lines.append(where)
            lines.append(translate("Export", "修改這些時間、改用 A2 或點毫秒格式，或將偏移保留為標籤，即可匯出。"))
            self.summary.setPlainText("\n".join(lines))
            self.jump.setVisible(self.blocked_at is not None)
            self.ok.setEnabled(False)
            return
        self.jump.setVisible(False)
        # 先決定副檔名：提示裡寫的檔名才是最後的
        hints = []
        self._suggest_ext(hints)
        lines = self.ex.summary(self.outcome, self.path_edit.text().strip()) + hints
        self.summary.setPlainText("\n".join(lines) if lines else translate("Export", "沒有會失去的資訊。"))
        if self.path_edit.text().strip():
            self.summary.appendPlainText(self.ex.lyrics_hint(self.path_edit.text().strip()))
        self.ok.setEnabled(self.ex.workdir is not None)
        self.wd_button.setVisible(self.ex.workdir is None)
        if self.ex.workdir is None:
            self.summary.appendPlainText(translate("Export", "請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」）：匯出僅會寫入工作目錄。"))

    def browse(self):
        wd = self.ex.workdir
        chosen = filedlg.file_save(
            self,
            title=translate("Export", "匯出歌詞"),
            folder=str(wd) if wd else None,
            client_guid=EXPORT_GUID,
            filters=[(self.format_box.currentText(), [f"*.{ext_of(self.fmt(), self.ex.doc.plugins)}"])],
            file_name=Path(self.path_edit.text()).name,
            default_extension=ext_of(self.fmt(), self.ex.doc.plugins),
        )
        if chosen:
            self.path_edit.setText(chosen[0])
            # 摘要裡寫的檔名、另存的翻譯檔名都照新的位置
            self.refresh()

    def confirm_replace(self, paths):
        """檔案已存在（含另存的翻譯檔）：列出名稱與修改時間，預設按鈕是取消（dialogs §3）。"""

        def when_of(p):
            return datetime.datetime.fromtimestamp(p.stat().st_mtime).strftime("%Y-%m-%d %H:%M:%S")

        when = when_of(paths[0]) if len(paths) == 1 else "".join(f"\n　{p.name}　{when_of(p)}" for p in paths)
        text = translate("Export", "{0} 已經存在，要取代嗎？").format("、".join(map(file_label, paths)))
        info = translate("Export", "現有的檔案：{0}\n本次匯出：現在").format(when)
        return plain.confirm(self, translate("Export", "取代檔案"), f"{text}\n\n{info}", translate("Export", "取代(&R)"), translate("Export", "取消"))

    def confirm_lost(self, count, paired):
        """所選的格式不會保留逐字時間：先問一次，預設按鈕是取消（dialogs §3.1）。`paired`＝只有翻譯、羅馬字的。"""
        if paired:
            text = translate("Export", "以「{0}」匯出時，翻譯或羅馬字的逐字時間不會寫入檔案（{1} 行）。\n\n需要保留時，請按「取消」，再將「翻譯」改為「另存翻譯檔」。").format(
                self.format_box.currentText(), count
            )
        else:
            text = translate("Export", "以「{0}」匯出時，逐字時間不會寫入檔案（{1} 處）。\n\n需要保留逐字時間時，請按「取消」，再將「格式」改為「A2 LRC」。").format(self.format_box.currentText(), count)
        return plain.confirm(self, translate("Export", "逐字時間不會保留"), text, translate("Export", "仍要匯出(&E)"), translate("Export", "取消"), QMessageBox.Icon.Warning)

    def confirm_chars(self, count):
        """有字元寫不出來、會變成「?」：每次都先問，預設按鈕是取消（dialogs §3.1）。回 `utf8`（改用 UTF-8）、`export`（照寫）、`cancel`。"""
        text = translate("Export", "編碼「{0}」無法表示歌詞中的部分字元（{1} 處）。匯出後，這些字元會變成「?」。\n\n需要保留時，請改用 UTF-8 匯出。").format(self.encoding_box.currentText(), count)
        box = QMessageBox(QMessageBox.Icon.Warning, translate("Export", "部分字元無法匯出"), text, QMessageBox.StandardButton.NoButton, self)
        box.setObjectName("export.charsConfirm")
        box.setTextFormat(Qt.TextFormat.PlainText)
        utf8 = box.addButton(translate("Export", "改用 UTF-8 匯出(&U)"), QMessageBox.ButtonRole.ActionRole)
        keep = box.addButton(translate("Export", "仍要匯出(&E)"), QMessageBox.ButtonRole.AcceptRole)
        no = box.addButton(translate("Export", "取消"), QMessageBox.ButtonRole.RejectRole)
        box.setDefaultButton(no)
        box.setEscapeButton(no)
        guard = ConfirmGuard(box)
        guard.start()
        try:
            box.exec()
            clicked = box.clickedButton()
        finally:
            guard.stop()
            box.deleteLater()
        return "utf8" if clicked is utf8 else "export" if clicked is keep else "cancel"

    def accept_export(self):
        if self.outcome is None or self.ex.workdir is None:
            return
        chars = chars_lost(self.outcome)
        answer = self.confirm_chars(chars) if chars else "export"
        if answer == "cancel":
            self.encoding_box.setFocus()
            return
        if answer == "utf8":
            self.encoding_box.setCurrentIndex(self.encoding_box.findData("utf-8"))
            self.refresh()
            if self.outcome is None:
                return
        lost, paired = word_times_lost(self.fmt(), self.outcome)
        if lost and not self.ex.agreed(self.fmt()) and not self.confirm_lost(lost, paired):
            self.format_box.setFocus()
            return
        path = Path(self.path_edit.text())
        if not path.is_absolute():
            path = Path(self.ex.workdir) / path
        taken = [p for p in output_paths(path, self.outcome) if p.exists()]
        if taken and not self.confirm_replace(taken):
            return
        try:
            paths, note = self.ex.write(path, self.outcome)
        except karastella.SaveFailed as e:
            code = e.args[0] if e.args else "io.write_failed"
            self.summary.appendPlainText(code_text(code, {"path": str(path)}))
            return
        self.ex.remember_choice(self.fmt(), self.choice(), bool(lost))
        if self.main_box.isChecked():
            self.ex.remember(paths, self.fmt(), self.choice(), bool(lost))
        self.ex.report(paths, self.outcome, note)
        self.accept()


def export_dialog(win, document, reason="", set_main=None):
    # 人在原始碼模式：先讀回（選「繼續編輯」就不匯出）
    if not all(f() for f in document.before_leave):
        return None
    dlg = ExportDialog(win, document, reason, set_main)
    dlg.exec()
    return dlg


def output_settings(win, document):
    """檔案 ▸ 輸出設定…：同一個對話框，預設勾「設為主要輸出」。"""
    return export_dialog(win, document, set_main=True)


def install_status(win, document):
    """狀態列一直顯示主要輸出；點一下開輸出設定。"""
    from PySide6.QtWidgets import QToolButton

    label = QToolButton()
    label.setObjectName("status.output")
    label.setAutoRaise(True)
    label.setToolTip(translate("Export", "主要輸出：「匯出」（Ctrl+E）將寫入此處。按一下可變更輸出設定。"))
    label.clicked.connect(lambda: output_settings(win, document))
    win.statusBar().addPermanentWidget(label)
    win.output_label = label

    def update():
        label.setText(main_output_text(document) if document.session is not None else "")

    document.sessionChanged.connect(update)
    update()
    return label


def missing_track(session, options):
    """上次指定只輸出某一條翻譯軌（`track:<id>`），那條軌之後刪掉了。"""
    want = str(options.get("tracks") or "")
    return want.startswith("track:") and want not in {f"track:{tid}" for tid, _role, _label in session.track_list()}


def quick_export(win, document):
    """快速匯出（不開對話框）；不能直接匯出時改開「匯出歌詞」並說明原因。"""
    if not all(f() for f in document.before_leave):
        return None
    ex = Exporter(win, document)
    raw = document.session.quick_export
    state = json.loads(raw) if raw else None
    reason = ""
    if ex.workdir is None:
        reason = translate("Export", "尚未設定工作目錄。")
    elif state is None:
        reason = translate("Export", "此文件尚未匯出。")
    else:
        path = Path(ex.workdir) / state["path"]
        if not path.parent.is_dir():
            reason = translate("Export", "找不到上次匯出的資料夾：{0}").format(state["path"])
        elif path.exists() and not same_stamp(file_stamp(path), state):
            reason = translate("Export", "上次匯出的檔案之後已被修改：{0}").format(state["path"])
        elif missing_track(document.session, state.get("options") or {}):
            # 不默默換成另一條，請你再選一次
            reason = translate("Export", "找不到上次選擇要輸出的翻譯軌。")
    if reason:
        # 回退成對話框時，寫好的那一份就是主要輸出
        return export_dialog(win, document, reason, set_main=True)
    try:
        result = ex.run(state["format"], state.get("options") or {})
    except karastella.ExportBlocked as e:
        win.statusBar().showMessage(translate("Export", "無法匯出：") + blocked_text(e), 8000)
        return None
    except (TypeError, ValueError):
        # 記住的選項這一版認不得（較新的版本存的、手改過的）：再選一次
        return export_dialog(win, document, "", set_main=True)
    lost = bool(word_times_lost(state["format"], result)[0])
    if lost and not ex.agreed(state["format"]):
        # 上次匯出時還沒有逐字時間（或那時沒有問過）：不默默丟掉，改開對話框確認
        name = next((n[1] for n in format_names(document.plugins) if n[0] == state["format"]), state["format"])
        return export_dialog(win, document, translate("Export", "以「{0}」匯出時，不會保留逐字時間。").format(name), set_main=True)
    chars = chars_lost(result)
    if chars:
        # 上次匯出之後才加了這個編碼沒有的字元：不默默寫成「?」，改開對話框確認
        name = str(result["options"]["encoding"])
        return export_dialog(win, document, translate("Export", "編碼「{0}」無法表示歌詞中的部分字元（{1} 處）。").format(name, chars), set_main=True)
    foreign = foreign_sides(output_paths(path, result), state)
    if foreign:
        reason = translate("Export", "另存的翻譯檔已經存在：{0}").format("、".join(map(file_label, foreign)))
        return export_dialog(win, document, reason, set_main=True)
    try:
        paths, note = ex.write(path, result)
    except karastella.SaveFailed as e:
        win.statusBar().showMessage(code_text(e.args[0] if e.args else "io.write_failed", {"path": str(path)}), 8000)
        return None
    ex.remember_choice(state["format"], state.get("options") or {}, lost)
    ex.remember(paths, state["format"], state.get("options") or {}, lost)
    ex.report(paths, result, note)
    return paths

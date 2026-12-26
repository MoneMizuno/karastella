"""歌詞表（design/studio-ui §1.2、§1.7、§1.8、§1.9）。

- 模型包核心的 Session：只取看得到的列（`rows(i0, i1)`，一次取一塊、快取起來）；不設可編輯（studio-ui §1.8 的
  做法 ①：清單元件不會因為「可編輯」自己把輸入法打開），改字在之後的步驟由程式開浮在列上的編輯框。
- 欄位：號碼（主歌詞是行號、其他軌是「〈軌名〉 #K」）、行頭、演唱者、單位（各自帶時間）。
- 單位欄自繪：每個單位一格，上面是讀音（有時）、中間是文字、下面是時間；沒有時間的單位用虛線框；最後一格是
  行尾。顏色一律取 QPalette 的角色（studio-ui §1.8）；文字都是純文字。
- 選取在核心：點單位選那個單位的起點、點行頭欄選行頭、點最後的行尾格選行尾；選到的站用
  `Highlight` 底色標出。畫和點擊判斷用同一份排版（[`unit_cells`]），不會對不上。
- 沒有歌詞時，表中央寫怎麼開始（studio-ui §1.7）。
"""

from karastella_qt import plain
from karastella_qt.appearance import line_color
from karastella_qt.i18n import translate
from karastella_qt.texts import time_text
from PySide6.QtCore import QAbstractTableModel, QEvent, QPoint, QPointF, QRect, QRectF, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QBrush, QContextMenuEvent, QFont, QFontMetrics, QPainter, QPalette, QPen, QPolygonF
from PySide6.QtWidgets import QAbstractItemView, QApplication, QFrame, QHeaderView, QLabel, QStyle, QStyledItemDelegate, QTableView, QToolTip

BLOCK = 64
COL_NUMBER, COL_HEAD, COL_SINGER, COL_UNITS = range(4)
UNITS_ROLE = Qt.ItemDataRole.UserRole + 1
KIND_ROLE = Qt.ItemDataRole.UserRole + 2
RAW_ROLE = Qt.ItemDataRole.UserRole + 3
IDS_ROLE = Qt.ItemDataRole.UserRole + 4
END_ROLE = Qt.ItemDataRole.UserRole + 5
# 選到假名行的站時：那一站在第幾個單位（假名行行尾是行尾那一格；對不齊的整行假名是第一格）
READING_CELL_ROLE = Qt.ItemDataRole.UserRole + 6
# 這一列在範圍裡的單位：(第一個, 最後一個)；不在範圍裡時 None（studio-ui §1.9 延伸選取）
RANGE_ROLE = Qt.ItemDataRole.UserRole + 7
# 選到一段讀音（照全假名打點的站）時：(那個單位的各段讀音, 選到第幾段)；只標那一段
READING_PART_ROLE = Qt.ItemDataRole.UserRole + 8
# 這一列各單位讀音的分段與有沒有時間：{單位序號: [(文字, 有時間)]}（讀音那一條照段畫，沒有時間的段用淡色）
READING_TIMES_ROLE = Qt.ItemDataRole.UserRole + 9
# 打樁模式的游標在這一列時：(列〔"text"／"reading"〕, 單位, 在第幾個字之前)（staking.py）
STAKE_ROLE = Qt.ItemDataRole.UserRole + 10
# 打點模式中這一列要標的（`LyricsTable.set_tap_face`；tap-flow §2.1、§7）
TAP_FACE_ROLE = Qt.ItemDataRole.UserRole + 11
# 即時驗證的問題：{單位序號或 "end": "error"／"warning"}（validation.py；studio-ui §1.2）
PROBLEM_ROLE = Qt.ItemDataRole.UserRole + 12
# 淡色預告（下一站、會一起寫的單位）的深淺；選取範圍是 0.35
PALE = 0.18
# 一行的說明最多列幾項
TIPS_MAX = 6
# 拖曳選取拖到表的上下外面時，多久捲一列（毫秒）
DRAG_SCROLL_MS = 80
# 選到的單位左右離邊緣至少留這麼多（像素）
REVEAL_PX = 8
# 密度（studio-ergonomics §3；預設標準；設定 `[editor] table_density`）：只改間距，不改字級。
# (格子左右的留白, 格子之間, 格子上下各留, 列高在三行字之外多加)
DENSITIES = {"compact": (2, 2, 1, 2), "standard": (4, 3, 2, 8), "loose": (6, 5, 3, 16)}
PAD, GAP, CELL_MARGIN, ROW_EXTRA = DENSITIES["standard"]


def set_density(name):
    """換密度（整個程式只有一張歌詞表；畫與點擊判斷共用這幾個值）。"""
    global PAD, GAP, CELL_MARGIN, ROW_EXTRA
    PAD, GAP, CELL_MARGIN, ROW_EXTRA = DENSITIES.get(name, DENSITIES["standard"])


def unit_cells(rect, fm, units):
    """單位欄每一格的位置：每個單位一格，最後一格是行尾。畫與點擊判斷共用。"""
    cells = []
    x = rect.left() + PAD
    width_of = [text for _uid, text, _s, _e, _r in units] + [translate("LyricsTable", "行尾")]
    for text in width_of:
        w = max(fm.horizontalAdvance(text), fm.horizontalAdvance("00:00.000") * 0.8) + 2 * PAD
        cells.append(QRect(int(x), rect.top() + CELL_MARGIN, int(w), rect.height() - 2 * CELL_MARGIN))
        x += w + GAP
    return cells


# 空白可視化認的字元：半形空白、全形空白、tab、不換行空白（editor-design §2.1；只是顯示，不改文字）
WHITESPACE = " 　	 "
WHITESPACE_STYLES = ("dot", "box", "underline")


def whitespace_marks(painter, rect, fm, text, style, color):
    """在置中畫好的 `text` 上，空白字元的位置疊記號（`style`：dot／box／underline；看不見的東西用顯示輔助）。"""
    if style not in WHITESPACE_STYLES or not any(c in WHITESPACE for c in text):
        return
    x0 = rect.left() + (rect.width() - fm.horizontalAdvance(text)) / 2
    base = rect.top() + (rect.height() + fm.ascent() - fm.descent()) / 2
    painter.save()
    painter.setPen(QPen(color, 1))
    for i, c in enumerate(text):
        if c not in WHITESPACE:
            continue
        x = x0 + fm.horizontalAdvance(text[:i])
        w = max(3.0, float(fm.horizontalAdvance(c)))
        if style == "dot":
            r = max(1.0, fm.height() / 14)
            painter.setBrush(color)
            painter.drawEllipse(QPointF(x + w / 2, base - fm.xHeight() / 2), r, r)
            painter.setBrush(Qt.BrushStyle.NoBrush)
        elif style == "box":
            painter.drawRect(QRectF(x + 1, base - fm.xHeight(), w - 2, fm.xHeight()))
        else:
            painter.drawLine(QPointF(x + 1, base + 1), QPointF(x + w - 1, base + 1))
    painter.restore()


def small_font(font):
    """讀音與時間用的小字（單位文字的 80%）。畫與點擊判斷共用。"""
    f = type(font)(font)
    f.setPointSizeF(max(6.0, f.pointSizeF() * 0.8))
    return f


def reading_part_rects(cell, fm_small, line_h, texts):
    """單位格子最上面那一條（讀音）裡每一段讀音的位置：整串置中畫，各段照字寬切開。畫與點擊判斷共用。"""
    widths = [fm_small.horizontalAdvance(t) for t in texts]
    x = cell.left() + (cell.width() - sum(widths)) / 2
    out = []
    for w in widths:
        out.append(QRect(round(x), cell.top(), max(1, round(w)), line_h))
        x += w
    return out


def quiet_text(text):
    """只有標點、符號、空白（停留字元那一類）的文字（歌詞表畫淡一點）。"""
    import unicodedata

    return bool(text) and all(unicodedata.category(ch)[0] in "PZS" or ch.isspace() for ch in text)


def kana_parts(session, track, line, word):
    """這個單位的各段讀音：[(照全假名打點的站序, 文字)]。"""
    got = session.kana_stations(track, line) if session is not None else None
    if not got:
        return []
    return [(k, text) for k, (w, text, _t, _u) in enumerate(got[0]) if w == word]


def track_name(label):
    """軌名（studio-ui §1.9）：自訂名稱，或種類加序號；名稱重複時加序號。"""
    role, name, ordinal, dup = label
    if name:
        base = name
    elif role == "main":
        base = translate("LyricsTable", "主歌詞")
    elif role == "simultaneous":
        base = translate("LyricsTable", "同時歌詞 {0}").format(ordinal)
    elif role == "romanization":
        base = translate("LyricsTable", "羅馬字 {0}").format(ordinal)
    else:
        base = translate("LyricsTable", "翻譯 {0}").format(ordinal)
    return translate("LyricsTable", "{0} {1}").format(base, dup) if dup else base


def pale(palette):
    """淡色預告的底色：選取色調淡（不寫死顏色）。"""
    c = palette.color(QPalette.ColorRole.Highlight)
    c.setAlphaF(PALE)
    return c


def mark_icon(level):
    """嚴重度的圖示（和驗證面板同一組系統圖示；形狀不同，不只靠顏色）。"""
    return QApplication.style().standardIcon(
        {
            "error": QStyle.StandardPixmap.SP_MessageBoxCritical,
            "warning": QStyle.StandardPixmap.SP_MessageBoxWarning,
            "info": QStyle.StandardPixmap.SP_MessageBoxInformation,
        }[level]
    )


class LyricsModel(QAbstractTableModel):
    def __init__(self, parent=None):
        super().__init__(parent)
        self._session = None
        self._count = 0
        self._cache = {}
        # 各列讀音的分段與時間（READING_TIMES_ROLE；列 → dict）
        self._kana = {}
        self.selection = None
        # 打樁模式的游標：(軌, 行, 列, 單位, 字)；不在打樁模式時 None
        self.stake_cursor = None
        # 範圍：行 id → (第一個, 最後一個單位)
        self.range = {}
        self._range_track = None
        # 假名對不上原文的行（PV-163）：(軌, 行) → (部分對齊, [沒有讀音的漢字段])；文件改了才重算
        self._mis = {}
        self._mis_rev = None
        # 打點模式的標示：(軌, 行) → {"pale": 淡色的單位, "part": 淡色的讀音段, "strike": 會被覆寫的時間, "note": 沒有讀音的單位,
        # "head": 下一站是行頭}
        self._tap_face = {}
        # 即時驗證的問題：(軌, 行) → (最重的嚴重度, [說明], {單位序號或 "end": 嚴重度})
        self._problems = {}
        # 讀進來已經切好、和目前切分規則不同的行（PV-170）：(軌, 行) 的集合；文件或規則改了才重算
        self.seg_rules_fn = None
        self._segd = set()
        self._segd_key = None

    def set_session(self, session):
        self.beginResetModel()
        self._session = session
        self._count = session.row_count() if session is not None else 0
        self._cache = {}
        self._kana = {}
        self._marks = None
        self._mis_rev = None
        self._segd_key = None
        # 選取：(軌 id, 行 id, 站)；站是 "head"、"end"、單位序號，或假名行的站 ("reading", k)、"reading_end"
        self.selection = session.selection if session is not None else None
        self.range = {}
        self.endResetModel()

    def refresh_rows(self, rows):
        """這幾列的內容改了（照變更集）：只丟掉那幾塊的快取、只通知那幾列（打點時每蓋一下都走這裡）。"""
        for r in rows:
            if r is not None and 0 <= r < self._count:
                self._cache.pop(r // BLOCK, None)
                self._kana.pop(r, None)
                self.dataChanged.emit(self.index(r, 0), self.index(r, 3))

    def reset_rows(self):
        """列序或列數變了：整份重排。"""
        self.set_session(self._session)

    def set_stake_cursor(self, cur):
        """打樁模式的游標變了：舊的與新的那一列重畫。"""
        old, self.stake_cursor = self.stake_cursor, cur
        rows = set()
        for c in (old, cur):
            if c is not None and self._session is not None:
                rows.add(self._session.row_of(c[0], c[1]))
        for r in rows:
            if r is not None:
                self._kana.pop(r, None)
                self.dataChanged.emit(self.index(r, 0), self.index(r, 3))

    def set_tap_face(self, face):
        old, self._tap_face = self._tap_face, face
        self._repaint_lines([k for k in set(old) | set(face) if old.get(k) != face.get(k)], TAP_FACE_ROLE)

    def set_problems(self, problems):
        """即時驗證的錯誤與警告（validation.py）：只重畫有變的行。"""
        old, self._problems = self._problems, problems
        self._repaint_lines([k for k in set(old) | set(problems) if old.get(k) != problems.get(k)], PROBLEM_ROLE)

    def mark_stamp(self, at, tip):
        """打點時剛蓋的那一站：`tip`＝比前一站早或同值的說明（馬上標出；驗證在離開打點後才重跑），None＝正常、
        拿掉先前標的（tap-flow §2.3、§7）。"""
        track, line, station = at[:3]
        if isinstance(station, tuple) or station in ("reading_end", "kana_end"):
            got = self._session.kana_stations(track, line) if station[0] == "kana" else self._session.reading_stations(track, line)
            k = station[1] if isinstance(station, tuple) else None
            station = "end" if k is None else (got[0][k][0] if got is not None and k < len(got[0]) else None)
        key = (track, line)
        worst, tips, units = self._problems.get(key, (None, [], {}))
        if tip is None and station not in units:
            return
        units = {k: v for k, v in units.items() if k != station}
        if tip is not None:
            if station is not None and station != "head":
                units[station] = "warning"
            if tip not in tips:
                tips = [*tips, tip]
            worst = worst or "warning"
        elif not units:
            tips, worst = [], None
        problems = dict(self._problems)
        if worst is None:
            problems.pop(key, None)
        else:
            problems[key] = (worst, tips, units)
        self.set_problems(problems)

    def _repaint_lines(self, keys, role):
        if self._session is None or not keys or not self._count:
            return
        if len(keys) > 64:
            self.dataChanged.emit(self.index(0, 0), self.index(self._count - 1, 3), [role])
            return
        for t, l in keys:
            r = self._session.row_of(t, l)
            if r is not None and r < self._count:
                self.dataChanged.emit(self.index(r, 0), self.index(r, 3), [role])

    def line_mark(self, track, line):
        """行號旁的圖示與說明：(最重的〔error／warning／info／None〕, [說明…])——即時驗證的問題（studio-ui §1.2）、
        假名對不上原文（PV-163）、讀進來已切好而和切分規則不同。"""
        worst, tips = None, []
        p = self._problems.get((track, line))
        if p is not None:
            worst = p[0]
            tips += p[1][:TIPS_MAX]
            if len(p[1]) > TIPS_MAX:
                tips.append(translate("LyricsTable", "（另有 {0} 項）").format(len(p[1]) - TIPS_MAX))
        if (track, line) in self.misaligned():
            worst = worst or "warning"
            tips.append(self.misaligned_tip(track, line))
        elif (track, line) in self.seg_differs():
            worst = worst or "info"
            tips.append(translate("LyricsTable", "此行讀入時已完成切分，與目前的切分規則不同：打點時依現有的單位停留。"))
            tips.append(translate("LyricsTable", "可按右鍵「依規則重切本行…」依目前的規則重切（將捨棄的時間會先列出）。"))
        return worst, tips

    def set_selection(self, sel):
        """選取變了：舊的與新的那一列重畫。"""
        old, self.selection = self.selection, sel
        rows = set()
        for s in (old, sel):
            if s is not None and self._session is not None:
                rows.add(self._session.row_of(s[0], s[1]))
        for r in rows:
            if r is not None:
                self.dataChanged.emit(self.index(r, 0), self.index(r, 3))

    def set_range(self, rng):
        """範圍變了（`multisel.merged_range` 的結果或 None）：舊的與新的那幾列重畫。"""
        new = {}
        track = None
        if rng is not None:
            track, lines = rng
            new = {line: spans for line, spans in lines.items() if spans}
        old, self.range = self.range, new
        self._range_track = track
        if self._session is None:
            return
        for line in set(old) | set(new):
            if old.get(line) != new.get(line):
                r = self._session.row_of_line(line)
                if r is not None:
                    self.dataChanged.emit(self.index(r, COL_UNITS), self.index(r, COL_UNITS))

    def rowCount(self, parent=None):
        return 0 if parent is not None and parent.isValid() else self._count

    def columnCount(self, parent=None):
        return 0 if parent is not None and parent.isValid() else 4

    def headerData(self, section, orientation, role=Qt.ItemDataRole.DisplayRole):
        if orientation != Qt.Orientation.Horizontal or role != Qt.ItemDataRole.DisplayRole:
            return None
        return [
            translate("LyricsTable", "#"),
            translate("LyricsTable", "行頭"),
            translate("LyricsTable", "演唱者"),
            translate("LyricsTable", "單位"),
        ][section]

    def flags(self, index):
        # 不可編輯（studio-ui §1.8 做法 ①）
        return Qt.ItemFlag.ItemIsEnabled | Qt.ItemFlag.ItemIsSelectable

    def misaligned(self):
        """假名對不上原文的行：{(軌, 行): (部分對齊, [沒有讀音的漢字段])}；文件改了才重算。"""
        s = self._session
        if s is None:
            return {}
        rev = s.revision
        if self._mis_rev != rev:
            self._mis = {(t, l): (p, g) for t, l, p, g in s.kana_misaligned()}
            self._mis_rev = rev
        return self._mis

    def seg_differs(self):
        """讀進來已經切好、和目前切分規則不同的行：{(軌, 行)}。沒有規則來源時空的。"""
        s = self._session
        if s is None or self.seg_rules_fn is None:
            return set()
        rules, latin = self.seg_rules_fn()
        key = (s.revision, tuple(sorted(rules.items())), latin)
        if self._segd_key != key:
            self._segd = set(s.seg_differs(rules=rules, latin_split=latin))
            self._segd_key = key
        return self._segd

    def misaligned_tip(self, track, line):
        """那一行的說明（不是對不上的行時 None）。"""
        got = self.misaligned().get((track, line))
        if got is None:
            return None
        partial, gaps = got
        where = translate("LyricsTable", "、").join(gaps)
        if partial:
            head = (
                translate("LyricsTable", "部分對齊：「{0}」沒有讀音。").format(where)
                if gaps
                else translate("LyricsTable", "部分對齊：部分假名與原文不一致。")
            )
        else:
            head = (
                translate("LyricsTable", "假名與原文不一致（「{0}」）。").format(where)
                if gaps
                else translate("LyricsTable", "假名與原文不一致。")
            )
        return "\n".join(
            (
                head,
                translate("LyricsTable", "打點對象 4（假名）在這一行只蓋整行假名，不寫原文的時間。"),
                translate("LyricsTable", "修改原文或假名後，請使用右鍵選單的「自動對齊假名」重新對齊。"),
            )
        )

    def _palette_brush(self, role):
        from PySide6.QtWidgets import QApplication

        return QApplication.palette().brush(role)

    def row(self, i):
        block = i // BLOCK
        if block not in self._cache:
            if len(self._cache) > 64:
                self._cache.clear()
            self._cache[block] = self._session.rows(block * BLOCK, (block + 1) * BLOCK)
        rows = self._cache[block]
        k = i - block * BLOCK
        return rows[k] if k < len(rows) else None

    def data(self, index, role=Qt.ItemDataRole.DisplayRole):
        if not index.isValid() or self._session is None:
            return None
        r = self.row(index.row())
        if r is None:
            return None
        kind, track, line, number, label, head, singers, units, raw, reading_text, end = r
        col = index.column()
        if role == KIND_ROLE:
            return kind
        if role == IDS_ROLE:
            return (track, line)
        sel = self.selection
        here = sel is not None and sel[0] == track and sel[1] == line and kind != "reading"
        if role == Qt.ItemDataRole.UserRole and col == COL_UNITS:
            # 這一列選到的站（給 delegate）
            return sel[2] if here else None
        if role == Qt.ItemDataRole.BackgroundRole and here and col == COL_HEAD and sel[2] == "head":
            return self._palette_brush(QPalette.ColorRole.Highlight)
        if role == Qt.ItemDataRole.ForegroundRole and here and col == COL_HEAD and sel[2] == "head":
            return self._palette_brush(QPalette.ColorRole.HighlightedText)
        if role == READING_CELL_ROLE and col == COL_UNITS:
            if not here or not (sel[2] in ("reading_end", "kana_end") or isinstance(sel[2], tuple)):
                return None
            if sel[2] in ("reading_end", "kana_end"):
                return len(units)
            if sel[2][0] == "kana":
                got = self._session.kana_stations(track, line)
            else:
                got = self._session.reading_stations(track, line)
            k = sel[2][1]
            if got is None or k >= len(got[0]):
                return None
            word = got[0][k][0]
            return 0 if word is None else word
        if role == STAKE_ROLE and col == COL_UNITS:
            c = self.stake_cursor
            return (c[2], c[3], c[4]) if c is not None and c[0] == track and c[1] == line and kind != "reading" else None
        if role == READING_TIMES_ROLE and col == COL_UNITS:
            # 沒有讀音的行也取（照全假名打點時一個字會停好幾站，原文那一條要畫出站的交界）
            if kind == "reading" or not units:
                return None
            got = self._kana.get(index.row())
            if got is None:
                got = {}
                ks = self._session.kana_stations(track, line)
                for w, text, t, _u in ks[0] if ks else []:
                    if w is not None:
                        got.setdefault(w, []).append((text, t is not None))
                self._kana[index.row()] = got
            return got
        if role == READING_PART_ROLE and col == COL_UNITS:
            if not here or not isinstance(sel[2], tuple) or sel[2][0] != "kana":
                return None
            got = self._session.kana_stations(track, line)
            k = sel[2][1]
            if got is None or k >= len(got[0]) or got[0][k][0] is None:
                return None
            parts = kana_parts(self._session, track, line, got[0][k][0])
            ks = [kk for kk, _t in parts]
            return ([t for _kk, t in parts], ks.index(k)) if k in ks else None
        if role == TAP_FACE_ROLE and col == COL_UNITS:
            return self._tap_face.get((track, line)) if kind != "reading" else None
        if role == PROBLEM_ROLE and col == COL_UNITS:
            p = self._problems.get((track, line)) if kind != "reading" else None
            return p[2] if p is not None else None
        if role == Qt.ItemDataRole.BackgroundRole and col == COL_HEAD and kind != "reading":
            # 下一站是這一行的行頭：淡色預告
            face = self._tap_face.get((track, line))
            if face is not None and face["head"]:
                return QBrush(pale(QApplication.palette()))
            return None
        if role == RANGE_ROLE and col == COL_UNITS:
            return self.range.get(line) if kind != "reading" else None
        if role == END_ROLE and col == COL_UNITS:
            return end
        if role == UNITS_ROLE and col == COL_UNITS:
            return units
        if role == RAW_ROLE and col == COL_UNITS:
            return raw if raw is not None else reading_text
        if col == COL_NUMBER and kind != "reading" and role in (Qt.ItemDataRole.DecorationRole, Qt.ItemDataRole.ToolTipRole):
            # 即時驗證的錯誤與警告、假名對不上原文的行：行號旁的圖示＋說明；讀進來已切好、和切分規則不同的行：資訊圖示
            worst, tips = self.line_mark(track, line)
            if worst is None:
                return None
            return "\n".join(tips) if role == Qt.ItemDataRole.ToolTipRole else mark_icon(worst)
        if col == COL_UNITS and kind != "reading" and role == Qt.ItemDataRole.ToolTipRole:
            p = self._problems.get((track, line))
            return "\n".join(p[1][:TIPS_MAX]) if p is not None else None
        if role != Qt.ItemDataRole.DisplayRole:
            return None
        if col == COL_NUMBER:
            if kind == "reading":
                return ""
            if label is None:
                return str(number)
            return translate("LyricsTable", "〈{0}〉 #{1}").format(track_name(label), number)
        if col == COL_HEAD:
            return time_text(head) if head is not None and kind != "reading" else ("—" if kind != "reading" else "")
        if col == COL_SINGER:
            if singers:
                return translate("LyricsTable", "、").join(singers)
            # 空白行標了是／不是間奏（歌詞 ▸ 標註 ▸ 間奏 ▸；PV-111）：在演唱者欄看得到
            # 標記只會在主軌的空白行上（核心的 interlude_targets）
            mark = self.interlude_mark(line) if kind == "main" else None
            if mark is True:
                return translate("LyricsTable", "♪ 間奏")
            if mark is False:
                return translate("LyricsTable", "不是間奏")
            return "—" if kind != "reading" and raw is None else ""
        return None

    def interlude_mark(self, line):
        """這一行的間奏標記（True／False；沒標＝None）。標記改了呼叫 `marks_changed`。"""
        if self._session is None or not hasattr(self._session, "interlude_marks"):
            return None
        if self._marks is None:
            self._marks = dict(self._session.interlude_marks())
        return self._marks.get(line)

    def marks_changed(self):
        """間奏標記改了：只重畫演唱者欄。"""
        self._marks = None
        if self._count:
            self.dataChanged.emit(self.index(0, COL_SINGER), self.index(self._count - 1, COL_SINGER))


class UnitsDelegate(QStyledItemDelegate):
    """單位欄：每個單位一格（讀音／文字／時間）；沒有時間的用虛線框；最後一格是行尾。"""

    PAD = PAD
    # 空白可視化的樣式（None＝不畫；LyricsTable.set_whitespace）
    whitespace = None

    def paint(self, painter, option, index):
        units = index.data(UNITS_ROLE)
        raw = index.data(RAW_ROLE)
        self.initStyleOption(option, index)
        style = option.widget.style() if option.widget else None
        if style is not None:
            option.text = ""
            style.drawControl(QStyle.ControlElement.CE_ItemViewItem, option, painter, option.widget)
        pal = option.palette
        selected = bool(option.state & QStyle.StateFlag.State_Selected)
        text_role = QPalette.ColorRole.HighlightedText if selected else QPalette.ColorRole.Text
        painter.save()
        fm = option.fontMetrics
        line_h = fm.height()
        rect = option.rect
        if not units:
            # 原樣行或讀音列：照原樣以淡色寫出
            painter.setPen(pal.color(QPalette.ColorRole.PlaceholderText))
            painter.drawText(
                rect.adjusted(self.PAD, 0, -self.PAD, 0),
                int(Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft | Qt.TextFlag.TextSingleLine),
                raw or "",
            )
            painter.restore()
            return
        small = small_font(option.font)
        station = index.data(Qt.ItemDataRole.UserRole)
        reading_cell = index.data(READING_CELL_ROLE)
        # 選到的是某一段讀音：只標那一段（其餘照常）
        part = index.data(READING_PART_ROLE)
        times = index.data(READING_TIMES_ROLE) or {}
        stake = index.data(STAKE_ROLE)
        span = index.data(RANGE_ROLE)
        # 打點的標示、即時驗證的問題
        face = index.data(TAP_FACE_ROLE)
        problems = index.data(PROBLEM_ROLE) or {}
        end = index.data(END_ROLE)
        cells = unit_cells(rect, fm, units)
        entries = [(text, start, reading) for _uid, text, start, _end, reading in units]
        entries.append((translate("LyricsTable", "行尾"), end, None))
        last = len(entries) - 1
        center = int(Qt.AlignmentFlag.AlignCenter | Qt.TextFlag.TextSingleLine)
        line = line_color(pal)
        for k, ((text, start, reading), cell) in enumerate(zip(entries, cells, strict=True)):
            if cell.left() > rect.right():
                break
            chosen = station == k or (k == last and station == "end")
            if chosen:
                painter.fillRect(cell, pal.color(QPalette.ColorRole.Highlight))
            elif span is not None and any(a <= k <= b for a, b in span):
                # 範圍裡的單位：半透明的選取色（不寫死顏色，gui-style）
                tint = pal.color(QPalette.ColorRole.Highlight)
                tint.setAlphaF(0.35)
                painter.fillRect(cell, tint)
            elif reading_cell == k and part is None:
                # 假名行的站：標在讀音那一層（主行的時間不動，tap-flow §2.1）
                painter.fillRect(QRect(cell.left(), cell.top(), cell.width(), line_h), pal.color(QPalette.ColorRole.Highlight))
            where = k if k < last else "end"
            if face is not None and where in face["pale"] and not chosen:
                # 下一站、照全假名打點時會一起寫的單位：淡色
                painter.fillRect(cell, pale(pal))
            pen = QPen(line)
            if start is None:
                pen.setStyle(Qt.PenStyle.DashLine)
            painter.setPen(pen)
            painter.drawRect(cell)
            # 只有標點、空白的單位（切出來的停留字元）畫淡一點；選到時照常反白
            faint = k == last or quiet_text(text)
            fg = QPalette.ColorRole.HighlightedText if chosen else (QPalette.ColorRole.PlaceholderText if faint else text_role)
            painter.setPen(pal.color(fg))
            painter.setFont(option.font if k < last else small)
            painter.drawText(QRect(cell.left(), cell.top() + line_h, cell.width(), line_h), center, text)
            if self.whitespace is not None and k < last:
                whitespace_marks(painter, QRect(cell.left(), cell.top() + line_h, cell.width(), line_h), fm, text, self.whitespace, line if not chosen else pal.color(QPalette.ColorRole.HighlightedText))
            own = times.get(k) if not reading else None
            if own and len(own) > 1 and "".join(t for t, _x in own) == text:
                # 沒有讀音的字照全假名打點會停好幾站（PV-164）：原文那一條在站與站之間畫細線（只是顯示）
                mid = QRect(cell.left(), cell.top() + line_h, cell.width(), line_h)
                painter.save()
                painter.setPen(QPen(line, 1))
                for r in reading_part_rects(mid, fm, line_h, [t for t, _x in own])[1:]:
                    painter.drawLine(r.left(), r.top() + 3, r.left(), r.bottom() - 3)
                painter.restore()
            if reading_cell == k and part is not None and not reading:
                # 照全假名打點的站落在沒有讀音的字上（例：「を」，那個字本身就是一站）：在原文那一條標出那一站
                # （游標看不見）
                mid = QRect(cell.left(), cell.top() + line_h, cell.width(), line_h)
                texts, i = part
                if "".join(texts) == text and 0 <= i < len(texts):
                    r = reading_part_rects(mid, fm, line_h, texts)[i]
                    piece = texts[i]
                else:
                    r, piece = mid, text
                painter.fillRect(r, pal.color(QPalette.ColorRole.Highlight))
                painter.setPen(pal.color(QPalette.ColorRole.HighlightedText))
                painter.drawText(r, center, piece)
            if where in problems:
                self._problem(painter, cell, fm, line_h, text, problems[where])
            painter.setFont(small)
            if face is not None and face["note"] == k and not reading:
                painter.setPen(pal.color(QPalette.ColorRole.PlaceholderText))
                painter.drawText(QRect(cell.left(), cell.top(), cell.width(), line_h), center, translate("LyricsTable", "沒有讀音"))
            if face is not None and face["part"] is not None and face["part"][0] == k:
                # 下一站是這個單位的某一段（讀音那一條；沒有讀音的字在原文那一條）
                texts = [t for t, _x in times.get(k) or []]
                if face["part"][1] < len(texts):
                    strip = cell if reading else QRect(cell.left(), cell.top() + line_h, cell.width(), line_h)
                    rects = reading_part_rects(strip, QFontMetrics(small) if reading else fm, line_h, texts)
                    painter.fillRect(rects[face["part"][1]], pale(pal))
            if reading_cell == k and part is None:
                painter.setPen(pal.color(QPalette.ColorRole.HighlightedText))
            segs = times.get(k)
            whole = reading_cell == k and part is None
            if reading and segs and not whole and "".join(t for t, _x in segs) == reading:
                # 讀音照段畫：有時間的段用一般的字色，沒有時間的段淡一點；選到的段反白
                rects = reading_part_rects(cell, QFontMetrics(small), line_h, [t for t, _x in segs])
                normal = painter.pen().color()
                for j, ((t, timed), r) in enumerate(zip(segs, rects, strict=True)):
                    if reading_cell == k and part is not None and part[1] == j:
                        painter.fillRect(r, pal.color(QPalette.ColorRole.Highlight))
                        painter.setPen(pal.color(QPalette.ColorRole.HighlightedText))
                    else:
                        painter.setPen(normal if timed else pal.color(QPalette.ColorRole.PlaceholderText))
                    painter.drawText(r, center, t)
                    if j > 0:
                        # 段（或樁）的交界：一條細線（只是顯示，不是內容）
                        painter.setPen(QPen(line, 1))
                        painter.drawLine(r.left(), r.top() + 2, r.left(), r.bottom() - 2)
            elif reading:
                painter.drawText(QRect(cell.left(), cell.top(), cell.width(), line_h), center, reading)
                if reading_cell == k and part is not None:
                    texts, i = part
                    rects = reading_part_rects(cell, QFontMetrics(small), line_h, texts)
                    if 0 <= i < len(rects):
                        painter.fillRect(rects[i], pal.color(QPalette.ColorRole.Highlight))
                        painter.setPen(pal.color(QPalette.ColorRole.HighlightedText))
                        painter.drawText(rects[i], center, texts[i])
            if stake is not None and stake[1] == k and k < last:
                # 打樁模式的游標：在那個字前面畫一條直線（原文在中間那一條、讀音在最上面那一條）
                if stake[0] == "reading" and reading:
                    sfm = QFontMetrics(small)
                    x = cell.left() + (cell.width() - sfm.horizontalAdvance(reading)) / 2 + sfm.horizontalAdvance(reading[: stake[2]])
                    top = cell.top()
                else:
                    x = cell.left() + (cell.width() - fm.horizontalAdvance(text)) / 2 + fm.horizontalAdvance(text[: stake[2]])
                    top = cell.top() + line_h
                # 那一格是選到的站（填了選取色）時改用選取文字色，不然和底色一樣看不見
                role = QPalette.ColorRole.HighlightedText if chosen else QPalette.ColorRole.Highlight
                painter.setPen(QPen(pal.color(role), 2))
                painter.drawLine(round(x), top + 1, round(x), top + line_h - 1)
            dim = QPalette.ColorRole.HighlightedText if chosen else (text_role if selected else QPalette.ColorRole.PlaceholderText)
            painter.setPen(pal.color(dim))
            if face is not None and face["strike"] == where:
                # 這一站（或一起寫的單位）已經有時間：按下去就覆寫——原時間加刪除線（狀態列寫「將覆寫」）
                gone = QFont(small)
                gone.setStrikeOut(True)
                painter.setFont(gone)
            painter.drawText(
                QRect(cell.left(), cell.top() + 2 * line_h, cell.width(), line_h),
                center,
                time_text(start) if start is not None else "—",
            )
        painter.restore()

    def _problem(self, painter, cell, fm, line_h, text, level):
        """即時驗證的問題：文字底下的線（錯誤＝波浪、警告＝點線）加右上角的小圖示——不只靠顏色（studio-ui §1.8）。"""
        w = max(line_h, fm.horizontalAdvance(text))
        x = cell.left() + (cell.width() - w) / 2
        y = cell.top() + 2 * line_h - 1.5
        painter.save()
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        pen = QPen(painter.pen().color(), 1.4)
        if level == "error":
            step = 3.0
            wave = [QPointF(x + i * step, y - (2.5 if i % 2 else 0)) for i in range(int(w / step) + 1)]
            painter.setPen(pen)
            painter.drawPolyline(QPolygonF(wave))
        else:
            pen.setStyle(Qt.PenStyle.DotLine)
            painter.setPen(pen)
            painter.drawLine(QPointF(x, y - 1), QPointF(x + w, y - 1))
        painter.restore()
        size = max(10, round(line_h * 0.7))
        mark_icon(level).paint(painter, QRect(cell.right() - size, cell.top() + 1, size, size))

    def sizeHint(self, option, index):
        fm = option.fontMetrics
        return QSize(400, fm.height() * 3 + ROW_EXTRA)


def pinch_units(e):
    """觸控板捏合（macOS、Linux 的原生手勢）換成滾輪的量：放大一成＝一格（120）；不是捏合時 None。Windows 的捏合本來就是 Ctrl＋滾輪。"""
    if e.type() == QEvent.Type.NativeGesture and e.gestureType() == Qt.NativeGestureType.ZoomNativeGesture:
        return e.value() * 1200
    return None


class LyricsTable(QTableView):
    # 正在開的右鍵選單是鍵盤叫出來的（選單鍵、Shift+F10）
    menu_by_key = False
    # 單位欄要多寬才放得下最長的一行（_measure_units；元件還沒建完、Qt 就會先算一次排版）
    _units_need = 0
    # 點到的站：(軌 id, 行 id, 站)
    stationClicked = Signal(int, int, object)
    # 在已經選取的那一站上再按一下（左鍵、沒有修飾鍵；I-51「點一下、停一下」的候選）：站與點的位置（viewport 座標）
    selectedClicked = Signal(int, int, object, QPoint)
    # 連按兩下的第二下
    stationDoubleClicked = Signal(int, int, object)
    # Shift＋點選（延伸選取到那一站）
    stationShiftClicked = Signal(int, int, object)
    # Ctrl＋點選（不連續的多段選取：加一段或取消那一段）
    stationCtrlClicked = Signal(int, int, object)
    # 按住左鍵拖曳：拖到哪一站（從按下的那一站延伸，只報起點那條軌；studio-ui §1.9）
    stationDragged = Signal(int, int, object)
    # 按著 Ctrl 開始的拖曳：(按下的那一站, 拖到的那一站)，各是 (軌 id, 行 id, 站)；加一段
    stationCtrlDragged = Signal(object, object)
    # 點到單位上面的讀音：(軌 id, 行 id, ("kana", 站序))
    readingClicked = Signal(int, int, object)

    def set_whitespace(self, style):
        """空白可視化（檢視 ▸ 空白可視化、選項的「空白的樣式」）：`style` 是 dot／box／underline，None 或 none＝不畫。"""
        style = style if style in WHITESPACE_STYLES else None
        if style != self.units_delegate.whitespace:
            self.units_delegate.whitespace = style
            self.viewport().update()

    # Ctrl＋滾輪縮放：累積到一格（120）送一次，正值放大（studio-ergonomics §3）
    zoomSteps = Signal(int, QPoint)

    def set_text_scale(self, percent):
        """縮放（studio-ergonomics §3）：字級照百分比（以基準字級為 100%），列高跟著字的高度重算。"""
        self._scale = percent
        f = QFont(self._base_font)
        f.setPointSizeF(max(1.0, self._base_point * percent / 100))
        self.setFont(f)
        self._relayout()

    def set_base_font(self, family, point_size):
        """選項「編輯」頁的歌詞表字型與基準字級（`[editor] table_font`、`table_font_size`）；空的＝系統預設。"""
        f = QFont(self._system_font)
        if family:
            f.setFamilies([family])
        self._base_point = float(point_size) if point_size else self._system_font.pointSizeF()
        self._base_font = f
        self.set_text_scale(self._scale)

    def set_density(self, name):
        set_density(name)
        self._relayout()

    def fit_numbers(self):
        """行號欄的寬：最寬的行號＋一個警示圖示。圖示出現、消失時欄寬不變——不會疊到行頭的時間，畫面也不會左右跳。"""
        self.resizeColumnToContents(COL_NUMBER)
        style = self.style()
        margin = 2 * (style.pixelMetric(QStyle.PixelMetric.PM_FocusFrameHMargin, None, self) + 1)
        text = max((self.fontMetrics().horizontalAdvance(self.model_.index(r, COL_NUMBER).data() or "") for r in self._number_samples()), default=0)
        icon = style.pixelMetric(QStyle.PixelMetric.PM_SmallIconSize, None, self)
        need = text + icon + 2 * margin + 2
        if self.columnWidth(COL_NUMBER) < need:
            self.setColumnWidth(COL_NUMBER, need)

    def _number_samples(self):
        """量行號寬要看的列：最後一段的行號最大；非主軌的列前面帶軌名，抽看得到的那一段。"""
        n = self.model_.rowCount()
        top = max(0, self.rowAt(0))
        return sorted(set(range(max(0, n - 40), n)) | set(range(top, min(n, top + 60))))

    def _relayout(self):
        self.verticalHeader().setDefaultSectionSize(self.fontMetrics().height() * 3 + ROW_EXTRA)
        self.fit_numbers()
        # 欄寬跟著字級（studio-ergonomics §3）：100% 時的寬乘上倍率，你自己拉過的寬度也照比例
        for col in (COL_HEAD, COL_SINGER):
            now, was = self.columnWidth(col), self._col_scale.get(col, 100)
            if now > 0:
                self.setColumnWidth(col, max(24, round(now * self._scale / was)))
                self._col_scale[col] = self._scale
        self._measure_units()
        self.viewport().update()

    # ------------------------------------------------------------------ 單位欄的寬：放得下最長的一行，放不下畫面時左右捲

    def _measure_units(self, rows=None):
        """量單位欄要多寬（最長的一行排得下）；`rows`：只量這幾列（改過的），變長才加寬——縮短的等整份重排時再收。"""
        s = self.model_._session
        need = 0 if rows is None else self._units_need
        if s is not None:
            fm = self.fontMetrics()
            at = QRect(0, 0, 0, 0)
            for i in range(self.model_.rowCount()) if rows is None else rows:
                units = self.model_.index(i, COL_UNITS).data(UNITS_ROLE)
                if units:
                    need = max(need, unit_cells(at, fm, units)[-1].right() + PAD)
        self._units_need = need
        self._fit_units()

    def _fit_units(self):
        others = sum(self.columnWidth(c) for c in (COL_NUMBER, COL_HEAD, COL_SINGER) if not self.isColumnHidden(c))
        w = max(self.viewport().width() - others, self._units_need)
        if w > 0 and self.columnWidth(COL_UNITS) != w:
            self.setColumnWidth(COL_UNITS, w)

    def updateGeometries(self):
        super().updateGeometries()
        self._fit_units()

    def _cells_changed(self, first, last, roles=()):
        if roles and not set(roles) - {TAP_FACE_ROLE, PROBLEM_ROLE}:
            # 只是標示，格子的寬沒變
            return
        if first.column() <= COL_UNITS <= last.column() and self.model_.rowCount():
            self._measure_units(range(first.row(), min(last.row(), first.row() + BLOCK) + 1))

    def reveal(self, row, station):
        """捲到看得到 `row` 列的那一站：上下捲那一列；左右只在放不下時捲，不必捲就回到最左邊（行號看得到）。"""
        bar = self.horizontalScrollBar()
        at = bar.value()
        self.scrollTo(self.model_.index(row, COL_NUMBER))
        bar.setValue(at)
        units = self.model_.index(row, COL_UNITS).data(UNITS_ROLE) or []
        if not units or station == "head":
            bar.setValue(0)
            return
        cells = unit_cells(self.visualRect(self.model_.index(row, COL_UNITS)), self.fontMetrics(), units)
        if isinstance(station, int):
            k = station
        elif station == "end":
            k = len(cells) - 1
        else:
            # 假名行的站：它所在的單位
            k = self.model_.index(row, COL_UNITS).data(READING_CELL_ROLE) or 0
        cell = cells[max(0, min(k, len(cells) - 1))]
        room = self.viewport().width() - REVEAL_PX
        if cell.right() + bar.value() <= room:
            bar.setValue(0)
        elif cell.left() < REVEAL_PX or cell.right() > room:
            # 放在畫面右邊三成的地方：往下走幾個單位不必每次都捲
            bar.setValue(cell.right() + bar.value() - int(room * 0.7))

    def _zoom_by(self, units, pos):
        # 高解析度滾輪、觸控板每次只送一小段：累積到一格才縮
        self._wheel_acc += units
        steps = int(self._wheel_acc / 120)
        if steps:
            self._wheel_acc -= steps * 120
            self.zoomSteps.emit(steps, pos)

    def wheelEvent(self, e):
        if e.modifiers() & Qt.KeyboardModifier.ControlModifier:
            self._zoom_by(e.angleDelta().y() or e.angleDelta().x() or e.pixelDelta().y(), e.position().toPoint())
            e.accept()
            return
        if e.modifiers() & Qt.KeyboardModifier.ShiftModifier:
            # Shift＋滾輪＝左右捲（studio-ergonomics §4；時間軸同）
            d = e.angleDelta().y() or e.angleDelta().x() or e.pixelDelta().y()
            bar = self.horizontalScrollBar()
            bar.setValue(bar.value() - round(d / 120 * 3 * bar.singleStep()))
            e.accept()
            return
        super().wheelEvent(e)

    def keep_row_at(self, row, frac, y):
        """縮放後把 `row` 的同一個比例位置捲回 viewport 的 `y`（游標下那一列不動）。"""
        if row < 0:
            return
        idx = self.model_.index(row, COL_UNITS)
        rect = self.visualRect(idx)
        bar = self.verticalScrollBar()
        bar.setValue(bar.value() + round(rect.top() + frac * rect.height() - y))

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setObjectName("lyricsTable")
        self.setAccessibleName(translate("ViewPrefs", "歌詞表"))
        self.model_ = LyricsModel(self)
        self.setModel(self.model_)
        self.units_delegate = UnitsDelegate(self)
        self.setItemDelegateForColumn(COL_UNITS, self.units_delegate)
        # 選取在核心；表格自己的選取不用（選到的站由 delegate 標出）
        self.setSelectionMode(QAbstractItemView.SelectionMode.NoSelection)
        self.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.setWordWrap(False)
        self.setShowGrid(False)
        # 指令面：關閉輸入法（studio-ui §1.8）
        self.setAttribute(Qt.WidgetAttribute.WA_InputMethodEnabled, False)
        self.verticalHeader().setVisible(False)
        self.verticalHeader().setSectionResizeMode(QHeaderView.ResizeMode.Fixed)
        self.verticalHeader().setDefaultSectionSize(self.fontMetrics().height() * 3 + ROW_EXTRA)
        h = self.horizontalHeader()
        # 基準字型（100%）：系統預設，或選項設的歌詞表字型與字級
        self._system_font = QFont(self.font())
        self._base_font = QFont(self.font())
        self._base_point = self.font().pointSizeF()
        self._scale = 100
        # 行頭、演唱者欄目前的寬是照哪一個倍率算的
        self._col_scale = {}
        self._wheel_acc = 0
        # 單位欄：放得下最長的一行，至少撐滿畫面（_fit_units）；放不下時整張表左右捲
        self._units_need = 0
        h.setSectionResizeMode(COL_UNITS, QHeaderView.ResizeMode.Fixed)
        h.setStretchLastSection(False)
        self.setHorizontalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
        self.horizontalScrollBar().setSingleStep(24)
        # 拖曳選取：按下的位置與那條軌、上次報的那一站；拖到表的上下外面時一直捲
        self._press = None
        self._drag_at = None
        self._drag_pos = QPoint()
        self._drag_scroll = QTimer(self)
        self._drag_scroll.setInterval(DRAG_SCROLL_MS)
        self._drag_scroll.timeout.connect(self._drag_step)
        # 行號欄的寬只在換文件、整份重排時算一次：設成「依內容自動調寬」的話，任何一列改了 Qt 都會把整份重量一遍
        # （400 列的文件每蓋一下多花約 8 ms）
        self.model_.modelReset.connect(self.fit_numbers)
        self.model_.modelReset.connect(self._measure_units)
        self.model_.dataChanged.connect(self._cells_changed)
        self.empty = QLabel(translate("LyricsTable", "開啟檔案（Ctrl+O）、貼上歌詞文字（Ctrl+V），或新增專案（Ctrl+N）。"), self.viewport())
        self.empty.setObjectName("lyricsTable.empty")
        self.empty.setTextFormat(Qt.TextFormat.PlainText)
        self.empty.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.empty.setForegroundRole(QPalette.ColorRole.PlaceholderText)
        # 打點擱置時蓋在表的上緣的一行字（tap-flow §1.3、§7「明顯的『已擱置』標示」）；點得到下面的歌詞表
        self.notice = QLabel(self)
        self.notice.setObjectName("lyricsTable.notice")
        self.notice.setTextFormat(Qt.TextFormat.PlainText)
        self.notice.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.notice.setAutoFillBackground(True)
        self.notice.setBackgroundRole(QPalette.ColorRole.ToolTipBase)
        self.notice.setForegroundRole(QPalette.ColorRole.ToolTipText)
        self.notice.setFrameShape(QFrame.Shape.Box)
        self.notice.setMargin(3)
        self.notice.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents)
        self.notice.hide()
        # 換文件之外，貼上、插入第一行與刪到一行不剩（含復原）也會重排
        self.model_.modelReset.connect(self._update_empty)
        self._update_empty()

    def set_session(self, session):
        self.model_.set_session(session)

    def _update_empty(self):
        self.empty.setVisible(self.model_.rowCount() == 0)
        self.empty.setGeometry(self.viewport().rect())

    def resizeEvent(self, e):
        super().resizeEvent(e)
        self.empty.setGeometry(self.viewport().rect())
        self._place_notice()

    def set_notice(self, text):
        """表的上緣明寫一行字（空的＝收起來）。"""
        self.notice.setText(text)
        self.notice.setVisible(bool(text))
        self._place_notice()

    def _place_notice(self):
        r = self.viewport().geometry()
        self.notice.setGeometry(r.left(), r.top(), r.width(), self.notice.sizeHint().height())
        self.notice.raise_()

    def set_tap_face(self, info):
        """打點模式中歌詞表要標的（tap-flow §2.1、§7）：下一站淡色預告、會被覆寫的時間加刪除線、照全假名打點時一起寫的單位
        淡色、沒有讀音的漢字註明。`info` 是 `Session.tap_info` 的結果；None＝清掉。"""
        face = {}
        s = self.model_._session
        if info is not None and s is not None:

            def of(track, line):
                return face.setdefault((track, line), {"pale": set(), "part": None, "strike": None, "note": None, "head": False})

            track, line, at = info["at"][:3]
            here = of(track, line)
            coupled = info["coupled"]
            if isinstance(at, tuple) and at[0] == "kana":
                if isinstance(coupled, int):
                    here["pale"].add(coupled)
                    if info["coupled_existing"] is not None:
                        here["strike"] = coupled
                if info["no_reading"] and isinstance(coupled, int):
                    here["note"] = coupled
            elif info["existing"] is not None and (isinstance(at, int) or at == "end"):
                here["strike"] = at
            if info["next"] is not None:
                track, line, at = info["next"][:3]
                there = of(track, line)
                if at == "head":
                    there["head"] = True
                elif isinstance(at, int) or at == "end":
                    there["pale"].add(at)
                elif at in ("reading_end", "kana_end"):
                    there["pale"].add("end")
                elif isinstance(at, tuple):
                    got = s.kana_stations(track, line) if at[0] == "kana" else s.reading_stations(track, line)
                    if got is not None and at[1] < len(got[0]):
                        word = got[0][at[1]][0]
                        there["part"] = (word, sum(1 for x in got[0][: at[1]] if x[0] == word))
        self.model_.set_tap_face(face)

    def station_at(self, point):
        """`point`（viewport 座標）上的站：(軌 id, 行 id, 站, 列的種類)；空白處、讀音列是 None。"""
        idx = self.indexAt(point)
        if not idx.isValid():
            return None
        ids = idx.data(IDS_ROLE)
        kind = idx.data(KIND_ROLE)
        if ids is None or kind == "reading":
            return None
        station = "head"
        if idx.column() == COL_UNITS:
            units = idx.data(UNITS_ROLE) or []
            cells = unit_cells(self.visualRect(idx), self.fontMetrics(), units)
            x = point.x()
            hit = [k for k, c in enumerate(cells) if c.left() <= x <= c.right() + GAP]
            if hit:
                station = hit[0] if hit[0] < len(units) else "end"
            elif cells and x > cells[-1].right():
                station = "end"
            elif units:
                station = 0
        return ids[0], ids[1], station, kind

    def reading_station_at(self, point):
        """`point` 落在某個單位上面的讀音那一條時：(軌 id, 行 id, ("kana", 站序))——那一段讀音；其餘 None。
        各段的位置和畫的時候一樣（[`reading_part_rects`]）；點在兩段之間或旁邊的空白時選最近的那一段。"""
        idx = self.indexAt(point)
        s = self.model_._session
        if not idx.isValid() or idx.column() != COL_UNITS or s is None:
            return None
        ids = idx.data(IDS_ROLE)
        if ids is None or idx.data(KIND_ROLE) == "reading":
            return None
        units = idx.data(UNITS_ROLE) or []
        fm = self.fontMetrics()
        line_h = fm.height()
        cells = unit_cells(self.visualRect(idx), fm, units)
        x = point.x()
        for k, (unit, cell) in enumerate(zip(units, cells, strict=False)):
            if not (cell.left() <= x <= cell.right()):
                continue
            if not unit[4] or not (cell.top() <= point.y() < cell.top() + line_h):
                return None
            parts = kana_parts(s, ids[0], ids[1], k)
            if not parts:
                return None
            rects = reading_part_rects(cell, QFontMetrics(small_font(self.font())), line_h, [t for _k, t in parts])

            def distance(i, rects=rects):
                r = rects[i]
                return 0 if r.left() <= x <= r.right() else min(abs(x - r.left()), abs(x - r.right()))

            best = min(range(len(parts)), key=distance)
            return ids[0], ids[1], ("kana", parts[best][0])
        return None

    def viewportEvent(self, e):
        pinch = pinch_units(e)
        if pinch is not None:
            self._zoom_by(pinch, e.position().toPoint())
            e.accept()
            return True
        # 滑鼠停在一個單位上：提示這個單位的讀音每一段與它的時間
        if e.type() == QEvent.Type.ToolTip:
            # 其他的說明照模型（即時驗證的問題、假名對不上原文的行），問題寫在前面
            idx = self.indexAt(e.pos())
            tip = idx.data(Qt.ItemDataRole.ToolTipRole) if idx.isValid() else None
            text = "\n".join(x for x in (tip, self.reading_tooltip(e.pos())) if x)
            if text:
                QToolTip.showText(e.globalPos(), plain.tip(text), self.viewport())
            else:
                QToolTip.hideText()
                e.ignore()
            return True
        return super().viewportEvent(e)

    def reading_tooltip(self, point):
        """`point` 上那個單位的讀音：每一段一行「假名　時間」（沒有時間寫「—」）；沒有讀音時空字串。"""
        at = self.station_at(point)
        s = self.model_._session
        if at is None or s is None or not isinstance(at[2], int):
            return ""
        got = s.kana_stations(at[0], at[1])
        if not got:
            return ""
        rows = [(text, t) for word, text, t, _unit in got[0] if word == at[2]]
        unit_text, reading = "", ""
        r = s.row_of(at[0], at[1])
        if r is not None:
            us = s.rows(r, r + 1)[0][7]
            if 0 <= at[2] < len(us):
                unit_text, reading = us[at[2]][1], us[at[2]][4] or ""
        # 沒有讀音的單位（含翻譯行的整行文字）、只有一段而且就是原文本身：不提示
        if not rows or not reading or (len(rows) == 1 and rows[0][0] == unit_text):
            return ""
        lines = [translate("LyricsTable", "讀音的時間：")]
        lines += [f"{text}　{time_text(t) if t is not None else '—'}" for text, t in rows]
        return "\n".join(lines)

    def mousePressEvent(self, e):
        pos = e.position().toPoint()
        if e.button() == Qt.MouseButton.LeftButton and e.modifiers() == Qt.KeyboardModifier.NoModifier:
            reading = self.reading_station_at(pos)
            if reading is not None:
                self.setFocus(Qt.FocusReason.MouseFocusReason)
                self.readingClicked.emit(*reading)
                return
        at = self.station_at(pos)
        if at is None:
            return super().mousePressEvent(e)
        self.setFocus(Qt.FocusReason.MouseFocusReason)
        # 從這一站往外拖＝選取（移動超過系統的拖曳距離才算）；按著 Ctrl 開始的是加一段
        ctrl = e.modifiers() == Qt.KeyboardModifier.ControlModifier
        self._press = (pos, at[0], at[:3] if ctrl else None) if e.button() == Qt.MouseButton.LeftButton else None
        self._drag_at = None
        if e.button() == Qt.MouseButton.LeftButton and e.modifiers() == Qt.KeyboardModifier.ShiftModifier:
            self.stationShiftClicked.emit(at[0], at[1], at[2])
            return
        if e.button() == Qt.MouseButton.LeftButton and e.modifiers() == Qt.KeyboardModifier.ControlModifier:
            self.stationCtrlClicked.emit(at[0], at[1], at[2])
            return
        sel = self.model_.selection
        again = (
            e.button() == Qt.MouseButton.LeftButton
            and e.modifiers() == Qt.KeyboardModifier.NoModifier
            and sel is not None
            and tuple(sel[:3]) == (at[0], at[1], at[2])
        )
        self.stationClicked.emit(at[0], at[1], at[2])
        if again:
            self.selectedClicked.emit(at[0], at[1], at[2], pos)

    def mouseMoveEvent(self, e):
        if self._press is None or not e.buttons() & Qt.MouseButton.LeftButton:
            return super().mouseMoveEvent(e)
        pos = e.position().toPoint()
        if self._drag_at is None and (pos - self._press[0]).manhattanLength() < QApplication.startDragDistance():
            return
        self._drag_pos = pos
        self._drag_to(pos)
        outside = pos.y() < 0 or pos.y() >= self.viewport().height()
        if outside != self._drag_scroll.isActive():
            self._drag_scroll.start() if outside else self._drag_scroll.stop()

    def mouseReleaseEvent(self, e):
        self._press = None
        self._drag_at = None
        self._drag_scroll.stop()
        super().mouseReleaseEvent(e)

    def _drag_step(self):
        """拖到表的上下外面：一次捲一列，選取跟著。"""
        if self._press is None or not QApplication.mouseButtons() & Qt.MouseButton.LeftButton:
            self._drag_scroll.stop()
            return
        bar = self.verticalScrollBar()
        bar.setValue(bar.value() + (-1 if self._drag_pos.y() < 0 else 1))
        self._drag_to(self._drag_pos)

    def _drag_to(self, pos):
        r = self.viewport().rect()
        # 上下外面算最靠近的那一列；左右外面照那一列的頭尾
        p = QPoint(max(0, min(pos.x(), r.width() - 1)), max(0, min(pos.y(), r.height() - 1)))
        at = self.station_at(p)
        if at is None or at[0] != self._press[1] or at[:3] == self._drag_at:
            return
        self._drag_at = at[:3]
        if self._press[2] is not None:
            self.stationCtrlDragged.emit(self._press[2], at[:3])
        else:
            self.stationDragged.emit(at[0], at[1], at[2])

    def mouseDoubleClickEvent(self, e):
        at = self.station_at(e.position().toPoint())
        if at is None or e.button() != Qt.MouseButton.LeftButton:
            return super().mouseDoubleClickEvent(e)
        self.stationDoubleClicked.emit(at[0], at[1], at[2])

    def show_selection(self, sel):
        """選取變了：標出來並捲到看得見。"""
        self.model_.set_selection(sel)
        if sel is not None and self.model_._session is not None:
            r = self.model_._session.row_of(sel[0], sel[1])
            # 拖曳中由拖曳自己捲
            if r is not None and self._drag_at is None:
                self.reveal(r, sel[2])

    def inputMethodQuery(self, query):
        # 輸入法一律關（清單元件換格時會依「可不可編輯」重新打開，studio-ui §1.8）
        if query == Qt.InputMethodQuery.ImEnabled:
            return False
        if query == Qt.InputMethodQuery.ImCursorRectangle:
            # 選單鍵、Shift+F10：系統把選單開在這個範圍的中間（studio-ui §3.2「位置對齊選取處」）
            r = self.selection_rect()
            if r is not None:
                return r
        return super().inputMethodQuery(query)

    def selection_rect(self):
        """選到的那一格（viewport 座標、看得到的部分）；沒有選取或捲到外面時 None。"""
        sel = self.model_.selection
        s = self.model_._session
        r = s.row_of(sel[0], sel[1]) if sel is not None and s is not None else None
        if r is None:
            return None
        idx = self.model_.index(r, COL_UNITS)
        units = idx.data(UNITS_ROLE) or []
        if sel[2] == "head" or not units:
            rect = self.visualRect(self.model_.index(r, COL_HEAD if not self.isColumnHidden(COL_HEAD) else COL_NUMBER))
        else:
            cells = unit_cells(self.visualRect(idx), self.fontMetrics(), units)
            k = sel[2] if isinstance(sel[2], int) else len(cells) - 1 if sel[2] == "end" else idx.data(READING_CELL_ROLE) or 0
            rect = cells[max(0, min(k, len(cells) - 1))]
        rect = rect.intersected(self.viewport().rect())
        return None if rect.isEmpty() else rect

    def event(self, e):
        # 鍵盤叫出的右鍵選單：照目前的選取，不改選（context_menus.menu_at 看這個記號）
        if e.type() == QEvent.Type.ContextMenu and e.reason() == QContextMenuEvent.Reason.Keyboard:
            self.menu_by_key = True
            try:
                return super().event(e)
            finally:
                self.menu_by_key = False
        return super().event(e)

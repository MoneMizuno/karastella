"""共用渲染模組的宿主（overlay-design §2、§7；tech-stack §3）。

- 用 `QQuickView`（不用 `QQuickWidget`）載 `LyricsView.qml`。Studio 的預覽用 `widget` 包成可以放進停靠面板的
  元件（`QWidget.createWindowContainer`，SP5 驗過停靠、浮動、重新停靠）；桌面歌詞用同一個 view 加視窗旗標。
- Python 只在換行、跳轉、改速度、打點時呼叫 `show`／`sync`；掃光在繪製執行緒上跑（WipeLine.qml）。
- 換頁在繪製端：`queue_next(下一份, 換頁的時刻)` 把下一份先建在後面那一頁，`sync` 時連換頁一起排成
  一串 Animator；主執行緒卡住時照常換。換好之後 `pageSwitched` 通知（主執行緒有空時），再補下一份。
- 預覽不接受焦點：點過預覽之後打點鍵仍送到時間軸（SP5）。
- **建頁花的時間補回去**（「卡頓一下」「其中一句突然變晚、拉回去又是準的」）：
  呼叫端照某一刻（`anchor`，`clock` 的時刻）算好歌曲的時間，建頁、排字要花時間，照原值開始的話整頁晚那麼多、
  而且呼叫端以為畫面是準的、不會再修。播放中照實際過了多久往前推（Python 這邊到交給 QML 為止；QML 自己的排版另外補）。
  自然換頁時只建後面那一頁（`queue_back`），不重排正在掃的那一頁。

顯示視圖（scene）的格式是第 2 版（核心的 `display` 算好）：

    {"v": 2, "state": "lyrics" | "idle" | "message", "message"?: 字串,
     "reserve": {"main_reading": n, "ruby": n, "simultaneous": n, "simultaneous_reading": n},
     "countdown"?: {"start": 毫秒, "end": 毫秒, "cell"?: n},
     "rows": [{"role": "main" | "next" | "simultaneous" | "reading" | "romanization" | "translation" | "hint",
               "slot"?: n, "singer"?: {"color": "#RRGGBB", "index": n}, "end_marker"?: 布林, "alt"?: 布林,
               "units": [{"start"?: 毫秒, "end"?: 毫秒, "runs": [{"text": 字串, "font": 代號}],
                          "ruby"?: [{"from": n, "to": n, "runs": [...], "segs": [{"text", "start"?, "end"?}]}],
                          "part"?: 字串, "emphasis"?: 布林}]}]}

- 由上往下一列一列；`start`、`end` 是有效時間（ir-reference §5.2、§5.4，含歌詞檔的偏移；推算與上限都已套用）。
- 文字一律以純文字顯示。格式不對或超過上限的 scene 整份拒絕（`ValueError`），不畫一半。
- 交給 QML 的是轉過的一份：每個單位多一個 `text`（字型段接起來）、每一段多一個 `qfont`（字型表把代號換成一串字型，
  `fonts.py`）。
"""

import time
from pathlib import Path

QML_DIR = Path(__file__).resolve().parent
ROLES = ("main", "next", "simultaneous", "reading", "romanization", "translation", "hint")
STATES = ("lyrics", "idle", "message")
FONTS = ("ja", "zh-Hant", "zh-Hans", "zh", "ko", "latin", "emoji", "other")
PARTS = ("lead", "backing", "adlib", "chorus")
MAX_ROWS = 64
MAX_UNITS = 4096
MAX_TEXT = 1000
MAX_RUNS = 16
MAX_RUBY = 8
MAX_SEGS = 64
MAX_SLOTS = 64
MAX_CREDITS = 16
MAX_MS = 359_999_999 + 86_400_000


def _int(v, lo=0, hi=None):
    return isinstance(v, int) and not isinstance(v, bool) and v >= lo and (hi is None or v <= hi)


def _time(v):
    return v is None or (isinstance(v, int) and not isinstance(v, bool) and abs(v) <= MAX_MS)


def _pair(where, start, end):
    if not (_time(start) and _time(end)):
        raise ValueError(f"{where}的時間不對")
    if (start is None) != (end is None) or (start is not None and start > end):
        raise ValueError(f"{where}的開始、結束不成對或倒過來")


def _runs(where, runs):
    if not isinstance(runs, list) or not 1 <= len(runs) <= MAX_RUNS:
        raise ValueError(f"{where}的 runs 要是 1～{MAX_RUNS} 段")
    for run in runs:
        if not isinstance(run, dict) or not isinstance(run.get("text"), str) or len(run["text"]) > MAX_TEXT:
            raise ValueError(f"{where}的字型段文字不對")
        if run.get("font") not in FONTS:
            raise ValueError(f"{where}的字型代號不對")


def _flag(v):
    """選填的布林（沒有＝否）。"""
    return v is None or type(v) is bool


def _color(v):
    return isinstance(v, str) and len(v) == 7 and v[0] == "#" and all(c in "0123456789abcdefABCDEF" for c in v[1:])


def check_scene(scene):
    """格式與上限；不合就丟 ValueError（說明哪裡不對）。"""
    if not isinstance(scene, dict) or scene.get("v") != 2:
        raise ValueError("scene 要是 {'v': 2, ...}")
    if scene.get("state", "lyrics") not in STATES:
        raise ValueError("state 不對")
    msg = scene.get("message")
    if msg is not None and (not isinstance(msg, str) or len(msg) > MAX_TEXT):
        raise ValueError("message 不對")
    reserve = scene.get("reserve", {})
    if not isinstance(reserve, dict) or not all(_int(reserve.get(k, 0), 0, MAX_SLOTS) for k in ("main_reading", "ruby", "simultaneous", "simultaneous_reading")):
        raise ValueError("reserve 不對")
    cd = scene.get("countdown")
    if cd is not None:
        if not isinstance(cd, dict) or cd.get("start") is None:
            raise ValueError("countdown 不對")
        _pair("countdown ", cd.get("start"), cd.get("end"))
        if "cell" in cd and not _int(cd["cell"], 0, MAX_SLOTS - 1):
            raise ValueError("countdown 的 cell 不對")
    rows = scene.get("rows")
    if not isinstance(rows, list) or len(rows) > MAX_ROWS:
        raise ValueError(f"rows 要是清單，最多 {MAX_ROWS} 列")
    for r, row in enumerate(rows):
        if not isinstance(row, dict) or row.get("role") not in ROLES:
            raise ValueError(f"第 {r} 列的 role 不對")
        if "slot" in row and not _int(row["slot"], 0, MAX_SLOTS - 1):
            raise ValueError(f"第 {r} 列的 slot 不對")
        singer = row.get("singer")
        if singer is not None and (not isinstance(singer, dict) or not _color(singer.get("color")) or not _int(singer.get("index"))):
            raise ValueError(f"第 {r} 列的演唱者不對")
        # 名牌（singer-display §3.1；最多 8 位）與這一句的已唱色
        plates = row.get("plates", [])
        if not isinstance(plates, list) or len(plates) > 8 or not all(
            isinstance(p, dict) and isinstance(p.get("name"), str) and 0 < len(p["name"]) <= 64 and _color(p.get("color")) and _plate_ruby(p.get("ruby", []))
            for p in plates
        ):
            raise ValueError(f"第 {r} 列的名牌不對")
        # 製作資訊名牌（最多 16 張，每張最多 16 位）
        credits = row.get("credits", [])
        if not isinstance(credits, list) or len(credits) > MAX_CREDITS:
            raise ValueError(f"第 {r} 列的製作資訊名牌要是清單，最多 {MAX_CREDITS} 張")
        for c, plate in enumerate(credits):
            _credit(f"第 {r} 列第 {c} 張製作資訊名牌", plate)
        if row.get("sung") is not None and not _color(row.get("sung")):
            raise ValueError(f"第 {r} 列的已唱色不對")
        if not _flag(row.get("end_marker")):
            raise ValueError(f"第 {r} 列的 end_marker 不對")
        if not _flag(row.get("alt")):
            raise ValueError(f"第 {r} 列的 alt 不對")
        units = row.get("units")
        if not isinstance(units, list) or len(units) > MAX_UNITS:
            raise ValueError(f"第 {r} 列的 units 要是清單，最多 {MAX_UNITS} 個")
        for u, unit in enumerate(units):
            where = f"第 {r} 列第 {u} 個單位"
            if not isinstance(unit, dict) or "runs" not in unit:
                raise ValueError(f"{where}不對")
            _runs(where, unit.get("runs"))
            _pair(where, unit.get("start"), unit.get("end"))
            if unit.get("part") is not None and unit["part"] not in PARTS:
                raise ValueError(f"{where}的聲部不對")
            if not _flag(unit.get("emphasis")):
                raise ValueError(f"{where}的強調不對")
            ruby = unit.get("ruby", [])
            if not isinstance(ruby, list) or len(ruby) > MAX_RUBY:
                raise ValueError(f"{where}的讀音最多 {MAX_RUBY} 份")
            for rb in ruby:
                if not isinstance(rb, dict) or not _int(rb.get("from")) or not _int(rb.get("to")) or rb["from"] > rb["to"]:
                    raise ValueError(f"{where}的讀音位置不對")
                _runs(where + "的讀音", rb.get("runs"))
                segs = rb.get("segs")
                if not isinstance(segs, list) or not 1 <= len(segs) <= MAX_SEGS:
                    raise ValueError(f"{where}的讀音段要是 1～{MAX_SEGS} 段")
                for g in segs:
                    if not isinstance(g, dict) or not isinstance(g.get("text"), str) or len(g["text"]) > MAX_TEXT:
                        raise ValueError(f"{where}的讀音段文字不對")
                    _pair(where + "的讀音段", g.get("start"), g.get("end"))


def _credit(where, plate):
    """製作資訊名牌（核心 `display::CreditPlate`）：{icon, label, names: [{runs, note?, cv?}]}。"""
    from karastella_qt.render.credits import ICONS

    if not isinstance(plate, dict) or plate.get("icon") not in ICONS:
        raise ValueError(f"{where}的圖示不對")
    label = plate.get("label")
    if not isinstance(label, str) or len(label) > 64:
        raise ValueError(f"{where}的標籤不對")
    names = plate.get("names")
    if not isinstance(names, list) or not 1 <= len(names) <= MAX_CREDITS:
        raise ValueError(f"{where}的人名要是 1～{MAX_CREDITS} 位")
    for n in names:
        if not isinstance(n, dict) or "runs" not in n:
            raise ValueError(f"{where}的人名不對")
        _runs(where, n.get("runs"))
        for k in ("note", "cv"):
            v = n.get(k, "")
            if not isinstance(v, str) or len(v) > 128:
                raise ValueError(f"{where}的附註不對")


def _plate_ruby(segs):
    """名牌名字的讀音分段（核心 `display::singers::PlateSeg`；singer-display §3.7）：[{text, rt?}]，名字最多 64 字。"""
    return isinstance(segs, list) and len(segs) <= 64 and all(
        isinstance(g, dict) and isinstance(g.get("text"), str) and 0 < len(g["text"]) <= 64
        and (g.get("rt") is None or (isinstance(g["rt"], str) and 0 < len(g["rt"]) <= 128))
        for g in segs
    )


def _qml_runs(runs, fonts):
    out = []
    for run in runs:
        fonts.check(run["font"], run["text"])
        out.append({**run, "qfont": fonts.qfont(run["font"])})
    return out


def _qml_credit(c, fonts):
    """製作資訊名牌交給 QML 的一份：圖示路徑、標籤、人名（多位用「、」）、第二層小字（「CV：聲優」或附註）與字型。"""
    from karastella_qt.render.credits import ICONS

    def text(n):
        return "".join(run["text"] for run in n["runs"])

    subs = []
    for n in c["names"]:
        if n.get("cv"):
            subs.append("CV：" + n["cv"])
        elif n.get("note"):
            subs.append(n["note"])
    first = c["names"][0]["runs"][0]
    fonts.check(first["font"], first["text"])
    return {
        "path": ICONS[c["icon"]],
        "label": c["label"],
        "name": "、".join(text(n) for n in c["names"]),
        "sub": "、".join(subs),
        "qfont": fonts.qfont(first["font"]),
    }


def for_qml(scene, fonts):
    """交給 QML 的一份：每個單位多一個 `text`（字型段接起來）、每一段多一個 `qfont`。原本的 scene 不動。"""
    rows = []
    for row in scene.get("rows", []):
        units = []
        for u in row["units"]:
            unit = {**u, "text": "".join(run["text"] for run in u["runs"]), "runs": _qml_runs(u["runs"], fonts)}
            if u.get("ruby"):
                unit["ruby"] = [{**rb, "runs": _qml_runs(rb["runs"], fonts)} for rb in u["ruby"]]
            units.append(unit)
        out = {**row, "units": units}
        if row.get("plates"):
            # 名牌的名字照文字系統換字型（和歌詞同一份字型表）
            out["plates"] = [{**p, "runs": _qml_runs(p["runs"], fonts) if p.get("runs") else []} for p in row["plates"]]
        if row.get("credits"):
            out["credits"] = [_qml_credit(c, fonts) for c in row["credits"]]
        rows.append(out)
    return {**scene, "rows": rows}


class RenderError(RuntimeError):
    """QML 載不起來（安裝不完整之類）；訊息是 Qt 的錯誤。"""


class RenderHost:
    def __init__(self, background=None):
        from PySide6.QtCore import QUrl
        from PySide6.QtGui import QColor
        from PySide6.QtQuick import QQuickView

        self.view = QQuickView()
        self.view.setResizeMode(QQuickView.ResizeMode.SizeRootObjectToView)
        # 預覽的底色：骨架先用接近桌面歌詞的深色；正式的樣式由樣式包與設定決定（lyrics-ui §3.3）
        self.view.setColor(background if background is not None else QColor(16, 16, 16))
        self.view.setSource(QUrl.fromLocalFile(str(QML_DIR / "LyricsView.qml")))
        if self.view.status() != QQuickView.Status.Ready:
            raise RenderError("; ".join(e.toString() for e in self.view.errors()))
        self.root = self.view.rootObject()
        self._container = None
        self._fonts = None
        # 補建頁時間用的時鐘（毫秒，只取差值）；桌面歌詞換成和播放位置同一個（karastella.mono_ms）
        self.clock = lambda: time.perf_counter() * 1000.0
        # 角色樣式（style.py）：內建預設 ← 你的覆寫；字級（%）；整體的未唱、已唱色
        from karastella_qt.render.style import FONT_BASE, KTV, resolve_roles

        self._roles = resolve_roles()
        self._scale = 100.0
        self._text = KTV["text"]
        self._sung = KTV["sung"]
        self._font_base = FONT_BASE
        self._push_styles()
        # 根節點的大小自己跟著視窗同步：只靠 SizeRootObjectToView 時，視窗還沒露出就被調大小（例：主視窗版面在顯示前
        # 又變了一次），根節點會停在 0×0——畫面空白、右鍵點不到（狀態列多一欄後重現）
        self.view.widthChanged.connect(self._fit_root)
        self.view.heightChanged.connect(self._fit_root)
        self._fit_root()

    def _fit_root(self, *_args):
        self.root.setWidth(self.view.width())
        self.root.setHeight(self.view.height())

    def widget(self, parent=None):
        """放進停靠面板用的元件（同一個 view，只建一次）。"""
        if self._container is None:
            from PySide6.QtCore import Qt
            from PySide6.QtWidgets import QWidget

            self._container = QWidget.createWindowContainer(self.view, parent)
            self._container.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        return self._container

    def show(self, scene, clock_ms, playing, rate=1.0, anchor=None):
        """換一份顯示視圖並從 clock_ms 開始（playing＝照時間掃；否則停在那個位置）。排著的換頁取消。
        `anchor`：clock_ms 是哪一刻的值（`clock` 的時刻；沒給＝呼叫的這一刻）。"""
        anchor = self.clock() if anchor is None else anchor
        check_scene(scene)
        self._call("showScene", for_qml(scene, self.fonts))
        self.sync(clock_ms, playing, rate, anchor=anchor)

    def queue_next(self, scene, switch_at_ms, clock_ms, playing, rate=1.0, anchor=None):
        """下一份顯示視圖：switch_at_ms（歌曲的時間）在繪製端換過去；之後重新對時（連換頁一起排，前面那一頁也重排）。"""
        anchor = self.clock() if anchor is None else anchor
        qml = self._next_for_qml(scene, switch_at_ms)
        self._call("queueNext", qml, int(switch_at_ms))
        self.sync(clock_ms, playing, rate, anchor=anchor)

    def queue_back(self, scene, switch_at_ms, clock_ms, playing, rate=1.0, anchor=None):
        """同 `queue_next`，但不動前面那一頁（它的掃光照原本排的繼續跑）：只建後面那一頁、排它的掃光與換頁。
        自然換頁之後補下一份用——重排前面那一頁會讓正在掃的那一句往回跳一下、晚掉建頁的時間。"""
        anchor = self.clock() if anchor is None else anchor
        qml = self._next_for_qml(scene, switch_at_ms)
        self._call("queueBack", qml, int(switch_at_ms), self._clock_now(clock_ms, playing, rate, anchor), bool(playing), float(rate))

    def _next_for_qml(self, scene, switch_at_ms):
        check_scene(scene)
        if not isinstance(switch_at_ms, int) or isinstance(switch_at_ms, bool) or abs(switch_at_ms) > MAX_MS:
            raise ValueError("換頁的時刻不對")
        return for_qml(scene, self.fonts)

    def _clock_now(self, clock_ms, playing, rate, anchor):
        """播放中：clock_ms 加上從 anchor 到現在過了多久（照速率）。"""
        if playing and anchor is not None:
            r = rate if rate and rate > 0 else 1.0
            clock_ms = clock_ms + max(0.0, self.clock() - anchor) * r
        return round(clock_ms)

    @property
    def fonts(self):
        """字型表（沒設過時用預設的；fonts.py）。"""
        if self._fonts is None:
            from karastella_qt.render.fonts import FontTable

            self._fonts = FontTable()
        return self._fonts

    def set_fonts(self, table):
        """換字型表（設定改了）：下一次 show／queue_next 起生效，呼叫端照目前的時刻重畫。
        字型風格換了，沒設字重的角色跟著換預設字重（PV-413）。"""
        self._fonts = table
        style = getattr(table, "style", None)
        if style is not None and style != getattr(self, "_font_style", None):
            self._font_style = style
            from karastella_qt.render.style import default_weights, resolve_roles

            self._roles = resolve_roles(getattr(self, "_user_fonts", None), default_weights(style))
            self._push_styles()

    def on_page_switched(self, fn):
        """繪製端換好頁時（主執行緒有空時）呼叫 fn。"""
        self.root.pageSwitched.connect(fn)

    def _call(self, name, *args):
        from PySide6.QtCore import Q_ARG, QMetaObject, Qt

        QMetaObject.invokeMethod(
            self.root, name, Qt.ConnectionType.DirectConnection, *(Q_ARG("QVariant", a) for a in args)
        )

    def sync(self, clock_ms, playing, rate=1.0, anchor=None):
        """同一份顯示視圖，重新對時（跳轉、播放或暫停、改速度、打點）；有下一份時連換頁一起排。
        `anchor`：clock_ms 是哪一刻的值（沒給＝不補）。"""
        self._call("sync", self._clock_now(clock_ms, playing, rate, anchor), bool(playing), float(rate))

    def set_style(self, background, text, sung):
        """底色與整體的未唱、已唱顏色（QColor）。角色自己設了顏色時用角色的。
        未唱、已唱一律當不透明的用（macOS 的系統文字色帶透明度；macOS 實測：Studio 預覽與桌面歌詞不一樣）。"""
        from PySide6.QtGui import QColor

        text, sung = QColor(text.name()), QColor(sung.name())
        self.view.setColor(background)
        self._text = text.name()
        self._sung = sung.name()
        self.root.setProperty("textColor", text)
        self.root.setProperty("sungColor", sung)
        self._push_styles()

    def set_credit_style(self, caption=False):
        """製作資訊名牌的樣式：`caption`＝字幕式；否則名牌式。"""
        self.root.setProperty("creditCaption", bool(caption))

    def set_plate_colors(self, bg=None, fg=None, border=None):
        """高對比時名牌的顏色（QColor；三個都給才用）；不給＝照演唱者的顏色（singer-display §6 的「高對比的畫法」）。"""
        if bg is None or fg is None or border is None:
            self.root.setProperty("plateColors", None)
        else:
            self.root.setProperty("plateColors", {"bg": bg.name(), "fg": fg.name(), "border": border.name()})

    def set_layout_style(self, align=None, easing=None):
        """每一列的左右對齊（left／center／right／alternate＝左右交錯）與掃光方式（linear／ease）；不認得的值照預設
        （center、linear）。
        改了之後照目前的時刻重排由呼叫端做（sync）。"""
        self.root.setProperty("align", align if align in ("left", "center", "right", "alternate") else "center")
        self.root.setProperty("sweepEasing", easing if easing in ("linear", "ease") else "linear")

    def full_size(self):
        """前面那一頁照現在的字級整個排開的（寬, 高）：比頁寬的列畫面上是裁掉的，`implicitWidth` 只到頁寬。"""
        from PySide6.QtCore import Q_RETURN_ARG, QMetaObject, Qt

        size = QMetaObject.invokeMethod(self.root, "fullSize", Qt.ConnectionType.DirectConnection, Q_RETURN_ARG("QVariant"))
        return (float(size.width()), float(size.height())) if size is not None else (0.0, 0.0)

    def unit_item(self, row, index):
        """第 row 列第 index 個單位（測試用）。"""
        from PySide6.QtCore import Q_ARG, Q_RETURN_ARG, QMetaObject, Qt

        items = self.row(row).property("baseUnits")
        return QMetaObject.invokeMethod(items, "itemAt", Qt.ConnectionType.DirectConnection, Q_RETURN_ARG("QQuickItem*"), Q_ARG("int", index))

    def set_unit_styles(self, fade=1.0, small=1.0, large=1.0, line=False):
        """標成伴唱、強調的字怎麼畫（style.unit_styles）：伴唱的濃度與大小、強調的大小與下面的線。
        改了之後照目前的時刻重排由呼叫端做（sync）。"""
        self.root.setProperty("partFade", float(fade))
        self.root.setProperty("partScale", float(small))
        self.root.setProperty("emphasisScale", float(large))
        self.root.setProperty("emphasisLine", bool(line))

    def set_font_size(self, size):
        """字級：size＝內建主歌詞字級（style.FONT_BASE）乘上整體縮放的像素；換算成縮放比例。"""
        self._scale = float(size) * 100.0 / self._font_base
        self._push_styles()

    def set_scale(self, percent):
        """字級（整體縮放，%）：所有角色的大小一起乘上它（lyrics-ui §3.3）。"""
        self._scale = float(percent)
        self._push_styles()

    def set_role_styles(self, user_fonts):
        """你的角色樣式覆寫（`[overlay.fonts]`，style.py）。"""
        from karastella_qt.render.style import default_weights, resolve_roles

        self._user_fonts = user_fonts
        self._roles = resolve_roles(user_fonts, default_weights(getattr(self, "_font_style", "mincho")))
        self._push_styles()

    def main_px(self):
        """主歌詞實際的字級（像素）。"""
        return self._roles["main"]["size"] * self._scale / 100.0

    def _push_styles(self):
        from karastella_qt.render.style import row_styles

        self.styles = row_styles(self._roles, self._scale, self._text, self._sung)
        self.root.setProperty("rowStyles", self.styles)
        self.root.setProperty("fontSize", float(self.main_px()))

    def row(self, index):
        """前面那一頁第 index 列的 QML 物件（測試與量測用）。"""
        return find_item(self.root, f"row{index}")

    def next_row(self, index):
        """後面那一頁（下一份）第 index 列的 QML 物件（測試與量測用）。"""
        return find_item(self.root, f"nextRow{index}")


def find_item(item, name):
    """在 Qt Quick 的項目樹（childItems）裡照 objectName 找（Repeater 產生的項目 findChild 找不到）。"""
    if item.objectName() == name:
        return item
    for c in item.childItems():
        hit = find_item(c, name)
        if hit is not None:
            return hit
    return None

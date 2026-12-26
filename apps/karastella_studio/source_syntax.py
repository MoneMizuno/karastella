"""原始碼模式的語法上色與時間（spec/source-mode.md §7；暫定 PV-350、PV-351）。

使用者觀點：原始碼裡的時間標籤、曲目資訊的標籤、讀音（`@Ruby` 等以 @ 開頭的行）、演唱者前綴用不同的顏色；按住 Ctrl 點一個時間
標籤，播放頭跳到那個時間；播放的時候目前那一行標出來。

技術觀點：
- 顏色一律從系統的調色盤拿（gui-style：不寫死顏色）：時間＝連結色、曲目資訊＝提示文字色、@ 行＝已造訪連結色＋斜體、
  演唱者前綴＝粗體。換外觀（淺色／深色）時重新上色（`refresh`）。
- 只看文字本身（Python 只做逐行的正規表示式，不逐字元處理）；格式之間的差別：LRC 系列看 `[分:秒…]`、`<分:秒…>`，
  SRT／WebVTT 看「時間 --> 時間」那一行（整個 cue 都算那個時間），ASS 看 `Dialogue:` 的開始時間。ASS 的 `\\k` 是相對的，不算。
- 演唱者前綴只認「行頭的時間標籤後面、16 個字以內、接全形冒號」（PV-350：半形冒號在英文歌詞裡太常見，先不認）。
- 這裡算的是標籤上寫的值；跳播放頭時由呼叫的人加上全曲偏移（有效時間＝標籤值＋偏移，ir-reference §3）。
"""

import bisect
import re

from PySide6.QtGui import QFont, QPalette, QSyntaxHighlighter, QTextCharFormat

# LRC 系列的時間標籤：[分:秒]、[分:秒.xx]、[分:秒.xxx]、[分:秒:xx]（仕様書，第三段是百分之一秒）；<…> 同樣
TAG_RE = re.compile(r"[\[<](\d{1,3}):(\d{2})(?:([.:])(\d{1,3}))?[\]>]")
# 曲目資訊的標籤：[ti:…]、[offset:…]、[#:…]
META_RE = re.compile(r"\[[A-Za-z#][A-Za-z0-9_#]*:[^\]]*\]")
# SRT／WebVTT 的時間行：(時:)分:秒,毫秒 --> …
CUE_RE = re.compile(r"(?:(\d+):)?(\d{1,2}):(\d{2})[,.](\d{3})")
ARROW = "-->"
# ASS 的事件：Dialogue: 層,開始,結束,…（時:分:秒.百分之一秒）
ASS_RE = re.compile(r"^Dialogue:\s*[^,]*,(\d+):(\d{2}):(\d{2})\.(\d{2}),")
ASS_TIME_RE = re.compile(r"(\d+):(\d{2}):(\d{2})\.(\d{2})")
# 行頭連續的時間標籤（`<…>` 字的時間也跳過：演唱者前綴用）
LEAD_RE = re.compile(r"^(?:\s*[\[<]\d{1,3}:\d{2}(?:[.:]\d{1,3})?[\]>])+")
# 行的時間：行頭連續的 `[…]`（`<…>` 是字的時間，不算行）
LINE_TAGS_RE = re.compile(r"^(?:\s*\[\d{1,3}:\d{2}(?:[.:]\d{1,3})?\])+")
# 演唱者前綴：行頭時間標籤之後、16 個字以內（不含空白、括號、冒號）、接全形冒號（PV-350）
PREFIX_RE = re.compile(r"[^\s\[\]<>:：]{1,16}：")
PREFIX_MAX = 16


def _frac_ms(sep, digits):
    if digits is None:
        return 0
    if sep == ":":
        # 仕様書的 [分:秒:xx]：百分之一秒
        return int(digits[:2].ljust(2, "0")) * 10
    return int(digits[:3].ljust(3, "0"))


def tag_ms(m):
    """TAG_RE 的比對結果 → 毫秒。"""
    return (int(m.group(1)) * 60 + int(m.group(2))) * 1000 + _frac_ms(m.group(3), m.group(4))


def _cue_ms(m):
    h = int(m.group(1)) if m.group(1) else 0
    return ((h * 60 + int(m.group(2))) * 60 + int(m.group(3))) * 1000 + int(m.group(4))


def _ass_ms(m):
    return ((int(m.group(1)) * 60 + int(m.group(2))) * 60 + int(m.group(3))) * 1000 + int(m.group(4)) * 10


def _is_cue_line(line):
    return ARROW in line and CUE_RE.search(line) is not None


def time_spans(line):
    """一行裡所有時間的 (開始欄, 結束欄, 毫秒)（點時間標籤、上色用）。"""
    out = []
    if line.startswith("Dialogue:"):
        for m in ASS_TIME_RE.finditer(line):
            out.append((m.start(), m.end(), _ass_ms(m)))
        return out[:2]
    if _is_cue_line(line):
        for m in CUE_RE.finditer(line):
            out.append((m.start(), m.end(), _cue_ms(m)))
        return out
    for m in TAG_RE.finditer(line):
        out.append((m.start(), m.end(), tag_ms(m)))
    return out


def ms_at(line, column):
    """`column` 那一格在哪個時間上：回毫秒；不在時間上回 None。"""
    for start, end, ms in time_spans(line):
        if start <= column < end:
            return ms
    return None


def line_times(text):
    """每一行（或每一個 cue）的開始時間：[(毫秒, 第一行, 最後一行)]，照時間排（行號從 0 起）。
    LRC 一行有好幾個行頭時間時每個都算；SRT／WebVTT 一個 cue 從時間行到下一個空行。"""
    lines = text.split("\n")
    out = []
    i = 0
    n = len(lines)
    while i < n:
        line = lines[i]
        if _is_cue_line(line):
            m = CUE_RE.search(line)
            j = i
            while j + 1 < n and lines[j + 1].strip():
                j += 1
            out.append((_cue_ms(m), i, j))
            i = j + 1
            continue
        m = ASS_RE.match(line)
        if m:
            out.append((_ass_ms(m), i, i))
        else:
            lead = LINE_TAGS_RE.match(line)
            if lead:
                for t in TAG_RE.finditer(lead.group(0)):
                    out.append((tag_ms(t), i, i))
        i += 1
    out.sort(key=lambda e: (e[0], e[1]))
    return out


def current(entries, ms, keys=None):
    """`ms` 時正在唱的那一筆（開始時間 ≤ ms 的最後一筆）；還沒開始回 None。`keys`：先算好的各筆開始時間（播放中每次都用）。"""
    if keys is None:
        keys = [e[0] for e in entries]
    k = bisect.bisect_right(keys, ms)
    return entries[k - 1] if k > 0 else None


def prefix_span(line):
    """演唱者前綴的 (開始欄, 結束欄)；沒有回 None（PV-350）。"""
    lead = LEAD_RE.match(line)
    if not lead:
        return None
    rest = line[lead.end():]
    m = PREFIX_RE.match(rest)
    if not m:
        return None
    return lead.end() + m.start(), lead.end() + m.end()


class SourceHighlighter(QSyntaxHighlighter):
    def __init__(self, document, palette_of):
        """`palette_of`：回目前調色盤的函式（換外觀時跟著變）。"""
        super().__init__(document)
        self._palette_of = palette_of
        self._formats()

    def _formats(self):
        pal = self._palette_of()
        self.f_time = QTextCharFormat()
        self.f_time.setForeground(pal.color(QPalette.ColorRole.Link))
        self.f_meta = QTextCharFormat()
        self.f_meta.setForeground(pal.color(QPalette.ColorRole.PlaceholderText))
        self.f_at = QTextCharFormat()
        self.f_at.setForeground(pal.color(QPalette.ColorRole.LinkVisited))
        self.f_at.setFontItalic(True)
        self.f_prefix = QTextCharFormat()
        self.f_prefix.setFontWeight(QFont.Weight.Bold)

    def refresh(self):
        """外觀換了：照新的調色盤重新上色。"""
        self._formats()
        self.rehighlight()

    def highlightBlock(self, text):
        if text.startswith("@"):
            self.setFormat(0, len(text), self.f_at)
            return
        for m in META_RE.finditer(text):
            self.setFormat(m.start(), m.end() - m.start(), self.f_meta)
        for start, end, _ms in time_spans(text):
            self.setFormat(start, end - start, self.f_time)
        span = prefix_span(text)
        if span is not None:
            self.setFormat(span[0], span[1] - span[0], self.f_prefix)

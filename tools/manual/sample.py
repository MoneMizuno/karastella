"""使用手冊第 2 章的示範檔：自己寫的八句歌詞與合成的旋律（一個音對應一個單位，跟著音打點就會準）。

用法：python -I -B -X utf8 tools/manual/sample.py [語言；預設全部] [--out 資料夾] [--onsets]
產生：<曲名>.lrc（只有文字，沒有時間）、<曲名>.wav（22 kHz、單聲道、約 37 秒）；
`--onsets` 另存每個單位的起音（onsets-<語言>.json，核對打點的結果用）。
"""

import argparse
import json
import wave
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[2]
TITLES = {"zh-TW": "星空之歌", "en": "Song of the Starry Sky", "ja": "星空のうた"}
LINES_ZH = [
    "星空裡亮起了一首歌",
    "我用很小的聲音呼喚",
    "有一顆星輕輕回答",
    "說出的話慢慢變成光",
    "越過了長長的夜晚",
    "去找還不認識的人",
    "等這首歌傳到那裡",
    "我們再一起唱到天亮",
]
LINES_EN = [
    "A song lights up the sky",
    "I call in a tiny voice",
    "One star sings a reply",
    "My words turn into light",
    "They cross the long night",
    "To someone I do not know",
    "When the song reaches you",
    "We will sing until dawn",
]
# 直線隔開的是一個單位（漢字一個字、かな一拍；促音、拗音、拉長的母音併入前一個），和編輯器的預設切分相同（測試會核對）
LINES_JA = [
    "星|空|に|歌|が|ひ|と|つ|灯|る",
    "小|さ|な|声|で|呼|び|か|け|た",
    "星|が|ひ|と|つ|返|事|を|し|た",
    "言|葉|は|や|が|て|光|に|な|り",
    "長|い|夜|を|越|え|てい|く",
    "名|前|も|知|ら|ない|誰|か|ま|で",
    "こ|の|歌|が|そっ|と|届|い|た|ら",
    "空|が|明|け|る|ま|で|歌|おう",
]
LINES = {"zh-TW": LINES_ZH, "en": LINES_EN, "ja": [t.replace("|", "") for t in LINES_JA]}
WORDS = {"zh-TW": [list(t) for t in LINES_ZH], "en": [t.split() for t in LINES_EN], "ja": [t.split("|") for t in LINES_JA]}
# 五聲音階上的級數，一個單位一個音；（前面的音, 收尾的音）：單位比較少的語言少唱幾個，收尾的音不變
TUNE = [
    ([0, 0, 3, 3, 4, 4, 3, 2, 1, 2], 1),
    ([2, 2, 1, 1, 0, 1, 2, 3, 2, 1], 1),
    ([3, 3, 4, 4, 5, 4, 3, 2, 3, 4], 3),
    ([5, 4, 3, 4, 5, 4, 3, 2, 1, 2], 2),
    ([2, 3, 4, 5, 6, 5, 4, 3, 4, 3], 4),
    ([4, 4, 3, 3, 2, 2, 3, 4, 3, 2], 3),
    ([5, 5, 4, 4, 3, 3, 2, 3, 4, 5], 4),
    ([3, 4, 5, 4, 3, 2, 1, 2, 1, 1], 0),
]
RATE, GAP, START = 22050, 4.4, 1.5
# 一個音多長（秒）：英文一句的單位比較少，唱慢一點
STEP = {"zh-TW": 0.38, "en": 0.5, "ja": 0.38}
SCALE = [0, 2, 4, 7, 9, 12, 14]


def onsets(lang):
    """每行：每個單位的起音（秒）與行尾。"""
    out = []
    for i, text in enumerate(WORDS[lang]):
        t = START + i * GAP
        marks = [round(t + k * STEP[lang], 3) for k in range(len(text))]
        out.append(marks + [round(marks[-1] + STEP[lang] + 0.14, 3)])
    return out


def tone(freq, seconds, loud):
    t = np.arange(int(RATE * seconds)) / RATE
    env = np.minimum(1, t / 0.012) * np.exp(-3.2 * t) * np.minimum(1, (seconds - t) / 0.04).clip(0)
    return loud * env * (np.sin(2 * np.pi * freq * t) + 0.35 * np.sin(4 * np.pi * freq * t) + 0.12 * np.sin(6 * np.pi * freq * t))


def make(lang, out, with_onsets=False):
    """寫出一種語言的示範檔；回傳寫了哪些檔。"""
    out.mkdir(parents=True, exist_ok=True)
    marks = onsets(lang)
    x = np.zeros(int(RATE * (marks[-1][-1] + 1.6)))

    def add(at, y):
        i = int(at * RATE)
        x[i : i + len(y)] += y[: max(0, len(x) - i)]

    for row, tune in zip(marks, TUNE, strict=True):
        notes = tune[0][: len(row) - 2] + [tune[1]]
        for at, k in zip(row[:-1], notes, strict=True):
            add(at, tone(261.63 * 2 ** (SCALE[k] / 12), STEP[lang] + 0.06, 0.30))
        # 每一句底下墊一個低音，聽得出一句的開頭
        add(row[0], tone(130.81, 1.6, 0.22))
        add(row[4], tone(196.00, 1.4, 0.16))
    x /= max(1.0, np.abs(x).max() / 0.85)
    files = [out / f"{TITLES[lang]}.wav", out / f"{TITLES[lang]}.lrc"]
    with wave.open(str(files[0]), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes((x * 32767).astype("<i2").tobytes())
    files[1].write_text("\n".join(LINES[lang]) + "\n", encoding="utf-8", newline="\n")
    if with_onsets:
        files.append(out / f"onsets-{lang}.json")
        files[2].write_text(json.dumps(marks), encoding="utf-8")
    return files


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("lang", nargs="*", default=[])
    ap.add_argument("--out", default=str(ROOT / "target" / "manual" / "sample"))
    ap.add_argument("--onsets", action="store_true")
    a = ap.parse_args()
    for lang in a.lang or TITLES:
        for f in make(lang, Path(a.out), a.onsets):
            print(f"{f}　{f.stat().st_size / 1024:.0f} KB")


if __name__ == "__main__":
    main()

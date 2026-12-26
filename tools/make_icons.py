"""軟體圖示（gui-style §8）：從 `assets/icons/*.svg` 畫出各尺寸，寫成 `.ico`（與 Android 的啟動圖示 PNG）。

最上層的是正式的圖示（星空掃光），只有官方建置使用；`ripple`、`bird`、`shell`、`rings` 四個子資料夾是其他建置用的，
建置時以 `KARASTELLA_ICONS` 選一套，沒寫時第一套（docs/design/branding.md §1）。

跑法：.toolchain/python/python.exe -I -B -X utf8 tools/make_icons.py
（改了 SVG 才要跑；產出的檔要一起提交。）

- 16～24 像素用 `*-small.svg`（線條加粗、細節少），32 像素以上用完整版。
- `.ico` 的每個尺寸都寫成 32 位元 BGRA 的 DIB（不用 PNG 壓縮），Windows 與 Qt 的 qico 外掛都讀得懂。
- 產出：
  - `apps/karastella_qt/icons/`：`studio.ico`、`lyrics.ico`（視窗圖示）；
    `tray-on-dark.ico`、`tray-on-light.ico`（系統匣：深色工作列用白色剪影、淺色用深色剪影，Windows 11 的慣例）；
    `tray-mask.png`（macOS 選單列的範本圖示：黑色＋透明，系統自己上色）。
  - `assets/icons/project.ico`：專案檔（`.kstproj`）的檔案圖示（放進 Studio 執行檔的第 2 個圖示資源）。
  - `crates/karastella-ui-slint/android/res/mipmap-*/ic_launcher.png`：Android 的啟動圖示（產品的主圖示＝studio.svg；
    mdpi 48～xxxhdpi 192，清單檔的 android:icon）。
  - `assets/icons/studio.icns`、`lyrics.icns`、`project.icns`：macOS 的程式與檔案圖示（照 Apple 的格線，圖案佔 824／1024）。
  - `assets/linux/icons/hicolor/`：Linux 的圖示主題（PNG 16～512 與向量檔）。檔名是桌面識別名稱
    （核心 `brand::desktop_id`）與專案檔的圖示名稱（`linux_desktop::PROJECT_ICON`），測試核對兩邊一致。
  - 啟動程式的 `build.rs` 把 `studio.ico`、`lyrics.ico`、`project.ico` 編進執行檔；安裝程式用 `studio.ico`。
  - 其他建置用的每一套：同名的子資料夾裡各一份 `.ico` 與 `tray-mask.png`（256 像素那一張用 PNG 壓縮，省空間）；
    `crates/karastella-ui-slint/android/icons/<套名>.png` 是 Android 的啟動圖示。Linux 直接用 SVG。
"""

import struct
import sys
from pathlib import Path

from PySide6.QtCore import QBuffer, QByteArray, QIODevice, QRectF, Qt
from PySide6.QtGui import QGuiApplication, QImage, QPainter
from PySide6.QtSvg import QSvgRenderer

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "assets" / "icons"
# 官方建置以外可以選的（核心 `brand::ICON_SETS`、`tools/winres.rs` 同一份名單；測試核對）
SETS = ("ripple", "bird", "shell", "rings")
QT_OUT = ROOT / "apps" / "karastella_qt" / "icons"
ANDROID_RES = ROOT / "crates" / "karastella-ui-slint" / "android" / "res"
ANDROID_SETS = ANDROID_RES.parent / "icons"
# Android 的啟動圖示：密度 → 像素（48 dp）
ANDROID_SIZES = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}
ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
TRAY_SIZES = [16, 20, 24, 32, 40, 48, 64]
SMALL_MAX = 24
# macOS：格線 1024 裡圖案佔 824（四周留 100），和系統裡其他程式的圖示一樣大
MAC_CONTENT = 824 / 1024
# .icns 的區塊：小圖用 ARGB（PNG 放在這兩格，新版 macOS 會畫錯），其他用 PNG。（類型, 像素, 顯示的點數）
ICNS_ARGB = [("ic04", 16), ("ic05", 32)]
ICNS_PNG = [("ic11", 32, 16), ("ic12", 64, 32), ("ic07", 128, 128), ("ic13", 256, 128), ("ic08", 256, 256),
            ("ic14", 512, 256), ("ic09", 512, 512), ("ic10", 1024, 512)]
LINUX_OUT = ROOT / "assets" / "linux" / "icons" / "hicolor"
LINUX_SIZES = [16, 22, 24, 32, 48, 64, 128, 256, 512]
# 來源 → （圖示主題的分類, 檔名）
LINUX_ICONS = {
    "studio": ("apps", "io.github.karastella.studio"),
    "lyrics": ("apps", "io.github.karastella.lyrics"),
    "project": ("mimetypes", "io.github.karastella.project"),
}


def render(svg_text, size, content=1.0):
    """畫成 `size` 見方；`content`＝圖案佔的比例（其餘是四周的透明邊）。"""
    r = QSvgRenderer(QByteArray(svg_text.encode("utf-8")))
    if not r.isValid():
        raise SystemExit("SVG 讀不懂")
    img = QImage(size, size, QImage.Format.Format_ARGB32)
    img.fill(Qt.GlobalColor.transparent)
    p = QPainter(img)
    p.setRenderHint(QPainter.RenderHint.Antialiasing)
    margin = size * (1 - content) / 2
    r.render(p, QRectF(margin, margin, size * content, size * content))
    p.end()
    return img


def dib(img):
    w, h = img.width(), img.height()
    rows = []
    for y in range(h - 1, -1, -1):  # DIB 由下往上
        line = bytearray()
        for x in range(w):
            argb = img.pixel(x, y)
            a, r, g, b = (argb >> 24) & 255, (argb >> 16) & 255, (argb >> 8) & 255, argb & 255
            line += bytes((b, g, r, a))
        rows.append(bytes(line))
    mask_row = ((w + 31) // 32) * 4
    header = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, w * h * 4 + mask_row * h, 0, 0, 0, 0)
    return header + b"".join(rows) + b"\0" * (mask_row * h)


def write_ico(path, images, packed=False):
    """`packed`＝256 像素那一張用 PNG（Windows Vista 起、Qt 的 qico 都讀得懂）。"""
    entries, blobs = [], []
    offset = 6 + 16 * len(images)
    for img in images:
        w = img.width()
        data = png(img) if packed and w == 256 else dib(img)
        entries.append(struct.pack("<BBBBHHII", w % 256, w % 256, 0, 0, 1, 32, len(data), offset))
        blobs.append(data)
        offset += len(data)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(struct.pack("<HHH", 0, 1, len(images)) + b"".join(entries) + b"".join(blobs))
    print("寫出", path.relative_to(ROOT), "：", "、".join(str(i.width()) for i in images))


def sources(name, src=SRC):
    """（完整版, 小尺寸版）的 SVG 文字；沒有小尺寸版的用完整版。"""
    full = (src / f"{name}.svg").read_text(encoding="utf-8")
    small_path = src / f"{name}-small.svg"
    return full, small_path.read_text(encoding="utf-8") if small_path.exists() else full


def icon(name, sizes=ICO_SIZES, src=SRC):
    full, small = sources(name, src)
    return [render(small if s <= SMALL_MAX else full, s) for s in sizes]


def png(img):
    buf = QBuffer()
    buf.open(QIODevice.OpenModeFlag.WriteOnly)
    img.save(buf, "PNG")
    return bytes(buf.data())


def packbits(data):
    """`.icns` 的壓縮：0～127＝接著 n+1 個原樣的位元組；128～255＝下一個位元組重複 n−125 次（3～130）。"""
    out, i, literal = bytearray(), 0, bytearray()

    def flush():
        while literal:
            part = literal[:128]
            out.append(len(part) - 1)
            out.extend(part)
            del literal[:128]

    while i < len(data):
        n = 1
        while i + n < len(data) and n < 130 and data[i + n] == data[i]:
            n += 1
        if n >= 3:
            flush()
            out.extend((n + 125, data[i]))
        else:
            literal.extend(data[i:i + n])
        i += n
    flush()
    return bytes(out)


def argb_planes(img):
    """`ic04`、`ic05` 的內容：`ARGB` 之後是 A、R、G、B 四個平面，各自壓縮。"""
    pixels = [img.pixel(x, y) for y in range(img.height()) for x in range(img.width())]
    return b"ARGB" + b"".join(packbits(bytes((p >> shift) & 255 for p in pixels)) for shift in (24, 16, 8, 0))


def write_icns(path, name):
    full, small = sources(name)
    blocks = [(kind, argb_planes(render(small if size <= SMALL_MAX else full, size, MAC_CONTENT)))
              for kind, size in ICNS_ARGB]
    blocks += [(kind, png(render(small if points <= SMALL_MAX else full, size, MAC_CONTENT)))
               for kind, size, points in ICNS_PNG]
    body = b"".join(kind.encode("ascii") + struct.pack(">I", len(data) + 8) + data for kind, data in blocks)
    path.write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)
    print("寫出", path.relative_to(ROOT), "：", "、".join(k for k, _ in blocks))


def write_hicolor(name):
    category, file = LINUX_ICONS[name]
    for size, img in zip(LINUX_SIZES, icon(name, LINUX_SIZES), strict=True):
        out = LINUX_OUT / f"{size}x{size}" / category / f"{file}.png"
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(png(img))
    out = LINUX_OUT / "scalable" / category / f"{file}.svg"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(sources(name)[0], encoding="utf-8", newline="\n")
    print("寫出", LINUX_OUT.relative_to(ROOT), "：", file)


def write_windows(src, out, packed=False):
    """Windows 與 Qt 用的一套：兩個程式、專案檔、系統匣的剪影。"""
    write_ico(out / "studio.ico", icon("studio", src=src), packed)
    write_ico(out / "lyrics.ico", icon("lyrics", src=src), packed)
    write_ico(src / "project.ico", icon("project", src=src), packed)
    tray = (src / "tray.svg").read_text(encoding="utf-8")
    write_ico(out / "tray-on-dark.ico", [render(tray.replace("#000000", "#ffffff"), s) for s in TRAY_SIZES])
    write_ico(out / "tray-on-light.ico", [render(tray.replace("#000000", "#1f1f1f"), s) for s in TRAY_SIZES])
    render(tray, 44).save(str(out / "tray-mask.png"), "PNG")
    print("寫出", (out / "tray-mask.png").relative_to(ROOT))


def main():
    QGuiApplication(sys.argv[:1] + ["-platform", "offscreen"])
    write_windows(SRC, QT_OUT)
    ANDROID_SETS.mkdir(parents=True, exist_ok=True)
    for name in SETS:
        write_windows(SRC / name, QT_OUT / name, packed=True)
        out = ANDROID_SETS / f"{name}.png"
        render(sources("studio", SRC / name)[0], ANDROID_SIZES["xxxhdpi"]).save(str(out), "PNG")
        print("寫出", out.relative_to(ROOT))
    studio = (SRC / "studio.svg").read_text(encoding="utf-8")
    for density, size in ANDROID_SIZES.items():
        out = ANDROID_RES / f"mipmap-{density}" / "ic_launcher.png"
        out.parent.mkdir(parents=True, exist_ok=True)
        render(studio, size).save(str(out), "PNG")
        print("寫出", out.relative_to(ROOT))
    for name in LINUX_ICONS:
        write_icns(SRC / f"{name}.icns", name)
        write_hicolor(name)


if __name__ == "__main__":
    main()

"""Studio 這一邊的程式間訊息（design/lyrics-ui §8）。

收（`install`）：`activate` 切到前景；`open` 照一般「開啟」處理、專案還沒有音檔時一併載入；`import_embedded` 取出音檔的
內嵌歌詞、開成工作目錄裡一份還沒存的新檔；`open_options` 開選項的那一頁（`workdir`＝變更工作目錄）；
`settings_changed` 照設定模組重讀（不信任訊息裡的任何值），介面語言改了的話問要不要重新啟動。
送（`notify_lyrics`、`open_lyrics_settings`、`launch_lyrics`）：桌面歌詞沒在執行時，只有你操作觸發的才啟動它。
命令列（對方啟動 Studio 時把要求放在參數裡）：檔案路徑、`--audio=<音檔>`、`--import-embedded=<音檔>`、`--open-options=<頁>`。
"""

import os
from pathlib import Path

from karastella_qt import instance
from karastella_qt.i18n import translate


def parse_args(argv):
    """{"files": [...], "audio": 路徑或 None, "import_embedded": 路徑或 None, "open_options": 頁或 None}。"""
    out = {"files": [], "audio": None, "import_embedded": None, "open_options": None}
    for a in argv:
        if a.startswith("--audio="):
            out["audio"] = a.split("=", 1)[1] or None
        elif a.startswith("--import-embedded="):
            out["import_embedded"] = a.split("=", 1)[1] or None
        elif a.startswith("--open-options="):
            out["open_options"] = a.split("=", 1)[1] or None
        elif not a.startswith("-"):
            out["files"].append(a)
    return out


def handoff(args):
    """搶不到單一執行個體時要交出去的訊息。"""
    msgs = []
    for i, p in enumerate(args["files"]):
        fields = {"path": os.path.abspath(p)}
        if i == 0 and args["audio"]:
            fields["audio"] = os.path.abspath(args["audio"])
        msgs.append(("open", fields))
    if args["import_embedded"]:
        msgs.append(("import_embedded", {"audio": os.path.abspath(args["import_embedded"])}))
    if args["open_options"]:
        msgs.append(("open_options", {"page": args["open_options"]}))
    return msgs or [("activate", {})]


def option_pages():
    from karastella_studio.options import pages

    return [key for key, _name, _fields in pages()]


class Messages:
    def __init__(self, win, settings, language=None):
        self.win = win
        self.settings = settings
        # 這次啟動用的介面語言（設定改了才知道要不要問重新啟動）
        self.language = language

    def install(self, server):
        from karastella_studio.app import bring_to_front

        return instance.Listener(
            server,
            handlers={
                "activate": lambda _a, _b: bring_to_front(self.win),
                "open": lambda a, b: self.open(a, b),
                "import_embedded": lambda a, _b: self.import_embedded(a),
                "open_options": lambda a, _b: self.open_options(a),
                "settings_changed": lambda a, _b: self.settings_changed(a),
            },
            parent=self.win,
        )

    def handle_args(self, args):
        """命令列帶來的要求（第一個執行個體；之後的由單一執行個體交過來）。"""
        if args["files"]:
            self.open(args["files"][0], args["audio"])
        if args["import_embedded"]:
            self.import_embedded(args["import_embedded"])
        if args["open_options"]:
            self.open_options(args["open_options"])

    # ── 收

    def open(self, path, audio=None, data=None):
        """照一般「開啟」處理（有未存變更先問）；同一個檔已經開著只切到前景；專案還沒有音檔時一併載入（lyrics-ui §8）。
        `data`：已經拿到的位元組（內嵌歌詞；`path` 只當名稱）。"""
        from karastella_studio.app import bring_to_front

        bring_to_front(self.win)
        doc = self.win.document
        cur = doc.session.path
        if data is None and cur is not None and _same(cur, path):
            self._attach_audio(audio)
            return
        if audio:
            pending = {"path": path, "audio": audio}

            def opened():
                doc.sessionChanged.disconnect(opened)
                if doc.session.path is not None and _same(doc.session.path, pending["path"]):
                    self._attach_audio(pending["audio"])

            doc.sessionChanged.connect(opened)
        doc.open_path(path, data=data)

    def _attach_audio(self, audio):
        if not audio:
            return
        doc = self.win.document
        if doc.session.audio() is None and Path(audio).is_file():
            self.win.transport.load_path(audio)

    def import_embedded(self, audio):
        """音檔的內嵌歌詞：Studio 自己用同一個核心函式取出（不經通道傳內容），開成工作目錄裡一份還沒存的新檔。"""
        import karastella

        from karastella_studio.app import bring_to_front

        bring_to_front(self.win)
        sb = self.win.statusBar()
        wd = getattr(self.win, "workdir", None)
        if wd is None or not wd.usable or wd.path is None:
            sb.showMessage(translate("Studio", "沒有可寫入的工作目錄：請先選擇工作目錄，才能匯入內嵌歌詞。"), 8000)
            return
        if not Path(audio).is_file():
            sb.showMessage(translate("Studio", "找不到音檔：{0}").format(audio), 8000)
            return
        got = karastella.embedded_lyrics(Path(audio), None)
        if got is None:
            sb.showMessage(translate("Studio", "這個音檔中沒有可讀取的歌詞。"), 8000)
            return
        data, _lang = got
        # 名稱是工作目錄裡還沒有的檔；歌詞檔的「儲存」一律先問存成哪個專案（document.save），不會蓋掉任何檔
        name = unused_name(Path(wd.path), Path(audio).stem)
        self.open(str(name), audio, data=bytes(data))

    def open_options(self, page):
        from karastella_studio.app import bring_to_front

        bring_to_front(self.win)
        if page == "workdir":
            self.win.commands.action("file.workdir.change").trigger()
        elif page in option_pages():
            self.win.options.open(page)

    def settings_changed(self, what):
        """另一個程式改了設定：照設定模組重讀（預覽的外觀等）；介面語言改了的話問要不要重新啟動。"""
        if self.settings is None:
            return
        self.settings.generation += 1
        preview = getattr(self.win, "preview", None)
        if preview is not None and getattr(preview, "host", None) is not None:
            preview.apply_fonts()
            preview._apply_look()
            preview.refresh()
        if what == "config" and self.language is not None:
            from karastella_qt import i18n

            now = i18n.resolve(self.settings.load().get("general.ui_language"))
            if now != self.language:
                self.language = now
                from karastella_studio.app import offer_restart

                offer_restart(self.win)


def _same(a, b):
    try:
        return os.path.normcase(os.path.abspath(str(a))) == os.path.normcase(os.path.abspath(str(b)))
    except (OSError, ValueError):
        return False


def unused_name(folder, stem):
    """工作目錄裡還沒有的檔名：「<主檔名>.lrc」，有了就加「 (2)」「 (3)」…。"""
    safe = "".join("_" if c in '<>:"/\\|?*' or ord(c) < 32 else c for c in stem).strip(" .") or "lyrics"
    for n in range(1, 1000):
        name = folder / (f"{safe}.lrc" if n == 1 else f"{safe} ({n}).lrc")
        if not name.exists():
            return name
    return folder / f"{safe} (embedded).lrc"


# ── 送

def notify_lyrics(what="config"):
    """設定改了：告訴桌面歌詞重讀（沒在執行就略過，不啟動它）。"""
    return instance.deliver("lyrics", "settings_changed", None, what=what)


def open_lyrics_settings(page=None):
    """開桌面歌詞設定（沒在執行就先啟動，到那一頁）。"""
    args = [f"--open-settings={page}"] if page else ["--open-settings"]
    return instance.deliver("lyrics", "open_settings", args, **({"page": page} if page else {}))


def launch_lyrics():
    """工具 ▸ 啟動桌面歌詞：已在執行時打開它的控制面板（lyrics-ui §8「再次啟動」）。"""
    return instance.deliver("lyrics", "activate", [])

"""Studio 的主視窗。

畫面只做呈現與事件轉送；資料與規則都在 Rust 核心（`karastella` 模組）。
"""

import sys

from karastella_qt import boot, brand, dialogs
from karastella_qt.commands import Command, Registry, build_menus, texts
from karastella_qt.i18n import translate

from karastella_studio import menus

# 程式名稱（各語言相同；官方建置才是正式名稱，docs/design/branding.md）
APP_NAME = brand.english("studio")


def commands():
    """主視窗自己的指令。"""
    from PySide6.QtGui import QAction, QKeySequence

    return [
        Command("file.new", QKeySequence.StandardKey.New),
        Command("file.open", QKeySequence.StandardKey.Open),
        Command("file.close", QKeySequence.StandardKey.Close),
        Command("file.save", QKeySequence.StandardKey.Save),
        Command("file.saveAs", QKeySequence.StandardKey.SaveAs),
        # 主要輸出：Ctrl+E 寫到主要輸出、Ctrl+Shift+E 匯出副本
        Command("file.quickExport", "Ctrl+E"),
        Command("file.export", "Ctrl+Shift+E"),
        Command("file.outputSettings"),
        Command("file.loadAudio", "Ctrl+Shift+O"),
        Command("file.relinkAudio"),
        Command("play.toggle", ("Ctrl+P", "Media Play", "Toggle Media Play/Pause")),
        Command("play.stop", "Shift+Space"),
        # 播放頭改用逗號、句點（暫定，PV-134）：方向鍵只留給打點游標；
        # 修飾鍵切步距（transport.seek_step），第一個是選單上顯示的
        Command("play.back", (",", "Shift+,", "Ctrl+,", "Alt+,")),
        Command("play.forward", (".", "Shift+.", "Ctrl+.", "Alt+.")),
        # 播放頭回到開頭（Ctrl+Home／End 讓給「第一行／最後一行」）
        Command("play.home", "Alt+Home"),
        # 播放頭移到選取處（指令面）
        Command("play.toSelection", "G"),
        Command("play.speed.050", checkable=True),
        Command("play.speed.075", checkable=True),
        Command("play.speed.100", checkable=True),
        Command("play.speed.125", checkable=True),
        Command("play.speed.150", checkable=True),
        Command("play.speed.custom"),
        # 播放速度：－／＝（不必按 Shift）。［／］讓給微調
        Command("play.speed.slower", "-"),
        Command("play.speed.faster", "="),
        # A-B 循環的開關：＼
        Command("play.loop.enable", "\\", checkable=True),
        # ［／］讓給時間標籤的微調（暫定，PV-135）：A-B 循環的設 A、設 B 改到 Ctrl＋Shift＋［／］
        # （Alt＋字母保留給選單的助記符，studio-ui §4.6；Ctrl＋［／］是播放速度）
        Command("play.loop.setA", "Ctrl+Shift+["),
        Command("play.loop.setB", "Ctrl+Shift+]"),
        Command("play.loop.clear"),
        Command("play.loop.line", ("L", "Ctrl+\\")),
        # 播放選取範圍、循環選取範圍（指令面）
        Command("play.selection", "P"),
        Command("play.loop.selection", "Shift+L"),
        Command("play.calibrate"),
        Command("play.volume.up"),
        Command("play.volume.down"),
        Command("play.volume.mute", checkable=True),
        Command("edit.undo", QKeySequence.StandardKey.Undo),
        Command("edit.redo", QKeySequence.StandardKey.Redo),
        # 設定時間…、設為播放頭位置（指令面）
        Command("tag.setTime", "Shift+T"),
        Command("tag.setToPlayhead", "T"),
        Command("tag.tapMode", "Ctrl+T", checkable=True),
        # 打樁模式
        Command("tag.stakeMode", "Ctrl+Shift+T", checkable=True),
        # 快速打點（design/quick-tap §2.1）：全螢幕的鍵加 Shift；功能鍵之外另有一組（studio-ui §4.7）
        Command("tag.quickTap", ("Shift+F11", "Alt+Shift+Return")),
        # 照假名編輯
        Command("tag.kanaEdit.stakeFirst"),
        Command("tag.kanaEdit.cutWhileTapping"),
        Command("lyric.reading.clearTimes"),
        Command("tag.target.line", "1"),
        Command("tag.target.word", "2"),
        Command("tag.target.reading", "3"),
        Command("tag.target.kana", "4"),
        Command("tag.target.stake", "5"),
        Command("tag.stamp"),
        Command("context.playHere"),
        Command("context.playheadHere"),
        Command("context.loopAHere"),
        Command("context.loopBHere"),
        Command("view.panel.timeline", checkable=True),
        Command("view.panel.preview", checkable=True),
        Command("view.panel.validation", checkable=True),
        Command("view.panel.text", checkable=True),
        Command("view.panel.translation", checkable=True),
        Command("view.panel.properties", checkable=True),
        Command("view.panel.reading", checkable=True),
        Command("view.panel.tapPad", checkable=True),
        Command("view.timeline.lanes.reading", checkable=True),
        Command("view.timeline.snap.zeroCrossing", checkable=True),
        Command("view.preview.style.ktv", checkable=True),
        Command("view.preview.style.window", checkable=True),
        Command("view.preview.translation", checkable=True),
        # 預覽的位置、外觀、大小（studio-ergonomics §2）
        Command("view.preview.position.right", checkable=True),
        Command("view.preview.position.top", checkable=True),
        Command("view.preview.position.hidden", checkable=True),
        Command("view.preview.look.follow", checkable=True),
        Command("view.preview.look.custom", checkable=True),
        Command("view.preview.look.compact", checkable=True),
        Command("view.preview.look.copy"),
        Command("view.preview.look.edit"),
        Command("view.preview.size.fit", checkable=True),
        Command("view.preview.size.fixed", checkable=True),
        Command("view.preview.size.overlay", checkable=True),
        Command("view.preview.fontSize.in"),
        Command("view.preview.fontSize.out"),
        Command("view.preview.fontSize.reset"),
        Command("view.preview.settings"),
        Command("play.click", checkable=True),
        Command("tools.conventions.save"),
        Command("tools.conventions.manage"),
        Command("view.whitespace", checkable=True),
        # 原始碼模式（spec/source-mode.md；PV-140）
        Command("view.sourceMode", "Ctrl+/", checkable=True),
        Command("view.workspace.text", "Ctrl+1", checkable=True),
        Command("view.workspace.tap", "Ctrl+2", checkable=True),
        Command("view.workspace.proof", "Ctrl+3", checkable=True),
        Command("view.workspace.save"),
        Command("view.workspace.manage"),
        Command("view.workspace.reset"),
        Command("view.appearance.system", checkable=True),
        Command("view.appearance.light", checkable=True),
        Command("view.appearance.dark", checkable=True),
        Command("view.textSize.in"),
        Command("view.textSize.out"),
        Command("view.textSize.reset"),
        Command("view.timeFormat.mmss", checkable=True),
        Command("view.timeFormat.seconds", checkable=True),
        Command("view.sheetColumns.lineTime", checkable=True),
        Command("view.sheetColumns.singer", checkable=True),
        Command("view.fullScreen", QKeySequence.StandardKey.FullScreen),
        Command("lyric.applyText", ("Ctrl+Return", "Ctrl+Enter")),
        Command("lyric.discardText"),
        Command("tools.validate.now", ("F7", "Ctrl+Shift+Y")),
        Command("tools.validate.goto"),
        Command("tools.validate.next", ("F8", "Alt+PgDown")),
        Command("tools.validate.prev", ("Shift+F8", "Alt+PgUp")),
        Command("tools.validate.filter.error", checkable=True),
        Command("tools.validate.filter.warning", checkable=True),
        Command("tools.validate.filter.info", checkable=True),
        Command("tools.validate.filter.reminder", checkable=True),
        Command("tools.validate.dontShow"),
        Command("tools.validate.skip"),
        # 放大／縮小／重設跟著焦點（studio-ergonomics §0 第 1 點）：快捷鍵只登錄在這三個上，
        # 由 zoomfocus 轉給有焦點的那一區；各區自己的項目不另綁（同一組鍵登錄兩次 Qt 會判成模稜兩可）
        Command("view.zoom.in", ("Ctrl++", "Ctrl+=")),
        Command("view.zoom.out", "Ctrl+-"),
        Command("view.zoom.reset", "Ctrl+0"),
        Command("view.timeline.in"),
        Command("view.timeline.out"),
        Command("view.timeline.fit"),
        Command("view.timeline.zoomSelection"),
        Command("view.timeline.follow.page", checkable=True),
        Command("view.timeline.follow.center", checkable=True),
        Command("view.timeline.follow.off", checkable=True),
        # 時間軸的鍵盤捲動（指令面；studio-ergonomics §1）：←／→ 照舊是單位移動
        Command("view.timeline.scroll.left", "Ctrl+Left"),
        Command("view.timeline.scroll.right", "Ctrl+Right"),
        Command("view.timeline.scroll.pageLeft", "Ctrl+PgUp"),
        Command("view.timeline.scroll.pageRight", "Ctrl+PgDown"),
        Command("view.timeline.scroll.start", "Home"),
        Command("view.timeline.scroll.end", "End"),
        Command("view.timeline.lanes.simultaneous", checkable=True),
        Command("view.timeline.lanes.translation", checkable=True),
        # 清除時間（指令面；Del 是刪除單位或行）
        Command("tag.clear", "Backspace"),
        # 微調（與補充，PV-135）：］／［ 50 ms、Ctrl 100 ms、Shift 10 ms；原本的 Alt＋方向鍵（10 ms、Shift 1 ms）照留
        Command("tag.nudge.plus50", "]"),
        Command("tag.nudge.minus50", "["),
        Command("tag.nudge.plus100", "Ctrl+]"),
        Command("tag.nudge.minus100", "Ctrl+["),
        Command("tag.nudge.plus10", ("Shift+]", "Alt+Right")),
        Command("tag.nudge.minus10", ("Shift+[", "Alt+Left")),
        Command("tag.nudge.plus1", "Alt+Shift+Right"),
        Command("tag.nudge.minus1", "Alt+Shift+Left"),
        # 單組平移（這一行連同同一組的翻譯、羅馬字、同時歌詞與讀音；glossary「單組」，PV-135）
        # 單組平移：修飾鍵和微調一致（Alt＋［］ 50 ms、再加 Shift 10 ms、再加 Ctrl 100 ms）
        Command("tag.groupShift.plus50", "Alt+]"),
        Command("tag.groupShift.minus50", "Alt+["),
        Command("tag.groupShift.plus10", "Alt+Shift+]"),
        Command("tag.groupShift.minus10", "Alt+Shift+["),
        Command("tag.groupShift.plus100", "Ctrl+Alt+]"),
        Command("tag.groupShift.minus100", "Ctrl+Alt+["),
        Command("tag.prevUnit", "Left"),
        Command("tag.nextUnit", "Right"),
        Command("tag.prevLine", "Up"),
        Command("tag.nextLine", "Down"),
        # 選到這條軌的第一行／最後一行（和 Ctrl+Shift+Home／End 的延伸選取一致）
        Command("tag.firstLine", "Ctrl+Home"),
        Command("tag.lastLine", "Ctrl+End"),
        Command("lyric.editLine", ("F2", "Return", "Enter")),
        Command("tag.extend.left", "Shift+Left"),
        Command("tag.extend.right", "Shift+Right"),
        Command("tag.extend.up", "Shift+Up"),
        Command("tag.extend.down", "Shift+Down"),
        Command("tag.extend.home", "Shift+Home"),
        Command("tag.extend.end", "Shift+End"),
        Command("tag.extend.pageUp", "Shift+PgUp"),
        Command("tag.extend.pageDown", "Shift+PgDown"),
        Command("tag.extend.trackStart", "Ctrl+Shift+Home"),
        Command("tag.extend.trackEnd", "Ctrl+Shift+End"),
        # 剪下、複製、貼上、全選保留 TextHeuristicRole：macOS 靠它對應原生的剪貼簿動作（studio-ui §2.3）
        Command("edit.selectAll", QKeySequence.StandardKey.SelectAll, QAction.MenuRole.TextHeuristicRole),
        Command("edit.selectLine"),
        Command("edit.cut", QKeySequence.StandardKey.Cut, QAction.MenuRole.TextHeuristicRole),
        Command("edit.copy", QKeySequence.StandardKey.Copy, QAction.MenuRole.TextHeuristicRole),
        Command("edit.paste", QKeySequence.StandardKey.Paste, QAction.MenuRole.TextHeuristicRole),
        Command("edit.copyTimes", "Ctrl+Shift+C"),
        Command("edit.pasteTimes", "Ctrl+Shift+V"),
        Command("edit.delete", QKeySequence.StandardKey.Delete),
        Command("edit.find", QKeySequence.StandardKey.Find),
        Command("edit.findNext", "F3"),
        Command("edit.findPrev", QKeySequence.StandardKey.FindPrevious),
        Command("edit.replace", QKeySequence.StandardKey.Replace),
        Command("edit.goto", ("Ctrl+G", "Ctrl+J")),
        Command("tag.distribute", "D"),
        # 整段平移…：Shift+O（和「設定時間…」的 Shift+T 同一種：選單助記字；指令面；打點模式中照樣能用；PV-425）
        Command("tag.shift", "Shift+O"),
        Command("tag.scale"),
        Command("tag.alignLineHead"),
        Command("tag.fixDupZero"),
        Command("tag.fixOrder"),
        Command("tag.fixEndOverlap"),
        Command("tag.fill.selection"),
        Command("tag.fill.all"),
        Command("tag.offset"),
        # 插入行、分割行、與下一行合併（指令面。Ctrl+Enter 在文字面板是套用變更，兩邊不同元件不衝突）
        Command("lyric.insertLine.above", ("Ctrl+Shift+Return", "Ctrl+Shift+Enter")),
        Command("lyric.insertLine.below", ("Ctrl+Return", "Ctrl+Enter")),
        Command("lyric.splitLine", ("Shift+Return", "Shift+Enter")),
        Command("lyric.joinLine", "Ctrl+Shift+J"),
        Command("lyric.deleteLine"),
        Command("lyric.seg.merge", "M"),
        # 與前一單位合併（M 是與後一單位合併）
        Command("lyric.seg.mergePrev", "Shift+M"),
        Command("lyric.seg.split", "S"),
        Command("lyric.seg.resegLine"),
        Command("lyric.seg.resegAll"),
        Command("lyric.seg.kanaMerge"),
        Command("lyric.track.addTranslation"),
        Command("lyric.track.addRomanization"),
        Command("lyric.track.addSimultaneous"),
        Command("lyric.track.settings"),
        Command("lyric.track.delete"),
        Command("lyric.pairTo"),
        Command("lyric.moveToTrack.new"),
        Command("lyric.track.realign"),
        Command("lyric.track.followMain"),
        Command("view.reading.none", checkable=True),
        Command("view.reading.ruby", checkable=True),
        Command("view.reading.twoLine", checkable=True),
        Command("lyric.reading.ruby"),
        Command("lyric.reading.twoLine"),
        Command("lyric.reading.autoAlign"),
        Command("lyric.reading.auto"),
        # ルビ ↔ 雙行（指令面）
        Command("lyric.reading.toggleDisplay", "R"),
        Command("lyric.reading.kanaTiming"),
        Command("lyric.reading.import"),
        Command("lyric.reading.table"),
        Command("lyric.mark.singer.none"),
        Command("lyric.mark.singer.manage"),
        Command("lyric.mark.part.lead", checkable=True),
        Command("lyric.mark.part.backing", checkable=True),
        Command("lyric.mark.part.adlib", checkable=True),
        Command("lyric.mark.part.chorus", checkable=True),
        Command("lyric.mark.part.none", checkable=True),
        Command("lyric.mark.emphasis", checkable=True),
        Command("lyric.mark.ending", checkable=True),
        Command("lyric.mark.info", checkable=True),
        Command("lyric.mark.interlude.auto", checkable=True),
        Command("lyric.mark.interlude.yes", checkable=True),
        Command("lyric.mark.interlude.no", checkable=True),
        Command("lyric.mark.interludeGap.default", checkable=True),
        Command("lyric.mark.interludeGap.3", checkable=True),
        Command("lyric.mark.interludeGap.5", checkable=True),
        Command("lyric.mark.interludeGap.8", checkable=True),
        Command("lyric.mark.interludeGap.10", checkable=True),
        Command("lyric.mark.interludeGap.15", checkable=True),
        Command("lyric.mark.interludeGap.20", checkable=True),
        Command("lyric.meta.edit"),
        Command("lyric.meta.syncTitle"),
        Command("lyric.meta.fillArtistAlbum"),
        Command("lyric.meta.clearLegacy"),
        Command("tools.plugins"),
        Command("tools.shortcuts"),
        Command("tools.options", QKeySequence.StandardKey.Preferences, QAction.MenuRole.PreferencesRole),
        Command("tools.batch"),
        Command("tools.batchMeta"),
        Command("tools.alignVersions"),
        Command("file.reopenAs.encoding"),
        Command("file.reopenAs.format"),
        Command("tools.resetReminders"),
        Command("lyric.seg.rules"),
        Command("tag.fill.settings"),
        Command("tools.conventions.recognize"),
        Command("tools.conventions.roles"),
        Command("tools.conventions.openResults"),
        Command("tools.conventions.revert"),
        Command("file.workdir.open"),
        Command("file.workdir.change"),
        Command("file.quit", QKeySequence.StandardKey.Quit, QAction.MenuRole.QuitRole),
        Command("help.contents", QKeySequence.StandardKey.HelpContents),
        Command("help.shortcuts"),
        Command("help.platforms"),
        Command("help.privacy"),
        Command("help.logs"),
        Command("help.licenses"),
        Command("tools.launchLyrics"),
        Command("help.aboutQt", None, QAction.MenuRole.AboutQtRole),
        Command("help.about", None, QAction.MenuRole.AboutRole),
    ]


def build_main_window(config_dir=None, logger=None, plugins=None, settings=None):
    """主視窗。`config_dir`：設定資料夾（開檔讀它的讀檔與辨識設定）；`logger`：記錄檔；`plugins`：擴充外掛；
    `settings`：設定模組（輸出裝置等；沒有時不記）。"""
    import karastella
    from PySide6.QtWidgets import QApplication, QMainWindow

    from karastella_studio.document import Document

    # 對話框的大小與位置記在這個設定模組（沒有時不記）
    dialogs.use(settings)
    win = QMainWindow()
    win.setObjectName("MainWindow")
    win.setWindowTitle(brand.title("studio"))
    catalog = menus.catalog(translate)
    reg = Registry({**texts(catalog), **texts(menus.keyboard_only(translate)), **texts(menus.context_only(translate))}, win)
    for c in commands():
        reg.register(c)
    from karastella_qt import usage

    if usage.enabled():
        # 開發用統計：只有 alpha 的建置登錄，選單才會出現
        reg.register(Command("help.devStats"))
    win.commands = reg
    win.menus = build_menus(win.menuBar(), catalog, reg, dynamic=("menu.play.device", "menu.view.translation", "menu.view.simultaneous", "menu.file.recent", "menu.view.statusFields"))

    reg.action("file.quit").triggered.connect(win.close)
    reg.action("help.aboutQt").triggered.connect(QApplication.aboutQt)
    # 說明 ▸ 關於：helpmenu.Help.about（about.py；branding §5）

    win.logger = logger
    win.document = Document(win, None if config_dir is None else str(config_dir), logger, plugins)
    win.setCentralWidget(win.document.widget)
    reg.action("file.new").triggered.connect(win.document.new)
    reg.action("file.open").triggered.connect(win.document.open_dialog)
    reg.action("file.close").triggered.connect(win.document.close)
    reg.action("file.save").triggered.connect(win.document.save)
    reg.action("file.saveAs").triggered.connect(win.document.save_as)
    win.settings_store = settings
    from karastella_studio import export

    reg.action("file.export").triggered.connect(lambda: export.export_dialog(win, win.document))
    reg.action("file.quickExport").triggered.connect(lambda: export.quick_export(win, win.document))
    reg.action("file.outputSettings").triggered.connect(lambda: export.output_settings(win, win.document))
    export.install_status(win, win.document)
    from karastella_studio.editing import Editing

    win.editing = Editing(win, win.document, reg)
    from karastella_studio.transport import Transport

    win.transport = Transport(win, win.document, reg, win.editing, settings)
    from karastella_studio.timeline import Timeline, make_dock

    win.timeline = Timeline(win, win.document, reg, win.editing, win.transport, settings)
    dock = make_dock(win, win.timeline)
    panel = reg.action("view.panel.timeline")
    panel.setChecked(True)
    panel.toggled.connect(dock.setVisible)
    # 面板自己的關閉鈕也要讓選單的勾跟著變
    dock.toggleViewAction().toggled.connect(panel.setChecked)
    from karastella_studio.tapping import Tapping

    win.tapping = Tapping(win, win.document, reg, win.editing, win.transport, win.timeline, settings)
    from karastella_studio.tappad import TapPad

    win.tap_pad = TapPad(win, reg, win.tapping, win.transport, settings)
    # 遊戲手把、快速打點（design/quick-tap）
    from karastella_studio.gamepad import Gamepad

    win.gamepad = Gamepad(win, reg, win.tapping, settings)
    from karastella_studio.quicktap import QuickTap

    win.quick_tap = QuickTap(win, reg, win.document, win.tapping, win.transport, win.gamepad)
    win.editing.applied.connect(lambda _cs: win.quick_tap.refresh())
    from karastella_studio.source_mode import SourceMode

    win.source_mode = SourceMode(win, win.document, reg, win.tapping)
    from karastella_studio.preview import Preview

    win.preview = Preview(win, win.document, reg, win.editing, win.transport, win.tapping, settings)
    from karastella_studio.validation import Validation

    win.validation = Validation(win, win.document, reg, win.editing, win.transport, win.tapping, settings)
    from karastella_studio.segmenting import Segmenting

    win.segmenting = Segmenting(win, win.document, reg, win.editing, settings)
    # 歌詞表標出和切分規則不同的行：規則照 Studio 的切分設定
    win.document.table.model_.seg_rules_fn = win.segmenting.rules
    from karastella_studio.staking import Staking

    win.staking = Staking(win, win.document, reg, win.editing, win.tapping, win.segmenting)
    # 照假名編輯
    from karastella_studio.kana_edit import KanaEdit

    win.kana_edit = KanaEdit(win, win.document, reg, win.tapping, win.staking)
    from karastella_studio.textpanel import TextPanel

    win.textpanel = TextPanel(win, win.document, reg, win.editing, win.segmenting)
    from karastella_studio.textedit import TextEditing

    win.textedit = TextEditing(win, win.document, reg, win.editing, win.segmenting, win.transport)
    from karastella_studio.lineops import LineOps

    win.lineops = LineOps(win, win.document, reg, win.editing, win.segmenting)
    from karastella_studio.tracks import Tracks

    win.tracks = Tracks(win, win.document, reg, win.editing, win.segmenting)
    from karastella_studio.translation_panel import TranslationPanel

    win.translation_panel = TranslationPanel(win, win.document, reg, win.editing, win.segmenting)
    from karastella_studio.readings import Readings

    win.readings = Readings(win, win.document, reg, win.editing, win.segmenting)
    from karastella_studio.marks import Marks

    win.marks = Marks(win, win.document, reg, win.editing)
    from karastella_studio.interlude import Interlude

    win.interlude = Interlude(win, win.document, reg, win.editing, settings)
    win.interlude.changed.connect(lambda: win.preview.refresh())
    # 歌詞表的演唱者欄顯示空白行的間奏標記（PV-111 的後續）
    win.interlude.changed.connect(lambda: win.document.table.model_.marks_changed())
    from karastella_studio.panels import PropertiesPanel, ReadingPanel

    win.properties = PropertiesPanel(win, win.document, reg, win.editing, win.marks, win.transport)
    win.reading_panel = ReadingPanel(win, win.document, reg, win.editing, win.readings)
    from karastella_studio.metainfo import MetaInfo

    win.metainfo = MetaInfo(win, win.document, reg, win.editing, win.segmenting, settings)
    from karastella_studio.pluginsdlg import PluginsUI

    win.plugins_ui = PluginsUI(win, reg, plugins, settings)
    from karastella_studio.helpmenu import Help
    from karastella_studio.recent import Recent

    win.recent = Recent(win, win.document, win.menus.get("menu.file.recent"), settings)
    win.help = Help(win, reg)
    from karastella_studio.viewprefs import ViewPrefs

    win.viewprefs = ViewPrefs(
        win, win.document, reg, win.transport, settings, text_widgets=(win.textpanel.editor, win.translation_panel.table)
    )
    from karastella_studio.zoomfocus import ZoomFocus

    win.zoomfocus = ZoomFocus(win, reg)
    from karastella_studio.recognition import Recognition

    win.recognition = Recognition(win, win.document, reg, win.editing, settings)
    from karastella_studio.ranges import Ranges

    win.ranges = Ranges(win, win.document, reg, win.editing, win.segmenting)
    from karastella_studio.transform import Transforms

    win.transforms = Transforms(win, win.document, reg, win.editing, win.transport)
    from karastella_studio.clipboard import Clipboard
    from karastella_studio.finding import Finding

    win.clipboard = Clipboard(win, win.document, reg, win.editing, win.lineops, win.textedit, win.segmenting)
    from karastella_studio.timeclip import TimeClipboard

    win.timeclip = TimeClipboard(win, win.document, reg, win.editing, win.transport, win.segmenting)
    from karastella_studio.multisel import MultiSelect

    win.multisel = MultiSelect(win, win.document, reg, win.editing, win.tapping)
    win.finding = Finding(win, win.document, reg, win.editing, win.textedit, win.segmenting, win.transport)
    from karastella_studio.tidy import Tidying

    win.tidying = Tidying(win, win.document, reg, win.editing, win.transport, settings)
    from karastella_studio.autosave import Autosaver

    win.autosave = Autosaver(win, win.document, win.tapping, settings, logger)
    from karastella_studio.shortcuts import Shortcuts

    win.shortcuts = Shortcuts(win, reg, settings)
    from karastella_studio.workspaces import Workspaces

    win.workspaces = Workspaces(win, reg, settings)
    win.workspaces.apply_startup()
    from karastella_studio.options import Options

    win.options = Options(win, reg, settings)
    from karastella_studio.batch import Batch

    win.batch = Batch(win, reg, settings)
    from karastella_studio.metabatch import MetaBatch

    win.metabatch = MetaBatch(win, reg, settings)
    from karastella_studio.align import Align

    win.align = Align(win, reg, settings)
    from karastella_studio.profiles import Profiles

    win.profiles = Profiles(win, reg, settings)
    from karastella_studio.reading_table import ReadingTable

    win.reading_table = ReadingTable(win, reg, settings)
    from karastella_studio.auto_reading import AutoReading

    win.auto_reading = AutoReading(win, win.document, reg, win.editing, settings)
    # 多段選取回到一段：各模組照現在的選取重算自己的指令能不能用
    for module in (win.segmenting, win.lineops, win.tracks, win.readings, win.ranges, win.clipboard, win.timeclip, win.tidying, win.auto_reading):
        win.multisel.unlocked.connect(module.update_enabled)
    from karastella_studio.licenses import Licenses

    # 程式資料夾（授權清單等隨程式發佈的檔；main 設定，開發版是 target/studio/）
    win.program_dir = None
    win.licenses = Licenses(win, reg)
    # 啟動桌面歌詞（已在執行時打開它的控制面板；lyrics-ui §8）
    reg.action("tools.launchLyrics").triggered.connect(lambda: report_delivery(win, launch_lyrics_now()))
    from karastella_studio.messages import Messages

    # 和桌面歌詞之間的訊息（收的一方在 main 裝上通道）
    win.messages = Messages(win, settings)
    from karastella_studio.statusbar import StatusFields

    win.status_fields = StatusFields(win, reg, settings)
    from karastella_studio.reopen import Reopen

    win.reopen = Reopen(win, reg, settings)
    win._close_guard = close_guard(win, settings)
    win.installEventFilter(win._close_guard)
    from karastella_studio.context_menus import install as install_context_menus

    install_context_menus(win)
    win.statusBar().showMessage(translate("Studio", "核心 {0}").format(karastella.__version__))
    win.shortcuts.announce()
    win.resize(960, 600)
    return win


def offer_restart(win):
    """介面語言改了：問你要不要現在重新啟動（dialogs §9；PV-81）。重新啟動＝照平常的流程結束（有未存變更先問，
    按取消就不重開），結束完再用同一個 Python 與同樣的參數開一次，目前的檔一併帶過去。"""
    from PySide6.QtCore import Qt
    from PySide6.QtWidgets import QMessageBox

    box = QMessageBox(win)
    box.setTextFormat(Qt.TextFormat.PlainText)
    box.setIcon(QMessageBox.Icon.Question)
    box.setWindowTitle(translate("Studio", "介面語言"))
    box.setText(translate("Studio", "介面語言已變更，重新啟動 Studio 後生效。要立即重新啟動嗎？"))
    now = box.addButton(translate("Studio", "現在重新啟動(&R)"), QMessageBox.ButtonRole.AcceptRole)
    box.addButton(translate("Studio", "稍後(&L)"), QMessageBox.ButtonRole.RejectRole)
    box.setDefaultButton(now)
    box.exec()
    if box.clickedButton() is not now:
        return False
    session = getattr(getattr(win, "document", None), "session", None)
    path = getattr(session, "path", None) if session is not None else None
    win.restart_args = [str(path)] if path else []
    win.restart_requested = True
    if not win.close():
        # 你在「未儲存的變更」按了取消：不重開
        win.restart_requested = False
        return False
    return True


def relaunch(args):
    """結束之後重開自己（同一個 Python、同樣的直譯器參數與啟動檔，加上要開的檔）。"""
    import subprocess

    from karastella_qt import instance

    # 正式版：經自己的啟動程式重開（同一套清環境、`-I -B`、程式資料夾）
    if "studio" in instance.LAUNCHER:
        subprocess.Popen([str(instance.LAUNCHER["studio"]), *args], close_fds=True)
        return
    base = list(getattr(sys, "orig_argv", [sys.executable, *sys.argv]))
    # 原本命令列上的檔（不是 - 開頭的）換成這次要開的
    script = [base[0]]
    rest = base[1:]
    i = 0
    while i < len(rest) and rest[i].startswith("-"):
        script.append(rest[i])
        # -X utf8 這種帶值的參數
        if rest[i] in ("-X", "-W", "-c", "-m") and i + 1 < len(rest):
            script.append(rest[i + 1])
            i += 1
        i += 1
    if i < len(rest):
        script.append(rest[i])
    subprocess.Popen([*script, *args], close_fds=True)


# 主視窗在介面狀態裡記位置與大小的名字（settings §9.2；karastella_qt/winpos.py）
MAIN_WINDOW_KEY = "studio_main"


def close_guard(win, settings=None):
    """關視窗（結束）前：有未存變更先問，取消就不關（dialogs §3「未儲存的變更」）；真的要關時記下大小與位置。"""
    from PySide6.QtCore import QEvent, QObject

    class _Guard(QObject):
        def eventFilter(self, obj, e):
            if obj is win and e.type() == QEvent.Type.Close and getattr(win, "over", False):
                # 系統要登出、關閉程式，已經收尾了：未存的變更在自動存檔裡，不再問
                return False
            if obj is win and e.type() == QEvent.Type.Close and not (win.batch.confirm_quit() and win.metabatch.confirm_quit() and win.document.confirm_unsaved()):
                e.ignore()
                return True
            if obj is win and e.type() == QEvent.Type.Close:
                # 問過了（或沒有未存的變更）：先前的登出被擋下來過的話，照平常收尾
                win.autosave.keep = False
                if settings is not None:
                    from karastella_qt import winpos

                    winpos.remember(win, settings, MAIN_WINDOW_KEY)
            return False

    return _Guard(win)


def setup_workdir(win, settings):
    """狀態列的工作目錄、檔案 ▸ 工作目錄 的兩個指令、第一次啟動的選擇（dialogs §3）。"""
    from pathlib import Path

    from karastella_qt import plain, workdir
    from PySide6.QtCore import QTimer, QUrl
    from PySide6.QtGui import QDesktopServices
    from PySide6.QtWidgets import QLabel

    label = QLabel()
    label.setObjectName("status.workdir")
    win.statusBar().addPermanentWidget(label)
    status_fields = getattr(win, "status_fields", None)
    if status_fields is not None:
        status_fields.register("workdir", label)
    reg = win.commands

    def show_label():
        wd = win.workdir
        if wd.path is None:
            label.setText(translate("Studio", "工作目錄：未設定"))
            label.setToolTip(translate("Studio", "要寫檔的功能（存檔、匯出、自動存檔、記錄檔）先停用；從「檔案 ▸ 工作目錄 ▸ 變更…」設定。"))
        elif wd.usable and getattr(win.document.session, "outside_workdir", False):
            # 開的檔不在工作目錄裡（studio-ui §1.6、§1.7）
            label.setText(translate("Studio", "工作目錄：{0}／檔案唯讀").format(wd.path.name or str(wd.path)))
            label.setToolTip(plain.tip(f"{wd.path}\n" + translate("Studio", "目前的檔案不在工作目錄裡：以唯讀方式開啟，儲存時將另存至工作目錄。")))
        elif wd.usable:
            label.setText(translate("Studio", "工作目錄：{0}").format(wd.path.name or str(wd.path)))
            label.setToolTip(plain.tip(wd.path))
        else:
            label.setText(translate("Studio", "工作目錄：{0}（無法使用）").format(wd.path.name or str(wd.path)))
            label.setToolTip(plain.tip(f"{wd.path}\n{workdir.reason_text(wd.status)}"))

    def refresh():
        wd = workdir.current(settings) if settings is not None else workdir.Workdir(None, "unset")
        win.workdir = wd
        show_label()
        reg.action("file.workdir.open").setEnabled(wd.path is not None and wd.status != "missing")
        logger = getattr(win, "logger", None)
        if logger is not None:
            logger.reopen(settings, wd)
        reg.action("help.logs").setEnabled(logger is not None and logger.folder is not None)

    def open_folder():
        wd = win.workdir
        if wd.path is not None:
            QDesktopServices.openUrl(QUrl.fromLocalFile(str(wd.path)))

    def change():
        if settings is None:
            plain.warning(win, translate("Studio", "無法變更工作目錄"), translate("Studio", "找不到程式設定資料夾，無法記住工作目錄。"))
            return
        if not win.document.confirm_workdir_change():
            return
        start = win.workdir.path if win.workdir.path is not None else None

        def really(new):
            # 換到別的位置才問；選到同一個就照常
            return Path(new) == Path(start) or plain.confirm(
                win, translate("Workdir", "變更工作目錄"), workdir.change_text(start, new), translate("Workdir", "變更(&C)"), translate("Workdir", "取消")
            )

        at = start if start is None or Path(start).exists() else None
        if workdir.choose(win, settings, start=at, change=None if start is None else really) is not None:
            refresh()
            win.document.workdir_changed(win.workdir)
            from karastella_studio.messages import notify_lyrics

            notify_lyrics("workdir")

    def open_logs():
        folder = win.logger.folder
        if folder is not None:
            # 還沒寫過時資料夾可能還不存在：開工作目錄
            target = folder if Path(folder).is_dir() else Path(folder).parent
            QDesktopServices.openUrl(QUrl.fromLocalFile(str(target)))

    reg.action("help.logs").triggered.connect(open_logs)
    reg.action("file.workdir.open").triggered.connect(open_folder)
    reg.action("file.workdir.change").triggered.connect(change)
    win.document.sessionChanged.connect(show_label)
    win.document.saved.connect(show_label)
    refresh()
    if settings is not None and win.workdir.path is None:
        # 視窗出現之後才問（第一次啟動）
        def ask():
            if workdir.first_run(win, settings) is not None:
                refresh()

        QTimer.singleShot(0, ask)


def launch_lyrics_now():
    from karastella_studio.messages import launch_lyrics

    return launch_lyrics()


def report_delivery(win, result):
    """送給桌面歌詞的結果：失敗時寫明原因。"""
    from karastella_qt import instance

    if result in ("sent", "launched", "skipped"):
        if result == "launched":
            win.statusBar().showMessage(translate("Studio", "正在啟動桌面歌詞…"), 5000)
        return True
    if result == instance.RUNNING_NO_CHANNEL:
        win.statusBar().showMessage(translate("Studio", "桌面歌詞已在執行中；此平台尚無法從 Studio 將其顯示。"), 8000)
        return False
    win.statusBar().showMessage(translate("Studio", "無法啟動桌面歌詞（{0}）。").format(result), 8000)
    return False


def bring_to_front(win):
    if win.isMinimized():
        win.showNormal()
    win.raise_()
    win.activateWindow()


def main(argv=None, config_dir=None, i18n_dir=None, program_dir=None, extra_plugin_dirs=()):
    """`config_dir`：程式設定資料夾；None＝這台電腦的正式位置（settings §2）。`i18n_dir`：`karastella_<語言>.qm` 所在。
    `program_dir`：程式資料夾（外掛搜尋路徑的相對路徑以它為準）；`extra_plugin_dirs`：開發版另外加的外掛資料夾。

    啟動順序（design/dialogs §3.2）：先確認沒有已在執行的 Studio（有就把要求交給它並結束），
    才寫「執行中」記號——否則第二次啟動會把正在執行的那一個誤判成當機。
    """
    import karastella

    argv = sys.argv if argv is None else argv
    boot.prepare()
    app = boot.application(argv, APP_NAME, icon="studio")
    from karastella_qt import instance
    from karastella_qt.settings import Settings

    from karastella_studio import messages

    args = messages.parse_args(argv[1:])
    claim = instance.claim("studio", messages=messages.handoff(args))
    if claim.handed_off:
        return 0
    path = config_dir if config_dir is not None else Settings.default_path()
    settings = Settings(path, default_location=config_dir is None) if path is not None else None
    instance.CONFIG_DIR = settings.path if settings is not None else None
    run = settings.start_running("studio", karastella.__version__) if settings else None
    app.settings = settings
    from karastella_qt import i18n

    language = i18n.install(app, i18n.resolve(settings.load().get("general.ui_language") if settings else None), i18n_dir)

    from karastella_qt.logs import Logger

    status = []
    logger = Logger("studio", on_failed=lambda detail: status and status[0].showMessage(translate("Studio", "無法寫入記錄檔：{0}").format(detail)))
    from karastella_qt import plugins as plugin_loader

    plugins, plugin_problem = plugin_loader.load(settings, program_dir, extra_plugin_dirs, path)
    win = build_main_window(path, logger, plugins, settings)
    win.program_dir = program_dir
    from karastella_studio import links

    if links.available(program_dir):
        # 工具 ▸ 修復捷徑…：只在正式版（有程式資料夾）的 Windows
        win.commands.register(Command("tools.repairShortcuts"))
        tools = win.menus["menu.tools"]
        acts = tools.actions()
        reset = win.commands.action("tools.resetReminders")
        i = acts.index(reset) if reset in acts else len(acts)
        # 放在「啟動桌面歌詞」後面、分隔線前面（照目錄的位置）
        before = acts[i - 1] if 0 < i <= len(acts) and acts[i - 1].isSeparator() else (acts[i] if i < len(acts) else None)
        tools.insertAction(before, win.commands.action("tools.repairShortcuts"))
        win.links = links.Links(win, win.commands, program_dir)
    from karastella_qt import usage

    win.usage = usage.install("studio", app, settings, win.commands, logger, karastella.__version__)
    status.append(win.statusBar())
    win.messages.language = i18n.resolve(settings.load().get("general.ui_language") if settings else None)
    if claim.server is not None:
        # 有未存變更時先詢問（open_path 裡）；訊息的種類見 messages.py
        win.instance = win.messages.install(claim.server)
    setup_workdir(win, settings)
    if settings is not None:
        # 設定檔讀進來時的診斷（壞檔、不認得的鍵…）寫進記錄檔
        for d in settings.load().diagnostics:
            win.logger.write(d)
    if plugin_problem is not None:
        logger.event("warning", "plugin.load_failed", plugin_problem, plugin="")
        win.statusBar().showMessage(translate("Studio", "擴充外掛無法使用，僅可開啟內建的格式：{0}").format(plugin_problem))
    if language.missing:
        win.statusBar().showMessage(translate("Studio", "找不到部分翻譯檔（{0}）：這些文字將以原文顯示。").format(", ".join(language.missing)))
    # 改名後的設定搬移（docs/design/branding.md §4）：提示一次（當機與設定不能寫的提示更重要，排在後面蓋過）
    notice = settings.migration_notice() if settings is not None else None
    if notice:
        win.statusBar().showMessage(notice)
    crashed = run is not None and run.detectable and not run.clean
    if run is None or not run.detectable:
        win.statusBar().showMessage(translate("Studio", "無法寫入程式設定資料夾：本次無法偵測當機。"))
    elif crashed:
        win.statusBar().showMessage(translate("Studio", "上次未正常結束。"))
    # 暫時的進階開關（settings §8.16）：要在開任何專案檔之前
    if settings is not None and settings.temporary_switches(crashed).startswith("expired"):
        win.statusBar().showMessage(translate("Studio", "「不檢查原始歌詞檔的合計大小」已自動關閉，專案檔的大小上限恢復正常。"))

    def cleanup():
        win.over = True
        win.autosave.shutdown()
        win.transport.close()
        win.logger.close()
        if getattr(win, "instance", None) is not None:
            win.instance.close()
        # 登出、關機時還有未存的變更：「執行中」的記號留著，下次啟動時照「上次未正常結束」列出來
        if settings is not None and run is not None and run.detectable and not win.autosave.keep:
            settings.finish_running("studio")

    app.aboutToQuit.connect(cleanup)
    # 登出、關機：系統不關視窗，問完就結束行程（參數是工作階段的管理員，這裡用不到）
    app.commitDataRequest.connect(lambda _manager: win.autosave.keep_for_next_time())
    if settings is not None:
        # 照上次關掉時的大小與位置；那個螢幕不在了時照系統的預設
        from karastella_qt import winpos

        winpos.restore(win, settings, MAIN_WINDOW_KEY)
    win.show()
    from PySide6.QtCore import QTimer

    from karastella_studio import autosave

    def after_shown():
        # 崩潰後復原：上次留下的自動存檔先列出來（dialogs §3.2）；之後才開從檔案總管交來的檔
        autosave.offer(win, settings, crashed)
        # 上次寫到一半就中斷留下的暫存檔：在背景清
        if settings is not None:
            import os

            wd = getattr(win, "workdir", None)
            settings.sweep_temps(wd.path if wd is not None and wd.usable else None, sorted({os.path.dirname(p) for p in win.recent.paths()}))
        # 從檔案總管開檔、桌面歌詞要求的（第一個執行個體；之後的由單一執行個體交過來）
        win.messages.handle_args(args)

    QTimer.singleShot(0, after_shown)
    code = app.exec()
    if getattr(win, "restart_requested", False):
        # 介面語言改了、你選了現在重新啟動：清理（單一執行個體的名稱已放出）之後才開新的
        relaunch(getattr(win, "restart_args", []))
    return code

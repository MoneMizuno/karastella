"""完整的選單目錄（design/studio-ui §2.2）。

- 三語「最終完整選單」的文字與助記符一次定完：之後加進選單的指令照這份，不改已經用慣的鍵。
  日文、英文在 `apps/i18n/ui_<語言>.ts`（情境 `Menu`，區分註記＝指令 ID，同一段原文在不同選單可以各自翻）。
- 畫面只放已登錄的指令（還沒做的不出現，§6.4）；`tools/check_i18n.py` 對整份目錄檢查三語的助記符不重複。
- `dynamic=True` 的子選單內容由程式填（最近開啟、軌、演唱者、裝置…）：那些項目不設助記符，外部文字的 `&` 寫成 `&&`
  （studio-ui §3.3）。
- 剪下、複製、貼上、全選在 macOS 要用 Qt 自己的翻譯、不帶助記符（studio-ui §2.3）：等有 macOS 再做（未驗）。
"""

from dataclasses import dataclass

SEPARATOR = None


@dataclass(frozen=True)
class Item:
    id: str
    text: str


@dataclass(frozen=True)
class Menu:
    id: str
    text: str
    children: tuple
    dynamic: bool = False


def catalog(translate):
    """選單列的八個選單（含還沒做的指令）。`translate` 是 `QCoreApplication.translate`（檢查時換成替身）。"""
    return (
        Menu("menu.file", translate("Menu", "檔案(&F)", "menu.file"), (
            Item("file.new", translate("Menu", "新增專案(&N)", "file.new")),
            Item("file.open", translate("Menu", "開啟…(&O)", "file.open")),
            Menu("menu.file.recent", translate("Menu", "最近開啟(&R)", "menu.file.recent"), (), dynamic=True),
            Menu("menu.file.reopenAs", translate("Menu", "以指定方式重新開啟(&D)", "menu.file.reopenAs"), (
                Item("file.reopenAs.encoding", translate("Menu", "指定編碼…(&E)", "file.reopenAs.encoding")),
                Item("file.reopenAs.format", translate("Menu", "指定格式…(&F)", "file.reopenAs.format")),
            )),
            SEPARATOR,
            Item("file.loadAudio", translate("Menu", "載入音訊…(&U)", "file.loadAudio")),
            Item("file.relinkAudio", translate("Menu", "重新定位音訊…(&L)", "file.relinkAudio")),
            SEPARATOR,
            Menu("menu.file.workdir", translate("Menu", "工作目錄(&W)", "menu.file.workdir"), (
                Item("file.workdir.open", translate("Menu", "開啟資料夾(&O)", "file.workdir.open")),
                Item("file.workdir.change", translate("Menu", "變更…(&C)", "file.workdir.change")),
            )),
            SEPARATOR,
            Item("file.close", translate("Menu", "關閉(&C)", "file.close")),
            Item("file.save", translate("Menu", "儲存專案(&S)", "file.save")),
            Item("file.saveAs", translate("Menu", "另存專案…(&A)", "file.saveAs")),
            SEPARATOR,
            Item("file.quickExport", translate("Menu", "匯出(&E)", "file.quickExport")),
            Item("file.export", translate("Menu", "匯出副本…(&P)", "file.export")),
            Item("file.outputSettings", translate("Menu", "輸出設定…(&T)", "file.outputSettings")),
            SEPARATOR,
            Item("file.quit", translate("Menu", "結束(&X)", "file.quit")),
        )),
        Menu("menu.edit", translate("Menu", "編輯(&E)", "menu.edit"), (
            Item("edit.undo", translate("Menu", "復原(&U)", "edit.undo")),
            Item("edit.redo", translate("Menu", "重做(&R)", "edit.redo")),
            SEPARATOR,
            Item("edit.cut", translate("Menu", "剪下(&T)", "edit.cut")),
            Item("edit.copy", translate("Menu", "複製(&C)", "edit.copy")),
            Item("edit.paste", translate("Menu", "貼上(&P)", "edit.paste")),
            Item("edit.copyTimes", translate("Menu", "複製時間(&M)", "edit.copyTimes")),
            Item("edit.pasteTimes", translate("Menu", "特殊貼上（只貼時間）…(&S)", "edit.pasteTimes")),
            Item("edit.delete", translate("Menu", "刪除(&L)", "edit.delete")),
            SEPARATOR,
            Item("edit.selectAll", translate("Menu", "全選(&A)", "edit.selectAll")),
            Item("edit.selectLine", translate("Menu", "選取整行(&I)", "edit.selectLine")),
            SEPARATOR,
            Item("edit.find", translate("Menu", "尋找…(&F)", "edit.find")),
            Item("edit.findNext", translate("Menu", "找下一個(&N)", "edit.findNext")),
            Item("edit.findPrev", translate("Menu", "找上一個(&V)", "edit.findPrev")),
            Item("edit.replace", translate("Menu", "取代…(&H)", "edit.replace")),
            Item("edit.goto", translate("Menu", "移至…(&G)", "edit.goto")),
        )),
        Menu("menu.view", translate("Menu", "檢視(&V)", "menu.view"), (
            Menu("menu.view.panel", translate("Menu", "面板(&P)", "menu.view.panel"), (
                Item("view.panel.timeline", translate("Menu", "時間軸(&T)", "view.panel.timeline")),
                Item("view.panel.properties", translate("Menu", "屬性(&R)", "view.panel.properties")),
                Item("view.panel.preview", translate("Menu", "即時預覽(&V)", "view.panel.preview")),
                Item("view.panel.validation", translate("Menu", "驗證(&D)", "view.panel.validation")),
                Item("view.panel.text", translate("Menu", "文字(&X)", "view.panel.text")),
                Item("view.panel.reading", translate("Menu", "讀音(&Y)", "view.panel.reading")),
                Item("view.panel.translation", translate("Menu", "翻譯(&N)", "view.panel.translation")),
                Item("view.panel.tapPad", translate("Menu", "打點區(&K)", "view.panel.tapPad")),
            )),
            Menu("menu.view.workspace", translate("Menu", "工作區(&W)", "menu.view.workspace"), (
                Item("view.workspace.text", translate("Menu", "文字整備(&1)", "view.workspace.text")),
                Item("view.workspace.tap", translate("Menu", "打點(&2)", "view.workspace.tap")),
                Item("view.workspace.proof", translate("Menu", "校對(&3)", "view.workspace.proof")),
                SEPARATOR,
                Item("view.workspace.save", translate("Menu", "另存目前配置…(&S)", "view.workspace.save")),
                Item("view.workspace.manage", translate("Menu", "管理…(&M)", "view.workspace.manage")),
                Item("view.workspace.reset", translate("Menu", "重設目前工作區(&R)", "view.workspace.reset")),
            ), dynamic=True),
            SEPARATOR,
            Menu("menu.view.appearance", translate("Menu", "外觀(&A)", "menu.view.appearance"), (
                Item("view.appearance.system", translate("Menu", "跟隨系統(&S)", "view.appearance.system")),
                Item("view.appearance.light", translate("Menu", "淺色(&L)", "view.appearance.light")),
                Item("view.appearance.dark", translate("Menu", "深色(&D)", "view.appearance.dark")),
            )),
            Menu("menu.view.zoom", translate("Menu", "縮放（跟著焦點）(&O)", "menu.view.zoom"), (
                Item("view.zoom.in", translate("Menu", "放大(&I)", "view.zoom.in")),
                Item("view.zoom.out", translate("Menu", "縮小(&O)", "view.zoom.out")),
                Item("view.zoom.reset", translate("Menu", "重設(&R)", "view.zoom.reset")),
            )),
            Menu("menu.view.textSize", translate("Menu", "文字大小(&Z)", "menu.view.textSize"), (
                Item("view.textSize.in", translate("Menu", "放大(&I)", "view.textSize.in")),
                Item("view.textSize.out", translate("Menu", "縮小(&O)", "view.textSize.out")),
                Item("view.textSize.reset", translate("Menu", "重設(&R)", "view.textSize.reset")),
            )),
            Menu("menu.view.reading", translate("Menu", "讀音顯示(&R)", "menu.view.reading"), (
                Item("view.reading.none", translate("Menu", "不顯示(&N)", "view.reading.none")),
                Item("view.reading.ruby", translate("Menu", "ルビ(&R)", "view.reading.ruby")),
                Item("view.reading.twoLine", translate("Menu", "雙行對照(&D)", "view.reading.twoLine")),
            )),
            Menu("menu.view.translation", translate("Menu", "顯示翻譯軌(&T)", "menu.view.translation"), (), dynamic=True),
            Menu("menu.view.simultaneous", translate("Menu", "顯示同時歌詞軌(&H)", "menu.view.simultaneous"), (), dynamic=True),
            Menu("menu.view.sheetColumns", translate("Menu", "歌詞表欄位(&C)", "menu.view.sheetColumns"), (
                Item("view.sheetColumns.lineTime", translate("Menu", "行頭時間(&T)", "view.sheetColumns.lineTime")),
                Item("view.sheetColumns.singer", translate("Menu", "演唱者(&S)", "view.sheetColumns.singer")),
            )),
            Item("view.whitespace", translate("Menu", "空白可視化(&B)", "view.whitespace")),
            Item("view.sourceMode", translate("Menu", "原始碼模式(&E)", "view.sourceMode")),
            SEPARATOR,
            Menu("menu.view.timeline", translate("Menu", "時間軸(&M)", "menu.view.timeline"), (
                Item("view.timeline.in", translate("Menu", "放大(&I)", "view.timeline.in")),
                Item("view.timeline.out", translate("Menu", "縮小(&O)", "view.timeline.out")),
                Item("view.timeline.fit", translate("Menu", "整首符合視窗(&F)", "view.timeline.fit")),
                Item("view.timeline.zoomSelection", translate("Menu", "放大至選取範圍(&S)", "view.timeline.zoomSelection")),
                SEPARATOR,
                Menu("menu.view.timeline.scroll", translate("Menu", "捲動(&R)", "menu.view.timeline.scroll"), (
                    Item("view.timeline.scroll.left", translate("Menu", "向左捲(&L)", "view.timeline.scroll.left")),
                    Item("view.timeline.scroll.right", translate("Menu", "向右捲(&R)", "view.timeline.scroll.right")),
                    Item("view.timeline.scroll.pageLeft", translate("Menu", "向左一頁(&P)", "view.timeline.scroll.pageLeft")),
                    Item("view.timeline.scroll.pageRight", translate("Menu", "向右一頁(&N)", "view.timeline.scroll.pageRight")),
                    Item("view.timeline.scroll.start", translate("Menu", "到開頭(&H)", "view.timeline.scroll.start")),
                    Item("view.timeline.scroll.end", translate("Menu", "到結尾(&E)", "view.timeline.scroll.end")),
                )),
                Menu("menu.view.timeline.follow", translate("Menu", "跟隨播放頭(&L)", "menu.view.timeline.follow"), (
                    Item("view.timeline.follow.page", translate("Menu", "翻頁(&P)", "view.timeline.follow.page")),
                    Item("view.timeline.follow.center", translate("Menu", "置中(&C)", "view.timeline.follow.center")),
                    Item("view.timeline.follow.off", translate("Menu", "不跟隨(&N)", "view.timeline.follow.off")),
                )),
                Menu("menu.view.timeline.lanes", translate("Menu", "顯示軌道(&K)", "menu.view.timeline.lanes"), (
                    Item("view.timeline.lanes.reading", translate("Menu", "讀音(&R)", "view.timeline.lanes.reading")),
                    Item("view.timeline.lanes.simultaneous", translate("Menu", "同時歌詞(&C)", "view.timeline.lanes.simultaneous")),
                    Item("view.timeline.lanes.translation", translate("Menu", "翻譯(&T)", "view.timeline.lanes.translation")),
                )),
                Menu("menu.view.timeline.snap", translate("Menu", "吸附(&N)", "menu.view.timeline.snap"), (
                    Item("view.timeline.snap.zeroCrossing", translate("Menu", "波形零交越(&Z)", "view.timeline.snap.zeroCrossing")),
                    Item("view.timeline.snap.beat", translate("Menu", "節拍（選配）(&B)", "view.timeline.snap.beat")),
                )),
            )),
            Menu("menu.view.timeFormat", translate("Menu", "時間格式(&I)", "menu.view.timeFormat"), (
                Item("view.timeFormat.mmss", translate("Menu", "mm:ss.mmm(&M)", "view.timeFormat.mmss")),
                Item("view.timeFormat.seconds", translate("Menu", "秒數(&S)", "view.timeFormat.seconds")),
            )),
            Menu("menu.view.preview", translate("Menu", "即時預覽(&V)", "menu.view.preview"), (
                Menu("menu.view.preview.style", translate("Menu", "預覽樣式(&S)", "menu.view.preview.style"), (
                    Item("view.preview.style.ktv", translate("Menu", "透明 KTV(&K)", "view.preview.style.ktv")),
                    Item("view.preview.style.window", translate("Menu", "視窗樣式(&W)", "view.preview.style.window")),
                )),
                Item("view.preview.translation", translate("Menu", "顯示翻譯(&T)", "view.preview.translation")),
                Menu("menu.view.preview.position", translate("Menu", "預覽位置(&L)", "menu.view.preview.position"), (
                    Item("view.preview.position.right", translate("Menu", "右側(&R)", "view.preview.position.right")),
                    Item("view.preview.position.top", translate("Menu", "上方(&T)", "view.preview.position.top")),
                    Item("view.preview.position.hidden", translate("Menu", "收起(&H)", "view.preview.position.hidden")),
                )),
                Menu("menu.view.preview.look", translate("Menu", "外觀(&A)", "menu.view.preview.look"), (
                    Item("view.preview.look.follow", translate("Menu", "跟隨桌面歌詞(&F)", "view.preview.look.follow")),
                    Item("view.preview.look.custom", translate("Menu", "獨立設定(&I)", "view.preview.look.custom")),
                    Item("view.preview.look.compact", translate("Menu", "精簡條（目前這一行與下一行）(&C)", "view.preview.look.compact")),
                    SEPARATOR,
                    Item("view.preview.look.copy", translate("Menu", "從桌面歌詞複製外觀(&Y)", "view.preview.look.copy")),
                    # 獨立外觀的編輯畫面（studio-ergonomics §5.1）
                    Item("view.preview.look.edit", translate("Menu", "編輯獨立外觀…(&E)", "view.preview.look.edit")),
                )),
                Menu("menu.view.preview.fontSize", translate("Menu", "字級(&Z)", "menu.view.preview.fontSize"), (
                    Item("view.preview.size.fit", translate("Menu", "符合預覽框(&F)", "view.preview.size.fit")),
                    Item("view.preview.size.fixed", translate("Menu", "固定比例(&X)", "view.preview.size.fixed")),
                    Item("view.preview.size.overlay", translate("Menu", "和桌面歌詞同大(&D)", "view.preview.size.overlay")),
                    SEPARATOR,
                    Item("view.preview.fontSize.in", translate("Menu", "放大(&I)", "view.preview.fontSize.in")),
                    Item("view.preview.fontSize.out", translate("Menu", "縮小(&O)", "view.preview.fontSize.out")),
                    Item("view.preview.fontSize.reset", translate("Menu", "重設(&R)", "view.preview.fontSize.reset")),
                )),
                SEPARATOR,
                Item("view.preview.settings", translate("Menu", "預覽設定…(&P)", "view.preview.settings")),
            )),
            Menu("menu.view.statusFields", translate("Menu", "狀態列欄位(&S)", "menu.view.statusFields"), (), dynamic=True),
            SEPARATOR,
            Item("view.fullScreen", translate("Menu", "全螢幕(&U)", "view.fullScreen")),
        )),
        Menu("menu.lyrics", translate("Menu", "歌詞(&L)", "menu.lyrics"), (
            Item("lyric.editLine", translate("Menu", "編輯此行文字(&E)", "lyric.editLine")),
            Menu("menu.lyric.insertLine", translate("Menu", "插入行(&I)", "menu.lyric.insertLine"), (
                Item("lyric.insertLine.above", translate("Menu", "在上方(&A)", "lyric.insertLine.above")),
                Item("lyric.insertLine.below", translate("Menu", "在下方(&B)", "lyric.insertLine.below")),
            )),
            Item("lyric.splitLine", translate("Menu", "分割行(&S)", "lyric.splitLine")),
            Item("lyric.joinLine", translate("Menu", "與下一行合併(&J)", "lyric.joinLine")),
            Item("lyric.deleteLine", translate("Menu", "刪除行(&D)", "lyric.deleteLine")),
            SEPARATOR,
            Item("lyric.pairTo", translate("Menu", "配對到行…(&L)", "lyric.pairTo")),
            Menu("menu.lyric.moveToTrack", translate("Menu", "移到軌(&O)", "menu.lyric.moveToTrack"), (
                Item("lyric.moveToTrack.new", translate("Menu", "新的軌…(&N)", "lyric.moveToTrack.new")),
            ), dynamic=True),
            SEPARATOR,
            Menu("menu.lyric.seg", translate("Menu", "切分(&G)", "menu.lyric.seg"), (
                Item("lyric.seg.merge", translate("Menu", "合併單位(&M)", "lyric.seg.merge")),
                Item("lyric.seg.mergePrev", translate("Menu", "與前一單位合併(&P)", "lyric.seg.mergePrev")),
                Item("lyric.seg.split", translate("Menu", "分割單位…(&S)", "lyric.seg.split")),
                SEPARATOR,
                Item("lyric.seg.resegLine", translate("Menu", "依規則重切本行…(&L)", "lyric.seg.resegLine")),
                Item("lyric.seg.resegAll", translate("Menu", "依規則重切全曲…(&A)", "lyric.seg.resegAll")),
                Item("lyric.seg.kanaMerge", translate("Menu", "合併 ん 與拉長的母音…(&N)", "lyric.seg.kanaMerge")),
                Item("lyric.seg.rules", translate("Menu", "切分規則設定…(&R)", "lyric.seg.rules")),
            )),
            Menu("menu.lyric.reading", translate("Menu", "讀音(&R)", "menu.lyric.reading"), (
                Item("lyric.reading.ruby", translate("Menu", "輸入ルビ…(&R)", "lyric.reading.ruby")),
                Item("lyric.reading.twoLine", translate("Menu", "輸入整行假名（雙行）…(&D)", "lyric.reading.twoLine")),
                Item("lyric.reading.autoAlign", translate("Menu", "自動對齊假名(&A)", "lyric.reading.autoAlign")),
                Item("lyric.reading.auto", translate("Menu", "自動推測讀音…(&G)", "lyric.reading.auto")),
                SEPARATOR,
                Item("lyric.reading.toggleDisplay", translate("Menu", "ルビ ↔ 雙行轉換(&C)", "lyric.reading.toggleDisplay")),
                Item("lyric.reading.kanaTiming", translate("Menu", "假名行時間：共用主行 ↔ 獨立(&T)", "lyric.reading.kanaTiming")),
                Item("lyric.reading.clearTimes", translate("Menu", "清除讀音的時間…(&E)", "lyric.reading.clearTimes")),
                SEPARATOR,
                Item("lyric.reading.import", translate("Menu", "從全假名文字檔匯入…(&I)", "lyric.reading.import")),
                Item("lyric.reading.table", translate("Menu", "我的讀音表…(&M)", "lyric.reading.table")),
            )),
            Menu("menu.lyric.track", translate("Menu", "軌(&K)", "menu.lyric.track"), (
                Item("lyric.track.addTranslation", translate("Menu", "新增翻譯軌…(&A)", "lyric.track.addTranslation")),
                Item("lyric.track.addRomanization", translate("Menu", "新增羅馬字軌…(&R)", "lyric.track.addRomanization")),
                Item("lyric.track.addSimultaneous", translate("Menu", "新增同時歌詞軌…(&C)", "lyric.track.addSimultaneous")),
                SEPARATOR,
                Item("lyric.track.settings", translate("Menu", "軌設定…(&S)", "lyric.track.settings")),
                Item("lyric.track.delete", translate("Menu", "刪除目前軌…(&D)", "lyric.track.delete")),
                Item("lyric.track.realign", translate("Menu", "重新對齊到行…(&L)", "lyric.track.realign")),
                Item("lyric.track.followMain", translate("Menu", "翻譯行的時間依主行…(&F)", "lyric.track.followMain")),
            )),
            Menu("menu.lyric.mark", translate("Menu", "標註(&N)", "menu.lyric.mark"), (
                Menu("menu.lyric.mark.singer", translate("Menu", "演唱者(&S)", "menu.lyric.mark.singer"), (
                    Item("lyric.mark.singer.none", translate("Menu", "無(&O)", "lyric.mark.singer.none")),
                    Item("lyric.mark.singer.manage", translate("Menu", "管理演唱者…(&M)", "lyric.mark.singer.manage")),
                ), dynamic=True),
                Menu("menu.lyric.mark.part", translate("Menu", "聲部(&P)", "menu.lyric.mark.part"), (
                    Item("lyric.mark.part.lead", translate("Menu", "主唱(&L)", "lyric.mark.part.lead")),
                    Item("lyric.mark.part.backing", translate("Menu", "伴唱(&B)", "lyric.mark.part.backing")),
                    Item("lyric.mark.part.adlib", translate("Menu", "即興(&A)", "lyric.mark.part.adlib")),
                    Item("lyric.mark.part.chorus", translate("Menu", "合唱(&C)", "lyric.mark.part.chorus")),
                    Item("lyric.mark.part.none", translate("Menu", "無(&N)", "lyric.mark.part.none")),
                )),
                Item("lyric.mark.emphasis", translate("Menu", "強調(&E)", "lyric.mark.emphasis")),
                Item("lyric.mark.ending", translate("Menu", "結尾標記(&F)", "lyric.mark.ending")),
                Item("lyric.mark.info", translate("Menu", "資訊行(&I)", "lyric.mark.info")),
                SEPARATOR,
                Menu("menu.lyric.mark.interlude", translate("Menu", "間奏(&T)", "menu.lyric.mark.interlude"), (
                    Item("lyric.mark.interlude.auto", translate("Menu", "自動判斷(&A)", "lyric.mark.interlude.auto")),
                    Item("lyric.mark.interlude.yes", translate("Menu", "是間奏(&Y)", "lyric.mark.interlude.yes")),
                    Item("lyric.mark.interlude.no", translate("Menu", "不是間奏(&N)", "lyric.mark.interlude.no")),
                    SEPARATOR,
                    Menu("menu.lyric.mark.interludeGap", translate("Menu", "這首的間奏門檻(&G)", "menu.lyric.mark.interludeGap"), (
                        Item("lyric.mark.interludeGap.default", translate("Menu", "依設定(&D)", "lyric.mark.interludeGap.default")),
                        Item("lyric.mark.interludeGap.3", translate("Menu", "3 秒(&3)", "lyric.mark.interludeGap.3")),
                        Item("lyric.mark.interludeGap.5", translate("Menu", "5 秒(&5)", "lyric.mark.interludeGap.5")),
                        Item("lyric.mark.interludeGap.8", translate("Menu", "8 秒(&8)", "lyric.mark.interludeGap.8")),
                        Item("lyric.mark.interludeGap.10", translate("Menu", "10 秒(&0)", "lyric.mark.interludeGap.10")),
                        Item("lyric.mark.interludeGap.15", translate("Menu", "15 秒(&L)", "lyric.mark.interludeGap.15")),
                        Item("lyric.mark.interludeGap.20", translate("Menu", "20 秒(&2)", "lyric.mark.interludeGap.20")),
                    )),
                )),
            )),
            SEPARATOR,
            Item("lyric.applyText", translate("Menu", "套用文字面板的變更…(&X)", "lyric.applyText")),
            Item("lyric.discardText", translate("Menu", "捨棄文字面板的變更(&V)", "lyric.discardText")),
            SEPARATOR,
            Menu("menu.lyric.meta", translate("Menu", "曲目資訊(&M)", "menu.lyric.meta"), (
                Item("lyric.meta.edit", translate("Menu", "編輯曲目資訊…(&E)", "lyric.meta.edit")),
                Item("lyric.meta.syncTitle", translate("Menu", "同步 [ti] 與顯示標題…(&T)", "lyric.meta.syncTitle")),
                Item("lyric.meta.fillArtistAlbum", translate("Menu", "由資訊區塊補齊 ar／al…(&A)", "lyric.meta.fillArtistAlbum")),
                Item("lyric.meta.clearLegacy", translate("Menu", "清除舊檔標記…(&K)", "lyric.meta.clearLegacy")),
            )),
        )),
        Menu("menu.playback", translate("Menu", "播放(&P)", "menu.playback"), (
            Item("play.toggle", translate("Menu", "播放／暫停(&P)", "play.toggle")),
            Item("play.stop", translate("Menu", "停止(&S)", "play.stop")),
            Item("play.selection", translate("Menu", "播放選取範圍(&A)", "play.selection")),
            SEPARATOR,
            Item("play.back", translate("Menu", "倒退(&B)", "play.back")),
            Item("play.forward", translate("Menu", "前進(&F)", "play.forward")),
            Item("play.home", translate("Menu", "移至開頭(&H)", "play.home")),
            Item("play.toSelection", translate("Menu", "播放頭移到選取處(&G)", "play.toSelection")),
            SEPARATOR,
            Menu("menu.play.speed", translate("Menu", "速度(&D)", "menu.play.speed"), (
                Item("play.speed.050", translate("Menu", "0.5×(&1)", "play.speed.050")),
                Item("play.speed.075", translate("Menu", "0.75×(&2)", "play.speed.075")),
                Item("play.speed.100", translate("Menu", "1.0×(&3)", "play.speed.100")),
                Item("play.speed.125", translate("Menu", "1.25×(&4)", "play.speed.125")),
                Item("play.speed.150", translate("Menu", "1.5×(&5)", "play.speed.150")),
                SEPARATOR,
                Item("play.speed.custom", translate("Menu", "自訂…(&C)", "play.speed.custom")),
            )),
            Menu("menu.play.loop", translate("Menu", "A-B 循環(&L)", "menu.play.loop"), (
                Item("play.loop.enable", translate("Menu", "啟用循環(&E)", "play.loop.enable")),
                SEPARATOR,
                Item("play.loop.setA", translate("Menu", "設定 A 點(&A)", "play.loop.setA")),
                Item("play.loop.setB", translate("Menu", "設定 B 點(&B)", "play.loop.setB")),
                Item("play.loop.selection", translate("Menu", "循環選取範圍(&S)", "play.loop.selection")),
                Item("play.loop.line", translate("Menu", "循環目前行(&C)", "play.loop.line")),
                SEPARATOR,
                Item("play.loop.clear", translate("Menu", "清除循環(&X)", "play.loop.clear")),
            )),
            SEPARATOR,
            Menu("menu.play.volume", translate("Menu", "音量(&V)", "menu.play.volume"), (
                Item("play.volume.up", translate("Menu", "增大(&U)", "play.volume.up")),
                Item("play.volume.down", translate("Menu", "減小(&D)", "play.volume.down")),
                Item("play.volume.mute", translate("Menu", "靜音(&M)", "play.volume.mute")),
            )),
            Menu("menu.play.device", translate("Menu", "輸出裝置(&O)", "menu.play.device"), (), dynamic=True),
            Item("play.calibrate", translate("Menu", "延遲校正…(&K)", "play.calibrate")),
            Item("play.click", translate("Menu", "混入點擊音(&M)", "play.click")),
        )),
        Menu("menu.timing", translate("Menu", "時間標籤(&T)", "menu.timing"), (
            Item("tag.tapMode", translate("Menu", "打點模式(&M)", "tag.tapMode")),
            Item("tag.stakeMode", translate("Menu", "打樁模式（先打樁再蓋）(&K)", "tag.stakeMode")),
            Item("tag.quickTap", translate("Menu", "快速打點（全螢幕）(&V)", "tag.quickTap")),
            Menu("menu.tag.kanaEdit", translate("Menu", "依假名編輯(&R)", "menu.tag.kanaEdit"), (
                Item("tag.kanaEdit.stakeFirst", translate("Menu", "先打樁再蓋(&S)", "tag.kanaEdit.stakeFirst")),
                Item("tag.kanaEdit.cutWhileTapping", translate("Menu", "邊打樁邊蓋(&T)", "tag.kanaEdit.cutWhileTapping")),
            )),
            Menu("menu.tag.target", translate("Menu", "打點對象(&G)", "menu.tag.target"), (
                Item("tag.target.line", translate("Menu", "行頭（第 1 段）(&L)", "tag.target.line")),
                Item("tag.target.word", translate("Menu", "逐字（第 2 段）(&W)", "tag.target.word")),
                Item("tag.target.reading", translate("Menu", "讀音行（目前行的假名行時間獨立時）(&R)", "tag.target.reading")),
                Item("tag.target.kana", translate("Menu", "假名（依全假名打點）(&K)", "tag.target.kana")),
                Item("tag.target.stake", translate("Menu", "樁＝打樁模式（先打樁再蓋）(&S)", "tag.target.stake")),
            )),
            Item("tag.stamp", translate("Menu", "打點（蓋章）(&S)", "tag.stamp")),
            Item("tag.setToPlayhead", translate("Menu", "設為播放頭位置(&H)", "tag.setToPlayhead")),
            SEPARATOR,
            Item("tag.prevUnit", translate("Menu", "上一個單位(&P)", "tag.prevUnit")),
            Item("tag.nextUnit", translate("Menu", "下一個單位(&N)", "tag.nextUnit")),
            Item("tag.prevLine", translate("Menu", "上一行(&U)", "tag.prevLine")),
            Item("tag.nextLine", translate("Menu", "下一行(&D)", "tag.nextLine")),
            Item("tag.firstLine", translate("Menu", "第一行(&I)", "tag.firstLine")),
            Item("tag.lastLine", translate("Menu", "最後一行(&W)", "tag.lastLine")),
            SEPARATOR,
            Menu("menu.tag.nudge", translate("Menu", "微調(&J)", "menu.tag.nudge"), (
                Item("tag.nudge.plus50", translate("Menu", "+50 ms(&1)", "tag.nudge.plus50")),
                Item("tag.nudge.minus50", translate("Menu", "−50 ms(&2)", "tag.nudge.minus50")),
                Item("tag.nudge.plus100", translate("Menu", "+100 ms(&3)", "tag.nudge.plus100")),
                Item("tag.nudge.minus100", translate("Menu", "−100 ms(&4)", "tag.nudge.minus100")),
                Item("tag.nudge.plus10", translate("Menu", "+10 ms(&5)", "tag.nudge.plus10")),
                Item("tag.nudge.minus10", translate("Menu", "−10 ms(&6)", "tag.nudge.minus10")),
                Item("tag.nudge.plus1", translate("Menu", "+1 ms(&7)", "tag.nudge.plus1")),
                Item("tag.nudge.minus1", translate("Menu", "−1 ms(&8)", "tag.nudge.minus1")),
                SEPARATOR,
                Item("tag.groupShift.plus50", translate("Menu", "單組 +50 ms(&M)", "tag.groupShift.plus50")),
                Item("tag.groupShift.minus50", translate("Menu", "單組 −50 ms(&N)", "tag.groupShift.minus50")),
                Item("tag.groupShift.plus10", translate("Menu", "單組 +10 ms(&G)", "tag.groupShift.plus10")),
                Item("tag.groupShift.minus10", translate("Menu", "單組 −10 ms(&H)", "tag.groupShift.minus10")),
                Item("tag.groupShift.plus100", translate("Menu", "單組 +100 ms(&K)", "tag.groupShift.plus100")),
                Item("tag.groupShift.minus100", translate("Menu", "單組 −100 ms(&L)", "tag.groupShift.minus100")),
            )),
            Item("tag.setTime", translate("Menu", "設定時間…(&T)", "tag.setTime")),
            Item("tag.distribute", translate("Menu", "在錨點間自動均分(&E)", "tag.distribute")),
            Item("tag.shift", translate("Menu", "整段平移…(&O)", "tag.shift")),
            Item("tag.scale", translate("Menu", "比例縮放…(&C)", "tag.scale")),
            Item("tag.clear", translate("Menu", "清除時間(&X)", "tag.clear")),
            SEPARATOR,
            Menu("menu.tag.fill", translate("Menu", "停留字元補完(&F)", "menu.tag.fill"), (
                Item("tag.fill.selection", translate("Menu", "套用到選取(&S)", "tag.fill.selection")),
                Item("tag.fill.all", translate("Menu", "套用到全曲…(&A)", "tag.fill.all")),
                Item("tag.fill.settings", translate("Menu", "補完設定…(&T)", "tag.fill.settings")),
            )),
            Item("tag.fixDupZero", translate("Menu", "修正零間隔重複標籤…(&Z)", "tag.fixDupZero")),
            Item("tag.fixOrder", translate("Menu", "修復逆序…(&Q)", "tag.fixOrder")),
            Item("tag.alignLineHead", translate("Menu", "行頭對齊第一個單位…(&L)", "tag.alignLineHead")),
            Item("tag.fixEndOverlap", translate("Menu", "行尾對齊下一行的行頭…(&B)", "tag.fixEndOverlap")),
            SEPARATOR,
            Item("tag.offset", translate("Menu", "全曲偏移（@Offset）…(&A)", "tag.offset")),
        )),
        Menu("menu.tools", translate("Menu", "工具(&O)", "menu.tools"), (
            Menu("menu.tools.validate", translate("Menu", "驗證(&V)", "menu.tools.validate"), (
                Item("tools.validate.now", translate("Menu", "立即驗證全曲(&V)", "tools.validate.now")),
                Item("tools.validate.goto", translate("Menu", "跳至目前問題(&G)", "tools.validate.goto")),
                Item("tools.validate.next", translate("Menu", "下一個問題(&N)", "tools.validate.next")),
                Item("tools.validate.prev", translate("Menu", "上一個問題(&P)", "tools.validate.prev")),
                SEPARATOR,
                Item("tools.validate.dontShow", translate("Menu", "此類提醒不再顯示(&D)", "tools.validate.dontShow")),
                Item("tools.validate.skip", translate("Menu", "略過這一項(&S)", "tools.validate.skip")),
                SEPARATOR,
                Menu("menu.tools.validate.filter", translate("Menu", "篩選(&F)", "menu.tools.validate.filter"), (
                    Item("tools.validate.filter.error", translate("Menu", "錯誤(&E)", "tools.validate.filter.error")),
                    Item("tools.validate.filter.warning", translate("Menu", "警告(&W)", "tools.validate.filter.warning")),
                    Item("tools.validate.filter.info", translate("Menu", "資訊(&I)", "tools.validate.filter.info")),
                    Item("tools.validate.filter.reminder", translate("Menu", "提醒(&R)", "tools.validate.filter.reminder")),
                )),
            )),
            SEPARATOR,
            Item("tools.batch", translate("Menu", "批次轉換…(&B)", "tools.batch")),
            Item("tools.batchMeta", translate("Menu", "批次整理曲目資訊…(&N)", "tools.batchMeta")),
            Item("tools.alignVersions", translate("Menu", "同曲多版本對齊…(&A)", "tools.alignVersions")),
            SEPARATOR,
            Menu("menu.tools.conventions", translate("Menu", "慣例 Profile(&C)", "menu.tools.conventions"), (
                Item("tools.conventions.recognize", translate("Menu", "依慣例辨識目前歌詞…(&R)", "tools.conventions.recognize")),
                Item("tools.conventions.roles", translate("Menu", "指定每組的角色…(&G)", "tools.conventions.roles")),
                Item("tools.conventions.openResults", translate("Menu", "開檔時的辨識結果…(&V)", "tools.conventions.openResults")),
                Item("tools.conventions.revert", translate("Menu", "還原開檔時的辨識(&U)", "tools.conventions.revert")),
                SEPARATOR,
                Item("tools.conventions.save", translate("Menu", "另存目前設定…(&S)", "tools.conventions.save")),
                Item("tools.conventions.manage", translate("Menu", "管理…(&M)", "tools.conventions.manage")),
            ), dynamic=True),
            Item("tools.plugins", translate("Menu", "擴充外掛…(&E)", "tools.plugins")),
            Item("tools.launchLyrics", translate("Menu", "啟動桌面歌詞(&D)", "tools.launchLyrics")),
            Item("tools.repairShortcuts", translate("Menu", "修復捷徑…(&L)", "tools.repairShortcuts")),
            SEPARATOR,
            Item("tools.resetReminders", translate("Menu", "重設所有提醒(&R)", "tools.resetReminders")),
            Item("tools.shortcuts", translate("Menu", "鍵盤快捷鍵…(&K)", "tools.shortcuts")),
            Item("tools.options", translate("Menu", "選項…(&O)", "tools.options")),
        )),
        Menu("menu.help", translate("Menu", "說明(&H)", "menu.help"), (
            Item("help.contents", translate("Menu", "使用說明(&H)", "help.contents")),
            Item("help.shortcuts", translate("Menu", "鍵盤快捷鍵一覽(&K)", "help.shortcuts")),
            Item("help.platforms", translate("Menu", "桌面歌詞支援的平台(&P)", "help.platforms")),
            Item("help.privacy", translate("Menu", "隱私說明(&V)", "help.privacy")),
            SEPARATOR,
            Item("help.logs", translate("Menu", "開啟記錄檔位置(&L)", "help.logs")),
            Item("help.devStats", translate("Menu", "開發用統計…(&D)", "help.devStats")),
            SEPARATOR,
            Item("help.licenses", translate("Menu", "授權與第三方聲明(&I)", "help.licenses")),
            Item("help.aboutQt", translate("Menu", "關於 Qt(&Q)", "help.aboutQt")),
            Item("help.about", translate("Menu", "關於 {studio}(&A)", "help.about")),
        )),
    )


def context_only(translate):
    """只在右鍵選單出現的位置相依指令（studio-ui §3.1）。"""
    return (
        Item("context.playHere", translate("Menu", "從這裡播放(&P)", "context.playHere")),
        Item("context.playheadHere", translate("Menu", "播放頭移到這裡(&H)", "context.playheadHere")),
        Item("context.loopAHere", translate("Menu", "在這裡設定 A 點(&A)", "context.loopAHere")),
        Item("context.loopBHere", translate("Menu", "在這裡設定 B 點(&B)", "context.loopBHere")),
    )


def keyboard_only(translate):
    """只有快捷鍵、不放進選單的指令（studio-ui §4.2）：文字給快捷鍵編輯器與工具提示用，不設助記符。"""
    return (
        Item("play.speed.slower", translate("Menu", "速度降一級", "play.speed.slower")),
        Item("play.speed.faster", translate("Menu", "速度升一級", "play.speed.faster")),
        Item("tag.extend.left", translate("Menu", "延伸選取：往左", "tag.extend.left")),
        Item("tag.extend.right", translate("Menu", "延伸選取：往右", "tag.extend.right")),
        Item("tag.extend.up", translate("Menu", "延伸選取：往上一行", "tag.extend.up")),
        Item("tag.extend.down", translate("Menu", "延伸選取：往下一行", "tag.extend.down")),
        Item("tag.extend.home", translate("Menu", "延伸選取：到行首", "tag.extend.home")),
        Item("tag.extend.end", translate("Menu", "延伸選取：到行尾", "tag.extend.end")),
        Item("tag.extend.pageUp", translate("Menu", "延伸選取：往上一頁", "tag.extend.pageUp")),
        Item("tag.extend.pageDown", translate("Menu", "延伸選取：往下一頁", "tag.extend.pageDown")),
        Item("tag.extend.trackStart", translate("Menu", "延伸選取：到這條軌的開頭", "tag.extend.trackStart")),
        Item("tag.extend.trackEnd", translate("Menu", "延伸選取：到這條軌的結尾", "tag.extend.trackEnd")),
    )


def walk(nodes):
    """依序產生 (父選單, 節點)；分隔線略過。"""
    for n in nodes:
        if isinstance(n, Menu):
            for c in n.children:
                if c is not None:
                    yield n, c
            yield from walk([c for c in n.children if isinstance(c, Menu)])

// 一行歌詞的逐單位掃光（overlay-design §2、§4；tech-stack §3）。Studio 的預覽與桌面歌詞共用。
//
// - 每個單位一段文字，排成一列；已唱的部分是同一列文字的另一份（換顏色），用一個外框裁出來。
// - 掃到的位置 W（0～整行寬）：外框往右移 W、裡面那一列往左移 W，字看起來不動（SP5 的做法）。
// - 播放中（playing）：照每個單位的有效開始、結束，把 W 的變化排成一串 XAnimator，在繪製執行緒上跑——
//   Python 忙或 GC 時照常掃。只在換行、跳轉、改速度時由 Python 重排（sync）。
// - 沒在播放（打點中跟著打點跳，studio-ui §1.8）：直接把 W 設到 clockMs 的位置。
// - 文字一律純文字（robustness-and-safety §3）。時間是有效時間（ir-reference §5.1），由核心算好給。
// - 依文字系統換字型：一個單位裡的每一段一個 Text，字型是 Python 做好的 QFont（含一串字型，
//   karastella_qt/render/fonts.py）；大小照這一列的角色在這裡設。
// - ルビ（讀音顯示＝ルビ）：親文字上方另一條，每一段照自己的時間掃（另一個外框，和主歌詞排在同一串
//   Animator 裡）。位置：親文字範圍（UTF-16 碼元，這一列的文字接起來為準）的正中間；比前一份ルビ的結尾早時往右推，
//   比親文字寬時左右超出（暫定，PV-83）。這首有ルビ時（reserve.ruby）沒有ルビ的行也預留那一條，換行時不跳。
import QtQuick

Item {
    id: line

    // [{ runs: [{ text, qfont }], text, start: 毫秒或 null, end: 毫秒或 null,
    //    ruby?: [{ from, to, runs: [{ text, qfont }], segs: [{ text, start, end }] }],
    //    part?: 聲部, emphasis?: 強調 }]
    // start、end 是核心算好的有效時間（ir-reference §5.2）
    property var units: []
    property bool wipe: true
    // 伴唱與強調的樣子（LyricsView 照 `[overlay] part_style`、`emphasis_style` 給；PV-570）：伴唱的濃度與大小、
    // 強調的大小與下面的線。大小是這一列字級的倍數，基線和其他字對齊；放大的不撐高這一列（換行時不跳）
    property real partFade: 1
    property real partScale: 1
    property real emphasisScale: 1
    property bool emphasisLine: false
    // 線的位置（基線往下）與粗細：字級的倍數
    readonly property real lineDrop: 0.2
    readonly property real lineThick: 0.07
    function backing(u) {
        return !!u && u.part === "backing"
    }
    function scaleOf(u) {
        return (backing(u) ? partScale : 1) * (u && u.emphasis === true ? emphasisScale : 1)
    }
    // 有要淡化的單位：另外疊一層只畫它們（字、外框、陰影、ルビ、已唱），整層一起變淡，重疊的地方才不會深淺不一
    readonly property bool hasFaded: partFade < 1 && units.some(backing)
    property real fontSize: 48
    property color textColor: "#ffffff"
    property color sungColor: "#40b0ff"
    property color outlineColor: "#202020"
    property bool outlined: true
    // 外框粗細（px）：未唱的底層下面一層往 outlineDirs 個方向各偏移一份的外框色的字
    property real outlineWidth: 1
    readonly property int outlineDirs: outlineWidth <= 1.5 ? 8 : outlineWidth <= 4 ? 16 : 24
    // 陰影與外框用材質（ShaderEffectSource）貼；Qt Quick 改用軟體繪製時（boot.renderer_fallback：沒有 OpenGL 的 Linux）
    // 非 1 倍縮放下材質畫不出來（實測：1.25 倍偏掉、2 倍整個不見），改成每個方向各放一份真的字
    readonly property bool textures: GraphicsInfo.api !== GraphicsInfo.Software
    property int weight: 400
    property real letterSpacing: 0
    // 掃光方式（LyricsView 照 sweep_easing 給）：false＝等速；true＝每個單位裡慢—快—慢（正弦的緩入緩出）。
    // Animator 本身是線性的：緩動時每個單位切成幾小段（約 50 ms 一段、最多 6 段），每段的端點照緩動曲線
    property bool ease: false
    // 陰影：未唱的底層下面一份位移的文字（不模糊、不隨掃光改變）；那份也有外框（陰影色）
    property color shadowColor: "transparent"
    property bool shadowed: false
    property real shadowDx: 0
    property real shadowDy: 0
    // ルビ的樣式（px、weight、color、sung、outline、spacing；LyricsView 照角色給）
    property var rubyStyle: ({})
    // 預留ルビ那一條（這首有ルビ；LyricsView 照 reserve.ruby 與角色給）
    property bool rubyBand: false
    // ルビ的大小：ルビ角色的大小照這一列與主歌詞的比例（style.py；沒給時是這一列的 50%，PV-83）
    readonly property real rubySize: rubyStyle && rubyStyle.px ? rubyStyle.px : fontSize * 0.5
    readonly property int rubyWeight: rubyStyle && rubyStyle.weight ? rubyStyle.weight : 400
    readonly property real rubySpacing: rubyStyle && rubyStyle.spacing ? rubyStyle.spacing : 0
    readonly property color rubyColor: rubyStyle && rubyStyle.color ? rubyStyle.color : textColor
    readonly property color rubySung: rowSung !== "" ? rowSung : (rubyStyle && rubyStyle.sung ? rubyStyle.sung : sungColor)
    // 這一句的已唱色（演唱者的顏色或合唱色；核心給的，空的＝照角色）：ルビ也跟著
    property string rowSung: ""
    // 名牌（singer-display §3.1、§4 V-4；核心給的 [{ name, color }]）：這一句的最前面、不掃光；兩位以上上下疊，一欄最多兩個、
    // 往右加。名字用深色字（Slint 版做不出挖空，兩版一致；PV-172）
    property var plates: []
    // 製作資訊名牌（核心給的、host.for_qml 轉好的 [{ path, label, name, sub, qfont }]）：
    // 有它時這一列換成一列名牌，原文的字不畫（LyricsView 交進來的 units 是空的）
    property var credits: []
    property bool creditCaption: false
    property color creditTone: "#F4511E"
    // 這一頁名牌區的寬與名牌到歌詞的間隔（LyricsView 照同一頁最寬的那一句給，整頁一樣，歌詞的開頭對齊；0＝這一頁沒有名牌）
    property real plateGutter: 0
    property real plateGap: 0
    readonly property real gutter: plateGutter > 0 ? plateGutter + plateGap : 0
    // 名牌放在句尾那一邊（左右交錯時靠右的那一句，待定的做法 B；singer-display §4）：名牌區在右邊、歌詞從左邊開始
    property bool plateEnd: false
    // 這一列自己的名牌要多寬（LyricsView 拿去比最寬的）；名牌的欄（每欄最多兩個）
    property real plateNeed: 0
    property var plateCols: []
    // 「演唱者名牌」角色的樣式（LyricsView 給 rowStyle("singer")：px、weight）；一位時照它，兩位以上 0.67 倍
    property var plateStyle: ({})
    // 高對比：名牌一律用系統色（{bg, fg, border}）；null＝演唱者的顏色＋深色字
    property var plateColors: null
    readonly property real plateFont: (plateStyle && plateStyle.px ? plateStyle.px : fontSize * 0.6) * (plates.length > 1 ? 0.67 : 1.0)
    readonly property int plateWeight: plateStyle && plateStyle.weight ? plateStyle.weight : 700
    // 名牌的讀音（singer-display §3.7）：名字的「讀音大小」倍（「演唱者名牌」角色的 ruby_scale，
    // 預設 0.55，0＝不顯示）。名牌往上長高一截放讀音，名字的大小與位置、名牌的下緣都不動；長出來的那截佔讀音那一條
    readonly property real plateRubyScale: plateStyle && plateStyle.ruby_scale !== undefined ? plateStyle.ruby_scale : 0
    // 一個名牌（沒有讀音時）的高；一欄最多兩個
    readonly property real plateItemH: plates.length > 1 ? Math.round((bodyHeight - 2) / 2) : Math.round(bodyHeight * 0.9)
    readonly property real plateBaseH: Math.min(plates.length, 2) * plateItemH + (plates.length > 1 ? 2 : 0)
    // 名牌往上長出來最多的那一欄（> 0 時這一列留讀音那一條）
    property real plateExtra: 0
    onPlateStyleChanged: measurePlates()
    onPlatesChanged: measurePlates()
    // 倍率是 plateStyle 衍生的：plateStyle 換了的那一刻還是舊值，變了再量一次
    onPlateRubyScaleChanged: measurePlates()
    function measurePlates() {
        const cols = []
        let need = 0
        let extraMax = 0
        for (let i = 0; i < plates.length; i += 2) {
            const col = plates.slice(i, i + 2).map(p => {
                const qf = p.runs && p.runs.length > 0 ? p.runs[0].qfont : null
                setFont(plateMetrics, qf, plateFont, plateWeight, 0)
                plateMetrics.text = p.name
                const one = { name: p.name, color: p.color, qfont: qf, w: Math.ceil(plateMetrics.advanceWidth + plateFont * 0.8), segs: [], rfs: 0, extra: 0 }
                if (plateRubyScale > 0 && p.ruby && p.ruby.length > 0) {
                    // 每一段的寬取名字與讀音較寬的，名牌照各段加起來的寬（同 Rust 版）
                    const rfs = plateFont * plateRubyScale
                    let x = plateFont * 0.4
                    const segs = []
                    for (const g of p.ruby) {
                        setFont(plateMetrics, qf, plateFont, plateWeight, 0)
                        plateMetrics.text = g.text
                        const bw = plateMetrics.advanceWidth
                        let rw = 0
                        if (g.rt) {
                            setFont(plateMetrics, qf, rfs, plateWeight, 0)
                            plateMetrics.text = g.rt
                            rw = plateMetrics.advanceWidth
                        }
                        const sw = Math.ceil(Math.max(bw, rw))
                        segs.push({ text: g.text, rt: g.rt || "", x: x, w: sw })
                        x += sw
                    }
                    one.w = Math.ceil(x + plateFont * 0.4)
                    one.segs = segs
                    one.rfs = rfs
                    one.extra = Math.round(rfs * 1.2)
                }
                return one
            })
            const w = Math.max(...col.map(c => c.w))
            const extra = col.reduce((a, c) => a + c.extra, 0)
            extraMax = Math.max(extraMax, extra)
            cols.push({ items: col, w: w, extra: extra })
            need += w + (cols.length > 1 ? 4 : 0)
        }
        plateCols = cols
        plateNeed = need
        plateExtra = extraMax
    }
    TextMetrics { id: plateMetrics }
    readonly property bool rubyOutlined: rubyStyle && rubyStyle.outline !== undefined ? rubyStyle.outline !== "" : outlined
    readonly property bool rubyShadowed: !!(rubyStyle && rubyStyle.shadow)
    readonly property color rubyShadow: rubyShadowed ? rubyStyle.shadow : "transparent"
    readonly property real rubyShadowDx: rubyStyle && rubyStyle.shadow_dx ? rubyStyle.shadow_dx : 0
    readonly property real rubyShadowDy: rubyStyle && rubyStyle.shadow_dy ? rubyStyle.shadow_dy : 0
    readonly property color rubyOutline: rubyStyle && rubyStyle.outline ? rubyStyle.outline : outlineColor
    readonly property real rubyOutlineWidth: rubyStyle && rubyStyle.outline_w !== undefined ? rubyStyle.outline_w : 1
    readonly property int rubyOutlineDirs: rubyOutlineWidth <= 1.5 ? 8 : rubyOutlineWidth <= 4 ? 16 : 24
    // layoutRuby 算好的ルビ：[{ x, w, text, qfont, start, end }]（x、w 是像素）
    property var rubySegs: []
    // 最右邊那一段ルビ的結尾（像素；layoutRuby 算，沒有ルビ＝0）
    property real rubyEnd: 0
    // ルビ掃光的範圍（像素；最右邊那一段的結尾，至少整行寬）。整行的寬一律照現在的：字級變小時不能停在舊的
    readonly property real rubyExtent: Math.max(base.width, rubyEnd)
    readonly property real rubyHeight: (rubyBand || rubySegs.length > 0 || plateExtra > 0) ? rubyProbe.height : 0
    // 這一列所有字型段共用的基線（離上緣的像素；alignBaselines 量）：不同字型（例：中日文與拉丁字母）的上緣
    // 高度不同，各段照自己的上緣排的話基線對不齊、g、y 這類字會「飛」起來。0＝還沒量
    property real lineAscent: 0
    // 各段照共用基線排好之後的高度
    property real lineHeight: 0
    readonly property real bodyHeight: Math.max(base.height, lineHeight)
    // 這一列能用的寬（LyricsView 給頁的寬；0＝不限）。整行比它寬時不換行、不縮字：在這個寬裡裁掉超出的部分，
    // 整行跟著掃光平移，正在唱的地方保持在中間（開頭與結尾不移過頭；要「像鏡頭運鏡、
    // 絕對不要拆成兩行、超出範圍就截掉」，暫定，PV-95）
    property real viewWidth: 0
    readonly property bool panning: viewWidth > 0 && base.width > viewWidth - gutter + 0.5
    // 上一次對時（頁寬變了要照「現在」重排平移：平移量是對時那一刻照當時的頁寬算的。macOS 實測：預覽面板還在
    // 調整大小時就對了時，排好後頁寬從 204 變 416，太長的那一行留在舊的平移、整行偏左；暫停時拉窗也一樣）
    property real lastClockMs: 0
    property bool lastPlaying: false
    property real lastRate: 1
    property double lastSyncAt: 0
    onViewWidthChanged: if (syncs > 0) resyncLater.restart()
    function resync() {
        const now = lastPlaying ? lastClockMs + Math.max(0, Date.now() - lastSyncAt) * (lastRate > 0 ? lastRate : 1) : lastClockMs
        sync(now, lastPlaying, lastRate)
    }
    // 裁切框上下多留的空間（像素）：外框只該在掃到的位置左右裁，不該上下裁。有些字型（例：源樣明體丹）宣告的上下緣
    // 比字形本身短，y、g、( 會畫到下緣以外，照文字高度裁的話已唱那一份基線以下的部分被截掉、看起來沒掃到
    // 留字級的一半，外框的線另外加
    readonly property real bleed: Math.ceil(fontSize * 0.5) + 2 + (shadowed ? Math.ceil(Math.max(Math.abs(shadowDx), Math.abs(shadowDy))) : 0)
    readonly property real rubyBleed: Math.ceil(rubySize * 0.5) + 2 + (rubyShadowed ? Math.ceil(Math.max(Math.abs(rubyShadowDx), Math.abs(rubyShadowDy))) : 0)

    // ルビ整體比整行還寬（例：三個漢字上面七個假名）時推不回整行裡、凸到右邊外面：寬度照ルビ算，靠右或貼視窗邊時
    // 才不會被裁掉（例：右下那一行的ルビ右邊被切掉）
    implicitWidth: credits.length > 0 ? creditRow.width : gutter + (panning ? viewWidth - gutter : Math.max(base.width, rubyExtent))
    // 整行排開有多寬（不夾在能用的寬裡）。先照現在的字級排好、量好高度：剛換字級時不會拿到舊的
    function measureFull() {
        bodyMain.settle()
        if (faded)
            faded.body.settle()
        alignBaselines()
        return credits.length > 0 ? creditRow.width : gutter + Math.max(base.width, rubyExtent)
    }
    implicitHeight: credits.length > 0 ? Math.max(creditRow.height, bodyHeight) : rubyHeight + bodyHeight

    CreditPlates {
        id: creditRow
        objectName: "credits"
        visible: line.credits.length > 0
        anchors.verticalCenter: parent.verticalCenter
        credits: line.credits
        caption: line.creditCaption
        tone: line.creditTone
        fontSize: line.fontSize
        weight: line.weight
    }

    // 掃到 w（像素）時整行往左移多少（≤ 0）
    function panOf(w) {
        if (!panning)
            return 0
        const vw = viewWidth - gutter
        return Math.max(vw - base.width, Math.min(0, vw / 2 - w))
    }

    // 字型段的字型：Python 給的 QFont（一串字型）設到 item 自己的 font，再改大小。不能寫成
    // 「font: 函式(modelData.qfont)」在函式裡改大小——那會改到來源那一份（值型別的參照），形成綁定迴圈
    function setFont(item, f, size, weight, spacing) {
        // 沒有字型段（例如名牌沒帶分段）：留著 Text 原本的字型，只改大小、字重（Qt.font({}) 會報「沒有有效的欄位」）
        if (f)
            item.font = f
        item.font.pixelSize = size
        item.font.weight = weight
        item.font.letterSpacing = spacing
    }

    // 一個單位：每個字型段一個 Text；強調的單位下面可以加一條線。`shown`＝false：這一層不畫它，照樣佔位置
    component UnitText: Item {
        id: unitText
        property var unit
        property color fill
        property color stroke: line.outlineColor
        property bool shown: true
        readonly property real k: line.scaleOf(unit)
        property alias runItems: runRep
        // 裡面的字先排好（量這個單位的寬之前）
        function settle() {
            runRow.forceLayout()
        }
        width: runRow.width
        // 放大的往上凸出去，這一列的高度照沒放大的算（換行時不跳）
        height: Math.floor(runRow.height / Math.max(1, k))
        opacity: shown ? 1 : 0
        Row {
            id: runRow
            Repeater {
                id: runRep
                model: unitText.unit ? unitText.unit.runs : []
                Text {
                    // 大小、字重、字距任一個改了就重設字型（px 把三個綁在一起）
                    property var px: [line.fontSize * unitText.k, line.weight, line.letterSpacing * unitText.k]
                    // 照這一列共用的基線往下移（baselineOffset 只跟字型有關，不會和 y 形成迴圈）
                    y: line.lineAscent > 0 ? line.lineAscent - baselineOffset : 0
                    text: modelData.text
                    textFormat: Text.PlainText
                    onPxChanged: {
                        line.setFont(this, modelData.qfont, px[0], px[1], px[2])
                        baselineLater.restart()
                    }
                    Component.onCompleted: line.setFont(this, modelData.qfont, px[0], px[1], px[2])
                    color: unitText.fill
                }
            }
        }
        Rectangle {
            objectName: "emphasisLine"
            visible: line.emphasisLine && !!unitText.unit && unitText.unit.emphasis === true
            width: parent.width
            y: Math.round(line.lineAscent + line.fontSize * line.lineDrop)
            height: Math.max(1, Math.round(line.fontSize * line.lineThick))
            color: unitText.fill
        }
    }

    // ルビ的一層（未唱或已唱）；`faded`：畫淡化的那幾段，還是其他的
    component RubyTexts: Item {
        id: rubyTexts
        property color fill
        property color stroke: line.rubyOutline
        property bool faded: false
        Repeater {
            model: line.rubySegs
            Text {
                property var px: [line.rubySize, line.rubyWeight, line.rubySpacing]
                visible: (modelData.faded === true && line.hasFaded) === rubyTexts.faded
                x: modelData.x
                y: modelData.y
                text: modelData.text
                textFormat: Text.PlainText
                onPxChanged: line.setFont(this, modelData.qfont, px[0], px[1], px[2])
                Component.onCompleted: line.setFont(this, modelData.qfont, px[0], px[1], px[2])
                color: fill
            }
        }
    }

    // 量ルビ那一條的高度、量字寬（不顯示）
    Text {
        id: rubyProbe
        objectName: "rubyProbe"
        visible: false
        text: "あ"
        textFormat: Text.PlainText
        font.pixelSize: line.rubySize
        font.weight: line.rubyWeight
    }
    TextMetrics { id: metrics }

    // ── ルビ的一份：陰影、外框、未唱、已唱
    component RubyLayer: Item {
        id: rubyLayer
        objectName: "rubyLayer"
        property bool faded: false
        property alias frameItem: rubyFrame
        property alias sungItem: rubySung
        width: line.rubyExtent
        height: line.rubyHeight
        // ルビ的陰影與外框：同主歌詞（一份當材質、往外框的方向貼幾份）
        readonly property real pad: Math.ceil(line.rubySize * 0.5 + line.rubyOutlineWidth)
        readonly property bool hasOutline: line.rubyOutlined && line.rubyOutlineWidth > 0
        RubyTexts {
            id: rubyShadowSrc
            faded: rubyLayer.faded
            objectName: "rubyShadow"
            visible: line.rubyShadowed && line.textures
            width: line.rubyExtent
            height: line.rubyHeight
            fill: line.rubyShadow
            stroke: line.rubyShadow
        }
        Repeater {
            // 軟體繪製：真的字（見 line.textures）
            model: line.rubyShadowed && !line.textures ? (rubyLayer.hasOutline ? 9 : 1) : 0
            RubyTexts {
                faded: rubyLayer.faded
                width: line.rubyExtent
                height: line.rubyHeight
                fill: line.rubyShadow
                x: line.rubyShadowDx + (index === 0 ? 0 : line.rubyOutlineWidth * Math.cos((index - 1) * Math.PI / 4))
                y: line.rubyShadowDy + (index === 0 ? 0 : line.rubyOutlineWidth * Math.sin((index - 1) * Math.PI / 4))
            }
        }
        Repeater {
            model: line.rubyShadowed && line.textures ? (rubyLayer.hasOutline ? 9 : 1) : 0
            ShaderEffectSource {
                sourceItem: rubyShadowSrc
                hideSource: true
                sourceRect: Qt.rect(-rubyLayer.pad, -rubyLayer.pad, rubyShadowSrc.width + 2 * rubyLayer.pad, rubyShadowSrc.height + 2 * rubyLayer.pad)
                width: sourceRect.width
                height: sourceRect.height
                x: -rubyLayer.pad + line.rubyShadowDx + (index === 0 ? 0 : line.rubyOutlineWidth * Math.cos((index - 1) * Math.PI / 4))
                y: -rubyLayer.pad + line.rubyShadowDy + (index === 0 ? 0 : line.rubyOutlineWidth * Math.sin((index - 1) * Math.PI / 4))
            }
        }
        RubyTexts {
            id: rubyOutlineSrc
            faded: rubyLayer.faded
            visible: rubyLayer.hasOutline && line.textures
            width: line.rubyExtent
            height: line.rubyHeight
            fill: line.rubyOutline
        }
        Repeater {
            model: rubyLayer.hasOutline && !line.textures ? line.rubyOutlineDirs : 0
            RubyTexts {
                faded: rubyLayer.faded
                width: line.rubyExtent
                height: line.rubyHeight
                fill: line.rubyOutline
                x: line.rubyOutlineWidth * Math.cos(index * 2 * Math.PI / line.rubyOutlineDirs)
                y: line.rubyOutlineWidth * Math.sin(index * 2 * Math.PI / line.rubyOutlineDirs)
            }
        }
        Repeater {
            objectName: "rubyOutline"
            model: rubyLayer.hasOutline && line.textures ? line.rubyOutlineDirs : 0
            ShaderEffectSource {
                sourceItem: rubyOutlineSrc
                hideSource: true
                sourceRect: Qt.rect(-rubyLayer.pad, -rubyLayer.pad, rubyOutlineSrc.width + 2 * rubyLayer.pad, rubyOutlineSrc.height + 2 * rubyLayer.pad)
                width: sourceRect.width
                height: sourceRect.height
                x: -rubyLayer.pad + line.rubyOutlineWidth * Math.cos(index * 2 * Math.PI / line.rubyOutlineDirs)
                y: -rubyLayer.pad + line.rubyOutlineWidth * Math.sin(index * 2 * Math.PI / line.rubyOutlineDirs)
            }
        }
        RubyTexts { faded: rubyLayer.faded; fill: line.rubyColor }
        Item {
            id: rubyFrame
            objectName: "rubyFrame"
            visible: line.wipe
            x: -line.rubyExtent
            y: -line.rubyBleed
            width: line.rubyExtent
            height: line.rubyHeight + 2 * line.rubyBleed
            clip: true
            RubyTexts {
                id: rubySung
                faded: rubyLayer.faded
                x: line.rubyExtent
                y: line.rubyBleed
                fill: line.rubySung
            }
        }
    }

    // ── 主歌詞的一份：陰影、外框、未唱、已唱
    component BodyLayer: Item {
        id: body
        property bool faded: false
        property alias baseRow: base
        property alias unitItems: baseUnits
        property alias frameItem: frame
        property alias sungRow: sung
        // 這一份畫不畫這個單位（不畫的照樣佔位置，兩份的位置才一樣）
        function shows(u) {
            return (line.hasFaded && line.backing(u)) === faded
        }
        // 先排每個單位裡的字，再排單位：換了內容、大小之後馬上量得到對的位置
        function settle() {
            for (const units of [baseUnits, sungUnits]) {
                for (let i = 0; i < units.count; i++) {
                    const item = units.itemAt(i)
                    if (item)
                        item.settle()
                }
            }
            base.forceLayout()
            sung.forceLayout()
        }
        width: base.width
        height: line.bodyHeight

        // 陰影與外框（PV-417）：各畫一份陰影色、外框色的字當材質（hideSource，本身不畫），
        // 再往外框的方向貼幾份——換頁時只多建一份 Text，貼的那幾份只是材質。已唱那一層只畫字，外框照樣露出來
        readonly property real pad: Math.ceil(line.fontSize * 0.5 + line.outlineWidth)
        readonly property bool hasOutline: line.outlined && line.outlineWidth > 0
        Row {
            id: shadowRow
            objectName: "shadow"
            visible: line.shadowed && line.textures
            Repeater {
                model: line.shadowed && line.textures ? line.units : []
                UnitText { unit: modelData; shown: body.shows(modelData); fill: line.shadowColor; stroke: line.shadowColor }
            }
        }
        Repeater {
            // 軟體繪製：真的字（見 line.textures）
            model: line.shadowed && !line.textures ? (body.hasOutline ? 9 : 1) : 0
            Row {
                x: line.shadowDx + (index === 0 ? 0 : line.outlineWidth * Math.cos((index - 1) * Math.PI / 4))
                y: line.shadowDy + (index === 0 ? 0 : line.outlineWidth * Math.sin((index - 1) * Math.PI / 4))
                Repeater {
                    model: line.units
                    UnitText { unit: modelData; shown: body.shows(modelData); fill: line.shadowColor }
                }
            }
        }
        Repeater {
            // 陰影：本身一份＋帶外框厚度時往 8 個方向各一份
            model: line.shadowed && line.textures ? (body.hasOutline ? 9 : 1) : 0
            ShaderEffectSource {
                objectName: index === 0 ? "shadowCopy" : ""
                sourceItem: shadowRow
                hideSource: true
                sourceRect: Qt.rect(-body.pad, -body.pad, shadowRow.width + 2 * body.pad, shadowRow.height + 2 * body.pad)
                width: sourceRect.width
                height: sourceRect.height
                x: -body.pad + line.shadowDx + (index === 0 ? 0 : line.outlineWidth * Math.cos((index - 1) * Math.PI / 4))
                y: -body.pad + line.shadowDy + (index === 0 ? 0 : line.outlineWidth * Math.sin((index - 1) * Math.PI / 4))
            }
        }
        Row {
            id: outlineRow
            visible: body.hasOutline && line.textures
            Repeater {
                model: body.hasOutline && line.textures ? line.units : []
                UnitText { unit: modelData; shown: body.shows(modelData); fill: line.outlineColor }
            }
        }
        Repeater {
            model: body.hasOutline && !line.textures ? line.outlineDirs : 0
            Row {
                x: line.outlineWidth * Math.cos(index * 2 * Math.PI / line.outlineDirs)
                y: line.outlineWidth * Math.sin(index * 2 * Math.PI / line.outlineDirs)
                Repeater {
                    model: line.units
                    UnitText { unit: modelData; shown: body.shows(modelData); fill: line.outlineColor }
                }
            }
        }
        Repeater {
            objectName: "outline"
            model: body.hasOutline && line.textures ? line.outlineDirs : 0
            ShaderEffectSource {
                sourceItem: outlineRow
                hideSource: true
                sourceRect: Qt.rect(-body.pad, -body.pad, outlineRow.width + 2 * body.pad, outlineRow.height + 2 * body.pad)
                width: sourceRect.width
                height: sourceRect.height
                x: -body.pad + line.outlineWidth * Math.cos(index * 2 * Math.PI / line.outlineDirs)
                y: -body.pad + line.outlineWidth * Math.sin(index * 2 * Math.PI / line.outlineDirs)
            }
        }

        Row {
            id: base
            Repeater {
                id: baseUnits
                model: line.units
                UnitText { unit: modelData; shown: body.shows(modelData); fill: line.textColor }
            }
        }

        Item {
            id: frame
            objectName: "frame"
            visible: line.wipe
            x: -base.width
            y: -line.bleed
            width: base.width
            height: line.bodyHeight + 2 * line.bleed
            clip: true
            Row {
                id: sung
                x: base.width
                y: line.bleed
                Repeater {
                    id: sungUnits
                    model: line.units
                    UnitText { unit: modelData; shown: body.shows(modelData); fill: line.sungColor }
                }
            }
        }
    }

    // 平常那一份的各部分（量位置、排掃光用）；淡化那一份的位置相同
    readonly property Item base: bodyMain.baseRow
    readonly property Item baseUnits: bodyMain.unitItems
    readonly property Item frame: bodyMain.frameItem
    readonly property Item sung: bodyMain.sungRow
    readonly property Item rubyFrame: rubyMain.frameItem
    readonly property Item rubySungRow: rubyMain.sungItem
    readonly property Item faded: fadedLoader.item

    // ── 整行（ルビ＋主歌詞）：太寬時整個平移（panOf）

    // 太寬時在 viewWidth 裡左右裁（上下照樣多留 bleed，不截字形）
    // ── 名牌：名牌區的右邊貼著歌詞，上下置中在主歌詞那一條（照沒有讀音時的高）；有讀音的那一欄往上長高
    Row {
        id: plateRow
        objectName: "plates"
        visible: line.plates.length > 0
        spacing: 4
        x: line.plateEnd ? line.implicitWidth - line.gutter + line.plateGap : line.plateGutter - width
        y: line.rubyHeight + (line.bodyHeight - line.plateBaseH) / 2
        Repeater {
            model: line.plateCols
            Column {
                y: -modelData.extra
                spacing: 2
                Repeater {
                    model: modelData.items
                    Item {
                    id: plateBox
                    property var info: modelData
                    width: modelData.w
                    height: line.plateItemH + modelData.extra
                    // 名牌的陰影（PV-362）：「演唱者名牌」角色的陰影設定（顏色＋不透明度、位移照字級縮放），
                    // 畫成同樣圓角的長方形、位移後放在名牌後面——只露出名牌外面那一圈，名字不受影響
                    Rectangle {
                        objectName: "plateShadow"
                        visible: !!(line.plateStyle && line.plateStyle.shadow)
                        x: line.plateStyle && line.plateStyle.shadow_dx ? line.plateStyle.shadow_dx : 0
                        y: line.plateStyle && line.plateStyle.shadow_dy ? line.plateStyle.shadow_dy : 0
                        width: parent.width
                        height: parent.height
                        radius: height * 0.3
                        color: visible ? line.plateStyle.shadow : "transparent"
                    }
                    Rectangle {
                        objectName: "plate"
                        width: parent.width
                        height: parent.height
                        radius: height * 0.3
                        color: line.plateColors ? line.plateColors.bg : modelData.color
                        // 名牌的邊框：「演唱者名牌」角色的外框色與外框粗細（預設 1.5 px；PV-417）。高對比照系統色 1 px
                        border.width: line.plateColors ? 1 : (line.plateStyle && line.plateStyle.outline ? (line.plateStyle.outline_w || 0) : 0)
                        border.color: line.plateColors ? line.plateColors.border : (line.plateStyle && line.plateStyle.outline ? line.plateStyle.outline : "transparent")
                        Text {
                            visible: plateBox.info.segs.length === 0
                            anchors.centerIn: parent
                            text: modelData.name
                            textFormat: Text.PlainText
                            color: line.plateColors ? line.plateColors.fg : "#141414"
                            property var px: [line.plateFont, line.plateWeight]
                            onPxChanged: line.setFont(this, modelData.qfont, px[0], px[1], 0)
                            Component.onCompleted: line.setFont(this, modelData.qfont, px[0], px[1], 0)
                        }
                        // 名字的讀音（singer-display §3.7）：畫在名牌裡、名字上方，只有漢字那幾段標；顏色、字型、字重跟著名字
                        Repeater {
                            model: plateBox.info.segs
                            Item {
                                x: modelData.x
                                width: modelData.w
                                height: parent.height
                                Text {
                                    objectName: "plateRuby"
                                    width: parent.width
                                    height: plateBox.info.extra
                                    horizontalAlignment: Text.AlignHCenter
                                    verticalAlignment: Text.AlignVCenter
                                    text: modelData.rt
                                    textFormat: Text.PlainText
                                    color: line.plateColors ? line.plateColors.fg : "#141414"
                                    property var px: [plateBox.info.rfs, line.plateWeight]
                                    onPxChanged: line.setFont(this, plateBox.info.qfont, px[0], px[1], 0)
                                    Component.onCompleted: line.setFont(this, plateBox.info.qfont, px[0], px[1], 0)
                                }
                                Text {
                                    objectName: "plateName"
                                    y: plateBox.info.extra
                                    width: parent.width
                                    height: parent.height - plateBox.info.extra
                                    horizontalAlignment: Text.AlignHCenter
                                    verticalAlignment: Text.AlignVCenter
                                    text: modelData.text
                                    textFormat: Text.PlainText
                                    color: line.plateColors ? line.plateColors.fg : "#141414"
                                    property var px: [line.plateFont, line.plateWeight]
                                    onPxChanged: line.setFont(this, plateBox.info.qfont, px[0], px[1], 0)
                                    Component.onCompleted: line.setFont(this, plateBox.info.qfont, px[0], px[1], 0)
                                }
                            }
                        }
                    }
                    }
                }
            }
        }
    }

    Item {
    id: view
    objectName: "viewport"
    x: line.plateEnd ? 0 : line.gutter
    y: -line.rubyBleed
    width: line.implicitWidth - line.gutter
    height: line.implicitHeight + line.rubyBleed + line.bleed
    clip: line.panning

    Item {
    id: pan
    objectName: "pan"
    y: line.rubyBleed
    width: Math.max(base.width, line.rubyExtent)
    height: line.rubyHeight + line.bodyHeight

    RubyLayer {
        id: rubyMain
    }
    BodyLayer {
        id: bodyMain
        y: line.rubyHeight
    }
    Loader {
        id: fadedLoader
        active: line.hasFaded
        sourceComponent: Item {
            objectName: "faded"
            property alias ruby: fadedRuby
            property alias body: fadedBody
            // 四周多留：外框、陰影與超出上下緣的筆畫不被這一層的材質裁掉
            readonly property real pad: Math.ceil(line.fontSize) + line.bleed
            x: -pad
            y: -pad
            width: Math.max(line.base.width, line.rubyExtent) + 2 * pad
            height: line.rubyHeight + line.bodyHeight + 2 * pad
            opacity: line.partFade
            // 軟體繪製不用材質（見 line.textures）：每一份各自變淡，重疊的外框會深一點
            layer.enabled: line.textures
            RubyLayer {
                id: fadedRuby
                faded: true
                x: parent.pad
                y: parent.pad
            }
            BodyLayer {
                id: fadedBody
                faded: true
                x: parent.pad
                y: parent.pad + line.rubyHeight
            }
        }
    }
    }
    }

    // 一段：主歌詞的 W 從 w0 到 w1、ルビ的從 r0 到 r1、整行的平移從 p0 到 p1，花 ms 毫秒（都是 Animator）
    Component {
        id: segment
        ParallelAnimation {
            property real w0
            property real w1
            property real r0
            property real r1
            property real p0
            property real p1
            property int ms
            XAnimator { target: pan; from: p0; to: p1; duration: ms }
            XAnimator { target: frame; from: w0 - base.width; to: w1 - base.width; duration: ms }
            XAnimator { target: sung; from: base.width - w0; to: base.width - w1; duration: ms }
            XAnimator { target: rubyFrame; from: r0 - line.rubyExtent; to: r1 - line.rubyExtent; duration: ms }
            XAnimator { target: rubySungRow; from: line.rubyExtent - r0; to: line.rubyExtent - r1; duration: ms }
        }
    }
    // 有淡化那一份時：兩份一起掃
    Component {
        id: segmentFaded
        ParallelAnimation {
            property real w0
            property real w1
            property real r0
            property real r1
            property real p0
            property real p1
            property int ms
            XAnimator { target: pan; from: p0; to: p1; duration: ms }
            XAnimator { target: frame; from: w0 - base.width; to: w1 - base.width; duration: ms }
            XAnimator { target: sung; from: base.width - w0; to: base.width - w1; duration: ms }
            XAnimator { target: rubyFrame; from: r0 - line.rubyExtent; to: r1 - line.rubyExtent; duration: ms }
            XAnimator { target: rubySungRow; from: line.rubyExtent - r0; to: line.rubyExtent - r1; duration: ms }
            XAnimator { target: faded.body.frameItem; from: w0 - base.width; to: w1 - base.width; duration: ms }
            XAnimator { target: faded.body.sungRow; from: base.width - w0; to: base.width - w1; duration: ms }
            XAnimator { target: faded.ruby.frameItem; from: r0 - line.rubyExtent; to: r1 - line.rubyExtent; duration: ms }
            XAnimator { target: faded.ruby.sungItem; from: line.rubyExtent - r0; to: line.rubyExtent - r1; duration: ms }
        }
    }

    SequentialAnimation { id: run }

    // 單位 i 的左右邊界（像素）
    function bounds(i) {
        const item = baseUnits.itemAt(i)
        return item ? [item.x, item.x + item.width] : [0, 0]
    }

    function timed(u) {
        return u.start !== null && u.start !== undefined && u.end !== null && u.end !== undefined
    }

    // 時刻 t（毫秒）掃到的位置：spans＝[{ l, r, start, end }]。一段開始的那一刻（t＝start）掃到它的左緣：
    // ルビ的各段之間常有空隙（沒有ルビ的字上方），不先跳過去的話，動畫會花前一段的時間慢慢掃過空隙，
    // 那一段ルビ看起來「白一陣子才掃」（主歌詞的各單位緊接著，沒有這個問題）。
    // before＝true 時取 t 之前一刻的值（還沒跳），排動畫時用來分出「掃到 t」與「在 t 跳過空隙」。
    function wipeOf(spans, t, before) {
        let w = 0
        for (let i = 0; i < spans.length; i++) {
            const s = spans[i]
            if (!timed(s))
                continue
            // 開始＝結束的一段（單位開頭的空格與標點：開始那一刻直接亮）：「p 之前一刻」還沒亮。照 t ≥ end
            // 算成已經亮了的話，排的那一段會從現在一路慢慢掃到它——下一行開頭的「＜」在上一行還在唱時就被掃紅
            if (before && s.start === s.end && t <= s.start)
                continue
            if (t >= s.end)
                w = Math.max(w, s.r)
            else if (t > s.start)
                w = Math.max(w, s.l + (s.r - s.l) * eased((t - s.start) / Math.max(1, s.end - s.start)))
            else if (!before && t >= s.start)
                w = Math.max(w, s.l)
        }
        return w
    }

    function eased(f) {
        return ease ? 0.5 - 0.5 * Math.cos(Math.PI * f) : f
    }

    // 從 clockMs 起要排的每一段：[{ w0, w1, r0, r1, ms }]（主歌詞與ルビ的 W；ms＝0 是跳過空隙）。測試也用
    function plan(clockMs, rate) {
        const r = rate > 0 ? rate : 1
        const bs = baseSpans()
        const rs = rubySpans()
        let points = []
        const all = bs.concat(rs)
        for (let i = 0; i < all.length; i++) {
            const u = all[i]
            if (!timed(u))
                continue
            if (u.start > clockMs) points.push(u.start)
            if (u.end > clockMs) points.push(u.end)
            if (ease) {
                const n = Math.max(1, Math.min(6, Math.round((u.end - u.start) / 50)))
                for (let k = 1; k < n; k++) {
                    // 切點取整數毫秒：每段的 ms 各自四捨五入時才不會累積誤差（整個單位的時間不變）
                    const p = Math.round(u.start + (u.end - u.start) * k / n)
                    if (p > clockMs) points.push(p)
                }
            }
        }
        points.sort(function(a, b) { return a - b })
        let out = []
        let t = clockMs
        let w = wipeOf(bs, clockMs)
        let rw = wipeOf(rs, clockMs)
        for (let j = 0; j < points.length; j++) {
            const p = points[j]
            if (p <= t) continue
            // 掃到 p 之前一刻，再在 p 跳過空隙（有的話）
            const w1 = wipeOf(bs, p, true)
            const r1 = wipeOf(rs, p, true)
            out.push({ w0: w, w1: w1, r0: rw, r1: r1, ms: Math.round((p - t) / r) })
            const w2 = wipeOf(bs, p)
            const r2 = wipeOf(rs, p)
            if (w2 !== w1 || r2 !== r1)
                out.push({ w0: w1, w1: w2, r0: r1, r1: r2, ms: 0 })
            t = p
            w = w2
            rw = r2
        }
        return withPan(out)
    }

    // 每一段補上整行的平移（p0、p1）。平移對 W 是折線（W 到 viewWidth/2 才開始移、到整行寬－viewWidth/2 停），
    // 一段跨過折點時在折點切成兩段，兩段裡都是直線（Animator 是線性的）
    function withPan(steps) {
        if (!panning) {
            for (let i = 0; i < steps.length; i++) {
                steps[i].p0 = 0
                steps[i].p1 = 0
            }
            return steps
        }
        const bends = [viewWidth / 2, base.width - viewWidth / 2]
        let out = []
        for (let i = 0; i < steps.length; i++) {
            let s = steps[i]
            for (let b = 0; b < bends.length; b++) {
                const k = bends[b]
                if (s.ms > 1 && s.w1 !== s.w0 && Math.min(s.w0, s.w1) < k && k < Math.max(s.w0, s.w1)) {
                    const f = (k - s.w0) / (s.w1 - s.w0)
                    const ms1 = Math.round(s.ms * f)
                    const rk = s.r0 + (s.r1 - s.r0) * f
                    out.push({ w0: s.w0, w1: k, r0: s.r0, r1: rk, ms: ms1 })
                    s = { w0: k, w1: s.w1, r0: rk, r1: s.r1, ms: s.ms - ms1 }
                }
            }
            out.push(s)
        }
        for (let j = 0; j < out.length; j++) {
            out[j].p0 = panOf(out[j].w0)
            out[j].p1 = panOf(out[j].w1)
        }
        return out
    }

    // 量這一列各字型段的基線，取最大的當共用基線（各段的 y 照它往下移；見 lineAscent）。縮小、放大的單位不算進來，
    // 整列都是的時候換算回原來的大小：標了伴唱、強調的那一句和其他句一樣高（換行時不跳）
    function alignBaselines() {
        let a = 0
        let texts = []
        const plain = units.some(u => scaleOf(u) === 1)
        for (let i = 0; i < units.length; i++) {
            const item = baseUnits.itemAt(i)
            const k = scaleOf(units[i])
            if (!item || (plain && k !== 1))
                continue
            for (let j = 0; j < item.runItems.count; j++) {
                const t = item.runItems.itemAt(j)
                if (t) {
                    texts.push([t.baselineOffset / k, t.height / k])
                    a = Math.max(a, t.baselineOffset / k)
                }
            }
        }
        let h = 0
        for (let i = 0; i < texts.length; i++)
            h = Math.max(h, a - texts[i][0] + texts[i][1])
        lineAscent = a
        lineHeight = h
    }

    function baseSpans() {
        let out = []
        for (let i = 0; i < units.length; i++) {
            const b = bounds(i)
            out.push({ l: b[0], r: b[1], start: units[i].start, end: units[i].end })
        }
        return out
    }

    function rubySpans() {
        let out = []
        for (let i = 0; i < rubySegs.length; i++) {
            const g = rubySegs[i]
            out.push({ l: g.x, r: g.x + g.w, start: g.start, end: g.end })
        }
        return out
    }

    // 時刻 t 主歌詞掃到的位置（測試也用）
    function wipeAt(t) {
        return wipeOf(baseSpans(), t)
    }

    function place(w, r) {
        pan.x = panOf(w)
        frame.x = w - base.width
        sung.x = base.width - w
        rubyFrame.x = r - line.rubyExtent
        rubySungRow.x = line.rubyExtent - r
        if (faded) {
            faded.body.frameItem.x = frame.x
            faded.body.sungRow.x = sung.x
            faded.ruby.frameItem.x = rubyFrame.x
            faded.ruby.sungItem.x = rubySungRow.x
        }
    }

    // 這一列文字（各單位接起來）的第 pos 個 UTF-16 碼元的左緣（像素）
    function posX(pos) {
        let acc = 0
        for (let i = 0; i < units.length; i++) {
            const u = units[i]
            const len = u.text.length
            const item = baseUnits.itemAt(i)
            if (!item)
                return 0
            if (pos <= acc + len || i === units.length - 1) {
                const k = Math.max(0, Math.min(len, pos - acc))
                if (k === 0)
                    return item.x
                if (k === len)
                    return item.x + item.width
                let ra = 0
                for (let j = 0; j < u.runs.length; j++) {
                    const r = u.runs[j]
                    const rl = r.text.length
                    if (k <= ra + rl) {
                        const ri = item.runItems.itemAt(j)
                        const size = scaleOf(u)
                        setFont(metrics, r.qfont, line.fontSize * size, line.weight, line.letterSpacing * size)
                        metrics.text = r.text.substring(0, k - ra)
                        return item.x + (ri ? ri.x : 0) + metrics.advanceWidth
                    }
                    ra += rl
                }
                return item.x + item.width
            }
            acc += len
        }
        return base.width
    }

    // ルビ文字的第 off 個碼元落在哪一個字型段
    function runAt(runs, off) {
        let acc = 0
        for (let j = 0; j < runs.length; j++) {
            acc += runs[j].text.length
            if (off < acc)
                return runs[j]
        }
        return runs.length ? runs[runs.length - 1] : null
    }

    // 照主歌詞排好的位置算ルビ的位置與寬（換了 units、字級之後；sync 時一定先做）
    function layoutRuby() {
        let out = []
        // 不超出整行的左緣：比親文字寬的ルビ凸到左邊外面時，凸出去的那一段落在已唱那一層的裁切框裡、還沒唱就顯示成
        // 已唱，視窗邊上的也會被裁掉（下一行的第一個ルビ自己開唱、頭尾的ルビ被裁切）
        let prevEnd = 0
        for (let i = 0; i < units.length; i++) {
            const list = units[i].ruby || []
            // 放大的字往上凸，上面的ルビ跟著往上移同樣的量；淡化的單位，ルビ也畫在淡化那一份
            const lift = -Math.max(0, scaleOf(units[i]) - 1) * lineAscent
            const dim = backing(units[i])
            for (let k = 0; k < list.length; k++) {
                const rb = list[k]
                const x0 = posX(rb.from)
                const x1 = posX(rb.to)
                let segs = []
                let total = 0
                let off = 0
                for (let s = 0; s < rb.segs.length; s++) {
                    const g = rb.segs[s]
                    const run = runAt(rb.runs, off)
                    const f = run ? run.qfont : null
                    setFont(metrics, f, line.rubySize, line.rubyWeight, line.rubySpacing)
                    metrics.text = g.text
                    const w = metrics.advanceWidth
                    segs.push({ w: w, y: lift, faded: dim, text: g.text, qfont: f, start: g.start, end: g.end })
                    total += w
                    off += g.text.length
                }
                let x = Math.max((x0 + x1) / 2 - total / 2, prevEnd)
                for (let s = 0; s < segs.length; s++) {
                    segs[s].x = x
                    x += segs[s].w
                    out.push(segs[s])
                }
                prevEnd = x
            }
        }
        // 不超出整行的右緣：從最後一段往前推回來（前一段擋到就一起推）；ルビ整體比整行還寬、推回來會超出左緣時照原樣
        if (prevEnd > base.width && out.length > 0) {
            let limit = base.width
            let xs = []
            for (let j = out.length - 1; j >= 0; j--) {
                const nx = Math.min(out[j].x, limit - out[j].w)
                xs.unshift(nx)
                limit = nx
            }
            if (xs[0] >= 0) {
                for (let j = 0; j < out.length; j++)
                    out[j].x = xs[j]
                prevEnd = base.width
            }
        }
        rubySegs = out
        rubyEnd = prevEnd
    }

    // 從 clockMs 開始：playing 時在繪製執行緒上照時間掃（rate＝播放速度），否則停在 clockMs 的位置
    // 重排過幾次（測試用：自然換頁時正在掃的那一句不重排）
    property int syncs: 0
    // 測試用：排版之後故意多花這麼多毫秒（模擬比較慢的電腦）
    property int debugLayoutDelayMs: 0

    function sync(clockMs, playing, rate) {
        const t0 = Date.now()
        syncs += 1
        // 換了 units 之後先排好再量單位的位置（apps/tests/test_render.py 有「換顯示視圖後立刻對時」的測試）
        bodyMain.settle()
        if (faded)
            faded.body.settle()
        alignBaselines()
        layoutRuby()
        if (debugLayoutDelayMs > 0) {
            const until = Date.now() + debugLayoutDelayMs
            while (Date.now() < until) {}
        }
        // 這一列自己排版（字、基線、ルビ）花的時間補回去：播放中照過了多久往前推再排掃光。比較慢的電腦上帶ルビ的
        // 一列要幾十毫秒以上，不補的話這一句整個晚那麼多（換頁修小誤差時正在掃的
        // 那一句重排，晚了一截）
        if (playing)
            clockMs = clockMs + Math.max(0, Date.now() - t0) * (rate > 0 ? rate : 1)
        lastClockMs = clockMs
        lastPlaying = playing
        lastRate = rate
        lastSyncAt = Date.now()
        run.stop()
        for (let i = 0; i < run.animations.length; i++)
            run.animations[i].destroy()
        run.animations = []
        place(wipeOf(baseSpans(), clockMs), wipeOf(rubySpans(), clockMs))
        // 不掃光的列（翻譯、預告）太寬時也照時間平移
        if (!playing || !(wipe || panning))
            return
        // 之後的每一個時間點（單位與ルビ段的開始、結束），兩點之間兩個 W 都是線性的
        const steps = plan(clockMs, rate)
        let segs = []
        for (let j = 0; j < steps.length; j++)
            segs.push((faded ? segmentFaded : segment).createObject(run, steps[j]))
        if (segs.length === 0)
            return
        run.animations = segs
        run.start()
    }

    onUnitsChanged: {
        rubySegs = []
        rubyEnd = 0
        place(0, 0)
    }
    // 下一輪才重排（同一輪的變化併成一次）。用這一列自己的計時器、不用 Qt.callLater：換一份畫面時這一列可能
    // 在那一輪之前就被刪掉，callLater 會在已經刪掉的物件上呼叫（「invalid context」的警告）
    // 字要到下一次排版才照新的大小排：先排好，ルビ的位置才對得上
    Timer {
        id: rubyLater
        interval: 0
        onTriggered: {
            bodyMain.settle()
            line.layoutRuby()
        }
    }
    Timer { id: resyncLater; interval: 0; onTriggered: line.resync() }
    Timer { id: baselineLater; interval: 0; onTriggered: line.alignBaselines() }
    // 對過時的照「現在」重排：停著的時候掃到的地方也要跟著新的字級
    onFontSizeChanged: {
        if (syncs > 0)
            resyncLater.restart()
        else
            rubyLater.restart()
        measurePlates()
    }
    onWeightChanged: rubyLater.restart()
    onLetterSpacingChanged: rubyLater.restart()
    // 換了樣子：單位的寬變了，照「現在」重排（淡化那一份也是這時才建）
    onPartScaleChanged: if (syncs > 0) resyncLater.restart()
    onEmphasisScaleChanged: if (syncs > 0) resyncLater.restart()
    onHasFadedChanged: if (syncs > 0) resyncLater.restart()
    onRubyStyleChanged: rubyLater.restart()
}

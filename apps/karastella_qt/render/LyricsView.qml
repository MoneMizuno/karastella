// 共用渲染模組的根（overlay-design §2、§7）：Studio 的即時預覽與桌面歌詞用同一份。
//
// 照「顯示視圖」（scene）由上往下畫一列一列；scene 由核心算好（哪一組、主歌詞行、同時歌詞、翻譯、
// 每個單位的有效開始與結束），這裡只照著畫、不判斷規則。格式見 karastella_qt/render/host.py 的說明。
// 角色只決定字級與要不要掃光；雙行的讀音另成一列（reading），ルビ畫在那一列的上方（WipeLine）。依文字系統換字型
// 的字型由 Python 做好（karastella_qt/render/fonts.py）。
//
// 換頁在繪製端：兩頁輪流用——前面那一頁是目前的視圖，後面那一頁是下一份（先建好、透明、掃光也先排好）。
// 換頁是一串 Animator（一個不動的 OpacityAnimator 當等待，再把兩頁的透明度對調），整串在繪製執行緒上跑：
// 主執行緒卡住時，掃光與換頁都照常。換頁後前面那一頁的列不重建（掃光不中斷）；主執行緒有空時才把換下來的那一頁
// 清空、通知 Python 補下一份（pageSwitched → host.queue_next）。內容一律由函式設定，不用綁定（換頁時不會重建）。
import QtQuick

Item {
    id: root

    // 前面那一頁的視圖（唯讀的鏡像；設定用 showScene）
    property var scene: ({ v: 2, rows: [] })
    // 後面那一頁的視圖（下一份；沒有時 rows 是空的）
    property var nextScene: ({ v: 2, rows: [] })
    // 主歌詞的字級；其他角色照比例（overlay-design §3：同時歌詞預設是主歌詞的 80%）
    property real fontSize: 48
    property real lineSpacing: 8
    // 樣式：未唱、已唱的顏色（Studio 的預覽樣式、桌面歌詞的樣式包決定）
    property color textColor: "#ffffff"
    property color sungColor: "#40b0ff"
    // 高對比時名牌的顏色（{bg, fg, border}；null＝照演唱者的顏色；singer-display §6）
    property var plateColors: null
    // 製作資訊名牌畫成字幕式（RenderHost.set_credit_style）
    property bool creditCaption: false
    // 左右交錯時靠右那一句的名牌放句尾那一邊（做法 B；預設 false＝放句首、跟著字走，做法 A；singer-display §4 待挑）
    property bool plateEndOnAlt: false
    // 列貼著下緣排（桌面歌詞的 KTV：視窗的高度固定，歌詞從底部往上長；預覽貼著上緣）
    property bool alignBottom: false
    // 每一列在頁裡的左右對齊（`[overlay] align`：left／center／right）；alternate＝左右交錯（像 KTV：第 1、3、5…行
    // 與它的讀音、翻譯靠左，第 2、4、6…行靠右；核心給每一列 alt）
    property string align: "center"
    // 掃光方式（`[overlay] sweep_easing`：linear＝等速、ease＝每個單位慢—快—慢）
    property string sweepEasing: "linear"
    // 伴唱與強調的樣子（host.set_unit_styles；PV-570）
    property real partFade: 1
    property real partScale: 1
    property real emphasisScale: 1
    property bool emphasisLine: false
    // 桌面歌詞的互動模式：畫外框、收左鍵拖移與 Esc（lyrics-ui §5）；hint＝外框上的一行說明（純文字）
    property bool interactive: false
    // 滑鼠穿透關著（`[overlay] click_through = false`）：不在互動模式也收左鍵拖移、右鍵選單，不畫外框
    property bool grabbable: false
    property string hint: ""
    // 時間微調（design/offset-nudge §4.2）：只在互動模式、外框右上角一小組——目前值（按了打開小選單）、
    // −、＋（每次 50 ms，按住連續）、對齊。nudgeText 空＝不畫（Studio 的預覽沒有）；nudgeToast＝下面浮出的提示（空＝不顯示）
    property string nudgeText: ""
    property string nudgeAlignText: ""
    property bool nudgeAligning: false
    property string nudgeToast: ""

    // hint＝前奏、間奏、尾奏的提示（不掃光，字級和主歌詞一樣、預留ルビ那一條）
    readonly property var roleScale: ({ main: 1.0, next: 0.85, simultaneous: 0.8, reading: 0.5, romanization: 0.6, translation: 0.6, hint: 1.0 })
    // 每種列的樣式（Python 的 style.row_styles 算好：px、weight、color、sung、outline、spacing、ruby）
    property var rowStyles: ({})
    function rowStyle(role) {
        const s = rowStyles[role]
        if (s)
            return s
        const px = root.fontSize * (root.roleScale[role] || 0.6)
        return { px: px, weight: 400, color: root.textColor, sung: root.sungColor, outline: "#202020", spacing: 0,
                 ruby: { px: px * 0.5, weight: 400, color: root.textColor, sung: root.sungColor, outline: "#202020", spacing: 0 } }
    }
    readonly property var roleWipe: ({ main: true, next: false, simultaneous: true, reading: true, romanization: false, translation: false, hint: false })
    readonly property var empty: ({ v: 2, rows: [] })
    // 會帶ルビ的角色（核心只在這幾種列放 ruby）
    readonly property var rubyRoles: ({ main: true, next: true, simultaneous: true, hint: true })
    // 留名牌區的角色（同一頁的歌詞開頭對齊；翻譯、羅馬字、提示不留）
    readonly property var plateRoles: ({ main: true, next: true, simultaneous: true, reading: true })

    // 哪一頁在前面（0＝pageA）；換頁的時刻（毫秒，歌曲的時間；-1＝沒有排換頁）；換過幾次頁（測試與記錄用）
    property int front: 0
    property real switchAt: -1
    property int switches: 0
    readonly property Item frontPage: front === 0 ? pageA : pageB
    readonly property Item backPage: front === 0 ? pageB : pageA

    implicitWidth: frontPage.implicitWidth
    implicitHeight: frontPage.implicitHeight
    // 前面那一頁照現在的字級整個排開有多大（即時預覽「符合預覽框」算字級用）：比頁寬的列在畫面上是裁掉的，
    // implicitWidth 只到頁寬；implicitHeight 剛換字級時還是舊的
    function fullSize() {
        return frontPage.fullSize()
    }
    // 前後兩頁裡比較高的那一頁（桌面歌詞的視窗照它的高度，換頁時不會先裁掉再變大；PV-95）
    // ＋前奏倒數的點（畫在第一列上方）
    // 字的墨水往某一邊最多超出字框多少：各角色（含ルビ）的外框粗細＋陰影往那一邊的位移（陰影也描外框），取最大。
    // toward(st)：陰影往那一邊的位移（正＝往那一邊）。原本只算陰影、沒算外框（「一階一階調大陰影、外框，
    // 可視內容都不應該被裁切」；PV-436，和 Rust 版的 ink_reach 同一套）
    function inkReach(toward) {
        let d = 0
        for (const role in root.rowStyles) {
            const st = root.rowStyles[role]
            if (!st)
                continue
            for (const part of [st, st.ruby]) {
                if (!part)
                    continue
                const o = part.outline ? Math.max(0, part.outline_w !== undefined ? part.outline_w : 1) : 0
                const sh = part.shadow ? Math.max(0, toward(part)) : 0
                d = Math.max(d, o + sh)
            }
        }
        return d
    }
    // 最下面那一列的字往下多出來的部分（字的下緣、外框、陰影的位移）：視窗的高度要算進去，不然基線以下被裁掉
    // （固定位置輪替時第二行的基線被裁切）。往上的陰影也算（原本的做法，照舊）
    readonly property real bottomBleed: Math.ceil(root.fontSize * 0.2
        + Math.max(inkReach(st => st.shadow_dy || 0), inkReach(st => -(st.shadow_dy || 0))))
    // 最上面那一列上方留的：前奏倒數的點（主字級的 0.6 倍），外框與往上的陰影比它多時照它們
    readonly property real topSpace: Math.max(root.fontSize * 0.6, Math.ceil(2 + inkReach(st => -(st.shadow_dy || 0))))
    readonly property real contentHeight: Math.max(pageA.implicitHeight, pageB.implicitHeight) + topSpace + bottomBleed

    // 字的左右兩邊多出來的部分（外框的線、陰影往左或往右的位移；ルビ也算）：靠左、靠右時字要往裡面縮這麼多，
    // 不然貼著視窗邊的那一側被裁掉（例：陰影往右 4 px 時，靠右的那一行右邊會被切掉）
    function sideBleedOf(sign) {
        return Math.ceil(2 + inkReach(st => sign * (st.shadow_dx || 0)))
    }
    readonly property real leftBleed: sideBleedOf(-1)
    readonly property real rightBleed: sideBleedOf(1)

    // 寬 w 的東西放在寬 total 的範圍裡的左緣（照 align）；inset＝這一層貼著視窗的左右邊（要留 leftBleed／rightBleed）
    function alignX(total, w, alt, inset) {
        const l = inset ? root.leftBleed : 0
        const r = inset ? root.rightBleed : 0
        if (root.align === "left" || (root.align === "alternate" && !alt))
            return l
        if (root.align === "right" || (root.align === "alternate" && alt))
            return total - w - r
        return (total - w + l - r) / 2
    }

    // 右鍵：交給 Python 用同一組 QAction 叫出選單（studio-ui §3.2 S18；預覽是不接受焦點的原生視窗）
    signal contextMenuRequested()
    // 繪製端換好頁了（主執行緒有空時才收到）：Python 補下一份
    signal pageSwitched()
    // 互動模式：左鍵按下（Python 交給視窗系統拖移）、放開、Esc
    signal dragRequested()
    signal dragEnded()
    signal escapePressed()
    // 鍵盤叫出右鍵選單（Menu 鍵、Shift+F10；gui-style：右鍵選單也要能用鍵盤叫出）
    signal keyMenuRequested()
    // 互動模式調整寬度：拉左右兩側的把手（edge＝"left"／"right"）、Ctrl＋←／→（step＝−1／+1）
    signal resizeRequested(string edge)
    signal widthStepRequested(int step)
    // 時間微調：−／＋（dir＝−1／+1）、目前值（小選單開在 x, y；視窗座標）、對齊
    signal nudgeStep(int dir)
    signal nudgeMenu(real x, real y)
    signal nudgeAlign()

    // 一直要求焦點：透明 KTV 不在互動模式時視窗本身不接受焦點（鍵盤到不了這裡）；
    // 視窗樣式與互動模式才收得到 Esc、Menu 鍵、Shift+F10
    focus: true
    Keys.onEscapePressed: root.escapePressed()
    Keys.onPressed: function(event) {
        if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))) {
            root.keyMenuRequested()
            event.accepted = true
        } else if (root.interactive && (event.modifiers & Qt.ControlModifier)
                   && (event.key === Qt.Key_Left || event.key === Qt.Key_Right)) {
            root.widthStepRequested(event.key === Qt.Key_Left ? -1 : 1)
            event.accepted = true
        }
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: root.interactive || root.grabbable ? (Qt.LeftButton | Qt.RightButton) : Qt.RightButton
        onPressed: function(mouse) {
            if (mouse.button === Qt.LeftButton)
                root.dragRequested()
        }
        onReleased: function(mouse) {
            if (mouse.button === Qt.LeftButton)
                root.dragEnded()
        }
        onClicked: function(mouse) {
            if (mouse.button === Qt.RightButton)
                root.contextMenuRequested()
        }
    }

    // 互動模式的外框與說明
    Rectangle {
        anchors.fill: parent
        visible: root.interactive
        color: "#40000000"
        border.color: root.sungColor
        border.width: 2
        radius: 6
        Text {
            anchors.top: parent.top
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.topMargin: 6
            text: root.hint
            textFormat: Text.PlainText
            color: root.textColor
            font.pixelSize: Math.max(12, root.fontSize * 0.3)
            style: Text.Outline
            styleColor: "#202020"
        }
    }

    // 微調那一組的按鈕：圓角的深色塊、白字；sign＝−1／+1 時畫減號／加號（不靠字型）；repeat＝按住連續（0.4 秒後每 0.1 秒一次）
    component NudgeButton: Rectangle {
        id: nb
        property string label: ""
        property int sign: 0
        property bool accent: false
        property bool repeat: false
        signal activated()
        height: nudgeRow.h
        width: sign !== 0 ? height : Math.max(height * 1.6, lbl.implicitWidth + height * 0.9)
        radius: height / 2
        color: accent ? root.sungColor : (ma.pressed ? "#f0303844" : "#d2141820")
        Text {
            id: lbl
            anchors.centerIn: parent
            visible: nb.sign === 0
            text: nb.label
            textFormat: Text.PlainText
            color: "white"
            font.pixelSize: nb.height * 0.44
        }
        Rectangle {
            visible: nb.sign !== 0
            anchors.centerIn: parent
            width: nb.height * 0.4
            height: Math.max(2, Math.round(nb.height * 0.08))
            radius: height / 2
            color: "white"
        }
        Rectangle {
            visible: nb.sign > 0
            anchors.centerIn: parent
            width: Math.max(2, Math.round(nb.height * 0.08))
            height: nb.height * 0.4
            radius: width / 2
            color: "white"
        }
        MouseArea {
            id: ma
            anchors.fill: parent
            acceptedButtons: Qt.LeftButton
            onPressed: {
                nb.activated()
                if (nb.repeat)
                    hold.start()
            }
            onReleased: hold.stop()
            onCanceled: hold.stop()
        }
        Timer {
            id: hold
            interval: 400
            repeat: true
            onTriggered: {
                interval = 100
                nb.activated()
            }
            onRunningChanged: if (!running) interval = 400
        }
    }

    Row {
        id: nudgeRow
        objectName: "nudge"
        visible: root.interactive && root.nudgeText !== ""
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.topMargin: 8
        anchors.rightMargin: 14
        spacing: 6
        readonly property real h: Math.max(26, Math.round(root.fontSize * 0.42))
        NudgeButton {
            objectName: "nudge_value"
            label: root.nudgeText
            onActivated: {
                const p = mapToItem(root, 0, height + 4)
                root.nudgeMenu(p.x, p.y)
            }
        }
        NudgeButton {
            objectName: "nudge_minus"
            sign: -1
            repeat: true
            onActivated: root.nudgeStep(-1)
        }
        NudgeButton {
            objectName: "nudge_plus"
            sign: 1
            repeat: true
            onActivated: root.nudgeStep(1)
        }
        NudgeButton {
            objectName: "nudge_align"
            label: root.nudgeAlignText
            accent: root.nudgeAligning
            onActivated: root.nudgeAlign()
        }
    }
    Rectangle {
        objectName: "nudge_toast"
        visible: root.interactive && root.nudgeText !== "" && root.nudgeToast !== ""
        anchors.top: nudgeRow.bottom
        anchors.right: parent.right
        anchors.topMargin: 6
        anchors.rightMargin: 14
        height: Math.round(nudgeRow.h * 1.1)
        width: toastText.implicitWidth + height
        radius: height / 2
        color: "#d2141820"
        Text {
            id: toastText
            anchors.centerIn: parent
            text: root.nudgeToast
            textFormat: Text.PlainText
            color: "white"
            font.pixelSize: parent.height * 0.42
        }
    }

    // 互動模式左右兩側的把手（拉寬度；高度照舊跟著內容）
    Repeater {
        model: root.interactive ? ["left", "right"] : []
        MouseArea {
            objectName: "resize_" + modelData
            width: 8
            anchors.top: parent ? parent.top : undefined
            anchors.bottom: parent ? parent.bottom : undefined
            x: modelData === "left" ? 0 : root.width - width
            cursorShape: Qt.SizeHorCursor
            acceptedButtons: Qt.LeftButton
            onPressed: root.resizeRequested(modelData)
            onReleased: root.dragEnded()
            Rectangle {
                anchors.centerIn: parent
                width: 3
                height: Math.min(parent.height * 0.5, 48)
                radius: 1.5
                color: root.sungColor
                opacity: 0.8
            }
        }
    }

    // 沒有歌詞時的一行（曲名、找不到歌詞…；idle 淡色顯示；純文字）
    Text {
        objectName: "message"
        visible: root.scene.state !== undefined && root.scene.state !== "lyrics" && (root.scene.message || "") !== ""
        text: root.scene.message || ""
        textFormat: Text.PlainText
        anchors.horizontalCenter: parent.horizontalCenter
        y: root.alignBottom ? parent.height - height - 4 : 4
        width: Math.min(implicitWidth, parent.width)
        elide: Text.ElideRight
        font.pixelSize: root.fontSize * 0.6
        color: root.textColor
        opacity: root.scene.state === "idle" ? 0.6 : 1.0
        style: Text.Outline
        styleColor: "#202020"
    }

    // 一頁：照一份視圖一列一列排
    component Page: Item {
        id: page
        property var pageScene: ({ v: 2, rows: [] })
        readonly property bool isFront: page === root.frontPage
        property alias rowCount: rowItems.count
        // 每一列名牌區的寬（PV-435；原本同一頁一樣寬、照最寬的那一句，沒有名牌的句子也被推開、換頁時跳回去）：
        // 照這一句自己的名牌；讀音列跟著它前面那一句（同一句的主歌詞或下一句）；沒有名牌的句子不留
        property var plateWs: []
        function updatePlateW() {
            const rs = pageScene.rows || []
            const out = []
            let last = 0
            for (let i = 0; i < rowItems.count; i++) {
                const it = rowItems.itemAt(i)
                const need = it ? it.plateNeed : 0
                const reading = !!rs[i] && rs[i].role === "reading"
                out.push(reading ? last : need)
                if (!reading)
                    last = need
            }
            plateWs = out
        }
        implicitWidth: rows.implicitWidth
        implicitHeight: rows.implicitHeight
        anchors.fill: parent
        function fullSize() {
            let w = 0
            for (let i = 0; i < rowItems.count; i++) {
                const it = rowItems.itemAt(i)
                if (it)
                    w = Math.max(w, it.measureFull())
            }
            rows.forceLayout()
            return Qt.size(w, rows.implicitHeight)
        }
        // 前奏倒數（overlay-design §4「● ● ●」；暫定，PV-84）：最上面那一列的左上方三個點，最後 3 秒每秒少一個
        // （右邊的先消失）。顯示與消失都排成 Animator，在繪製執行緒上照時間走；沒在播放時直接照時刻設。
        Row {
            id: dots
            objectName: (page.isFront ? "" : "next") + "countdown"
            // 倒數給哪一列：固定位置輪替時是要開始唱的那一格（countdown.cell）的第一列，捲動時是最上面那一列；
            // 照那一列的位置與對齊放（syncDots 設 dotRow）
            property int dotRow: 0
            readonly property Item target: rowItems.count > dotRow ? rowItems.itemAt(dotRow) : null
            x: rows.x + (target ? target.x : 0)
            y: rows.y + (target ? target.y : 0) - height - root.lineSpacing / 2
            spacing: root.fontSize * 0.25
            Repeater {
                id: dotItems
                model: 3
                Text {
                    objectName: "dot" + index
                    text: "\u25cf"
                    textFormat: Text.PlainText
                    font.pixelSize: root.fontSize * 0.4
                    color: root.sungColor
                    style: Text.Outline
                    styleColor: "#202020"
                    opacity: 0
                }
            }
        }
        // 每個點各自一串（不包進同一個 ParallelAnimation）：包在一起時，繪製執行緒上點的透明度中途不會變，
        // 三個點一直亮到換頁（原本的寫法會一直顯示三個點；換頁、掃光的 Animator 沒有這個問題）
        property var dotSeqs: []
        Component {
            id: dotSeq
            SequentialAnimation {
                property Item dot
                property int wait
                property int hold
                property bool shown
                // 還沒亮的：等到開始再亮；已經亮著的：直接從亮著開始等
                OpacityAnimator { target: dot; from: shown ? 1 : 0; to: shown ? 1 : 0; duration: wait }
                OpacityAnimator { target: dot; from: shown ? 1 : 0; to: 1; duration: 1 }
                OpacityAnimator { target: dot; from: 1; to: 1; duration: hold }
                OpacityAnimator { target: dot; from: 1; to: 0; duration: 1 }
            }
        }
        // 第 k 個點（左起）顯示的範圍：倒數開始～結束前 k 秒
        function dotSpan(k) {
            const cd = page.pageScene.countdown
            if (!cd)
                return null
            const hide = cd.end - k * 1000
            return hide > cd.start ? [cd.start, hide] : null
        }
        function syncDots(clockMs, playing, rate) {
            const cd = page.pageScene.countdown
            let target = 0
            const rs = page.pageScene.rows || []
            if (cd && cd.cell !== undefined) {
                for (let j = 0; j < rs.length; j++) {
                    if (rs[j].cell === cd.cell) {
                        target = j
                        break
                    }
                }
            } else if (cd && rs.length > 0 && rs[0].role === "hint") {
                // 捲動、最上面是前奏或間奏的提示：倒數畫在要開唱的那一句（第一個預告）上方
                for (let j = 1; j < rs.length; j++) {
                    if (rs[j].role === "next") {
                        target = j
                        break
                    }
                }
            }
            dots.dotRow = target
            for (let i = 0; i < page.dotSeqs.length; i++) {
                page.dotSeqs[i].stop()
                page.dotSeqs[i].destroy()
            }
            page.dotSeqs = []
            const r = rate > 0 ? rate : 1
            let seqs = []
            for (let k = 0; k < 3; k++) {
                const d = dotItems.itemAt(k)
                const span = dotSpan(k)
                if (!d)
                    continue
                const on = span !== null && clockMs >= span[0] && clockMs < span[1]
                d.opacity = on ? 1 : 0
                if (!playing || span === null || clockMs >= span[1])
                    continue
                const wait = Math.max(0, Math.round((span[0] - clockMs) / r))
                const hold = Math.max(0, Math.round((span[1] - Math.max(span[0], clockMs)) / r))
                seqs.push(dotSeq.createObject(page, { dot: d, wait: on ? 0 : wait, hold: hold, shown: on }))
            }
            page.dotSeqs = seqs
            for (let j = 0; j < seqs.length; j++)
                seqs[j].start()
        }

        Column {
            id: rows
            spacing: root.lineSpacing
            x: root.align === "alternate" ? 0 : root.alignX(page.width, width, false, true)
            width: root.align === "alternate" ? page.width : implicitWidth
            // 貼下緣時，最下面一列的下面要留 bottomBleed（g、y 的下緣、陰影）：視窗的高度已經算進去了，
            // 只對齊到 page 的底的話，多出來的那段跑到上面、下面照樣被裁（例：右下那一行的基線以下被切掉）
            y: root.alignBottom ? page.height - height - root.bottomBleed : root.topSpace
            Repeater {
                id: rowItems
                model: page.pageScene.rows
                onItemAdded: Qt.callLater(page.updatePlateW)
                onItemRemoved: Qt.callLater(page.updatePlateW)
                WipeLine {
                    property var st: root.rowStyle(modelData.role)
                    objectName: (page.isFront ? "row" : "nextRow") + index
                    // 輪替時每一列直接貼著頁的左右邊（Column 和頁一樣寬），要留邊；其他對齊由 Column 那一層留
                    x: parent ? root.alignX(parent.width, width, modelData.alt === true, root.align === "alternate") : 0
                    ease: root.sweepEasing === "ease"
                    partFade: root.partFade
                    partScale: root.partScale
                    emphasisScale: root.emphasisScale
                    emphasisLine: root.emphasisLine
                    // 比頁寬的列在頁寬裡裁掉、跟著掃光平移（WipeLine.viewWidth；PV-95）
                    viewWidth: Math.max(1, page.width - root.leftBleed - root.rightBleed)
                    // 製作資訊名牌的列：原文的字不畫，換成一列名牌
                    units: modelData.credits && modelData.credits.length > 0 ? [] : modelData.units
                    credits: modelData.credits || []
                    creditCaption: root.creditCaption
                    creditTone: st.sung
                    wipe: root.roleWipe[modelData.role] === true
                    // 這首有ルビ：會帶ルビ的角色每一行都預留那一條（換行時不跳）
                    rubyBand: !!(page.pageScene.reserve && page.pageScene.reserve.ruby > 0) && root.rubyRoles[modelData.role] === true
                    fontSize: st.px
                    weight: st.weight
                    letterSpacing: st.spacing
                    textColor: st.color
                    sungColor: modelData.sung ? modelData.sung : st.sung
                    rowSung: modelData.sung ? modelData.sung : ""
                    plates: modelData.plates || []
                    plateStyle: root.rowStyle("singer")
                    plateColors: root.plateColors
                    plateEnd: root.plateEndOnAlt && root.align === "alternate" && modelData.alt === true
                    plateGutter: root.plateRoles[modelData.role] === true ? (page.plateWs[index] || 0) : 0
                    plateGap: Math.round(root.fontSize * 0.25)
                    onPlateNeedChanged: Qt.callLater(page.updatePlateW)
                    outlineColor: st.outline !== "" ? st.outline : "transparent"
                    outlined: st.outline !== "" && (st.outline_w === undefined || st.outline_w > 0)
                    outlineWidth: st.outline_w !== undefined ? st.outline_w : 1
                    shadowColor: st.shadow ? st.shadow : "transparent"
                    shadowed: !!st.shadow
                    shadowDx: st.shadow_dx || 0
                    shadowDy: st.shadow_dy || 0
                    rubyStyle: st.ruby
                    opacity: modelData.role === "next" ? 0.75 : 1.0
                }
            }
        }
        // t0：呼叫端交來 clockMs 的那一刻（Date.now）。每一列排版要花時間，播放中照過了多久往前推再排
        function syncRows(clockMs, playing, rate, t0) {
            for (let i = 0; i < rowItems.count; i++)
                rowItems.itemAt(i).sync(root.clockAt(clockMs, playing, rate, t0), playing, rate)
            syncDots(root.clockAt(clockMs, playing, rate, t0), playing, rate)
        }
    }

    Page {
        id: pageA
        objectName: "pageA"
        opacity: 1
    }
    Page {
        id: pageB
        objectName: "pageB"
        opacity: 0
    }

    // 換頁：等待（前面那一頁的透明度 1→1，不動）→ 兩頁的透明度對調。全是 Animator：在繪製執行緒上跑（暫定，PV-75）。
    // 目標在排的時候固定下來（不跟著 front 變）
    SequentialAnimation {
        id: pager
        objectName: "pager"
        property int waitMs: 0
        property Item from: pageA
        property Item to: pageB
        // 排上、還沒取消的那一次才算數：在繪製執行緒上跑的 Animator 被主執行緒停下時，照樣會回報 finished，
        // 不擋的話跳轉之後還會換到跳轉前排的那一頁，前後兩頁和 Python 記的「現在是哪一頁」就對不上，
        // 之後排不上下一頁、整個停住（「跳轉時常常整個卡住」）
        property bool armed: false
        OpacityAnimator { target: pager.from; from: 1; to: 1; duration: pager.waitMs }
        ParallelAnimation {
            OpacityAnimator { target: pager.from; from: 1; to: 0; duration: 1 }
            OpacityAnimator { target: pager.to; from: 0; to: 1; duration: 1 }
        }
        onFinished: {
            if (!armed)
                return
            armed = false
            root.swapPages()
        }
    }

    // 取消排著的換頁（之後回報的 finished 不算數）
    function stopPager() {
        pager.armed = false
        pager.stop()
    }

    // 換一份視圖（不排換頁；Studio 的預覽與跳轉後重排用）
    function showScene(s) {
        stopPager()
        root.switchAt = -1
        backPage.pageScene = root.empty
        frontPage.pageScene = s
        frontPage.opacity = 1
        backPage.opacity = 0
        root.scene = s
        root.nextScene = root.empty
    }

    // 下一份：建在後面那一頁，at（毫秒）換過去；之後 Python 呼叫 sync 排掃光與換頁
    function queueNext(s, at) {
        stopPager()
        backPage.pageScene = s
        root.nextScene = s
        root.switchAt = at
    }

    // 換好之後（主執行緒有空時）：前後對調；換下來的那一頁清空，等 Python 補下一份
    function swapPages() {
        const old = root.frontPage
        root.front = 1 - root.front
        root.frontPage.opacity = 1
        old.opacity = 0
        old.pageScene = root.empty
        root.scene = root.nextScene
        root.nextScene = root.empty
        root.switchAt = -1
        root.switches += 1
        root.pageSwitched()
    }

    // 播放中：clockMs 是 t0 那一刻的值，現在已經過了一些（排版、建頁花的時間；在比較慢的電腦上
    // 回報「卡頓一下」「其中一句突然變晚」）
    function clockAt(clockMs, playing, rate, t0) {
        if (!playing || t0 === undefined)
            return clockMs
        const r = rate > 0 ? rate : 1
        return clockMs + Math.max(0, Date.now() - t0) * r
    }

    // 排換頁：有下一份、正在播時才排（暫停時由 Python 決定顯示哪一份）
    function armPager(clockMs, playing, rate, t0) {
        if (!playing || root.switchAt < 0)
            return
        const r = rate > 0 ? rate : 1
        pager.from = frontPage
        pager.to = backPage
        pager.waitMs = Math.max(0, Math.round((root.switchAt - clockAt(clockMs, playing, rate, t0)) / r))
        pager.armed = true
        pager.start()
    }

    // 從 clockMs 開始播放（playing）或停在那個位置（打點中跟著打點跳）；換行、跳轉、改速度時由 Python 呼叫
    function sync(clockMs, playing, rate) {
        const t0 = Date.now()
        stopPager()
        frontPage.opacity = 1
        backPage.opacity = 0
        frontPage.syncRows(clockMs, playing, rate, t0)
        backPage.syncRows(clockMs, playing, rate, t0)
        armPager(clockMs, playing, rate, t0)
    }

    // 下一份建在後面那一頁、排它的掃光與換頁；前面那一頁不動（它的掃光照原本排的繼續跑）。自然換頁之後補下一份用
    function queueBack(s, at, clockMs, playing, rate) {
        const t0 = Date.now()
        stopPager()
        backPage.pageScene = s
        backPage.opacity = 0
        root.nextScene = s
        root.switchAt = at
        backPage.syncRows(clockMs, playing, rate, t0)
        armPager(clockMs, playing, rate, t0)
    }
}

import QtQuick

// 製作資訊名牌：資訊行換成一列名牌，從左往右排。
// 名牌式（預設）：淺色圓角底、深色字、外框，左邊圖示，接著標籤字（小一號、灰色）與內容；
// 字幕式：標籤與圖示放在彩色小膠囊裡，內容白字＋黑色外框。圖示是 24×24 的線條路徑（不靠 emoji 字型）。
Row {
    id: strip
    property var credits: []
    property bool caption: false
    property real fontSize: 22
    property int weight: Font.Black
    property color tone: "#F4511E"
    readonly property real fs: fontSize * 0.55
    spacing: fontSize * 0.4

    // 字型：Python 給的 QFont（一串字型）設到 Text 自己的 font，再改大小、字重（和 WipeLine.setFont 同一個做法；
    // 寫成「font: qfont」再接「font.pixelSize」會重複指定）
    function applyFont(item) {
        if (item.qf)
            item.font = item.qf
        item.font.pixelSize = item.px
        item.font.weight = item.wt
    }

    Repeater {
        model: strip.credits
        delegate: Item {
            id: plate
            required property var modelData
            readonly property bool hasSub: modelData.sub !== ""
            width: body.width
            // 兩層（角色＋聲優、人名＋附註）時跟著內容長高，不讓小字超出底框
            height: Math.max(strip.fs * 2.2, body.implicitHeight + strip.fs * 0.5)

            Rectangle {
                visible: !strip.caption
                anchors.fill: parent
                radius: height * 0.3
                color: "#f2f2f2"
                border.width: 1.5
                border.color: "#202020"
            }
            Row {
                id: body
                anchors.verticalCenter: parent.verticalCenter
                leftPadding: strip.caption ? 0 : strip.fs * 0.45
                rightPadding: strip.caption ? 0 : strip.fs * 0.45
                spacing: strip.fs * 0.35

                // 字幕式的膠囊（圖示＋標籤）；名牌式時只畫圖示與灰色標籤
                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: strip.caption
                    height: strip.fs * 1.3
                    width: capRow.width + strip.fs * 0.6
                    radius: height / 2
                    color: strip.tone
                    Row {
                        id: capRow
                        anchors.centerIn: parent
                        spacing: strip.fs * 0.2
                        CreditIcon { size: strip.fs * 0.9; path: plate.modelData.path; stroke: "white"; anchors.verticalCenter: parent.verticalCenter }
                        Text {
                            textFormat: Text.PlainText
                            visible: plate.modelData.label !== ""
                            text: plate.modelData.label
                            property var qf: plate.modelData.qfont
                            readonly property real px: strip.fs * 0.65
                            readonly property int wt: Font.Bold
                            onPxChanged: strip.applyFont(this)
                            onWtChanged: strip.applyFont(this)
                            Component.onCompleted: strip.applyFont(this)
                            color: "white"
                            anchors.verticalCenter: parent.verticalCenter
                        }
                    }
                }
                CreditIcon {
                    visible: !strip.caption
                    size: strip.fs * 1.1
                    path: plate.modelData.path
                    stroke: "#303030"
                    anchors.verticalCenter: parent.verticalCenter
                }
                Text {
                    textFormat: Text.PlainText
                    visible: !strip.caption && plate.modelData.label !== ""
                    text: plate.modelData.label
                    property var qf: plate.modelData.qfont
                    readonly property real px: strip.fs * 0.7
                    readonly property int wt: Font.Bold
                    onPxChanged: strip.applyFont(this)
                    onWtChanged: strip.applyFont(this)
                    Component.onCompleted: strip.applyFont(this)
                    color: "#606060"
                    anchors.verticalCenter: parent.verticalCenter
                }
                Column {
                    anchors.verticalCenter: parent.verticalCenter
                    Text {
                        textFormat: Text.PlainText
                        objectName: "creditName"
                        text: plate.modelData.name
                        property var qf: plate.modelData.qfont
                        readonly property real px: strip.fs
                        readonly property int wt: strip.weight
                        onPxChanged: strip.applyFont(this)
                        onWtChanged: strip.applyFont(this)
                        Component.onCompleted: strip.applyFont(this)
                        color: strip.caption ? "white" : "#141414"
                        style: strip.caption ? Text.Outline : Text.Normal
                        styleColor: "#202020"
                    }
                    Text {
                        textFormat: Text.PlainText
                        visible: plate.hasSub
                        text: plate.modelData.sub
                        property var qf: plate.modelData.qfont
                        readonly property real px: strip.fs * 0.65
                        readonly property int wt: Font.Normal
                        onPxChanged: strip.applyFont(this)
                        onWtChanged: strip.applyFont(this)
                        Component.onCompleted: strip.applyFont(this)
                        color: strip.caption ? "#e0e0e0" : "#505050"
                        style: strip.caption ? Text.Outline : Text.Normal
                        styleColor: "#202020"
                    }
                }
            }
        }
    }
}

import QtQuick

// 製作資訊名牌的圖示：24×24 的線條路徑照 size 縮放。
// 用 QtQuick 內建的 Canvas 畫 SVG 路徑（Context2D 的 path 收 SVG 路徑字串）；不用 QtQuick.Shapes——
// 發行資料夾只帶 import QtQuick 用得到的 QML 模組（release/allowlist.txt），Shapes 不在裡面
Canvas {
    id: icon
    property real size: 20
    property string path: ""
    property color stroke: "#303030"
    width: size
    height: size
    antialiasing: true
    onPathChanged: requestPaint()
    onStrokeChanged: requestPaint()
    onSizeChanged: requestPaint()
    onPaint: {
        const ctx = getContext("2d")
        ctx.reset()
        ctx.clearRect(0, 0, width, height)
        if (icon.path === "")
            return
        ctx.save()
        ctx.scale(width / 24, height / 24)
        ctx.lineWidth = 1.8
        ctx.lineCap = "round"
        ctx.lineJoin = "round"
        ctx.strokeStyle = icon.stroke
        ctx.beginPath()
        ctx.path = icon.path
        ctx.stroke()
        ctx.restore()
    }
}

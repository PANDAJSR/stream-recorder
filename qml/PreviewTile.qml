import QtQuick
import QtQuick.Layouts
import RinUI as Rin

Rectangle {
    id: tile
    required property string key
    required property string label
    required property bool online
    required property bool armed
    required property bool recording
    required property bool splitting
    required property int seconds
    required property string message
    required property string lastFile

    property int generation: -1
    property bool hasFrame: false
    property real lastFrameAt: 0
    property bool stale: false
    readonly property color ink: "#1c2634"
    readonly property color muted: "#5b6878"

    height: content.implicitHeight + 20
    color: "white"
    border.color: recording ? "#dc8a93" : "#d9e0e8"
    radius: 10

    function duration(value) {
        function pad(n) { return String(n).padStart(2, "0") }
        return pad(Math.floor(value / 3600)) + ":" +
               pad(Math.floor(value / 60) % 60) + ":" + pad(value % 60)
    }

    function status(value) {
        const states = {
            "Connecting…": "正在连接…", "Live": "直播中", "Offline": "离线",
            "Waiting for video…": "等待视频…", "Recording": "录制中",
            "Waiting for a keyframe…": "等待关键帧…",
            "Splitting at a keyframe…": "正在等待关键帧分割…",
            "Offline · will resume recording": "离线，恢复后继续录制"
        }
        return states[value] || value
    }

    onOnlineChanged: {
        if (!online) {
            generation = -1
            hasFrame = false
            lastFrameAt = 0
            stale = false
            preview.source = ""
        }
    }

    Timer {
        interval: 125
        repeat: true
        running: tile.online && tile.visible
        onTriggered: {
            const now = Date.now()
            const frame = Recorder.preview(tile.key, tile.generation)
            if (frame.length) {
                const at = frame.indexOf("|")
                tile.generation = Number(frame.slice(0, at))
                tile.lastFrameAt = now
                preview.source = frame.slice(at + 1)
            }
            tile.stale = tile.hasFrame && now - tile.lastFrameAt > 2500
        }
    }

    ColumnLayout {
        id: content
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: 10
        spacing: 8

        RowLayout {
            Layout.fillWidth: true
            Rectangle {
                implicitWidth: 7
                implicitHeight: 7
                radius: 4
                color: tile.recording ? "#cb3548" : tile.online ? "#28845e" : "#8491a1"
            }
            Text {
                Layout.fillWidth: true
                text: tile.label
                elide: Text.ElideRight
                color: tile.ink
                font.family: "Segoe UI"
                font.weight: Font.DemiBold
                font.pixelSize: 15
            }
            Text {
                visible: tile.recording
                color: "#a52436"
                text: tile.duration(tile.seconds)
                font.family: "Consolas"
                font.pixelSize: 13
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: width * 9 / 16
            color: "#182330"
            radius: 5
            clip: true
            Image {
                id: preview
                anchors.fill: parent
                fillMode: Image.PreserveAspectFit
                cache: false
                retainWhileLoading: true
                onStatusChanged: {
                    if (status === Image.Ready && tile.online)
                        tile.hasFrame = true
                }
            }
            Text {
                anchors.centerIn: parent
                visible: !tile.hasFrame
                text: tile.online ? "等待画面" : "离线"
                color: "#d2dce9"
                font.pixelSize: 13
            }
        }

        Text {
            Layout.fillWidth: true
            text: tile.stale ? "预览暂未更新 · " + tile.status(tile.message) : tile.status(tile.message)
            color: tile.stale ? "#8a4d16" : tile.muted
            elide: Text.ElideRight
            font.pixelSize: 12
        }

        GridLayout {
            Layout.fillWidth: true
            columns: width >= 254 ? 3 : width >= 168 ? 2 : 1
            columnSpacing: 6
            rowSpacing: 4
            Rin.Button {
                text: tile.armed ? "停止录制" : "开始录制"
                highlighted: tile.online && !tile.armed
                enabled: tile.online || tile.armed
                onClicked: Recorder.command(tile.key, tile.armed ? "stop" : "start")
            }
            Rin.Button {
                text: "分割"
                enabled: tile.recording && !tile.splitting
                onClicked: Recorder.command(tile.key, "split")
            }
            Rin.Button {
                text: "打开上一段"
                enabled: tile.lastFile.length > 0
                onClicked: Qt.openUrlExternally(Recorder.file_url(tile.lastFile))
            }
        }
    }
}

import QtQuick
import QtQuick.Controls.Basic as Controls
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
    required property bool previewEnabled

    property int generation: -1
    property bool hasFrame: false
    property real lastFrameAt: 0
    property bool stale: false
    readonly property bool compactActions: width < 405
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
            "Connecting…": "正在连接…", "Offline": "离线",
            "Waiting for video…": "等待视频…", "Recording": "录制中",
            "Waiting for a keyframe…": "等待关键帧…",
            "Splitting at a keyframe…": "正在等待关键帧分割…",
            "Offline · will resume recording": "离线，恢复后继续录制"
        }
        return states[value] || value
    }

    function resetPreview() {
        generation = -1
        hasFrame = false
        lastFrameAt = 0
        stale = false
        preview.source = ""
    }

    onOnlineChanged: {
        if (!online)
            resetPreview()
    }

    onPreviewEnabledChanged: {
        if (!previewEnabled)
            resetPreview()
    }

    component TileButton: Rin.Button {
        required property string label
        Layout.minimumWidth: tile.compactActions ? 29 : implicitWidth
        Layout.preferredWidth: tile.compactActions ? 29 : implicitWidth
        text: tile.compactActions ? "" : label
        Accessible.name: label
        Controls.ToolTip.text: label
        Controls.ToolTip.visible: hovered
        Controls.ToolTip.delay: 350
    }

    Timer {
        interval: 32
        repeat: true
        running: tile.online && tile.previewEnabled && tile.visible
        onTriggered: {
            const now = Date.now()
            const token = Recorder.preview_token(tile.key, tile.generation)
            if (token.length) {
                tile.generation = Number(token.slice(token.indexOf("/") + 1))
                tile.lastFrameAt = now
                preview.source = "image://preview/" + token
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
                    if (status === Image.Ready && tile.online && tile.previewEnabled)
                        tile.hasFrame = true
                }
            }
            Text {
                anchors.centerIn: parent
                visible: !tile.hasFrame
                text: !tile.online ? "离线" : tile.previewEnabled ? "等待画面" : "预览已暂停"
                color: "#d2dce9"
                font.pixelSize: 13
            }
        }

        Text {
            readonly property string streamStatus: tile.message === "Live" ? "" : tile.status(tile.message)
            Layout.fillWidth: true
            visible: text.length > 0
            text: tile.stale ? (streamStatus.length ? "预览暂未更新 · " + streamStatus : "预览暂未更新")
                             : streamStatus
            color: tile.stale ? "#8a4d16" : tile.muted
            elide: Text.ElideRight
            font.pixelSize: 12
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 4
            TileButton {
                label: tile.armed ? "停止录制" : "开始录制"
                icon.name: tile.armed ? "ic_fluent_stop_20_regular" : "ic_fluent_record_20_regular"
                highlighted: tile.online && !tile.armed
                enabled: tile.online || tile.armed
                onClicked: Recorder.command(tile.key, tile.armed ? "stop" : "start")
            }
            TileButton {
                label: "分割"
                icon.name: "ic_fluent_cut_20_regular"
                enabled: tile.recording && !tile.splitting
                onClicked: Recorder.command(tile.key, "split")
            }
            TileButton {
                label: "打开上一段"
                icon.name: "ic_fluent_folder_open_20_regular"
                enabled: tile.lastFile.length > 0
                onClicked: Qt.openUrlExternally(Recorder.file_url(tile.lastFile))
            }
            TileButton {
                label: tile.previewEnabled ? "暂停预览" : "继续预览"
                icon.name: tile.previewEnabled ? "ic_fluent_pause_20_regular" : "ic_fluent_play_20_regular"
                enabled: tile.online
                onClicked: Recorder.command(tile.key, tile.previewEnabled ? "pause-preview" : "resume-preview")
            }
            Item { Layout.fillWidth: true }
        }
    }
}

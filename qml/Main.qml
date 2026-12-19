import QtQuick
import QtQuick.Controls.Basic as Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import RinUI as Rin

Controls.ApplicationWindow {
    id: window
    width: 1160
    height: 800
    minimumWidth: 720
    minimumHeight: 510
    visible: true
    title: "Stream Recorder"
    color: "#101216"

    property color ink: "#f0f2f7"
    property color muted: "#a9b2c2"
    property color panel: "#191d24"
    property color stroke: "#2e3542"
    property color accent: "#8dc9fb"
    property string connectionText: "输入 Mac 上 SRS 的地址以发现推流。"
    property bool connected: false
    property int online: 0
    property int recording: 0

    ListModel { id: sources }

    function refresh() {
        const state = JSON.parse(Recorder.snapshot())
        connectionText = state.message || ""
        connected = state.connected || false
        const items = state.streams || []
        let live = 0
        let active = 0
        for (let i = 0; i < sources.count; ++i) {
            if (!items.some(item => item.id === sources.get(i).key)) {
                sources.remove(i)
                i--
            }
        }
        for (const item of items) {
            if (item.online) live++
            if (item.recording) active++
            const row = {
                key: item.id, label: item.label, online: item.online,
                armed: item.armed, recording: item.recording, splitting: item.splitting,
                seconds: item.seconds, message: item.message, lastFile: item.last_file
            }
            let index = -1
            for (let i = 0; i < sources.count; ++i) {
                if (sources.get(i).key === row.key) {
                    index = i
                    break
                }
            }
            if (index < 0) sources.append(row)
            else sources.set(index, row)
        }
        online = live
        recording = active
    }

    function connectServer() {
        Recorder.connect_server(api.text, playback.text, folder.text)
    }

    Component.onCompleted: {
        const settings = JSON.parse(Recorder.settings())
        api.text = settings.api
        playback.text = settings.playback
        folder.text = settings.folder
        if (api.text.length && playback.text.length && folder.text.length)
            connectServer()
    }

    Timer { interval: 300; running: true; repeat: true; onTriggered: window.refresh() }

    FolderDialog {
        id: chooseFolder
        title: "选择录制目录"
        onAccepted: folder.text = Recorder.file_path(selectedFolder.toString())
    }

    component Entry: Controls.TextField {
        color: window.ink
        placeholderTextColor: window.muted
        selectionColor: "#356184"
        selectedTextColor: "white"
        font.family: "Segoe UI"
        font.pixelSize: 13
        leftPadding: 10
        rightPadding: 10
        implicitHeight: 35
        background: Rectangle {
            color: "#111419"
            radius: 5
            border.color: parent.activeFocus ? window.accent : window.stroke
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 24
        spacing: 16

        RowLayout {
            Layout.fillWidth: true
            Text {
                text: "Stream Recorder"
                color: window.ink
                font.family: "Segoe UI"
                font.pixelSize: 30
                font.weight: Font.DemiBold
            }
            Item { Layout.fillWidth: true }
            Rectangle {
                implicitWidth: totals.implicitWidth + 22
                implicitHeight: 30
                radius: 6
                color: window.panel
                border.color: window.stroke
                Text {
                    id: totals
                    anchors.centerIn: parent
                    text: window.online + " 路在线  ·  " + window.recording + " 路录制"
                    color: window.muted
                    font.family: "Segoe UI"
                    font.pixelSize: 12
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: connection.implicitHeight + 24
            radius: 8
            color: window.panel
            border.color: window.stroke
            ColumnLayout {
                id: connection
                anchors.fill: parent
                anchors.margins: 12
                spacing: 8
                RowLayout {
                    spacing: 8
                    Text { text: "SRS API"; color: window.ink; Layout.preferredWidth: 72 }
                    Entry {
                        id: api
                        Layout.fillWidth: true
                        placeholderText: "http://Mac-IP:1985"
                        onAccepted: window.connectServer()
                    }
                    Text { text: "HTTP-FLV"; color: window.ink }
                    Entry {
                        id: playback
                        Layout.fillWidth: true
                        placeholderText: "http://Mac-IP:18080"
                        onAccepted: window.connectServer()
                    }
                    Rin.Button {
                        text: "连接 SRS"
                        highlighted: true
                        enabled: api.text.length > 0 && playback.text.length > 0
                        onClicked: window.connectServer()
                    }
                }
                RowLayout {
                    spacing: 8
                    Text { text: "录制目录"; color: window.ink; Layout.preferredWidth: 72 }
                    Entry { id: folder; Layout.fillWidth: true }
                    Rin.Button {
                        text: "浏览"
                        onClicked: {
                            const url = Recorder.file_url(folder.text)
                            if (url.length) chooseFolder.currentFolder = url
                            chooseFolder.open()
                        }
                    }
                }
                Text {
                    Layout.fillWidth: true
                    color: window.connected ? "#84d6b0" : window.muted
                    text: window.connectionText === "Connected to SRS"
                          ? "已连接到 SRS" : window.connectionText
                    elide: Text.ElideRight
                    font.pixelSize: 12
                }
            }
        }

        Item {
            Layout.fillHeight: true
            Layout.fillWidth: true
            Rectangle {
                anchors.fill: parent
                visible: sources.count === 0
                color: "#14171d"
                radius: 8
                border.color: window.stroke
                Text {
                    anchors.centerIn: parent
                    text: window.connected ? "等待 SRS 上的推流" : "连接 SRS 后显示视频墙"
                    color: window.muted
                    font.pixelSize: 15
                }
            }
            Flickable {
                id: wall
                anchors.fill: parent
                visible: sources.count > 0
                clip: true
                contentWidth: width
                contentHeight: grid.height
                boundsBehavior: Flickable.StopAtBounds
                Controls.ScrollBar.vertical: Controls.ScrollBar {}
                Grid {
                    id: grid
                    width: wall.width
                    columns: wall.width < 740 ? 1 : wall.width < 1440 ? 2 : 3
                    spacing: 12
                    Repeater {
                        model: sources
                        delegate: PreviewTile {
                            width: (grid.width - (grid.columns - 1) * grid.spacing) / grid.columns
                        }
                    }
                }
            }
        }
    }
}

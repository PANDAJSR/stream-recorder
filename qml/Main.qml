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
    color: "#f3f5f8"
    palette.window: window.color
    palette.windowText: window.ink
    palette.base: "white"
    palette.text: window.ink
    palette.highlight: window.accent
    palette.highlightedText: "white"

    readonly property color ink: "#1c2634"
    readonly property color secondaryInk: "#5b6878"
    readonly property color line: "#d9e0e8"
    readonly property color accent: "#246bb2"
    property string connectionText: ""
    property bool connected: false
    property int online: 0
    property int recording: 0
    property int gridColumns: 2
    property int requestNumber: 0
    property int pendingRequest: 0
    property string toolbarError: ""

    ListModel { id: sources }

    function refresh() {
        const state = JSON.parse(Recorder.snapshot())
        connectionText = state.message || ""
        connected = state.connected || false
        gridColumns = state.columns || 2
        const result = state.options_result
        if (pendingRequest && result && result.request === pendingRequest) {
            pendingRequest = 0
            if (options.visible) {
                options.error = result.error || ""
                if (!result.error)
                    options.close()
            } else {
                toolbarError = result.error || ""
            }
        }

        let live = 0
        let active = 0
        const items = state.streams || []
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
                seconds: item.seconds, message: item.message, lastFile: item.last_file,
                previewEnabled: item.preview_enabled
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

    function applySettings(api, playback, folder, columns, segmentSeconds, webdav, webdavUser, webdavPassword, webdavFolder, vps, vpsToken, streamKey) {
        toolbarError = ""
        pendingRequest = ++requestNumber
        Recorder.apply_settings(pendingRequest, api, playback, folder, columns, segmentSeconds, webdav, webdavUser, webdavPassword, webdavFolder, vps, vpsToken, streamKey)
    }

    function resizeGrid(columns) {
        const current = JSON.parse(Recorder.settings())
        applySettings(current.api, current.playback, current.folder, columns)
    }

    Component.onCompleted: refresh()

    Timer { interval: 250; running: true; repeat: true; onTriggered: window.refresh() }

    FolderDialog {
        id: chooseFolder
        title: "选择录制目录"
        onAccepted: {
            const path = Recorder.file_path(selectedFolder.toString())
            if (path.length)
                folder.text = path
            else
                options.error = "无法读取所选目录，请手动输入完整路径。"
        }
    }

    component Entry: Controls.TextField {
        color: window.ink
        placeholderTextColor: window.secondaryInk
        font.family: "Segoe UI"
        font.pixelSize: 13
        leftPadding: 11
        rightPadding: 11
        implicitHeight: 36
        selectByMouse: true
        background: Rectangle {
            color: "white"
            radius: 6
            border.color: parent.activeFocus ? window.accent : window.line
        }
    }

    Controls.Dialog {
        id: options
        parent: Controls.Overlay.overlay
        anchors.centerIn: parent
        width: Math.min(540, window.width - 40)
        title: "选项"
        padding: 20
        modal: true
        closePolicy: window.pendingRequest ? Controls.Popup.NoAutoClose : Controls.Popup.CloseOnEscape
        property string error: ""

        onAboutToShow: {
            const current = JSON.parse(Recorder.settings())
            api.text = current.api
            playback.text = current.playback
            folder.text = current.folder
            segmentSeconds.value = current.segment_seconds || 15
            webdav.text = current.webdav || ""
            webdavUser.text = current.webdav_user || ""
            webdavPassword.text = current.webdav_password || ""
            webdavFolder.text = current.webdav_folder || "carnival/segments"
            vps.text = current.vps || ""
            vpsToken.text = current.vps_token || ""
            streamKey.text = current.stream_key || "pgm"
            error = ""
        }

        background: Rectangle {
            color: "white"
            radius: 12
            border.color: window.line
        }

        header: Text {
            text: options.title
            color: window.ink
            font.family: "Segoe UI"
            font.pixelSize: 22
            font.weight: Font.DemiBold
            leftPadding: 20
            topPadding: 18
        }

        contentItem: ColumnLayout {
            spacing: 14
            GridLayout {
                Layout.fillWidth: true
                columns: 2
                columnSpacing: 12
                rowSpacing: 10
                Text { text: "SRS API"; color: window.ink }
                Entry { id: api; Layout.fillWidth: true; placeholderText: "http://Mac-IP:1985" }
                Text { text: "HTTP-FLV"; color: window.ink }
                Entry { id: playback; Layout.fillWidth: true; placeholderText: "http://Mac-IP:18080" }
                Text { text: "录制目录"; color: window.ink }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 6
                    Entry { id: folder; Layout.fillWidth: true }
                    Rin.Button {
                        text: "浏览"
                        enabled: !window.pendingRequest
                        onClicked: {
                            const url = Recorder.file_url(folder.text)
                            if (url.length) chooseFolder.currentFolder = url
                            chooseFolder.open()
                        }
                    }
                }
                Text { text: "自动分段（秒）"; color: window.ink }
                Controls.SpinBox { id: segmentSeconds; from: 10; to: 30; stepSize: 5; editable: true; Layout.fillWidth: true }
                Text { text: "云盘 WebDAV"; color: window.ink }
                Entry { id: webdav; Layout.fillWidth: true; placeholderText: "http://SeewoPan主机:8088" }
                Text { text: "云盘用户名"; color: window.ink }
                Entry { id: webdavUser; Layout.fillWidth: true }
                Text { text: "云盘密码"; color: window.ink }
                Entry { id: webdavPassword; Layout.fillWidth: true; echoMode: TextInput.Password }
                Text { text: "云盘目录"; color: window.ink }
                Entry { id: webdavFolder; Layout.fillWidth: true; placeholderText: "carnival/segments" }
                Text { text: "VPS 地址"; color: window.ink }
                Entry { id: vps; Layout.fillWidth: true; placeholderText: "https://live.example.com" }
                Text { text: "录制器 Token"; color: window.ink }
                Entry { id: vpsToken; Layout.fillWidth: true; echoMode: TextInput.Password }
                Text { text: "流标识"; color: window.ink }
                Entry { id: streamKey; Layout.fillWidth: true; placeholderText: "pgm" }
            }
            Text {
                Layout.fillWidth: true
                text: options.error || "更改目录后，下一段或下次录制会写入新目录。"
                color: options.error.length ? "#a32835" : window.secondaryInk
                wrapMode: Text.Wrap
                font.pixelSize: 13
            }
            RowLayout {
                Layout.fillWidth: true
                Item { Layout.fillWidth: true }
                Rin.Button {
                    text: "取消"
                    enabled: !window.pendingRequest
                    onClicked: options.close()
                }
                Rin.Button {
                    text: window.pendingRequest ? "保存中…" : "保存"
                    highlighted: true
                    enabled: !window.pendingRequest && folder.text.trim().length > 0
                    onClicked: {
                        options.error = ""
                        window.applySettings(api.text, playback.text, folder.text, window.gridColumns, segmentSeconds.value, webdav.text, webdavUser.text, webdavPassword.text, webdavFolder.text, vps.text, vpsToken.text, streamKey.text)
                    }
                }
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 22
        spacing: 14

        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            Text {
                text: "Stream Recorder"
                color: window.ink
                font.family: "Segoe UI"
                font.pixelSize: 26
                font.weight: Font.DemiBold
            }
            Item { Layout.fillWidth: true }
            Text {
                text: window.online + " 路在线 · " + window.recording + " 路录制"
                color: window.secondaryInk
                font.pixelSize: 13
            }
            Rin.Button {
                text: "−"
                Accessible.name: "减少视频墙列数"
                enabled: window.gridColumns > 1 && !window.pendingRequest
                onClicked: window.resizeGrid(window.gridColumns - 1)
            }
            Text {
                text: window.gridColumns + " 列"
                color: window.ink
                font.pixelSize: 13
            }
            Rin.Button {
                text: "+"
                Accessible.name: "增加视频墙列数"
                enabled: window.gridColumns < 4 && !window.pendingRequest
                onClicked: window.resizeGrid(window.gridColumns + 1)
            }
            Rin.Button {
                text: "打开录制目录"
                icon.name: "ic_fluent_folder_open_20_regular"
                enabled: !window.pendingRequest
                onClicked: {
                    const url = Recorder.recording_folder_url()
                    window.toolbarError = url.length && Qt.openUrlExternally(url)
                        ? "" : "无法打开录制目录，请检查选项中的路径。"
                }
            }
            Rin.Button {
                text: "选项"
                enabled: !window.pendingRequest
                onClicked: options.open()
            }
        }

        Text {
            Layout.fillWidth: true
            visible: text.length > 0
            text: window.toolbarError || window.connectionText
            color: window.toolbarError ? "#a32835" : window.connected ? "#256446" : window.secondaryInk
            font.pixelSize: 12
            elide: Text.ElideRight
        }

        Item {
            Layout.fillHeight: true
            Layout.fillWidth: true
            Rectangle {
                anchors.fill: parent
                visible: sources.count === 0
                color: "#ffffff"
                radius: 10
                border.color: window.line
                Text {
                    anchors.centerIn: parent
                    text: window.connected ? "等待 SRS 上的推流" : "在「选项」中设置 SRS 连接"
                    color: window.secondaryInk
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
                    width: wall.width - 12
                    columns: window.gridColumns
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

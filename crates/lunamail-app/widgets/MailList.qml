import QtQuick
import Quickshell
import Quickshell.Io
import qs.Common
import qs.Widgets

Item {
    id: root
    property int unread: 0
    property var items: []
    property string openId: ""
    property bool syncing: false
    property string syncError: ""

    function reload() { if (!load.running) load.running = true }
    function act(args) {
        if (args.length && args[0] === "sync" && syncing) return
        Quickshell.execDetached(["@BIN@", "--widget-action"].concat(args))
        if (args[0] === "sync") {
            syncing = true
            syncError = ""
        }
        soon.restart()
    }
    Process {
        id: load
        command: ["@BIN@", "--widget-json"]
        stdout: StdioCollector {
            onStreamFinished: {
                try {
                    const d = JSON.parse(text)
                    root.unread = d.unread || 0
                    root.items = d.items || []
                    root.syncing = !!d.sync_running
                    root.syncError = d.sync_error || ""
                } catch (e) { root.syncError = "Unable to load inbox" }
            }
        }
    }
    Timer { interval: root.syncing ? 900 : 12000; running: true; repeat: true; triggeredOnStart: true; onTriggered: root.reload() }
    Timer { id: soon; interval: 450; onTriggered: root.reload() }

    component Action: StyledText {
        property var args: []
        property bool muted: false
        color: muted ? Theme.surfaceVariantText : Theme.primary
        font.pixelSize: 12
        MouseArea { anchors.fill: parent; anchors.margins: -5; cursorShape: Qt.PointingHandCursor; onClicked: root.act(parent.args) }
    }

    Rectangle {
        anchors.fill: parent
        radius: 16
        color: Theme.surfaceContainer
        border.width: 1
        border.color: Theme.surfaceVariantText
    }
    Column {
        anchors.fill: parent
        anchors.margins: 14
        spacing: 10
        Row {
            width: parent.width
            spacing: 10
            StyledText { text: "LunaMail"; color: Theme.surfaceText; font.pixelSize: 20; font.bold: true }
            Rectangle { radius: 10; color: Theme.surfaceVariant; height: 22; width: unreadLabel.implicitWidth + 14; anchors.verticalCenter: parent.verticalCenter
                StyledText { id: unreadLabel; anchors.centerIn: parent; text: root.unread + " unread"; color: Theme.surfaceText; font.pixelSize: 11 }
            }
            Item { width: 1; height: 1 }
            Action { text: "Clear unread"; args: ["clear-unread"]; muted: root.unread === 0; visible: root.unread > 0 }
        }
        Row {
            spacing: 16
            height: 24
            Row {
                spacing: 5
                Text { id: refreshIcon; text: "↻"; color: root.syncing ? Theme.primary : Theme.surfaceVariantText; font.pixelSize: 18; anchors.verticalCenter: parent.verticalCenter
                    RotationAnimation on rotation { running: root.syncing; from: 0; to: 360; duration: 850; loops: Animation.Infinite }
                }
                Action { text: root.syncing ? "Checking mail…" : "Check mail"; args: ["sync"]; muted: root.syncing }
            }
            Action { text: "Compose"; args: ["compose"] }
            Item { width: 1; height: 1 }
        }
        StyledText { visible: root.syncError.length > 0; width: parent.width; text: root.syncError; color: "#d65b5b"; font.pixelSize: 11; elide: Text.ElideRight }
        Rectangle { width: parent.width; height: 1; color: Theme.surfaceVariantText }
        ListView {
            id: list
            width: parent.width
            height: Math.max(0, parent.height - 90)
            clip: true
            spacing: 5
            model: root.items
            delegate: Rectangle {
                id: mail
                required property var modelData
                readonly property bool expanded: root.openId === modelData.id
                width: ListView.view.width
                height: mailContent.implicitHeight + 16
                radius: 10
                color: expanded ? Theme.surfaceVariant : (modelData.unread ? Theme.surface : "transparent")
                border.width: modelData.unread ? 1 : 0
                border.color: Theme.surfaceVariantText
                Column {
                    id: mailContent
                    anchors { left: parent.left; right: parent.right; top: parent.top; margins: 9 }
                    spacing: 4
                    Row {
                        width: parent.width
                        spacing: 8
                        Rectangle {
                            id: senderAvatar
                            width: 34; height: 34; radius: 17
                            color: Theme.primary
                            clip: true
                            anchors.verticalCenter: parent.verticalCenter
                            StyledText {
                                anchors.centerIn: parent
                                text: mail.modelData.initials || "?"
                                color: "white"
                                font.pixelSize: 12
                                font.bold: true
                            }
                            Image {
                                anchors.fill: parent
                                source: mail.modelData.avatar_url || ""
                                visible: status === Image.Ready
                                asynchronous: true
                                cache: true
                                fillMode: Image.PreserveAspectCrop
                                sourceSize.width: 96
                                sourceSize.height: 96
                            }
                        }
                        Column {
                            width: parent.width - senderAvatar.width - 8
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: 2
                            Row {
                                width: parent.width
                                spacing: 5
                                Rectangle { width: 7; height: 7; radius: 4; color: mail.modelData.unread ? Theme.primary : "transparent"; anchors.verticalCenter: parent.verticalCenter }
                                StyledText { width: parent.width - 12; text: mail.modelData.from || "Unknown sender"; color: Theme.surfaceText; font.pixelSize: 12; font.bold: mail.modelData.unread; elide: Text.ElideRight }
                            }
                            StyledText { width: parent.width; text: mail.modelData.from_email || ""; color: Theme.surfaceVariantText; font.pixelSize: 10; elide: Text.ElideRight }
                        }
                        TapHandler { onTapped: root.openId = mail.expanded ? "" : mail.modelData.id }
                    }
                    Row {
                        width: parent.width
                        spacing: 5
                        StyledText { width: parent.width - 20; text: mail.modelData.subject || "(No subject)"; color: Theme.surfaceText; font.pixelSize: 13; font.bold: mail.modelData.unread; elide: Text.ElideRight }
                        StyledText { visible: !!mail.modelData.starred; text: "★"; color: "#e5ad32"; font.pixelSize: 13 }
                    }
                    StyledText { width: parent.width; text: mail.modelData.body || ""; color: Theme.surfaceVariantText; font.pixelSize: 11; maximumLineCount: mail.expanded ? 8 : 1; elide: Text.ElideRight; wrapMode: Text.Wrap }
                    Row {
                        visible: mail.expanded
                        spacing: 12
                        Action { text: "Open"; args: ["open", mail.modelData.account, mail.modelData.id] }
                        Action { text: mail.modelData.unread ? "Mark read" : "Mark unread"; args: [mail.modelData.unread ? "read" : "unread", mail.modelData.account, mail.modelData.id] }
                        Action { text: mail.modelData.starred ? "Unstar" : "Star"; args: [mail.modelData.starred ? "unstar" : "star", mail.modelData.account, mail.modelData.id] }
                        Action { text: "Archive"; args: ["archive", mail.modelData.account, mail.modelData.id] }
                        Action { text: "Trash"; args: ["trash", mail.modelData.account, mail.modelData.id] }
                    }
                }
            }
            StyledText { anchors.centerIn: parent; visible: root.items.length === 0; text: "Your inbox is up to date"; color: Theme.surfaceVariantText; font.pixelSize: 12 }
        }
    }
}

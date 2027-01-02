import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import qs.Common
import qs.Widgets

Item {
    id: root
    property int unread: 0
    property var items: []
    property var accounts: []
    property string account: ""
    property int viewUnread: 0
    property string unreadAccount: ""
    property string openId: ""
    property bool syncing: false
    property real askedAt: 0
    property string syncError: ""
    // True when the parent already draws a popout with its own header.
    property bool embedded: false

    function reload() { if (!load.running) load.running = true }
    function act(args) {
        if (args.length && args[0] === "sync" && syncing) return
        Quickshell.execDetached(["@BIN@", "--widget-action"].concat(args))
        if (args[0] === "sync") {
            syncing = true
            askedAt = Math.floor(Date.now() / 1000)
            syncError = ""
        }
        soon.restart()
    }
    function timeLabel(ms) {
        if (!ms) return ""
        const d = new Date(ms)
        const now = new Date()
        const sameDay = d.toDateString() === now.toDateString()
        if (sameDay) {
            return d.toLocaleTimeString(Qt.locale(), "hh:mm")
        }
        return d.toLocaleDateString(Qt.locale(), "dd MMM")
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
                    root.accounts = d.accounts || []
                    root.account = d.selected_account || ""
                    root.viewUnread = d.view_unread || 0
                    root.unreadAccount = d.unread_account || ""
                    const waiting = Date.now() / 1000 - root.askedAt < 60 && !d.sync_error && (d.last_sync_completed_at || 0) < root.askedAt
                    root.syncing = !!d.sync_running || waiting
                    root.syncError = d.sync_error || ""
                } catch (e) { root.syncError = "Unable to load inbox" }
            }
        }
    }
    Timer { interval: root.syncing ? 900 : 3000; running: true; repeat: true; triggeredOnStart: true; onTriggered: root.reload() }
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
        color: root.embedded ? "transparent" : Theme.surfaceContainer
        border.width: root.embedded ? 0 : 1
        border.color: Theme.surfaceVariantText
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: root.embedded ? 0 : 14
        spacing: 10

        // Title row: only for the desktop widget. The DMS bar has its own header.
        RowLayout {
            visible: !root.embedded
            Layout.fillWidth: true
            spacing: 8
            StyledText { text: "LunaMail"; color: Theme.surfaceText; font.pixelSize: 19; font.bold: true }
            Rectangle {
                visible: root.unread > 0
                radius: 10
                color: Theme.surfaceVariant
                implicitHeight: 22
                implicitWidth: unreadLabel.implicitWidth + 14
                StyledText { id: unreadLabel; anchors.centerIn: parent; text: root.unread + " unread" + (root.unreadAccount ? " · " + root.unreadAccount : ""); color: Theme.surfaceText; font.pixelSize: 11 }
            }
            Item { Layout.fillWidth: true }
        }

        // Toolbar: check mail, compose, clear unread. All controls aligned on one line.
        RowLayout {
            Layout.fillWidth: true
            spacing: 14
            RowLayout {
                spacing: 4
                Text {
                    id: refreshIcon
                    text: "↻"
                    color: root.syncing ? Theme.primary : Theme.surfaceVariantText
                    font.pixelSize: 16
                    RotationAnimation on rotation { running: root.syncing; from: 0; to: 360; duration: 850; loops: Animation.Infinite }
                }
                Action { text: root.syncing ? "Checking mail…" : "Check mail"; args: ["sync"]; muted: root.syncing }
            }
            Action { text: "Compose"; args: ["compose"] }
            Action { text: "Clear unread"; args: ["clear-unread", root.account]; visible: root.viewUnread > 0 }
            Item { Layout.fillWidth: true }
            Rectangle {
                visible: root.embedded && root.unread > 0
                radius: 10
                color: Theme.surfaceVariant
                implicitHeight: 20
                implicitWidth: badgeLabel.implicitWidth + 12
                StyledText { id: badgeLabel; anchors.centerIn: parent; text: root.unread + " unread"; color: Theme.surfaceText; font.pixelSize: 10 }
            }
        }

        // Account selector: which inbox is listed below. The unread badge is
        // set separately, in LunaMail's Settings.
        Flow {
            visible: root.accounts.length > 0
            Layout.fillWidth: true
            spacing: 6
            Repeater {
                model: [{ id: "", email: "All accounts", unread: 0 }].concat(root.accounts)
                delegate: Rectangle {
                    id: chip
                    required property var modelData
                    readonly property bool current: root.account === modelData.id
                    radius: 11
                    implicitHeight: 22
                    implicitWidth: chipLabel.implicitWidth + 16
                    color: current ? Theme.primary : Theme.surfaceVariant
                    StyledText {
                        id: chipLabel
                        anchors.centerIn: parent
                        text: chip.modelData.email + (chip.modelData.unread > 0 ? " (" + chip.modelData.unread + ")" : "")
                        color: chip.current ? "white" : Theme.surfaceText
                        font.pixelSize: 11
                    }
                    MouseArea {
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        onClicked: { root.account = chip.modelData.id; root.openId = ""; root.act(["select-account", chip.modelData.id]) }
                    }
                }
            }
        }

        StyledText {
            visible: root.syncError.length > 0
            Layout.fillWidth: true
            text: root.syncError
            color: "#d65b5b"
            font.pixelSize: 11
            elide: Text.ElideRight
        }

        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Theme.surfaceVariantText; opacity: 0.6 }

        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 4
            model: root.items
            delegate: Rectangle {
                id: mail
                required property var modelData
                readonly property bool expanded: root.openId === modelData.id
                width: ListView.view.width
                implicitHeight: mailContent.implicitHeight + 20
                radius: 10
                color: expanded ? Theme.surfaceVariant : (modelData.unread ? Theme.surface : "transparent")
                border.width: modelData.unread ? 1 : 0
                border.color: Theme.surfaceVariantText

                // Declared first so it sits underneath: the action links on
                // top keep their own clicks, anywhere else expands the card.
                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: { if (!mail.expanded) root.act(["open", mail.modelData.account, mail.modelData.id]); root.openId = mail.expanded ? "" : mail.modelData.id }
                }

                ColumnLayout {
                    id: mailContent
                    anchors { left: parent.left; right: parent.right; top: parent.top; margins: 10 }
                    spacing: 4

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 10
                        Rectangle {
                            id: senderAvatar
                            Layout.alignment: Qt.AlignTop
                            width: 34; height: 34; radius: 17
                            color: Theme.primary
                            clip: true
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
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 1
                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 5
                                Rectangle {
                                    width: 7; height: 7; radius: 4
                                    color: mail.modelData.unread ? Theme.primary : "transparent"
                                    Layout.alignment: Qt.AlignVCenter
                                }
                                StyledText {
                                    Layout.fillWidth: true
                                    text: mail.modelData.from || "Unknown sender"
                                    color: Theme.surfaceText
                                    font.pixelSize: 13
                                    font.bold: mail.modelData.unread
                                    elide: Text.ElideRight
                                }
                                StyledText {
                                    text: root.timeLabel(mail.modelData.date)
                                    color: Theme.surfaceVariantText
                                    font.pixelSize: 10
                                }
                            }
                            StyledText {
                                Layout.fillWidth: true
                                Layout.leftMargin: 12
                                text: mail.modelData.from_email || ""
                                color: Theme.surfaceVariantText
                                font.pixelSize: 10
                                elide: Text.ElideRight
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.leftMargin: 56
                        spacing: 5
                        StyledText {
                            Layout.fillWidth: true
                            text: mail.modelData.subject || "(No subject)"
                            color: Theme.surfaceText
                            font.pixelSize: 13
                            font.bold: mail.modelData.unread
                            elide: Text.ElideRight
                        }
                        StyledText { visible: !!mail.modelData.starred; text: "★"; color: "#e5ad32"; font.pixelSize: 13 }
                    }

                    StyledText {
                        Layout.fillWidth: true
                        Layout.leftMargin: 56
                        text: mail.modelData.body || ""
                        color: Theme.surfaceVariantText
                        font.pixelSize: 11
                        maximumLineCount: mail.expanded ? 8 : 1
                        elide: Text.ElideRight
                        wrapMode: Text.Wrap
                    }

                    Row {
                        visible: mail.expanded
                        Layout.leftMargin: 56
                        spacing: 12
                        Action { text: "Open"; args: ["open", mail.modelData.account, mail.modelData.id] }
                        Action { text: mail.modelData.unread ? "Mark read" : "Mark unread"; args: [mail.modelData.unread ? "read" : "unread", mail.modelData.account, mail.modelData.id] }
                        Action { text: mail.modelData.starred ? "Unstar" : "Star"; args: [mail.modelData.starred ? "unstar" : "star", mail.modelData.account, mail.modelData.id] }
                        Action { text: "Archive"; args: ["archive", mail.modelData.account, mail.modelData.id] }
                        Action { text: "Trash"; args: ["trash", mail.modelData.account, mail.modelData.id] }
                    }
                }
            }
            StyledText {
                anchors.centerIn: parent
                visible: root.items.length === 0
                text: "Your inbox is up to date"
                color: Theme.surfaceVariantText
                font.pixelSize: 12
            }
        }
    }
}

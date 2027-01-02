import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PC
import org.kde.plasma.plasma5support as P5

PlasmoidItem {
    id: root
    property int unread: 0
    property var items: []
    property var accounts: []
    property string account: ""
    property int viewUnread: 0
    property string openId: ""
    property bool syncing: false
    property string syncError: ""
    readonly property string bin: "'" + "@BIN@".replace(/'/g, "'\\''") + "'"
    toolTipSubText: unread + " unread"
    function q(s) { return "'" + String(s).replace(/'/g, "'\\''") + "'" }
    function act(args) { if (args[0] === "sync" && syncing) return; run.connectSource(bin + " --widget-action " + args.map(q).join(" ")); if (args[0] === "sync") syncing = true; refreshSoon.restart() }
    function refresh() { run.connectSource(bin + " --widget-json") }
    P5.DataSource {
        id: run
        engine: "executable"
        onNewData: (source, data) => {
            disconnectSource(source)
            if (source.endsWith("--widget-json")) {
                try { const d = JSON.parse(data.stdout); root.unread = d.unread || 0; root.items = d.items || []; root.accounts = d.accounts || []; root.account = d.selected_account || ""; root.viewUnread = d.view_unread || 0; root.syncing = !!d.sync_running; root.syncError = d.sync_error || "" } catch (e) {}
            }
        }
    }
    Timer { interval: root.syncing ? 900 : 3000; running: true; repeat: true; triggeredOnStart: true; onTriggered: root.refresh() }
    Timer { id: refreshSoon; interval: 450; onTriggered: root.refresh() }
    fullRepresentation: Rectangle {
        color: "transparent"
        implicitWidth: 420; implicitHeight: 480
        ColumnLayout {
            anchors.fill: parent; spacing: 8
            RowLayout {
                PC.Label { text: "LunaMail"; font.bold: true; font.pointSize: 15 }
                PC.Label { text: root.unread + " unread"; opacity: 0.75; Layout.fillWidth: true }
                PC.Button { text: "Clear unread"; visible: root.viewUnread > 0; onClicked: root.act(["clear-unread", root.account]) }
            }
            Flow {
                visible: root.accounts.length > 0
                Layout.fillWidth: true; spacing: 4
                Repeater {
                    model: [{ id: "", email: "All accounts", unread: 0 }].concat(root.accounts)
                    delegate: PC.Button {
                        required property var modelData
                        text: modelData.email + (modelData.unread > 0 ? " (" + modelData.unread + ")" : "")
                        highlighted: root.account === modelData.id
                        down: root.account === modelData.id
                        onClicked: { root.account = modelData.id; root.openId = ""; root.act(["select-account", modelData.id]) }
                    }
                }
            }
            RowLayout {
                PC.Button { text: root.syncing ? "↻ Checking mail…" : "↻ Check mail"; enabled: !root.syncing; onClicked: root.act(["sync"]) }
                PC.Button { text: "Compose"; onClicked: root.act(["compose"]) }
                PC.Label { text: root.syncError; color: "#d65b5b"; elide: Text.ElideRight; Layout.fillWidth: true }
            }
            PC.ScrollView {
                Layout.fillWidth: true; Layout.fillHeight: true
                ListView {
                    model: root.items; spacing: 5; clip: true
                    delegate: Rectangle {
                        id: mail
                        required property var modelData
                        width: ListView.view.width; height: content.implicitHeight + 16; radius: 8
                        color: mail.modelData.unread ? Qt.rgba(0.4,0.5,0.7,0.12) : "transparent"
                        border.width: mail.modelData.unread ? 1 : 0; border.color: palette.mid
                        // Underneath the content, so the buttons keep their clicks.
                        MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.openId = root.openId === mail.modelData.id ? "" : mail.modelData.id }
                        ColumnLayout {
                            id: content; anchors.fill: parent; anchors.margins: 8; spacing: 3
                            PC.Label { Layout.fillWidth: true; text: (mail.modelData.unread ? "●  " : "") + (mail.modelData.from || "Unknown sender"); font.bold: mail.modelData.unread; elide: Text.ElideRight }
                            PC.Label { Layout.fillWidth: true; text: mail.modelData.subject || "(No subject)"; font.bold: mail.modelData.unread; elide: Text.ElideRight }
                            PC.Label { Layout.fillWidth: true; text: mail.modelData.body || ""; opacity: 0.7; wrapMode: Text.Wrap; maximumLineCount: root.openId === mail.modelData.id ? 8 : 1; elide: Text.ElideRight }
                            RowLayout {
                                visible: root.openId === mail.modelData.id
                                PC.Button { text: "Open"; onClicked: root.act(["open", mail.modelData.account, mail.modelData.id]) }
                                PC.Button { text: mail.modelData.unread ? "Mark read" : "Mark unread"; onClicked: root.act([mail.modelData.unread ? "read" : "unread", mail.modelData.account, mail.modelData.id]) }
                                PC.Button { text: "Archive"; onClicked: root.act(["archive", mail.modelData.account, mail.modelData.id]) }
                                PC.Button { text: "Trash"; onClicked: root.act(["trash", mail.modelData.account, mail.modelData.id]) }
                            }
                        }
                    }
                }
            }
        }
    }
}

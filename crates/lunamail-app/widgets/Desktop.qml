import QtQuick
import qs.Common
import qs.Modules.Plugins

DesktopPluginComponent {
    minWidth: 280
    minHeight: 200
    Rectangle {
        anchors.fill: parent
        radius: Theme.cornerRadius
        color: Theme.surfaceContainer
        MailList { anchors.fill: parent; anchors.margins: Theme.spacingM }
    }
}

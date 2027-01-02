import QtQuick
import qs.Common
import qs.Widgets
import qs.Modules.Plugins

PluginComponent {
    id: plugin
    MailList { id: feed; visible: false }
    horizontalBarPill: Component {
        Row {
            spacing: Theme.spacingXS
            DankIcon { name: "mail"; size: Theme.iconSize - 6; color: Theme.surfaceText }
            StyledText { text: feed.unread; color: Theme.surfaceText }
        }
    }
    verticalBarPill: horizontalBarPill
    popoutWidth: 420
    popoutHeight: 480
    popoutContent: Component {
        PopoutComponent {
            headerText: "LunaMail"
            showCloseButton: true
            MailList { width: parent.width; height: 400; embedded: true }
        }
    }
}

pragma ComponentBehavior: Bound
import QtQuick
import Ryoku.PluginKit.Singletons

// On the bar: the current layout and a status dot. A click opens the panel.
Item {
    id: root

    property var pluginApi
    property var screen
    property bool active: false
    property string density: "glyph"
    property real s: 1
    property real widthBudget: 0
    property bool open: false
    property real reveal: 0
    property bool tabActive: false
    signal requestClose()

    readonly property var service: pluginApi ? pluginApi.mainInstance : null
    readonly property bool running: service ? service.running : false
    readonly property bool paused: service ? service.paused : false
    readonly property string layout: service ? service.layout.split("(")[0] : ""
    readonly property bool missing: service ? (service.state.languages || []).some(l => l.code && !l.installed) : false

    implicitWidth: row.implicitWidth
    implicitHeight: Math.max(row.implicitHeight, 18 * root.s)

    Row {
        id: row
        anchors.verticalCenter: parent.verticalCenter
        spacing: 5 * root.s

        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            width: 7 * root.s
            height: width
            radius: width / 2
            color: !root.running ? Theme.vermDim : (root.paused ? Theme.dim : Theme.accent)
            opacity: root.paused ? 0.5 : 1
        }

        Text {
            anchors.verticalCenter: parent.verticalCenter
            text: (root.layout === "us" || root.layout === "gb" ? "EN" : (root.layout.toUpperCase() || "—")) + (root.missing ? " ↓" : "")
            color: root.paused || !root.running ? Theme.dim : Theme.bright
            font.family: Theme.mono
            font.pixelSize: 12 * root.s
            font.weight: Font.Medium
        }
    }

    MouseArea {
        anchors.fill: parent
        onClicked: {
            if (!root.pluginApi)
                return;
            if (root.open)
                root.requestClose();
            else if (root.pluginApi.togglePanel)
                root.pluginApi.togglePanel();
        }
    }
}

pragma ComponentBehavior: Bound
import QtQuick
import Ryoku.PluginKit.Singletons

// The panel: pause, languages, switches, caution, hotkey, recent corrections.
Item {
    id: root

    property var pluginApi
    property string density: "full"
    property real s: 1
    property real widthBudget: 320
    property bool active: false

    readonly property var service: pluginApi ? pluginApi.mainInstance : null
    readonly property var st: service ? service.state : ({})
    readonly property bool running: service ? service.running : false

    readonly property var tr: service ? service.tr : ({})
    readonly property var languages: st.languages || []
    readonly property var missing: languages.filter(l => l.code && !l.installed)

    readonly property var hotkeys: ["rightctrl", "leftctrl", "menu", "insert", "scrolllock", "pause", "rightmeta"]
    readonly property var keyNames: ({ menu: "Menu", insert: "Insert", scrolllock: "Scroll Lock", pause: "Pause" })

    function next(list, v) {
        return list[(list.indexOf(v) + 1) % list.length];
    }

    function languageState(l) {
        if (!l.code)
            return root.tr.unsupported;
        if (root.st.installing && root.st.installing.code === l.code)
            return root.st.installing.step === "build" ? root.tr.building : root.tr.downloading;
        return l.installed ? "✓" : l.download_mb + " " + root.tr.mb;
    }

    implicitWidth: root.widthBudget
    implicitHeight: col.implicitHeight + 24 * root.s

    // ---------------------------------------------------------------- elements
    component Label: Text {
        color: Theme.bright
        font.family: Theme.font
        font.pixelSize: 13 * root.s
    }

    component Hint: Text {
        color: Theme.dim
        font.family: Theme.font
        font.pixelSize: 11 * root.s
        wrapMode: Text.Wrap
    }

    component Toggle: Item {
        id: tg
        property string text
        property string hint
        property bool checked
        signal toggled(bool value)
        width: col.width
        implicitHeight: Math.max(tgText.implicitHeight, sw.height) + 4 * root.s
        Column {
            id: tgText
            anchors.left: parent.left
            anchors.right: sw.left
            anchors.rightMargin: 10 * root.s
            anchors.verticalCenter: parent.verticalCenter
            Label { text: tg.text; width: parent.width; elide: Text.ElideRight }
            Hint { text: tg.hint; width: parent.width; visible: tg.hint !== "" }
        }
        Rectangle {
            id: sw
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            width: 30 * root.s
            height: 16 * root.s
            radius: height / 2
            color: tg.checked ? Theme.accent : Theme.tileBg
            border.color: tg.checked ? Theme.accent : Theme.border
            Rectangle {
                width: 12 * root.s
                height: width
                radius: width / 2
                y: 2 * root.s
                x: tg.checked ? parent.width - width - 2 * root.s : 2 * root.s
                color: tg.checked ? Theme.cardBot : Theme.dim
                Behavior on x { NumberAnimation { duration: Motion.fast } }
            }
        }
        MouseArea {
            anchors.fill: parent
            enabled: root.running
            onClicked: tg.toggled(!tg.checked)
        }
    }

    component Button: Rectangle {
        id: btn
        property string text
        property bool primary: false
        signal clicked()
        implicitWidth: btnText.implicitWidth + 16 * root.s
        implicitHeight: btnText.implicitHeight + 8 * root.s
        radius: Theme.radius
        color: btnArea.pressed ? Theme.vermDeep : (primary ? Theme.accent : (btnArea.containsMouse ? Theme.sheen : "transparent"))
        border.color: primary ? Theme.accent : Theme.border
        Text {
            id: btnText
            anchors.centerIn: parent
            text: btn.text
            color: btn.primary ? Theme.cardBot : Theme.bright
            font.family: Theme.font
            font.pixelSize: 12 * root.s
        }
        MouseArea {
            id: btnArea
            anchors.fill: parent
            hoverEnabled: true
            onClicked: btn.clicked()
        }
    }

    // ---------------------------------------------------------------- content
    Column {
        id: col
        x: 12 * root.s
        y: 12 * root.s
        width: root.width - 24 * root.s
        spacing: 10 * root.s

        Item {
            width: col.width
            height: Math.max(title.implicitHeight, pauseBtn.implicitHeight)
            Column {
                id: title
                anchors.left: parent.left
                anchors.right: pauseBtn.visible ? pauseBtn.left : parent.right
                anchors.rightMargin: pauseBtn.visible ? 10 * root.s : 0
                anchors.verticalCenter: parent.verticalCenter
                Text {
                    width: parent.width
                    elide: Text.ElideRight
                    text: "mislay"
                    color: Theme.bright
                    font.family: Theme.display
                    font.pixelSize: 16 * root.s
                }
                Hint {
                    width: parent.width
                    text: !root.running ? root.tr.stopped : (root.st.paused ? root.tr.paused : (root.st.window_excluded ? root.tr.excluded : root.tr.running))
                    color: !root.running ? Theme.vermDim : Theme.dim
                }
            }
            Button {
                id: pauseBtn
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                visible: root.running
                text: root.st.paused ? root.tr.resume : root.tr.pause
                primary: !!root.st.paused
                onClicked: root.service.ctl(["toggle"])
            }
        }

        Hint {
            width: col.width
            visible: !root.running
            text: root.tr.start
        }

        Rectangle { width: col.width; height: 1; color: Theme.hair }

        // languages: a button while some are missing, one line when all is well
        Column {
            width: col.width
            spacing: 6 * root.s
            visible: root.running && root.missing.length > 0
            Label { text: root.tr.needed; width: parent.width; wrapMode: Text.Wrap }
            Repeater {
                model: root.languages
                delegate: Item {
                    id: li
                    required property var modelData
                    width: col.width
                    height: liName.implicitHeight
                    Hint { id: liName; text: li.modelData.name }
                    Hint { anchors.right: parent.right; text: root.languageState(li.modelData) }
                }
            }
            Button {
                visible: !root.st.installing
                primary: true
                text: root.tr.download
                onClicked: root.service.ctl(["install"].concat(root.missing.map(l => l.code)))
            }
            Hint {
                width: parent.width
                visible: !!root.st.install_error
                color: Theme.vermDim
                text: root.tr.failed + (root.st.install_error || "")
            }
            Rectangle { width: col.width; height: 1; color: Theme.hair }
        }

        Toggle {
            text: root.tr.auto
            hint: root.tr.autoHint
            checked: !!root.st.auto
            onToggled: v => root.service.setOption("auto", v)
        }
        Toggle {
            text: root.tr.shortWords
            hint: root.tr.shortHint
            checked: !!root.st.short_words
            onToggled: v => root.service.setOption("short_words", v)
        }
        Toggle {
            text: root.tr.typos
            hint: root.tr.typosHint
            checked: !!root.st.spellcheck
            onToggled: v => root.service.setOption("spellcheck", v)
        }

        // caution
        Item {
            width: col.width
            height: seg.height
            Label { anchors.verticalCenter: parent.verticalCenter; text: root.tr.caution }
            Row {
                id: seg
                anchors.right: parent.right
                Repeater {
                    model: ["low", "normal", "high"]
                    delegate: Rectangle {
                        id: segItem
                        required property string modelData
                        readonly property bool on: root.st.caution === modelData
                        width: segText.implicitWidth + 12 * root.s
                        height: segText.implicitHeight + 6 * root.s
                        color: on ? Theme.threadBg : "transparent"
                        border.color: on ? Theme.accent : Theme.border
                        Text {
                            id: segText
                            anchors.centerIn: parent
                            text: root.tr[segItem.modelData] || ""
                            color: segItem.on ? Theme.bright : Theme.dim
                            font.family: Theme.font
                            font.pixelSize: 11 * root.s
                        }
                        MouseArea {
                            anchors.fill: parent
                            enabled: root.running
                            onClicked: root.service.setOption("caution", segItem.modelData)
                        }
                    }
                }
            }
        }

        // hotkey
        Item {
            width: col.width
            height: Math.max(hkText.implicitHeight, hkBtn.implicitHeight)
            Column {
                id: hkText
                anchors.left: parent.left
                anchors.right: hkBtn.left
                anchors.rightMargin: 10 * root.s
                anchors.verticalCenter: parent.verticalCenter
                Label { text: root.tr.hotkey; width: parent.width; elide: Text.ElideRight }
                Hint { text: root.tr.hotkeyHint; width: parent.width }
            }
            Button {
                id: hkBtn
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                text: (root.tr[root.st.hotkey] && root.st.hotkey !== "pause" ? root.tr[root.st.hotkey] : (root.keyNames[root.st.hotkey] || "—")) + "  ›"
                onClicked: if (root.running) root.service.setOption("hotkey", root.next(root.hotkeys, root.st.hotkey))
            }
        }

        // panel language
        Item {
            width: col.width
            height: uiBtn.implicitHeight
            Label { anchors.verticalCenter: parent.verticalCenter; text: root.tr.uiLanguage }
            Button {
                id: uiBtn
                anchors.right: parent.right
                text: (root.service ? root.service.uiLanguageName(root.st.ui_language) : "") + "  ›"
                onClicked: if (root.running) root.service.setOption("ui_language", root.next(root.service.uiLanguages, root.st.ui_language))
            }
        }

        Rectangle { width: col.width; height: 1; color: Theme.hair; visible: histRep.count > 0 }

        Hint {
            visible: histRep.count > 0
            text: root.tr.recent
        }

        Repeater {
            id: histRep
            model: (root.st.history || []).slice(0, 5)
            delegate: Item {
                id: hi
                required property var modelData
                width: col.width
                height: Math.max(hiText.implicitHeight, hiBtn.implicitHeight)
                Text {
                    id: hiText
                    anchors.left: parent.left
                    anchors.right: hiBtn.left
                    anchors.rightMargin: 8 * root.s
                    anchors.verticalCenter: parent.verticalCenter
                    text: hi.modelData.from + "  →  " + hi.modelData.to
                    color: hi.modelData.undone ? Theme.dim : Theme.bright
                    font.family: Theme.font
                    font.pixelSize: 12 * root.s
                    font.strikeout: hi.modelData.undone
                    elide: Text.ElideRight
                }
                Button {
                    id: hiBtn
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !hi.modelData.undone && hi.modelData.kind !== "manual"
                    text: root.tr.never
                    onClicked: root.service.ctl(["never", String(hi.modelData.id)])
                }
            }
        }

        Hint {
            width: col.width
            visible: root.running
            text: root.tr.languages + ": " + root.languages.map(l => l.name).join(", ") + ". " + root.tr.exceptions + (root.st.exceptions || 0) + "."
        }
    }
}

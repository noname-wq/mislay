pragma ComponentBehavior: Bound

import QtQuick
import Quickshell.Io
import "strings.js" as Strings

// The state of mislay: listens to `mislay ctl watch` (a line of JSON per change) and
// sends commands with `mislay ctl ...`. The program itself runs separately as a user service.
Item {
    id: svc

    property var pluginApi

    property bool running: false
    property var state: ({})

    readonly property bool paused: !!state.paused
    readonly property string layout: state.layout || ""
    readonly property var history: state.history || []
    readonly property var tr: Strings.pick(state.ui_language || "auto", Qt.locale().name)
    readonly property var uiLanguages: ["auto"].concat(Strings.order)

    function uiLanguageName(code) {
        return Strings.all[code] ? Strings.all[code].name : svc.tr.system;
    }

    // ---- commands, one at a time so that none is lost
    property var queue: []

    function ctl(args) {
        svc.queue = svc.queue.concat([args]);
        svc.pump();
    }

    function pump() {
        if (cmd.running || svc.queue.length === 0)
            return;
        const next = svc.queue[0];
        svc.queue = svc.queue.slice(1);
        cmd.command = ["mislay", "ctl"].concat(next);
        cmd.running = true;
    }

    function setOption(key, value) {
        svc.ctl(["set", key, String(value)]);
    }

    Process {
        id: cmd
        onExited: svc.pump()
    }

    // ---- watching the state
    Process {
        id: watcher
        command: ["mislay", "ctl", "watch"]
        running: true
        stdout: SplitParser {
            onRead: line => {
                try {
                    const s = JSON.parse(line);
                    if (s.ok) {
                        svc.state = s;
                        svc.running = true;
                    }
                } catch (e) {}
            }
        }
        onExited: {
            svc.running = false;
            retry.start();
        }
    }

    Timer {
        id: retry
        interval: 3000
        onTriggered: watcher.running = true
    }
}

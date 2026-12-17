import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// mislay on the bar: whether it is correcting, and a panel with its settings and recent corrections.
// The program itself is a user service; `mislay ctl watch` prints its state on every change.
Panel {
  id: root
  moduleName: "noname-wq.mislay"
  ipcTarget: "noname-wq.mislay"
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  property var info: Model.parse('{"ok":true}')
  property bool running: false
  property bool expanded: false

  readonly property bool correcting: running && !info.paused
  readonly property color foreground: Commons.Color.popups.text
  readonly property color dim: Qt.darker(foreground, 1.4)
  readonly property var rows: running ? Model.rows(info, expanded) : []
  readonly property string appName: {
    // the list of applications arrives after the widget, so ask again when it does
    var entry = info.app !== "" && DesktopEntries.applications.values.length > 0 ? DesktopEntries.heuristicLookup(info.app) : null
    return entry && entry.name ? Model.label(entry.name) : info.app
  }
  readonly property string statusText: !running ? strings.t("stopped")
    : info.paused && info.until > 0 ? strings.t("pausedUntil").arg(new Date(info.until).toLocaleTimeString(Qt.locale(Commons.I18n.formatLocale), Locale.ShortFormat))
    : info.paused ? strings.t("paused")
    : info.excluded ? strings.t("excluded")
    : strings.t("running")

  function run(command) {
    if (command !== "" && root.bar) root.bar.run(command)
  }

  function toggleCorrecting() {
    if (running) run("mislay ctl toggle")
    else {
      run("systemctl --user start mislay.service")
      reconnect.soon()
    }
  }

  // ---- The rows: what a click, Enter and the arrows do.
  function activate(row) {
    switch (row.kind) {
    case "switch": run(Model.setCommand(row.id, !row.checked)); break
    case "caution": run(Model.setCommand("caution", Model.nextCaution(info.caution, 1, true))); break
    case "app": run(row.checked ? "mislay ctl app off" : "mislay ctl app on"); break
    case "pause": run("mislay ctl pause 15"); break
    case "exceptions": expanded = !expanded; break
    }
  }

  function adjust(row, dx) {
    if (row.kind === "caution") run(Model.setCommand("caution", Model.nextCaution(info.caution, dx, false)))
    else if (row.kind === "exceptions") expanded = dx > 0
    else if ((row.kind === "switch" || row.kind === "app") && row.checked !== dx > 0) activate(row)
  }

  // The button at the end of a word's row.
  function act(row) {
    // a word is whatever was typed, so it must not pass through a shell
    if (row.kind === "exception") Util.execArgv(["mislay", "ctl", "forget", row.word])
    else if (row.kind === "change" && canLeave(row)) run(Model.neverCommand(row.change.id))
  }

  function canLeave(row) {
    return row.kind === "change" && !row.change.undone && !row.change.manual
  }

  // ---- Keyboard cursor: "main" is the switch in the header. The mouse moves the same one.
  property bool cursorActive: false
  property string cursorRow: "main"
  readonly property var stops: ["main"].concat(rows.map(function(r) { return r.id }))
  onStopsChanged: if (stops.indexOf(cursorRow) < 0) cursorRow = "main"

  function setCursor(id) {
    cursorActive = true
    cursorRow = id
  }

  function moveCursor(dy) {
    var i = Math.max(0, stops.indexOf(cursorRow))
    cursorRow = stops[Math.max(0, Math.min(stops.length - 1, i + dy))]
  }

  function atCursor() {
    return rows[stops.indexOf(cursorRow) - 1] || null
  }

  onOpenedChanged: {
    if (!opened) return
    cursorActive = false
    cursorRow = "main"
    expanded = false
    if (!running) reconnect.soon()
  }

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  Process {
    id: watcher
    command: ["mislay", "ctl", "watch"]
    running: true
    stdout: SplitParser {
      onRead: function(line) {
        var next = Model.parse(line)
        if (!next) return
        root.info = next
        root.running = true
        reconnect.tries = 0
      }
    }
    onExited: {
      root.running = false
      reconnect.next()
    }
  }

  // The service went away. A restart takes a moment; after that it was stopped on purpose, so give
  // up until the user opens the panel or starts it.
  Timer {
    id: reconnect
    property int tries: 0
    interval: 2000
    function next() { if (tries < 10) { tries++; start() } }
    function soon() { tries = 0; if (!watcher.running) restart() }
    onTriggered: watcher.running = true
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.correcting ? "󰌌" : "󰌐"
    centerFigures: false
    active: !root.running || root.info.missing.length > 0
    dimmed: root.info.paused
    tooltipText: strings.t("tooltip").arg(root.statusText)
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.RightButton) root.toggleCorrecting()
      else root.toggle()
    }
  }

  component Label: Text {
    textFormat: Text.PlainText
    color: root.foreground
    font.family: Style.font.family
    font.pixelSize: Style.font.body
    elide: Text.ElideRight
  }

  component SettingRow: Column {
    id: line
    required property int index
    readonly property var row: root.rows[index] || ({ id: "", kind: "" })
    readonly property bool isSwitch: row.kind === "switch" || row.kind === "app"
    readonly property bool isWord: row.kind === "exception" || row.kind === "change"
    signal shown(Item item)

    width: parent ? parent.width : 0

    Item {
      visible: !!line.row.section
      width: parent.width
      height: Style.space(13)
      PanelSeparator { anchors.verticalCenter: parent.verticalCenter; foreground: root.foreground }
    }

    PanelSectionHeader {
      visible: line.row.kind === "change" && !!line.row.section
      leftPadding: Style.space(6)
      bottomPadding: Style.space(4)
      text: strings.t("recent")
      foreground: root.foreground
    }

    CursorSurface {
      id: surface
      width: parent.width
      implicitHeight: Style.space(30)
      foreground: root.foreground
      hasCursor: root.cursorActive && root.cursorRow === line.row.id
      onHasCursorChanged: if (hasCursor) line.shown(surface)

      HoverHandler { id: hover; onHoveredChanged: if (hovered) root.setCursor(line.row.id) }

      MouseArea {
        anchors.fill: parent
        enabled: !line.isWord
        cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
        onClicked: root.activate(line.row)
      }

      Label {
        anchors.left: parent.left
        anchors.leftMargin: Style.space(line.row.kind === "exception" ? 18 : 6)
        anchors.right: trailing.left
        anchors.rightMargin: Style.space(8)
        anchors.verticalCenter: parent.verticalCenter
        color: line.row.kind === "change" && line.row.change.undone ? root.dim : root.foreground
        font.strikeout: line.row.kind === "change" && line.row.change.undone
        text: {
          switch (line.row.kind) {
          case "": return ""
          case "app": return Model.fill(strings.t("app"), [root.appName])
          case "exception": return line.row.text
          case "change": return Model.fill(strings.t("change"), [line.row.change.from, line.row.change.to])
          }
          return strings.t(line.row.id)
        }
      }

      Row {
        id: trailing
        anchors.right: parent.right
        anchors.rightMargin: Style.space(6)
        anchors.verticalCenter: parent.verticalCenter
        spacing: Style.space(6)

        Label {
          visible: text !== ""
          anchors.verticalCenter: parent.verticalCenter
          color: root.dim
          text: line.row.kind === "caution" ? strings.t("caution." + root.info.caution)
            : line.row.kind === "exceptions" ? Commons.I18n.formatNumber(line.row.count) : ""
        }

        Label {
          visible: text !== ""
          anchors.verticalCenter: parent.verticalCenter
          color: root.dim
          text: line.row.kind === "exceptions" ? (root.expanded ? "󰅀" : (Commons.I18n.rightToLeft ? "󰅁" : "󰅂")) : ""
        }

        ToggleSwitch {
          visible: line.isSwitch
          checked: !!line.row.checked
          interactive: false
          trackHeight: Style.space(18)
          foreground: root.foreground
        }

        PanelActionButton {
          visible: line.row.kind === "exception" || root.canLeave(line.row)
          iconText: line.row.kind === "exception" ? "󰅖" : "󰜺"
          tooltipText: strings.t(line.row.kind === "exception" ? "forget" : "never")
          foreground: root.dim
          hoverColor: root.foreground
          onClicked: root.act(line.row)
        }
      }

      PanelToolTip {
        visible: hover.hovered && line.isSwitch
        text: line.isSwitch ? strings.t(line.row.id + ".hint") : ""
      }
    }
  }

  KeyboardPanel {
    id: panel
    anchorItem: button
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: panel.loadedContent
    contentWidth: panel.fittedContentWidth(Style.space(320))
    contentHeight: panel.fittedContentHeight(panel.loadedContentHeight, Style.space(640))

    content: PanelKeyCatcher {
      anchors.fill: parent
      implicitHeight: column.implicitHeight
      onMoveRequested: function(dx, dy) {
        if (!root.cursorActive) root.cursorActive = true
        else if (dy !== 0) root.moveCursor(dy)
        else if (root.cursorRow === "main") { if (root.correcting !== dx > 0) root.toggleCorrecting() }
        else root.adjust(root.atCursor(), dx)
      }
      onActivateRequested: {
        if (!root.cursorActive) return
        if (root.cursorRow === "main") root.toggleCorrecting()
        else root.activate(root.atCursor())
      }
      onDeleteRequested: if (root.cursorActive && root.atCursor()) root.act(root.atCursor())
      onCloseRequested: root.close()
      onTabRequested: function(direction) { root.switchPanel(direction) }

      Flickable {
        id: flick
        anchors.fill: parent
        contentHeight: column.implicitHeight
        clip: contentHeight > height
        boundsBehavior: Flickable.StopAtBounds

        function reveal(item) {
          var top = item.mapToItem(column, 0, 0).y
          if (top < contentY) contentY = top
          else if (top + item.height > contentY + height) contentY = top + item.height - height
        }

        Column {
          id: column
          width: flick.width

          PanelHero {
            title: "mislay"
            meta: root.statusText
            foreground: root.foreground
            iconOpacity: root.correcting ? 1 : 0.5
            iconComponent: Component {
              Label { text: button.text; font.pixelSize: Style.font.display }
            }
            trailingControl: Component {
              ToggleSwitch {
                checked: root.correcting
                hasCursor: root.cursorActive && root.cursorRow === "main"
                onHasCursorChanged: if (hasCursor) flick.contentY = 0
                foreground: root.foreground
                onToggled: root.toggleCorrecting()
                onHovered: function(isHovered) { if (isHovered) root.setCursor("main") }
              }
            }
          }

          Label {
            visible: root.info.missing.length > 0
            width: parent.width
            topPadding: Style.space(8)
            wrapMode: Text.WordWrap
            text: strings.t("missing").arg("mislay lang add " + root.info.missing.join(" "))
            color: Commons.Color.urgent
          }

          Item {
            visible: root.running
            width: parent.width
            height: Style.space(17)
            PanelSeparator { anchors.verticalCenter: parent.verticalCenter; foreground: root.foreground }
          }

          // by number, not by value: a row that stays keeps its item, and its switch slides
          Repeater {
            model: root.rows.length
            delegate: SettingRow { onShown: function(item) { flick.reveal(item) } }
          }
        }
      }
    }
  }
}

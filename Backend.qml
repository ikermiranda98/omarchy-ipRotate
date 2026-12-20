import QtQuick
import Quickshell.Io

// Front end for helper/rotate_helper.py: one long-lived Python process that
// runs the local omarchy-rotate.sh and speaks newline-delimited JSON with us.
Item {
  id: root

  property bool wantRunning: true
  property bool foreground: false

  property bool ready: false
  property bool refreshing: false
  property bool busy: false
  property string busyAction: ""
  property string busyApp: ""

  property bool statusLoaded: false
  property var status: ({})
  property var apps: []
  property bool appsLoaded: false

  property string error: ""

  // Last completed action, for the confirmation line in the popup.
  property string action: ""
  property bool actionOk: false
  property string actionMessage: ""
  property string actionApp: ""
  property bool actionExcluded: false
  property int actionSeq: 0

  signal statusReceived()
  signal appsReceived()
  signal actionReceived()

  readonly property string helperPath: {
    var url = Qt.resolvedUrl("helper/rotate_helper.py").toString()
    return decodeURIComponent(url.replace(/^file:\/\//, ""))
  }

  function send(object) {
    if (!helper.running)
      return
    helper.write(JSON.stringify(object) + "\n")
  }

  function refreshFull() { send({ "cmd": "refresh" }) }
  function refreshFast() { send({ "cmd": "fast" }) }
  function loadApps() { send({ "cmd": "apps" }) }
  function rotate() { send({ "cmd": "rotate" }) }
  function power(on) { send({ "cmd": "power", "on": !!on }) }
  function setAppExcluded(id, excluded) {
    send({ "cmd": "set-app", "app": String(id || ""), "excluded": !!excluded })
  }
  function setPluginExcluded(id, excluded) {
    send({ "cmd": "set-plugin", "plugin": String(id || ""), "excluded": !!excluded })
  }

  function setForeground(active) {
    var next = !!active
    if (root.foreground === next)
      return
    root.foreground = next
    send({ "cmd": next ? "open" : "close" })
  }

  function clearResult() {
    root.action = ""
    root.actionOk = false
    root.actionMessage = ""
    root.actionApp = ""
    root.actionExcluded = false
  }

  function handleLine(line) {
    var message
    try {
      message = JSON.parse(line)
    } catch (e) {
      return
    }
    switch (message.event) {
    case "hello":
      root.ready = true
      if (root.foreground)
        send({ "cmd": "open" })
      return
    case "status":
      root.status = (message.data && typeof message.data === "object") ? message.data : ({})
      root.statusLoaded = true
      root.error = ""
      root.statusReceived()
      return
    case "apps":
      root.apps = Array.isArray(message.items) ? message.items : []
      root.appsLoaded = true
      root.error = ""
      root.appsReceived()
      return
    case "refreshing":
      root.refreshing = !!message.active
      return
    case "busy":
      root.busy = !!message.active
      root.busyAction = root.busy ? String(message.action || "") : ""
      root.busyApp = root.busy ? String(message.app || "") : ""
      if (root.busy)
        root.clearResult()
      return
    case "action":
      root.busy = false
      root.busyAction = ""
      root.busyApp = ""
      root.action = String(message.action || "")
      root.actionOk = !!message.ok
      root.actionMessage = String(message.message || "")
      root.actionApp = String(message.app || "")
      root.actionExcluded = !!message.excluded
      root.actionSeq += 1
      root.actionReceived()
      return
    case "error":
      root.error = String(message.message || "")
      return
    }
  }

  Component.onCompleted: helper.running = true

  Process {
    id: helper
    command: ["python3", "-B", root.helperPath]
    stdinEnabled: true
    running: false
    stdout: SplitParser {
      onRead: function(line) { root.handleLine(line) }
    }
    stderr: SplitParser {
      onRead: function(line) { console.log("omarchy-rotate helper:", line) }
    }
    onExited: function(exitCode) {
      root.ready = false
      root.busy = false
      root.busyAction = ""
      root.busyApp = ""
      root.refreshing = false
      if (root.wantRunning)
        restartTimer.restart()
    }
  }

  Timer {
    id: restartTimer
    interval: 2000
    onTriggered: if (root.wantRunning) helper.running = true
  }
}

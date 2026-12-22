import QtQuick
import Quickshell.Io

// Front end for helper/rotate_helper.py: one long-lived Python process that
// runs the local omarchy-iprotate.sh and speaks newline-delimited JSON with us.
Item {
  id: root

  property bool wantRunning: true
  property bool foreground: false

  property bool busy: false
  property string busyAction: ""
  // Whether a rotation is running, even one started outside this helper
  // (the CLI or a manual wake-up marker).
  property bool rotating: false

  property bool statusLoaded: false
  property var status: ({})
  property var apps: []
  property bool appsLoaded: false

  property string error: ""

  signal rotationFinished(bool ok)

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

  function handleLine(line) {
    var message
    try {
      message = JSON.parse(line)
    } catch (e) {
      return
    }
    switch (message.event) {
    case "hello":
      if (root.foreground)
        send({ "cmd": "open" })
      return
    case "status":
      root.status = (message.data && typeof message.data === "object") ? message.data : ({})
      root.statusLoaded = true
      root.error = ""
      return
    case "apps":
      root.apps = Array.isArray(message.items) ? message.items : []
      root.appsLoaded = true
      root.error = ""
      return
    case "busy":
      root.busy = !!message.active
      root.busyAction = root.busy ? String(message.action || "") : ""
      return
    case "rotating":
      root.rotating = !!message.active
      return
    case "rotation":
      root.rotationFinished(!!message.ok)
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
      onRead: function(line) { console.log("omarchy-iprotate helper:", line) }
    }
    onExited: function(exitCode) {
      root.busy = false
      root.busyAction = ""
      root.rotating = false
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

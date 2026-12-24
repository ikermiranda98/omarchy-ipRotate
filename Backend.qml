import QtQuick
import Quickshell.Io

// Front end for the Rust backend in helper/omarchy-iprotate: one long-lived
// native process speaking newline-delimited JSON with the QML widget.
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
  // Domains that use WARP inside Chrome, and "empty", "ok", "rule-missing"
  // or "proxy-down" ("" until the helper reports).
  property var sites: []
  property string sitesState: ""
  // The list is kept but not applied: all of Chrome is outside WARP.
  property bool sitesPaused: false
  // Local image file per site, for those whose icon has been fetched.
  property var siteIcons: ({})

  property string error: ""

  signal rotationFinished(bool ok)
  signal siteResult(string action, string site, string error)

  readonly property string helperPath: {
    var url = Qt.resolvedUrl("helper/omarchy-iprotate").toString()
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
  // mode: "off", "sites" or "full"
  function setChromeMode(id, mode) {
    send({ "cmd": "set-chrome", "app": String(id || ""), "mode": mode })
  }
  function addSite(text) { send({ "cmd": "add-site", "site": String(text || "") }) }
  function removeSite(site) { send({ "cmd": "remove-site", "site": String(site || "") }) }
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
    case "sites":
      root.sites = message.data && Array.isArray(message.data.items) ? message.data.items : []
      root.siteIcons = message.data && message.data.icons ? message.data.icons : ({})
      root.sitesPaused = !!(message.data && message.data.paused)
      root.sitesState = message.data ? String(message.data.state || "") : ""
      return
    case "site-result":
      root.siteResult(String(message.action || ""), String(message.site || ""), String(message.error || ""))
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
    command: [root.helperPath, "--daemon"]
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

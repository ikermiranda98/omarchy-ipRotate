import QtQuick
import Quickshell
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Menu-bar entry for ipRotate: a small ringed planet. Clicking it opens the
// panel and a middle click asks for a new IP. Its colour is the state: green
// with WARP connected, grey when it is off, the bar's own colour while
// something is in progress and red only for problems, that is, a rotation that
// failed (until the panel has been seen) or a tunnel that stays down.
BarWidget {
  id: root
  moduleName: "omarchy-iprotate"

  property bool popupOpen: false
  property bool failed: false
  // The result arrived, even if the backend is still wrapping up.
  property bool finished: false
  property bool turningOn: false
  // WARP is switched on but has had no connection for a while.
  property bool lost: false
  property int lostAfter: 12000
  readonly property bool disconnected: statusLoaded && serviceActive && !connected && !inProgress

  readonly property var status: (backend && backend.status) ? backend.status : ({})
  readonly property bool statusLoaded: backend ? !!backend.statusLoaded : false
  readonly property bool connected: status.warp_connected === true
  readonly property bool serviceActive: status.service_active === true
  readonly property bool rotating: backend
    ? (backend.rotating || (backend.busy && backend.busyAction === "rotate"))
    : false
  readonly property bool busyOn: backend ? backend.busy && backend.busyAction === "on" : false
  readonly property bool inProgress: rotating || (busyOn && !connected)
  readonly property bool working: inProgress && !finished
  readonly property bool canAnimate: visible && !underFullscreen && !Style.reduceMotion
    && (!bar || (!bar.barHidden && !bar.sessionLocked))

  readonly property string look: working ? "working"
    : planet.celebrating ? "on"
    : failed ? "failed"
    : !statusLoaded ? "waiting"
    : connected ? "on"
    : !serviceActive ? "off"
    : lost ? "lost" : "waiting"

  readonly property color barForeground: bar ? bar.barForeground : Commons.Color.foreground
  readonly property color urgentColor: bar ? bar.urgent : Commons.Color.urgent
  // The same green as the panel's card.
  readonly property color greenTint: controls.positive
  readonly property color redTint: Util.mix(barForeground, urgentColor, 0.7)

  readonly property string tooltip: {
    if (look === "working")
      return controls.t(rotating ? "status.rotating" : "status.connecting")
    if (look === "failed")
      return controls.t("bar.failed")
    if (look === "lost")
      return controls.t("bar.lost")
    if (look === "waiting")
      return controls.t(statusLoaded ? "status.connecting" : "status.loading")
    if (look === "off")
      return controls.t("status.off")
    var age = controls.lastRotationText
    return controls.t("status.on") + (age !== "" ? " · " + controls.t("bar.changed").replace("%1", age) : "")
  }

  function close() {
    popupOpen = false
  }

  function open() {
    popupOpen = true
  }

  function clearFailed() { failed = false }

  function togglePopup() { popupOpen = !popupOpen }

  // Middle click. When there is nothing to rotate, the panel says why.
  function quickRotate() {
    if (connected && !backend.busy && !inProgress)
      backend.rotate()
    else if (!inProgress)
      open()
  }

  visible: true
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  onInProgressChanged: {
    if (inProgress) {
      failed = false
      finished = false
    }
  }

  onBusyOnChanged: turningOn = busyOn && !connected

  onConnectedChanged: {
    if (connected && turningOn) {
      turningOn = false
      planet.celebrate()
    }
  }

  onDisconnectedChanged: if (!disconnected) lost = false

  // A deliberate switch-off leaves nothing to warn about.
  onServiceActiveChanged: if (!serviceActive) failed = false

  Timer {
    interval: root.lostAfter
    running: root.disconnected
    onTriggered: root.lost = true
  }

  // `omarchy-shell omarchy-iprotate open|close|toggle|refresh|rotate`
  // and the shell's summon/hide routing both land here.
  Commons.ShellIpc {
    target: "omarchy-iprotate"

    function open() { root.open() }
    function close() { root.close() }
    function toggle() { root.togglePopup() }
    function refresh() { backend.refreshFull() }
    function rotate() { backend.rotate() }
  }

  Backend {
    id: backend
  }

  Connections {
    target: backend
    function onRotationFinished(ok) {
      root.finished = true
      root.failed = !ok
      if (ok)
        planet.celebrate()
      else
        planet.shake()
    }
  }

  Timer {
    id: focusSearchTimer
    interval: 160
    onTriggered: {
      if (root.popupOpen)
        controls.focusSearch()
    }
  }

  onPopupOpenChanged: {
    if (!popupOpen) {
      controls.resetSearch()
      // The panel has shown it: every monitor's icon can calm down.
      if (failed)
        broadcast("clearFailed")
    }
    backend.setForeground(popupOpen)
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    centerFigures: false
    // Reserves the slot and handles input; the mark itself is drawn below.
    text: "󰇧"
    foreground: "transparent"
    useActiveColor: false
    tooltipText: root.tooltip
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.MiddleButton)
        root.quickRotate()
      else
        root.togglePopup()
    }
  }

  PlanetIcon {
    id: planet
    // Same placement as WidgetButton's own icons, to line up with the rest.
    x: (parent.width - width) / 2
    y: (parent.height - height) / 2
    width: Style.bar.iconCanvas
    height: Style.bar.iconCanvas
    animate: root.canAnimate
    working: root.working
    pressScale: button.pressScale
    satelliteColor: root.greenTint
    tint: root.look === "on" ? root.greenTint
      : root.look === "failed" || root.look === "lost" ? root.redTint
      : root.look === "off" ? Util.alpha(root.barForeground, 0.5)
      : root.barForeground
    Behavior on tint {
      enabled: root.canAnimate
      ColorAnimation { duration: Style.duration(280) }
    }
  }

  KeyboardPanel {
    id: popup
    anchorItem: root
    bar: root.bar
    owner: root
    open: root.popupOpen
    focusTarget: controls.searchFocusItem
    contentWidth: popup.fittedContentWidth(Style.space(350))
    contentHeight: popup.fittedContentHeight(controls.implicitHeight, Style.space(860))

    onOpenChanged: {
      if (open)
        focusSearchTimer.restart()
      else
        focusSearchTimer.stop()
    }

    Controls {
      id: controls
      width: parent.width
      height: parent.height
      backend: backend
      rotationFailed: root.failed
      lost: root.look === "lost"
      working: root.working
      animate: root.popupOpen
      onCloseRequested: root.close()
    }
  }
}

import QtQuick
import QtQuick.Effects
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Menu-bar entry for ipRotate: a globe that opens the ipRotate card on click.
// While an IP rotation runs (from the popup, the CLI or a wake-up marker), the
// globe stays still and a dot travels a full turn around it along a thin
// diagonal orbit with a trailing direction line. When a new IP is connected
// the dot leaves the orbit and crashes onto one of the planet's landmasses,
// lighting a compact green patch over a quarter of its surface at the hit
// point; the satellite's green dot then stays parked on that exact spot,
// blinking as a permanent mark. A failed rotation veers away burning red and
// fades out. Turning WARP off flies the parked dot back to the orbit and paints
// the red ring; turning it on reverses that trip, ending in a landing. Satellite
// animations use only two colour families: green for a working connection and
// red for a failed one.
BarWidget {
  id: root
  moduleName: "omarchy-iprotate"

  property bool popupOpen: false
  property bool markerPresent: false
  property string markerRaw: ""
  property real orbitAngle: 0
  property bool crashActive: false
  property real crashProgress: 0
  property real impactProgress: 0
  property real crashStartX: 0
  property real crashStartY: 0
  property real crashControlX: 0
  property real crashControlY: 0
  property real crashTargetX: 0
  property real crashTargetY: 0
  property real impactPointX: 0
  property real impactPointY: 0
  property bool hasImpactPoint: false
  property real dotPhase: 0
  // Interior points of the two landmasses of the connected globe glyph,
  // normalised to planetRadius (origin at the planet centre). Picking from
  // these guarantees the satellite always lands on solid ground, never on
  // the glyph's cut-out ocean or its thin outer rim.
  readonly property var landSpots: [
    [-0.11, -0.79], [0.0, -0.79],
    [-0.32, -0.68], [-0.21, -0.68],
    [-0.53, -0.58], [-0.42, -0.58], [-0.32, -0.58],
    [-0.63, -0.47], [-0.53, -0.47], [-0.42, -0.47],
    [-0.63, -0.37], [-0.53, -0.37],
    [-0.11, 0.26], [0.0, 0.26],
    [-0.11, 0.37], [0.0, 0.37],
    [0.0, 0.47],
    [0.11, 0.58], [0.11, 0.68],
    [0.21, 0.68], [0.32, 0.68],
    [0.11, 0.79]
  ]
  property string crashOutcome: "crash"
  property bool crashStartsBehind: false
  property real crashEmergeAt: 0

  readonly property var status: (backend && backend.status) ? backend.status : ({})
  readonly property bool statusLoaded: backend ? !!backend.statusLoaded : false
  readonly property bool connected: status.warp_connected === true
  readonly property bool serviceActive: status.service_active === true
  readonly property string barGlyph: "󰇧"
  readonly property string stateHome: Quickshell.env("XDG_STATE_HOME") || ((Quickshell.env("HOME") || "") + "/.local/state")
  readonly property bool rotating: markerPresent
    || (backend && (backend.rotating || (backend.busy && backend.busyAction === "rotate")))
  readonly property bool canAnimate: visible && !underFullscreen && !Style.reduceMotion
    && (!bar || (!bar.barHidden && !bar.sessionLocked))
  readonly property bool spinActive: rotating && !crashActive && canAnimate
  readonly property bool disconnected: statusLoaded && !connected
  readonly property int orbitDuration: 2800
  readonly property bool turnOnOrbiting: turnOnActive && !turnOnLanding && canAnimate
  readonly property bool ringVisible: turnOffActive
    || (turnOnActive && turnOnLap < 1)
    || (disconnected && !turnOnActive && !crashActive && ringErase < 1)
  // Parked satellite dot: always marks the connected state. It stays on the
  // last impact point after a rotation, or on a fixed land spot before the
  // first crash so a freshly started shell never shows a bare planet.
  readonly property bool parkedDotVisible: (!statusLoaded || connected)
    && !turnOffActive && !turnOnActive
    && !(crashActive && crashOutcome === "crash")
  readonly property var defaultParkedSpot: [0.0, 0.37]
  readonly property color barForeground: bar ? bar.barForeground : Commons.Color.foreground
  readonly property color planetColor: barForeground
  readonly property color urgentColor: bar ? bar.urgent : Commons.Color.urgent
  readonly property color impactColor: "#32e874"
  readonly property color impactDeepColor: "#10a146"
  readonly property color satelliteColor: Qt.lighter(root.impactColor, 1.12)
  readonly property color fireColor: "#ff453a"
  readonly property color fireDeepColor: "#c91818"
  readonly property color fireHotColor: "#ff8c82"
  readonly property color turnOffDotColor: Util.mix(root.satelliteColor,
    root.urgentColor, Math.min(1, root.turnOffReturn))
  readonly property color turnOffDotDeepColor: Util.mix(root.impactDeepColor,
    root.fireDeepColor, Math.min(1, root.turnOffReturn))
  readonly property color orbitDotColor: turnOnOrbiting
    ? Util.mix(root.urgentColor, root.satelliteColor, Math.min(1, root.turnOnLap))
    : root.satelliteColor
  property real ringBreath: 0
  property real ringErase: 0
  property bool turnOnActive: false
  property bool turnOnLanding: false
  property real turnOnLap: 0
  property bool turnOffActive: false
  property real turnOffReturn: 0
  property real turnOffLap: 0
  property real turnOffStartX: 0
  property real turnOffStartY: 0
  property real turnOffControlX: 0
  property real turnOffControlY: 0
  property real turnOffTargetX: 0
  property real turnOffTargetY: 0
  // Steeper viewing angle than edge-on so the far half of the diagonal orbit
  // passes behind the planet instead of showing the full ring.
  readonly property real planetRadius: Math.max(3, Style.bar.iconSize / 2)
  readonly property real orbitRx: planetRadius * 1.57
  readonly property real orbitSize: 2 * (orbitRx + Style.space(1.5))
  readonly property real orbitRy: orbitRx * 0.42
  readonly property real orbitTilt: -25
  // Start (and loop) with the satellite hidden behind the planet so it
  // emerges from the far limb instead of popping into view.
  readonly property real orbitStartAngle: 280
  // Remaining disconnected ring as the satellite erases it behind its path
  // during the first revolution. Turn on uses the same sweep via turnOnLap.
  readonly property real ringEraseProgress: turnOnActive ? turnOnLap : ringErase
  readonly property real ringArcStart: orbitStartAngle + 360 * ringEraseProgress
  readonly property real ringFrontStart: Math.max(ringArcStart, 360)
  readonly property real ringFrontSweep: Math.max(0, 540 - ringFrontStart)
  readonly property real ringBack1Sweep: Math.max(0, 360 - ringArcStart)
  readonly property real ringBack2Start: Math.max(ringArcStart, 540)
  readonly property real ringBack2Sweep: Math.max(0, 640 - ringBack2Start)
  // Turn-off transition: the parked dot first flies back to the orbit while
  // shifting from green to red, then completes one revolution leaving the red
  // ring behind it. The ring grows from turnOffStartAngle up to +360 degrees.
  readonly property real turnOffStartAngle: 90
  readonly property real turnOffSweep: 360 * Math.max(0, Math.min(1, turnOffLap))
  readonly property real drawFront1Start: turnOffActive ? turnOffStartAngle : ringFrontStart
  readonly property real drawFront1Sweep: turnOffActive
    ? Math.min(turnOffSweep, 180 - turnOffStartAngle) : ringFrontSweep
  readonly property real drawFront2Start: 360
  readonly property real drawFront2Sweep: turnOffActive
    ? Math.max(0, Math.min(turnOffSweep - 270, 90)) : 0
  readonly property real drawBack1Start: turnOffActive ? 180 : ringArcStart
  readonly property real drawBack1Sweep: turnOffActive
    ? Math.max(0, Math.min(turnOffSweep - 90, 180)) : ringBack1Sweep
  readonly property real drawBack2Start: turnOffActive ? 540 : ringBack2Start
  readonly property real drawBack2Sweep: turnOffActive ? 0 : ringBack2Sweep
  readonly property bool dotOnFront: Math.sin(orbitAngle * Math.PI / 180) >= 0
  readonly property bool crashIsBehind: crashStartsBehind
    && (crashOutcome === "miss" || crashProgress < crashEmergeAt)

  function orbitPoint(angleDeg) {
    var theta = angleDeg * Math.PI / 180
    var tilt = orbitTilt * Math.PI / 180
    var localX = orbitRx * Math.cos(theta)
    var localY = orbitRy * Math.sin(theta)
    return {
      x: rotatingVisual.width / 2 + localX * Math.cos(tilt) - localY * Math.sin(tilt),
      y: rotatingVisual.height / 2 + localX * Math.sin(tilt) + localY * Math.cos(tilt)
    }
  }

  function orbitTangent(angleDeg) {
    var theta = angleDeg * Math.PI / 180
    var tilt = orbitTilt * Math.PI / 180
    var localX = -orbitRx * Math.sin(theta)
    var localY = orbitRy * Math.cos(theta)
    var dx = localX * Math.cos(tilt) - localY * Math.sin(tilt)
    var dy = localX * Math.sin(tilt) + localY * Math.cos(tilt)
    var length = Math.sqrt(dx * dx + dy * dy) || 1
    return { x: dx / length, y: dy / length }
  }

  function crashPoint(progress) {
    var t = Math.max(0, Math.min(1, progress))
    var u = 1 - t
    return {
      x: u * u * crashStartX + 2 * u * t * crashControlX + t * t * crashTargetX,
      y: u * u * crashStartY + 2 * u * t * crashControlY + t * t * crashTargetY
    }
  }

  function distanceFromCenter(x, y) {
    var dx = x - rotatingVisual.width / 2
    var dy = y - rotatingVisual.height / 2
    return Math.sqrt(dx * dx + dy * dy)
  }

  function findExitTime() {
    if (distanceFromCenter(crashStartX, crashStartY) >= planetRadius)
      return 0
    for (var i = 1; i <= 100; i++) {
      var p = crashPoint(i / 100)
      if (distanceFromCenter(p.x, p.y) >= planetRadius)
        return i / 100
    }
    return 1
  }

  function parkedPoint() {
    if (hasImpactPoint)
      return { x: impactPointX, y: impactPointY }
    return {
      x: rotatingVisual.width / 2 + defaultParkedSpot[0] * planetRadius,
      y: rotatingVisual.height / 2 + defaultParkedSpot[1] * planetRadius
    }
  }

  function turnOffReturnPoint(progress) {
    var t = Math.max(0, Math.min(1, progress))
    var u = 1 - t
    return {
      x: u * u * turnOffStartX + 2 * u * t * turnOffControlX + t * t * turnOffTargetX,
      y: u * u * turnOffStartY + 2 * u * t * turnOffControlY + t * t * turnOffTargetY
    }
  }

  function maybeStartTurnOff() {
    if (!backend || !backend.busy || backend.busyAction !== "off")
      return
    if (turnOffActive || !connected || !canAnimate || crashActive)
      return
    startTurnOffAnimation()
  }

  function startTurnOffAnimation() {
    var start = parkedPoint()
    var target = orbitPoint(turnOffStartAngle)
    var cx = rotatingVisual.width / 2
    var cy = rotatingVisual.height / 2
    var midX = (start.x + target.x) / 2
    var midY = (start.y + target.y) / 2
    var dx = midX - cx
    var dy = midY - cy
    var dist = Math.sqrt(dx * dx + dy * dy) || 1
    var lift = planetRadius * 0.55
    turnOffStartX = start.x
    turnOffStartY = start.y
    turnOffTargetX = target.x
    turnOffTargetY = target.y
    turnOffControlX = midX + dx / dist * lift
    turnOffControlY = midY + dy / dist * lift
    ringErase = 0
    turnOffReturn = 0
    turnOffLap = 0
    turnOffActive = true
    turnOffReturnAnimation.restart()
  }

  function cancelTurnOffAnimation() {
    turnOffReturnAnimation.stop()
    turnOffLapAnimation.stop()
    turnOffActive = false
    turnOffReturn = 0
    turnOffLap = 0
  }

  function finishTurnOffAnimation() {
    turnOffActive = false
    turnOffReturn = 0
    turnOffLap = 0
  }

  function maybeStartTurnOn() {
    if (!backend || !backend.busy || backend.busyAction !== "on")
      return
    if (turnOnActive || !statusLoaded || connected || !canAnimate || crashActive)
      return
    if (turnOffActive)
      cancelTurnOffAnimation()
    startTurnOnAnimation()
  }

  function startTurnOnAnimation() {
    turnOnLanding = false
    turnOnLap = 0
    turnOnActive = true
    turnOnLapAnimation.restart()
  }

  function maybeLandTurnOn() {
    if (!turnOnActive || turnOnLanding || !connected || turnOnLap < 1)
      return
    if (!canAnimate) {
      finishTurnOnAnimation()
      return
    }
    turnOnLanding = true
    triggerCrash()
    if (!crashActive)
      finishTurnOnAnimation()
  }

  function finishTurnOnAnimation() {
    turnOnLapAnimation.stop()
    turnOnActive = false
    turnOnLanding = false
    turnOnLap = 0
  }

  function cancelTurnOnAnimation(withMiss) {
    if (!turnOnActive)
      return
    var hadLanding = turnOnLanding || crashActive
    turnOnLapAnimation.stop()
    turnOnActive = false
    turnOnLanding = false
    turnOnLap = 0
    if (hadLanding) {
      fallAnimation.stop()
      impactAnimation.stop()
      crashProgress = 0
      impactProgress = 0
      crashActive = false
    }
    if (withMiss && canAnimate)
      triggerMiss()
  }

  function maybeFailTurnOn() {
    if (!backend || backend.busy)
      return
    if (turnOnActive && !connected)
      cancelTurnOnAnimation(true)
  }

  function triggerCrash() {
    if (!canAnimate || crashActive)
      return
    if (turnOffActive)
      cancelTurnOffAnimation()
    var start = orbitPoint(orbitAngle)
    var cx = rotatingVisual.width / 2
    var cy = rotatingVisual.height / 2
    var spot = landSpots[Math.floor(Math.random() * landSpots.length)]
    var startsBehind = Math.sin(orbitAngle * Math.PI / 180) < 0
    crashStartX = start.x
    crashStartY = start.y
    crashTargetX = cx + spot[0] * planetRadius
    crashTargetY = cy + spot[1] * planetRadius
    impactPointX = crashTargetX
    impactPointY = crashTargetY
    hasImpactPoint = true
    if (startsBehind) {
      // Leave orbit away from the planet first so the curve clears the limb
      // behind it before bending toward the visible impact point.
      var r = distanceFromCenter(start.x, start.y) || 1
      var reach = r + orbitRx * 0.8
      crashControlX = cx + (start.x - cx) / r * reach
      crashControlY = cy + (start.y - cy) / r * reach
    } else {
      var tangent = orbitTangent(orbitAngle)
      var kick = orbitRx * (0.12 + Math.random() * 0.22)
      crashControlX = start.x + tangent.x * kick
      crashControlY = start.y + tangent.y * kick
    }
    crashOutcome = "crash"
    crashStartsBehind = startsBehind
    crashEmergeAt = 0
    impactProgress = 0
    crashProgress = 0
    if (startsBehind)
      crashEmergeAt = findExitTime() + 0.2
    crashActive = true
    fallAnimation.restart()
  }

  function triggerMiss() {
    if (!canAnimate || crashActive)
      return
    if (turnOffActive)
      cancelTurnOffAnimation()
    var start = orbitPoint(orbitAngle)
    var cx = rotatingVisual.width / 2
    var cy = rotatingVisual.height / 2
    var dx = start.x - cx
    var dy = start.y - cy
    var r0 = Math.sqrt(dx * dx + dy * dy) || 1
    var ux = dx / r0
    var uy = dy / r0
    var side = Math.random() < 0.5 ? -1 : 1
    var endRadius = Math.max(r0 + orbitRx * 0.25,
      orbitRx * (1.24 + Math.random() * 0.2))
    var spread = side * (0.22 + Math.random() * 0.5)
    var cs = Math.cos(spread)
    var ss = Math.sin(spread)
    var outKick = (endRadius - r0) * (0.42 + Math.random() * 0.18)
    var sideKick = endRadius * (0.10 + Math.random() * 0.16) * side
    crashStartX = start.x
    crashStartY = start.y
    crashTargetX = cx + (ux * cs - uy * ss) * endRadius
    crashTargetY = cy + (ux * ss + uy * cs) * endRadius
    crashControlX = start.x + ux * outKick - uy * sideKick
    crashControlY = start.y + uy * outKick + ux * sideKick
    crashOutcome = "miss"
    crashStartsBehind = Math.sin(orbitAngle * Math.PI / 180) < 0
    crashEmergeAt = 0
    impactProgress = 0
    crashProgress = 0
    crashActive = true
    fallAnimation.restart()
  }

  function finishLanding() {
    crashProgress = 0
    impactProgress = 0
    crashActive = false
    if (turnOnActive)
      finishTurnOnAnimation()
  }

  function updateMarker(raw) {
    markerRaw = String(raw || "")
    var text = markerRaw.trim()
    if (!text) {
      markerPresent = false
      return
    }
    var stamp = parseInt(text.split(/\s+/)[0], 10)
    if (!isFinite(stamp) || stamp <= 0) {
      markerPresent = true
      return
    }
    markerPresent = (Date.now() / 1000 - stamp) < 900
  }

  function close() {
    popupOpen = false
  }

  function open() {
    popupOpen = true
  }

  function togglePopup() { popupOpen = !popupOpen }

  visible: true
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  FileView {
    path: root.stateHome + "/omarchy-iprotate/in-progress"
    watchChanges: true
    printErrors: false
    onLoaded: root.updateMarker(text())
    onLoadFailed: {
      root.markerRaw = ""
      root.markerPresent = false
    }
    onFileChanged: reload()
  }

  // The marker can be left behind if a rotation is killed hard; drop the
  // animation once its timestamp is stale.
  Timer {
    interval: 30000
    repeat: true
    running: root.markerPresent
    onTriggered: root.updateMarker(root.markerRaw)
  }

  // One full diagonal turn around the still planet while a rotation or a
  // turn-on runs.
  NumberAnimation on orbitAngle {
    running: root.spinActive || root.turnOnOrbiting
    from: root.orbitStartAngle
    to: root.orbitStartAngle + 360
    duration: Style.duration(root.orbitDuration)
    loops: Animation.Infinite
    easing.type: Easing.Linear
  }

  // Turn on: the first lap erases the red ring behind the satellite. Once the
  // ring is gone, wait for WARP to connect and then land.
  NumberAnimation {
    id: turnOnLapAnimation
    target: root
    property: "turnOnLap"
    from: 0
    to: 1
    duration: Style.duration(root.orbitDuration)
    loops: 1
    easing.type: Easing.Linear
    onFinished: root.maybeLandTurnOn()
  }

  // The disconnected ring is erased behind the satellite during its first
  // revolution. It starts and ends in lockstep with orbitAngle.
  NumberAnimation {
    id: ringEraseAnimation
    target: root
    property: "ringErase"
    from: 0
    to: 1
    duration: Style.duration(root.orbitDuration)
    running: root.spinActive
    loops: 1
    easing.type: Easing.Linear
  }

  onSpinActiveChanged: {
    if (!spinActive)
      root.ringErase = 0
  }

  // Turn off: the parked dot flies back to the orbit while shifting from green
  // to red, then makes one revolution drawing the red ring behind it.
  NumberAnimation {
    id: turnOffReturnAnimation
    target: root
    property: "turnOffReturn"
    from: 0
    to: 1
    duration: Style.duration(1100)
    easing.type: Easing.InOutCubic
    onFinished: turnOffLapAnimation.restart()
  }

  NumberAnimation {
    id: turnOffLapAnimation
    target: root
    property: "turnOffLap"
    from: 0
    to: 1
    duration: Style.duration(root.orbitDuration)
    easing.type: Easing.Linear
    onFinished: root.finishTurnOffAnimation()
  }

  onRotatingChanged: {
    if (rotating && turnOffActive)
      root.cancelTurnOffAnimation()
    if (rotating && turnOnActive)
      root.cancelTurnOnAnimation(false)
  }

  onConnectedChanged: {
    if (connected && turnOffActive)
      root.cancelTurnOffAnimation()
    if (connected)
      root.maybeLandTurnOn()
  }

  // Blink the parked dot on a 1.5 s cycle: full brightness at phase 0 so it
  // takes over seamlessly from the crash dot, dimming and returning.
  NumberAnimation on dotPhase {
    running: root.parkedDotVisible && root.canAnimate
    from: 0
    to: 1
    duration: Style.duration(1500)
    loops: Animation.Infinite
    easing.type: Easing.Linear
  }

  // Disconnected WARP: a thin urgent-coloured ring around the untouched
  // planet breathes slowly. It holds a steady, visible outline when motion is
  // reduced or the bar is hidden.
  SequentialAnimation {
    id: ringBreathAnimation
    running: root.ringVisible && root.canAnimate
    loops: Animation.Infinite
    NumberAnimation {
      target: root
      property: "ringBreath"
      from: 0
      to: 1
      duration: Style.duration(1400)
      easing.type: Easing.InOutSine
    }
    NumberAnimation {
      target: root
      property: "ringBreath"
      from: 1
      to: 0
      duration: Style.duration(1400)
      easing.type: Easing.InOutSine
    }
  }

  NumberAnimation {
    id: fallAnimation
    target: root
    property: "crashProgress"
    from: 0
    to: 1
    duration: root.crashOutcome === "miss" ? Style.duration(760) : Style.duration(620)
    easing.type: Easing.Linear
    onFinished: {
      if (root.crashOutcome === "crash")
        impactAnimation.restart()
      else
        root.finishLanding()
    }
  }

  NumberAnimation {
    id: impactAnimation
    target: root
    property: "impactProgress"
    from: 0
    to: 1
    duration: Style.duration(760)
    easing.type: Easing.Linear
    onFinished: root.finishLanding()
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
      if (ok)
        root.triggerCrash()
      else
        root.triggerMiss()
    }
    function onBusyChanged() {
      root.maybeStartTurnOff()
      root.maybeStartTurnOn()
      root.maybeFailTurnOn()
    }
    function onBusyActionChanged() {
      root.maybeStartTurnOff()
      root.maybeStartTurnOn()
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
    if (!popupOpen)
      controls.resetSearch()
    backend.setForeground(popupOpen)
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    centerFigures: false
    text: root.barGlyph
    // The planet is always painted by rotatingVisual so the same glyph stays
    // on screen through every transition, without a swap or fade between
    // copies. The button still reserves the bar slot and handles input.
    foreground: "transparent"
    activeColor: "transparent"
    active: root.statusLoaded && !root.connected
    onPressed: function(mouseButton) {
      root.togglePopup()
    }
  }

  Item {
    id: rotatingVisual
    anchors.fill: parent
    z: 1

    // The planet stays still and occludes the far half of the orbit.
    Item {
      // Match WidgetButton's iconLoader positioning exactly so the planet
      // does not shift a pixel when the animation takes over the glyph.
      x: (parent.width - width) / 2
      y: (parent.height - height) / 2
      width: Style.bar.iconCanvas
      height: Style.bar.iconCanvas
      z: 2
      scale: button.pressScale
      transformOrigin: Item.Center

      OpticalGlyph {
        anchors.fill: parent
        text: root.barGlyph
        fontFamily: root.bar ? root.bar.fontFamily : Style.font.family
        fontSize: Style.font.body
        paintedSize: Style.bar.iconSize
        color: root.planetColor
      }

      // Mask that clips the impact patch to the planet.
      OpticalGlyph {
        id: planetWashMask
        anchors.fill: parent
        text: root.barGlyph
        fontFamily: root.bar ? root.bar.fontFamily : Style.font.family
        fontSize: Style.font.body
        paintedSize: Style.bar.iconSize
        color: "white"
        visible: false
        layer.enabled: true
      }

      Item {
        id: planetWash
        anchors.fill: parent
        visible: root.crashOutcome === "crash"
          && root.impactProgress > 0 && root.impactProgress < 1
        layer.enabled: true
        layer.effect: MultiEffect {
          maskEnabled: true
          maskSource: planetWashMask
          maskThresholdMin: 0.5
          maskSpreadAtMin: 1.0
        }

        readonly property real progress: Math.max(0, Math.min(1, root.impactProgress))
        // Radius 0.56R lights roughly a quarter of the visible globe (the
        // glyph's cut-outs trim the painted area). The patch snaps to full
        // size in the first fifth of the impact, stays anchored at the hit
        // point and fades in place so the location is unmistakable.
        readonly property real grow: Math.min(1, progress / 0.2)
        readonly property real reach: root.planetRadius * 0.56 * grow * (2 - grow)
        readonly property real fade: Math.pow(1 - progress, 0.55)
        readonly property color washColor: Util.mix(root.impactColor, root.impactDeepColor,
          Math.min(1, progress * 0.9))
        readonly property real localX: root.crashTargetX - rotatingVisual.width / 2 + width / 2
        readonly property real localY: root.crashTargetY - rotatingVisual.height / 2 + height / 2

        Shape {
          anchors.fill: parent
          antialiasing: true
          preferredRendererType: Shape.CurveRenderer
          ShapePath {
            strokeColor: "transparent"
            fillGradient: RadialGradient {
              centerX: planetWash.localX
              centerY: planetWash.localY
              centerRadius: Math.max(0.5, planetWash.reach)
              focalX: planetWash.localX
              focalY: planetWash.localY
              GradientStop {
                position: 0.0
                color: Util.alpha(planetWash.washColor, 0.98 * planetWash.fade)
              }
              GradientStop {
                position: 0.78
                color: Util.alpha(planetWash.washColor, 0.94 * planetWash.fade)
              }
              GradientStop {
                position: 0.95
                color: Util.alpha(root.impactDeepColor, 0.62 * planetWash.fade)
              }
              GradientStop {
                position: 1.0
                color: Util.alpha(root.impactDeepColor, 0)
              }
            }
            PathAngleArc {
              centerX: planetWash.width / 2
              centerY: planetWash.height / 2
              radiusX: planetWash.width / 2
              radiusY: planetWash.height / 2
              startAngle: 0
              sweepAngle: 360
            }
          }
        }
      }

    }

    // Disconnected marker: a thin urgent-coloured ring drawn along the exact
    // satellite orbit (same radii, tilt and angle). It is split into the near
    // and far halves so it layers around the planet like the satellite does.
    // The glyph stays untouched in the normal foreground colour and the ring
    // breathes gently; when a rotation starts, the satellite eats the ring
    // behind its path until none remains at the end of the first revolution.
    Item {
      id: disconnectedOrbitBack
      anchors.centerIn: parent
      width: root.orbitSize
      height: root.orbitSize
      rotation: root.orbitTilt
      transformOrigin: Item.Center
      z: 1
      visible: root.ringVisible
      opacity: root.canAnimate ? 0.35 + 0.6 * root.ringBreath : 0.85

      Shape {
        anchors.fill: parent
        antialiasing: true
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
          fillColor: "transparent"
          strokeColor: root.drawBack1Sweep > 0.05 ? root.urgentColor : "transparent"
          strokeWidth: Math.max(1, Style.spaceReal(1.1))
          PathAngleArc {
            centerX: disconnectedOrbitBack.width / 2
            centerY: disconnectedOrbitBack.height / 2
            radiusX: root.orbitRx
            radiusY: root.orbitRy
            startAngle: root.drawBack1Start
            sweepAngle: root.drawBack1Sweep
          }
        }
        ShapePath {
          fillColor: "transparent"
          strokeColor: root.drawBack2Sweep > 0.05 ? root.urgentColor : "transparent"
          strokeWidth: Math.max(1, Style.spaceReal(1.1))
          PathAngleArc {
            centerX: disconnectedOrbitBack.width / 2
            centerY: disconnectedOrbitBack.height / 2
            radiusX: root.orbitRx
            radiusY: root.orbitRy
            startAngle: root.drawBack2Start
            sweepAngle: root.drawBack2Sweep
          }
        }
      }
    }

    Item {
      id: disconnectedOrbitFront
      anchors.centerIn: parent
      width: root.orbitSize
      height: root.orbitSize
      rotation: root.orbitTilt
      transformOrigin: Item.Center
      z: 4
      visible: root.ringVisible
      opacity: root.canAnimate ? 0.35 + 0.6 * root.ringBreath : 0.85

      Shape {
        anchors.fill: parent
        antialiasing: true
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
          fillColor: "transparent"
          strokeColor: root.drawFront1Sweep > 0.05 ? root.urgentColor : "transparent"
          strokeWidth: Math.max(1, Style.spaceReal(1.1))
          PathAngleArc {
            centerX: disconnectedOrbitFront.width / 2
            centerY: disconnectedOrbitFront.height / 2
            radiusX: root.orbitRx
            radiusY: root.orbitRy
            startAngle: root.drawFront1Start
            sweepAngle: root.drawFront1Sweep
          }
        }
        ShapePath {
          fillColor: "transparent"
          strokeColor: root.drawFront2Sweep > 0.05 ? root.urgentColor : "transparent"
          strokeWidth: Math.max(1, Style.spaceReal(1.1))
          PathAngleArc {
            centerX: disconnectedOrbitFront.width / 2
            centerY: disconnectedOrbitFront.height / 2
            radiusX: root.orbitRx
            radiusY: root.orbitRy
            startAngle: root.drawFront2Start
            sweepAngle: root.drawFront2Sweep
          }
        }
      }
    }

    // Small satellite and its short thin direction line. It goes behind the
    // planet on the far half and comes back in front on the near half.
    Item {
      id: orbitFrame
      anchors.centerIn: parent
      width: root.orbitSize
      height: root.orbitSize
      rotation: root.orbitTilt
      transformOrigin: Item.Center
      z: root.dotOnFront ? 4 : 1
      visible: root.spinActive || root.turnOnOrbiting

      Shape {
        anchors.fill: parent
        antialiasing: true
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
          fillColor: "transparent"
          strokeColor: root.orbitDotColor
          strokeWidth: Math.max(1, Style.spaceReal(1.1))
          capStyle: ShapePath.RoundCap
          PathAngleArc {
            centerX: orbitFrame.width / 2
            centerY: orbitFrame.height / 2
            radiusX: root.orbitRx
            radiusY: root.orbitRy
            startAngle: root.orbitAngle - 52
            sweepAngle: 52
          }
        }
      }

      Rectangle {
        readonly property real theta: root.orbitAngle * Math.PI / 180
        width: Math.max(2, Style.space(1.5))
        height: width
        radius: width / 2
        color: root.orbitDotColor
        x: orbitFrame.width / 2 + root.orbitRx * Math.cos(theta) - width / 2
        y: orbitFrame.height / 2 + root.orbitRy * Math.sin(theta) - height / 2
      }
    }

    // Solid planet silhouette used to hide anything travelling behind it,
    // regardless of the transparent cut-outs of the globe glyph.
    Item {
      id: crashOccluderMask
      anchors.fill: parent
      visible: false
      layer.enabled: true

      Rectangle {
        x: rotatingVisual.width / 2 - root.planetRadius
        y: rotatingVisual.height / 2 - root.planetRadius
        width: root.planetRadius * 2
        height: width
        radius: width / 2
        color: "white"
      }
    }

    // The satellite leaves the orbit and crashes into a random visible point
    // of the planet, followed by a short impact flash. When its path is on
    // the far side, the inverted disc mask hides the part behind the planet.
    Item {
      anchors.fill: parent
      visible: root.crashActive
      z: 5
      layer.enabled: true
      layer.effect: MultiEffect {
        maskEnabled: root.crashIsBehind
        maskSource: crashOccluderMask
        maskInverted: true
        maskThresholdMin: 0.5
        maskSpreadAtMin: 1.0
      }

      Item {
        id: crashTrail
        readonly property real span: root.crashOutcome === "miss" ? 0.2 : 0.16
        readonly property real ignite: Math.max(0, Math.min(1, root.crashProgress / 0.12))
        readonly property real missFade: {
          var q = Math.max(0, Math.min(1, (root.crashProgress - 0.58) / 0.42))
          return 1 - q * q * (3 - 2 * q)
        }
        readonly property var tail: root.crashPoint(Math.max(0, root.crashProgress - span))
        readonly property var head: root.crashPoint(root.crashProgress)
        readonly property real dx: head.x - tail.x
        readonly property real dy: head.y - tail.y
        x: tail.x
        y: tail.y - height / 2
        width: Math.sqrt(dx * dx + dy * dy)
        height: root.crashOutcome === "miss"
          ? Math.max(1, Style.spaceReal(1.25))
          : Math.max(1, Style.spaceReal(1.0))
        rotation: Math.atan2(dy, dx) * 180 / Math.PI
        transformOrigin: Item.Left
        visible: root.crashProgress > 0.01 && root.impactProgress === 0
        opacity: root.crashOutcome === "miss" ? missFade : 1

        Rectangle {
          anchors.fill: parent
          radius: height / 2
          color: root.crashOutcome === "miss" ? root.fireColor : root.satelliteColor
          opacity: 0.6
        }

        // On a failed rotation the path burns red and intensifies from its
        // tail into the hot head before disappearing.
        Rectangle {
          visible: root.crashOutcome === "miss" && crashTrail.ignite > 0
          anchors.fill: parent
          radius: height / 2
          opacity: crashTrail.ignite
          gradient: Gradient {
            orientation: Gradient.Horizontal
            GradientStop { position: 0.0; color: Util.alpha(root.fireDeepColor, 0.0) }
            GradientStop { position: 0.32; color: Util.alpha(root.fireDeepColor, 0.45) }
            GradientStop { position: 0.7; color: Util.alpha(root.fireColor, 0.9) }
            GradientStop { position: 1.0; color: Util.alpha(root.fireHotColor, 0.95) }
          }
        }
      }

      Item {
        id: crashDot
        readonly property var pos: root.crashPoint(root.crashProgress)
        readonly property real dotSize: Math.max(2, Style.space(1.5))
        readonly property real ignite: Math.max(0, Math.min(1, root.crashProgress / 0.12))
        readonly property real missFade: {
          var q = Math.max(0, Math.min(1, (root.crashProgress - 0.58) / 0.42))
          return 1 - q * q * (3 - 2 * q)
        }
        width: dotSize
        height: dotSize
        x: pos.x - width / 2
        y: pos.y - height / 2
        opacity: root.crashOutcome === "miss" ? missFade : 1

        Rectangle {
          visible: root.crashOutcome === "miss" && crashDot.ignite > 0
          anchors.centerIn: parent
          width: parent.width * (2.1 + 0.35 * Math.sin(root.crashProgress * 38))
          height: width
          radius: width / 2
          color: Util.alpha(root.fireColor, 0.3 * crashDot.ignite)
        }

        Rectangle {
          anchors.fill: parent
          radius: width / 2
          color: root.crashOutcome === "miss" ? root.fireColor : root.satelliteColor
        }

        Rectangle {
          visible: root.crashOutcome === "miss" && crashDot.ignite > 0.2
          anchors.centerIn: parent
          width: parent.width * 0.48
          height: width
          radius: width / 2
          color: Util.alpha(root.fireHotColor, 0.85 * crashDot.ignite)
        }
      }

      Rectangle {
        readonly property real progress: Math.max(0, Math.min(1, root.impactProgress))
        readonly property real base: Math.max(2, Style.space(1.5))
        visible: root.crashOutcome === "crash" && root.impactProgress > 0
        width: base * (1.0 + 0.45 * progress)
        height: width
        radius: width / 2
        x: root.crashTargetX - width / 2
        y: root.crashTargetY - height / 2
        color: Qt.lighter(root.impactColor, 1.3)
        opacity: 0.95 * Math.pow(1 - progress, 1.6)
      }
    }

    // Turn-off transition: the parked dot leaves the planet, joins the orbit
    // while shifting from green to red, then laps the planet painting the red
    // ring behind it.
    Item {
      id: turnOffDot
      readonly property bool returning: root.turnOffReturn < 1
      readonly property real angle: root.turnOffStartAngle + 360 * root.turnOffLap
      readonly property var orbitPos: root.orbitPoint(angle)
      readonly property var returnPos: root.turnOffReturnPoint(root.turnOffReturn)
      readonly property real centerX: returning ? returnPos.x : orbitPos.x
      readonly property real centerY: returning ? returnPos.y : orbitPos.y
      readonly property real dotSize: Math.max(2, Style.space(1.5))
      visible: root.turnOffActive
      width: dotSize * 5
      height: width
      x: centerX - width / 2
      y: centerY - height / 2
      z: returning || Math.sin(angle * Math.PI / 180) >= 0 ? 6 : 1
      opacity: 0.95

      Shape {
        anchors.fill: parent
        antialiasing: true
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
          strokeColor: "transparent"
          fillGradient: RadialGradient {
            centerX: turnOffDot.width / 2
            centerY: turnOffDot.height / 2
            centerRadius: turnOffDot.width / 2
            focalX: turnOffDot.width / 2
            focalY: turnOffDot.height / 2
            GradientStop {
              position: 0.0
              color: Util.alpha(root.turnOffDotColor, 0.72)
            }
            GradientStop {
              position: 0.32
              color: Util.alpha(root.turnOffDotColor, 0.36)
            }
            GradientStop {
              position: 0.7
              color: Util.alpha(root.turnOffDotDeepColor, 0.12)
            }
            GradientStop {
              position: 1.0
              color: Util.alpha(root.turnOffDotDeepColor, 0)
            }
          }
          PathAngleArc {
            centerX: turnOffDot.width / 2
            centerY: turnOffDot.height / 2
            radiusX: turnOffDot.width / 2
            radiusY: turnOffDot.width / 2
            startAngle: 0
            sweepAngle: 360
          }
        }
      }

      Rectangle {
        anchors.centerIn: parent
        width: turnOffDot.dotSize
        height: width
        radius: width / 2
        color: root.turnOffDotColor
      }
    }

    // The satellite's green dot stays parked on the exact point it hit so
    // the crash mark remains visible until a new crash moves it.
    Item {
      id: parkedDot
      readonly property real pulse: (1 + Math.cos(root.dotPhase * Math.PI * 2)) / 2
      readonly property real dotSize: Math.max(2, Style.space(1.5))
      readonly property real centerX: root.hasImpactPoint
        ? root.impactPointX
        : rotatingVisual.width / 2 + root.defaultParkedSpot[0] * root.planetRadius
      readonly property real centerY: root.hasImpactPoint
        ? root.impactPointY
        : rotatingVisual.height / 2 + root.defaultParkedSpot[1] * root.planetRadius
      visible: root.parkedDotVisible
      width: dotSize * 5
      height: width
      x: centerX - width / 2
      y: centerY - height / 2
      z: 5
      opacity: root.canAnimate ? 0.15 + 0.85 * pulse : 0.85

      // Unmasked radial halo keeps the glow perfectly centred on the dot,
      // even where the planet glyph has cut-outs.
      Shape {
        anchors.fill: parent
        antialiasing: true
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
          strokeColor: "transparent"
          fillGradient: RadialGradient {
            centerX: parkedDot.width / 2
            centerY: parkedDot.height / 2
            centerRadius: parkedDot.width / 2
            focalX: parkedDot.width / 2
            focalY: parkedDot.height / 2
            GradientStop {
              position: 0.0
              color: Util.alpha(root.impactColor, 0.75 * parkedDot.pulse)
            }
            GradientStop {
              position: 0.32
              color: Util.alpha(root.impactColor, 0.38 * parkedDot.pulse)
            }
            GradientStop {
              position: 0.7
              color: Util.alpha(root.impactDeepColor, 0.12 * parkedDot.pulse)
            }
            GradientStop {
              position: 1.0
              color: Util.alpha(root.impactDeepColor, 0)
            }
          }
          PathAngleArc {
            centerX: parkedDot.width / 2
            centerY: parkedDot.height / 2
            radiusX: parkedDot.width / 2
            radiusY: parkedDot.height / 2
            startAngle: 0
            sweepAngle: 360
          }
        }
      }

      Rectangle {
        anchors.centerIn: parent
        width: parkedDot.dotSize
        height: width
        radius: width / 2
        color: root.satelliteColor
      }
    }
  }

  KeyboardPanel {
    id: popup
    anchorItem: root
    bar: root.bar
    owner: root
    open: root.popupOpen
    focusTarget: controls.searchFocusItem
    contentWidth: popup.fittedContentWidth(Style.space(340))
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
      onCloseRequested: root.close()
    }
  }
}

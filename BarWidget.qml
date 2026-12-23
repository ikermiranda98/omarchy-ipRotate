import QtQuick
import QtQuick.Effects
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Menu-bar entry for ipRotate: a globe that opens the ipRotate card on click.
// The planet carries the connection state: red while WARP is disconnected,
// green once connected. The only animation is the satellite: while a rotation
// or turn-on runs, a green dot travels around the still planet along a thin
// diagonal orbit with a trailing green line. When a rotation succeeds (or a
// turn-on connects), the satellite leaves the orbit, falls onto a random
// landmass of the planet and disappears on impact; the impact sends a green
// shockwave across the planet that turns it from red to green. A failed
// rotation simply stops the satellite.
BarWidget {
  id: root
  moduleName: "omarchy-iprotate"

  property bool popupOpen: false
  property bool markerPresent: false
  property string markerRaw: ""
  property real orbitAngle: 280
  property color planetTint: barForeground
  property bool turnOnActive: false

  // Landing + shockwave state.
  property bool landingActive: false
  property real landingProgress: 0
  property real fallStartX: 0
  property real fallStartY: 0
  property real fallControlX: 0
  property real fallControlY: 0
  property real fallTargetX: 0
  property real fallTargetY: 0
  property bool fallStartsBehind: false
  property real fallEmergeAt: 0
  property bool waveActive: false
  property real waveProgress: 0
  property int lastLandIndex: -1

  // Interior points of the two landmasses of the globe glyph, normalised to
  // planetRadius (origin at the planet centre). Picking from these guarantees
  // the satellite always lands on solid ground, never on the glyph's cut-out
  // ocean or its thin outer rim.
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
  // Satellite in orbit: a rotation is running or WARP is being turned on.
  readonly property bool orbiting: canAnimate && !landingActive && !waveActive
    && (rotating || turnOnActive)
  readonly property int orbitDuration: 3200
  readonly property color barForeground: bar ? bar.barForeground : Commons.Color.foreground
  readonly property color urgentColor: bar ? bar.urgent : Commons.Color.urgent
  readonly property color greenTint: Util.mix(barForeground, Qt.color("#41d47c"), 0.5)
  readonly property color redTint: Util.mix(barForeground, urgentColor, 0.45)
  // The satellite is always green, in orbit and while falling.
  readonly property color satelliteColor: Qt.lighter(
    Util.mix(Qt.color("#32e874"), Commons.Color.accent, 0.18), 1.12)
  readonly property color waveCrestColor: Qt.lighter(
    Util.mix(Qt.color("#5cf29a"), Commons.Color.accent, 0.1), 1.08)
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
  readonly property bool dotOnFront: Math.sin(orbitAngle * Math.PI / 180) >= 0
  readonly property bool fallIsBehind: fallStartsBehind
    && landingProgress < fallEmergeAt
  // Shockwave geometry: starts at the impact point and grows until it has
  // swept the whole glyph.
  readonly property real waveClamped: Math.max(0, Math.min(1, waveProgress))
  readonly property real waveReach: planetRadius * (0.10 + 2.35 * waveClamped)
  readonly property real waveLocalX: planetFrame.width / 2
    + (fallTargetX - rotatingVisual.width / 2)
  readonly property real waveLocalY: planetFrame.height / 2
    + (fallTargetY - rotatingVisual.height / 2)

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

  function landingPoint(progress) {
    var t = Math.max(0, Math.min(1, progress))
    var u = 1 - t
    return {
      x: u * u * fallStartX + 2 * u * t * fallControlX + t * t * fallTargetX,
      y: u * u * fallStartY + 2 * u * t * fallControlY + t * t * fallTargetY
    }
  }

  function distanceFromCenter(x, y) {
    var dx = x - rotatingVisual.width / 2
    var dy = y - rotatingVisual.height / 2
    return Math.sqrt(dx * dx + dy * dy)
  }

  // Parametric time at which the fall curve first reaches the planet's rim
  // (used to keep the satellite hidden behind the disc while it starts on
  // the far side of the orbit).
  function findExitTime() {
    if (distanceFromCenter(fallStartX, fallStartY) >= planetRadius)
      return 0
    for (var i = 1; i <= 100; i++) {
      var p = landingPoint(i / 100)
      if (distanceFromCenter(p.x, p.y) >= planetRadius)
        return i / 100
    }
    return 1
  }

  function restingPlanetColor() {
    return connected ? greenTint : redTint
  }

  function paintPlanet(color) {
    planetTintAnim.stop()
    planetTint = color
  }

  function fadePlanet(color, ms) {
    if (!canAnimate || ms <= 0) {
      paintPlanet(color)
      return
    }
    planetTintAnim.stop()
    planetTintAnim.from = planetTint
    planetTintAnim.to = color
    planetTintAnim.duration = Style.duration(ms)
    planetTintAnim.restart()
  }

  function triggerLanding() {
    if (landingActive || waveActive)
      return
    turnOnActive = false
    if (!canAnimate) {
      paintPlanet(restingPlanetColor())
      return
    }
    // Random land spot, avoiding an immediate repeat of the previous one.
    var idx = Math.floor(Math.random() * landSpots.length)
    if (landSpots.length > 1 && idx === lastLandIndex)
      idx = (idx + 1 + Math.floor(Math.random() * (landSpots.length - 1))) % landSpots.length
    lastLandIndex = idx
    var spot = landSpots[idx]
    var cx = rotatingVisual.width / 2
    var cy = rotatingVisual.height / 2
    var start = orbitPoint(orbitAngle)
    var tangent = orbitTangent(orbitAngle)
    fallStartX = start.x
    fallStartY = start.y
    fallTargetX = cx + spot[0] * planetRadius
    fallTargetY = cy + spot[1] * planetRadius
    var startsBehind = Math.sin(orbitAngle * Math.PI / 180) < 0
    fallStartsBehind = startsBehind
    if (startsBehind) {
      // Keep the orbit's direction at hand-off while biasing outward so the
      // curve still clears the limb behind the planet before bending toward
      // the visible impact point.
      var r = distanceFromCenter(start.x, start.y) || 1
      var ox = (start.x - cx) / r
      var oy = (start.y - cy) / r
      var dx = tangent.x * 0.85 + ox * 0.55
      var dy = tangent.y * 0.85 + oy * 0.55
      var len = Math.sqrt(dx * dx + dy * dy) || 1
      var reach = orbitRx * 0.9
      fallControlX = start.x + dx / len * reach
      fallControlY = start.y + dy / len * reach
    } else {
      var kick = orbitRx * (0.12 + Math.random() * 0.22)
      fallControlX = start.x + tangent.x * kick
      fallControlY = start.y + tangent.y * kick
    }
    fallEmergeAt = 0
    landingProgress = 0
    waveProgress = 0
    // The planet stays red until the impact wave sweeps it green.
    paintPlanet(redTint)
    landingActive = true
    if (startsBehind)
      fallEmergeAt = findExitTime() + 0.2
    fallAnim.restart()
  }

  function beginWave() {
    landingActive = false
    paintPlanet(redTint)
    waveProgress = 0
    waveActive = true
    waveAnim.restart()
  }

  function finishWave() {
    // Swap the base colour under the fully expanded overlay, then hide it:
    // the planet stays green without a visible pop.
    planetTintAnim.stop()
    planetTint = connected ? greenTint : redTint
    waveActive = false
    waveProgress = 0
  }

  function cancelAnimations(resetPlanet) {
    fallAnim.stop()
    waveAnim.stop()
    landingActive = false
    waveActive = false
    landingProgress = 0
    waveProgress = 0
    if (resetPlanet)
      paintPlanet(restingPlanetColor())
  }

  function syncTurnOn() {
    var busyOn = backend && backend.busy && backend.busyAction === "on"
    if (busyOn && !connected && canAnimate && !rotating
        && !landingActive && !waveActive) {
      turnOnActive = true
    } else if (!busyOn && turnOnActive) {
      // Turn-on finished without connecting: stop orbiting, planet stays red.
      turnOnActive = false
      if (!connected && !landingActive && !waveActive)
        fadePlanet(redTint, 300)
    }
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
    id: orbitAnim
    running: false
    to: root.orbitStartAngle + 360
    duration: Style.duration(root.orbitDuration)
    loops: Animation.Infinite
    easing.type: Easing.Linear
  }

  // Satellite falls from the orbit to the chosen land spot: a soft lift-off
  // that accelerates gently into the impact.
  NumberAnimation {
    id: fallAnim
    target: root
    property: "landingProgress"
    from: 0
    to: 1
    duration: Style.duration(780)
    easing.type: Easing.BezierSpline
    easing.bezierCurve: [[0, 0], [0.34, 0.14], [0.66, 0.84], [1, 1]]
    onFinished: root.beginWave()
  }

  // Impact shockwave: bursts out of the impact point and decelerates smoothly
  // as it sweeps the whole globe.
  NumberAnimation {
    id: waveAnim
    target: root
    property: "waveProgress"
    from: 0
    to: 1
    duration: Style.duration(900)
    easing.type: Easing.OutQuad
    onFinished: root.finishWave()
  }

  ColorAnimation {
    id: planetTintAnim
    target: root
    property: "planetTint"
  }

  onOrbitingChanged: {
    if (orbiting) {
      orbitAnim.stop()
      orbitAngle = orbitStartAngle
      orbitAnim.start()
      fadePlanet(redTint, 420)
    } else {
      orbitAnim.stop()
    }
  }

  onRotatingChanged: {
    if (rotating) {
      if (turnOnActive)
        turnOnActive = false
      if (!landingActive && !waveActive && canAnimate)
        fadePlanet(redTint, 420)
    } else if (!landingActive && !waveActive && !turnOnActive) {
      // Rotation ended without a landing (failed or cancelled): restore tint
      // one tick later so a rotation result arriving right after the busy
      // flag still gets to start its fall without a green flash.
      Qt.callLater(function() {
        if (!root.rotating && !root.landingActive && !root.waveActive
            && !root.orbiting) {
          if (!root.turnOnActive)
            root.fadePlanet(root.restingPlanetColor(), 360)
          root.syncTurnOn()
        }
      })
    }
  }

  onConnectedChanged: {
    if (!statusLoaded)
      return
    if (!connected) {
      if (landingActive || waveActive)
        cancelAnimations(false)
      turnOnActive = false
      fadePlanet(redTint, 400)
      return
    }
    if (turnOnActive) {
      triggerLanding()
    } else if (!landingActive && !waveActive && !orbiting) {
      fadePlanet(greenTint, 420)
    }
  }

  onStatusLoadedChanged: {
    if (statusLoaded)
      paintPlanet(status.warp_connected === true ? greenTint : redTint)
  }

  onBarForegroundChanged: {
    // Resolve the tint bindings after the new bar colour has been applied.
    Qt.callLater(function() {
      if (root.statusLoaded && !root.landingActive && !root.waveActive && !root.orbiting)
        root.paintPlanet(root.restingPlanetColor())
    })
  }

  onCanAnimateChanged: {
    if (!canAnimate && (landingActive || waveActive))
      cancelAnimations(true)
    if (canAnimate)
      syncTurnOn()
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
        root.triggerLanding()
      else if (!root.landingActive && !root.waveActive)
        root.fadePlanet(root.restingPlanetColor(), 360)
    }
    function onBusyChanged() {
      root.syncTurnOn()
    }
    function onBusyActionChanged() {
      root.syncTurnOn()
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

    // The planet stays still; the orbit's far half passes behind it.
    Item {
      id: planetFrame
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
        color: root.planetTint
      }

      // Glyph silhouette used to clip the shockwave overlay to the planet.
      OpticalGlyph {
        id: planetMask
        anchors.fill: parent
        text: root.barGlyph
        fontFamily: root.bar ? root.bar.fontFamily : Style.font.family
        fontSize: Style.font.body
        paintedSize: Style.bar.iconSize
        color: "white"
        visible: false
        layer.enabled: true
      }

      // Green shockwave: a radial gradient revealed inside the glyph whose
      // solid green core grows from the impact point, followed by a bright
      // crest. What it has not reached yet shows the red base glyph.
      Item {
        id: waveOverlay
        anchors.fill: parent
        visible: root.waveActive
        layer.enabled: true
        layer.effect: MultiEffect {
          maskEnabled: true
          maskSource: planetMask
          maskThresholdMin: 0.5
          maskSpreadAtMin: 1.0
        }

        Shape {
          anchors.fill: parent
          antialiasing: true
          preferredRendererType: Shape.CurveRenderer
          ShapePath {
            strokeColor: "transparent"
            fillGradient: RadialGradient {
              centerX: root.waveLocalX
              centerY: root.waveLocalY
              centerRadius: Math.max(0.5, root.waveReach)
              focalX: root.waveLocalX
              focalY: root.waveLocalY
              GradientStop {
                position: 0.0
                color: root.greenTint
              }
              GradientStop {
                position: 0.80
                color: root.greenTint
              }
              GradientStop {
                position: 0.89
                color: root.waveCrestColor
              }
              GradientStop {
                position: 0.95
                color: Util.alpha(root.waveCrestColor, 0.66)
              }
              GradientStop {
                position: 0.985
                color: Util.alpha(root.waveCrestColor, 0.18)
              }
              GradientStop {
                position: 1.0
                color: Util.alpha(root.waveCrestColor, 0.0)
              }
            }
            PathAngleArc {
              centerX: waveOverlay.width / 2
              centerY: waveOverlay.height / 2
              radiusX: waveOverlay.width / 2
              radiusY: waveOverlay.height / 2
              startAngle: 0
              sweepAngle: 360
            }
          }
        }
      }
    }

    // Small green satellite and its short thin direction line in orbit. It
    // goes behind the planet on the far half and comes back in front on the
    // near half.
    Item {
      id: orbitFrame
      anchors.centerIn: parent
      width: root.orbitSize
      height: root.orbitSize
      rotation: root.orbitTilt
      transformOrigin: Item.Center
      z: root.dotOnFront ? 4 : 1
      visible: root.orbiting
      opacity: visible ? 1 : 0

      Shape {
        anchors.fill: parent
        antialiasing: true
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
          fillColor: "transparent"
          strokeColor: Util.alpha(root.satelliteColor, 0.78)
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
        color: root.satelliteColor
        x: orbitFrame.width / 2 + root.orbitRx * Math.cos(theta) - width / 2
        y: orbitFrame.height / 2 + root.orbitRy * Math.sin(theta) - height / 2
      }
    }

    // Solid planet silhouette used to hide anything travelling behind it
    // regardless of the transparent cut-outs of the globe glyph.
    Item {
      id: planetOccluderMask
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

    // The green satellite leaves the orbit and falls onto a land spot. When
    // its path starts on the far side, the inverted disc mask hides the part
    // that passes behind the planet.
    Item {
      anchors.fill: parent
      visible: root.landingActive
      z: 5
      layer.enabled: true
      layer.effect: MultiEffect {
        maskEnabled: root.fallIsBehind
        maskSource: planetOccluderMask
        maskInverted: true
        maskThresholdMin: 0.5
        maskSpreadAtMin: 1.0
      }

      Item {
        id: fallTrail
        readonly property real span: 0.22
        readonly property var tail: root.landingPoint(Math.max(0, root.landingProgress - span))
        readonly property var head: root.landingPoint(root.landingProgress)
        readonly property real dx: head.x - tail.x
        readonly property real dy: head.y - tail.y
        x: tail.x
        y: tail.y - height / 2
        width: Math.sqrt(dx * dx + dy * dy)
        height: Math.max(1, Style.spaceReal(1.1))
        rotation: Math.atan2(dy, dx) * 180 / Math.PI
        transformOrigin: Item.Left
        visible: root.landingProgress > 0.01
        opacity: 0.78 * Math.min(1, root.landingProgress / 0.12)

        Rectangle {
          anchors.fill: parent
          radius: height / 2
          color: root.satelliteColor
        }
      }

      Rectangle {
        id: fallDot
        readonly property var pos: root.landingPoint(root.landingProgress)
        width: Math.max(2, Style.space(1.5))
        height: width
        radius: width / 2
        color: root.satelliteColor
        x: pos.x - width / 2
        y: pos.y - height / 2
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
    padding: Math.max(0, Style.spacing.popupPadding - Style.space(6))
    contentWidth: popup.fittedContentWidth(Style.space(328))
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

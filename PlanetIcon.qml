import QtQuick
import QtQuick.Shapes
import qs.Commons
import qs.Commons as Commons

// The ipRotate mark, in the menu bar and the panel: a small planet with a tilted ring. It is still at rest.
// While the IP is changing, a satellite runs along the ring, passing behind
// the planet on the far half; it fades away as soon as the change ends.
// `celebrate()` sends one short wave out of the planet and `shake()` marks a
// failure.
Item {
  id: root

  property color tint: Commons.Color.foreground
  property color satelliteColor: "#9ece6a"
  property bool working: false
  // Off for reduced motion or a hidden bar: states still show, without moving.
  property bool animate: true
  property real pressScale: 1

  // The drawing is laid out on an 18-unit wide mark.
  property real markSize: Style.bar.iconSize
  readonly property real unit: markSize / 18
  readonly property real planetRadius: 5.5 * unit
  readonly property real ringRx: 10 * unit
  readonly property real ringRy: 4 * unit
  property real angle: 60
  readonly property bool satelliteInFront: Math.sin(angle * Math.PI / 180) >= 0
  readonly property alias satelliteOpacity: satellite.opacity
  readonly property alias celebrating: waveAnim.running

  // Vector circle: stays round and sharp while it turns, grows or is scaled.
  component Disc: Shape {
    id: disc
    property real diameter: 0
    property color color: "white"
    property color lineColor: "transparent"
    property real lineWidth: -1
    width: diameter
    height: diameter
    preferredRendererType: Shape.CurveRenderer
    ShapePath {
      fillColor: disc.color
      strokeColor: disc.lineColor
      strokeWidth: disc.lineWidth
      PathAngleArc {
        centerX: disc.diameter / 2
        centerY: disc.diameter / 2
        radiusX: disc.diameter / 2
        radiusY: disc.diameter / 2
        startAngle: 0
        sweepAngle: 360
      }
    }
  }

  implicitWidth: Style.bar.iconCanvas
  implicitHeight: Style.bar.iconCanvas

  function celebrate() {
    if (root.animate && !waveAnim.running)
      waveAnim.restart()
  }

  function shake() {
    if (root.animate)
      shakeAnim.restart()
  }

  onAnimateChanged: {
    if (root.animate)
      return
    waveAnim.stop()
    shakeAnim.stop()
    wave.opacity = 0
    mark.shift = 0
  }

  // Starts behind the planet, so the satellite comes out instead of popping in.
  NumberAnimation {
    target: root
    property: "angle"
    running: root.working && root.animate
    from: 270
    to: 630
    duration: Style.duration(1700)
    loops: Animation.Infinite
  }

  Item {
    id: mark
    property real shift: 0
    anchors.centerIn: parent
    anchors.alignWhenCentered: false
    anchors.horizontalCenterOffset: shift
    width: root.ringRx * 2
    height: width
    rotation: -25
    scale: root.pressScale

    // Only the two sides of the ring: the planet covers the rest, and leaving
    // that out keeps a see-through tint even.
    Shape {
      anchors.fill: parent
      z: 0
      preferredRendererType: Shape.CurveRenderer
      ShapePath {
        fillColor: "transparent"
        strokeColor: root.tint
        strokeWidth: Math.max(1, 1.3 * root.unit)
        capStyle: ShapePath.RoundCap
        PathAngleArc {
          centerX: mark.width / 2
          centerY: mark.height / 2
          radiusX: root.ringRx
          radiusY: root.ringRy
          startAngle: -48
          sweepAngle: 109
        }
        PathAngleArc {
          moveToStart: true
          centerX: mark.width / 2
          centerY: mark.height / 2
          radiusX: root.ringRx
          radiusY: root.ringRy
          startAngle: 119
          sweepAngle: 109
        }
      }
    }

    Disc {
      z: 2
      anchors.centerIn: parent
      anchors.alignWhenCentered: false
      diameter: root.planetRadius * 2
      color: root.tint
    }

    Disc {
      id: satellite
      readonly property real theta: root.angle * Math.PI / 180
      z: root.satelliteInFront ? 3 : 1
      diameter: Math.max(3, 4 * root.unit)
      color: root.satelliteColor
      x: mark.width / 2 + root.ringRx * Math.cos(theta) - width / 2
      y: mark.height / 2 + root.ringRy * Math.sin(theta) - height / 2
      opacity: root.working ? 1 : 0
      visible: opacity > 0
      Behavior on opacity {
        enabled: root.animate
        NumberAnimation { duration: Style.duration(220) }
      }
    }
  }

  Disc {
    id: wave
    property real spread: 1
    anchors.centerIn: parent
    anchors.alignWhenCentered: false
    diameter: root.planetRadius * 2 * spread
    color: "transparent"
    lineWidth: Math.max(1, 1.2 * root.unit)
    lineColor: root.satelliteColor
    opacity: 0
    visible: opacity > 0
  }

  ParallelAnimation {
    id: waveAnim
    NumberAnimation { target: wave; property: "spread"; from: 1; to: 2.5; duration: Style.duration(700); easing.type: Easing.OutCubic }
    NumberAnimation { target: wave; property: "opacity"; from: 0.9; to: 0; duration: Style.duration(700); easing.type: Easing.InQuad }
  }

  SequentialAnimation {
    id: shakeAnim
    NumberAnimation { target: mark; property: "shift"; from: 0; to: -2; duration: Style.duration(60) }
    NumberAnimation { target: mark; property: "shift"; to: 2; duration: Style.duration(90) }
    NumberAnimation { target: mark; property: "shift"; to: -1.5; duration: Style.duration(80) }
    NumberAnimation { target: mark; property: "shift"; to: 1; duration: Style.duration(70) }
    NumberAnimation { target: mark; property: "shift"; to: 0; duration: Style.duration(60) }
  }
}

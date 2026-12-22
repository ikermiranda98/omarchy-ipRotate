import QtQuick
import qs.Commons
import qs.Ui

// Shared pill control for the ipRotate panel's top bar. Network, Rotate IP
// and Turn off use the same height, radius, padding, typography, border and
// state ladder; only their colour role changes (neutral, accent, urgent).
BorderSurface {
  id: root

  property string label: ""
  property string leadingIcon: ""
  property string trailingIcon: ""
  property color tone: Commons.Color.foreground
  property bool selected: false
  property bool spinning: false

  signal activated()

  readonly property bool hot: pointer.containsMouse

  width: row.implicitWidth + Style.space(24)
  height: Style.space(32)
  radius: Style.cornerRadius
  color: !enabled ? Util.alpha(tone, 0.03)
    : pointer.pressed ? Util.alpha(tone, 0.28)
    : hot ? Util.alpha(tone, 0.18)
    : selected ? Util.alpha(tone, 0.12)
    : Util.alpha(tone, 0.07)
  borderSpec: Border.flat(Util.alpha(tone,
    !enabled ? 0.1 : hot || selected ? 0.4 : 0.2), 1)
  opacity: enabled ? 1 : 0.45
  scale: pointer.pressed ? 0.97 : 1

  Behavior on color { ColorAnimation { duration: Style.duration(120) } }
  Behavior on scale {
    NumberAnimation {
      duration: Style.duration(160)
      easing.type: Easing.Bezier
      easing.bezierCurve: Style.easeOut
    }
  }

  Row {
    id: row
    anchors.centerIn: parent
    spacing: Style.space(6)

    Text {
      visible: root.leadingIcon !== ""
      anchors.verticalCenter: parent.verticalCenter
      textFormat: Text.PlainText
      text: root.leadingIcon
      color: root.tone
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall

      RotationAnimation on rotation {
        from: 0
        to: 360
        duration: Style.duration(900)
        loops: Animation.Infinite
        running: root.spinning && !Style.reduceMotion
      }
    }

    Text {
      anchors.verticalCenter: parent.verticalCenter
      textFormat: Text.PlainText
      text: root.label
      color: root.tone
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      font.weight: Font.Medium
    }

    Text {
      visible: root.trailingIcon !== ""
      anchors.verticalCenter: parent.verticalCenter
      textFormat: Text.PlainText
      text: root.trailingIcon
      color: Util.alpha(root.tone, 0.66)
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
    }
  }

  MouseArea {
    id: pointer
    anchors.fill: parent
    enabled: root.enabled
    hoverEnabled: true
    cursorShape: root.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
    onClicked: root.activated()
  }
}

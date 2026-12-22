import QtQuick
import qs.Commons
import qs.Ui

// Segment button inside the ipRotate panel's top-bar action capsule.
BorderSurface {
  id: root

  property string label: ""
  property string leadingIcon: ""
  property color tone: Commons.Color.foreground
  property bool emphasized: false
  property bool spinning: false

  signal activated()

  readonly property bool hot: pointer.containsMouse

  width: row.implicitWidth + Style.space(20)
  height: Style.space(28)
  radius: Math.max(0, Style.cornerRadius - Style.space(2))
  color: pointer.pressed ? Util.alpha(tone, 0.2)
    : hot ? Util.alpha(tone, 0.11)
    : "transparent"
  borderSpec: Border.none()
  opacity: enabled ? 1 : 0.45

  Behavior on color { ColorAnimation { duration: Style.duration(120) } }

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
      font.pixelSize: Style.font.bodySmall
      font.weight: root.emphasized ? Font.DemiBold : Font.Medium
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

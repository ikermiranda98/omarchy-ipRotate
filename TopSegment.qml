import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// Action button in the ipRotate panel's top bar. Renders as a text button
// when `label` is set, or as a square icon-only button when it is empty.
BorderSurface {
  id: root

  property string label: ""
  property string leadingIcon: ""
  property string accessibleName: ""
  property color tone: Commons.Color.foreground
  property bool emphasized: false
  property bool spinning: false

  signal activated()

  readonly property bool hot: pointer.containsMouse
  readonly property bool iconOnly: root.label === ""
  readonly property color neutral: Commons.Color.popups.text

  width: root.iconOnly ? Style.space(32) : row.implicitWidth + Style.space(24)
  height: Style.space(32)
  radius: Style.cornerRadius
  color: pointer.pressed ? Util.alpha(tone, 0.2)
    : hot ? Util.alpha(tone, 0.1)
    : root.emphasized ? Util.alpha(tone, 0.07)
    : Util.alpha(neutral, 0.045)
  borderSpec: Border.flat(
    hot ? Util.alpha(tone, 0.35)
      : root.emphasized ? Util.alpha(tone, 0.3)
      : Util.alpha(neutral, 0.14),
    1)
  opacity: enabled ? 1 : 0.45

  Behavior on color { ColorAnimation { duration: Style.duration(120) } }

  Row {
    id: row
    anchors.centerIn: parent
    spacing: root.label !== "" && root.leadingIcon !== "" ? Style.space(6) : 0

    Text {
      visible: root.leadingIcon !== ""
      anchors.verticalCenter: parent.verticalCenter
      textFormat: Text.PlainText
      text: root.leadingIcon
      color: root.tone
      font.family: Style.font.family
      font.pixelSize: Style.font.body

      RotationAnimation on rotation {
        from: 0
        to: 360
        duration: Style.duration(900)
        loops: Animation.Infinite
        running: root.spinning && !Style.reduceMotion
      }
    }

    Text {
      visible: !root.iconOnly
      anchors.verticalCenter: parent.verticalCenter
      textFormat: Text.PlainText
      text: root.label
      color: root.tone
      font.family: Style.font.family
      font.pixelSize: Style.font.body
      font.weight: root.emphasized ? Font.DemiBold : Font.Medium
    }
  }

  MouseArea {
    id: pointer
    anchors.fill: parent
    enabled: root.enabled
    hoverEnabled: true
    cursorShape: root.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
    Accessible.name: root.accessibleName !== "" ? root.accessibleName : root.label
    Accessible.role: Accessible.Button
    onClicked: root.activated()
  }
}

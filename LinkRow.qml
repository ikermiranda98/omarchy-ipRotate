import QtQuick
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Slim suggestion strip: a message and the single action it offers.
BorderSurface {
  id: root

  property string glyph: ""
  property string text: ""
  property string actionText: ""
  property color foreground: Commons.Color.popups.text
  property color accent: Commons.Color.accent

  signal activated()

  implicitHeight: Style.space(32)
  radius: Style.cornerRadius
  color: Util.alpha(root.accent, pointer.containsMouse ? 0.16 : 0.08)
  borderSpec: Border.none()
  opacity: root.enabled ? 1 : 0.5

  Text {
    id: glyphText
    anchors.left: parent.left
    anchors.leftMargin: Style.space(10)
    anchors.verticalCenter: parent.verticalCenter
    textFormat: Text.PlainText
    text: root.glyph
    color: root.accent
    font.family: Style.font.family
    font.pixelSize: Style.font.body
  }

  Text {
    anchors.left: glyphText.right
    anchors.leftMargin: Style.space(8)
    anchors.right: action.left
    anchors.rightMargin: Style.space(8)
    anchors.verticalCenter: parent.verticalCenter
    textFormat: Text.PlainText
    text: root.text
    color: Util.alpha(root.foreground, 0.85)
    font.family: Style.font.family
    font.pixelSize: Style.font.bodySmall
    elide: Text.ElideMiddle
  }

  Text {
    id: action
    anchors.right: parent.right
    anchors.rightMargin: Style.space(12)
    anchors.verticalCenter: parent.verticalCenter
    textFormat: Text.PlainText
    text: root.actionText
    color: root.accent
    font.family: Style.font.family
    font.pixelSize: Style.font.bodySmall
    font.weight: Font.DemiBold
  }

  MouseArea {
    id: pointer
    anchors.fill: parent
    enabled: root.enabled
    hoverEnabled: true
    cursorShape: Qt.PointingHandCursor
    Accessible.role: Accessible.Button
    Accessible.name: root.actionText + ": " + root.text
    onClicked: root.activated()
  }
}

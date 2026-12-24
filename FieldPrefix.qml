import QtQuick
import qs.Commons
import qs.Commons as Commons

// Left side of a text field: a glyph and, when there is something to count,
// a small number.
Row {
  id: root

  property string glyph: ""
  property int count: 0
  property bool spinning: false
  property bool active: false
  property string description: ""
  property color foreground: Commons.Color.popups.text

  spacing: Style.space(7)
  Accessible.role: Accessible.StaticText
  Accessible.name: root.description

  Text {
    id: glyphText
    anchors.verticalCenter: parent.verticalCenter
    textFormat: Text.PlainText
    text: root.spinning ? "󰑐" : root.glyph
    color: Util.alpha(root.foreground, root.active ? 1 : 0.7)
    font.family: Style.font.family
    font.pixelSize: Style.font.body

    RotationAnimation on rotation {
      from: 0
      to: 360
      duration: Style.duration(900)
      loops: Animation.Infinite
      running: root.spinning && root.visible && !Style.reduceMotion
      onRunningChanged: if (!running) glyphText.rotation = 0
    }
  }

  Rectangle {
    visible: root.count > 0
    anchors.verticalCenter: parent.verticalCenter
    width: Math.max(height, countText.implicitWidth + Style.space(10))
    height: Style.space(18)
    radius: Math.min(Style.cornerRadius, Style.space(5))
    color: Util.alpha(root.foreground, 0.12)

    Text {
      id: countText
      anchors.centerIn: parent
      textFormat: Text.PlainText
      text: String(root.count)
      color: root.foreground
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
      font.weight: Font.DemiBold
    }
  }
}

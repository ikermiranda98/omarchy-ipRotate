import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// Round icon button. It keeps its footprint in every state: it only dims when
// unavailable, and its glyph turns while the action is running. The label is
// shown as a tooltip.
Rectangle {
  id: root

  property string label: ""
  property string icon: ""
  property bool spinning: false
  property color tone: Commons.Color.accent

  signal activated()

  readonly property bool hot: pointer.containsMouse && root.enabled

  implicitWidth: Style.space(30)
  implicitHeight: implicitWidth
  radius: width / 2
  color: Util.alpha(root.tone, pointer.pressed && root.enabled ? 0.3 : root.hot ? 0.18 : 0)
  opacity: root.enabled || root.spinning ? 1 : 0.4

  Behavior on color { ColorAnimation { duration: Style.duration(120) } }
  Behavior on opacity { NumberAnimation { duration: Style.duration(120) } }

  Text {
    id: glyph
    anchors.centerIn: parent
    textFormat: Text.PlainText
    text: root.icon
    color: root.tone
    font.family: Style.font.family
    font.pixelSize: Math.round(Style.font.icon * 1.25)

    RotationAnimation on rotation {
      from: 0
      to: 360
      duration: Style.duration(900)
      loops: Animation.Infinite
      running: root.spinning && root.visible && !Style.reduceMotion
      onRunningChanged: if (!running) glyph.rotation = 0
    }
  }

  MouseArea {
    id: pointer
    anchors.fill: parent
    enabled: root.enabled
    hoverEnabled: true
    cursorShape: Qt.PointingHandCursor
    Accessible.name: root.label
    Accessible.role: Accessible.Button
    onClicked: root.activated()
  }

  PanelToolTip {
    visible: root.hot && root.label !== ""
    text: root.label
  }
}

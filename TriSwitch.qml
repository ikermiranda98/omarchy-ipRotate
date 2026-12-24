import QtQuick
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Three-position switch in the style of the bar's ToggleSwitch. Clicking a
// position selects it. The caller owns the value: bind `position` to the real
// state and change it in response to `selected`.
Item {
  id: root

  property int position: 0
  property bool busy: false
  property var names: ["", "", ""]
  property int trackHeight: 22
  property color foreground: Commons.Color.popups.text
  property color accent: Commons.Color.accent
  // Position under the pointer, or -1.
  property int hoveredPosition: -1

  readonly property bool rounded: Style.cornerRadius > 0
  readonly property int inset: Math.max(2, Math.round(trackHeight * 0.14))
  readonly property int knob: trackHeight - inset * 2
  readonly property real step: (track.width - inset * 2 - knob) / 2

  signal selected(int position)

  implicitWidth: Math.round(trackHeight * 2.9)
  implicitHeight: trackHeight

  BorderSurface {
    id: track
    anchors.fill: parent
    radius: root.rounded ? height / 2 : 0
    color: root.position > 0
      ? Style.selectedFillFor(root.foreground, root.accent)
      : Style.normalFillFor(root.foreground, root.accent)
    borderSpec: Border.controlSpec(root.position > 0 ? "selected" : "normal", root.foreground, root.accent)

    // Marks for the positions the knob is not on.
    Repeater {
      model: 3
      delegate: Rectangle {
        required property int index
        readonly property bool hot: root.hoveredPosition === index
        width: hot ? Style.space(6) : Style.space(4)
        height: width
        radius: root.rounded ? width / 2 : 0
        x: root.inset + root.knob / 2 + root.step * index - width / 2
        y: (track.height - height) / 2
        color: Util.alpha(root.foreground, hot ? 0.8 : 0.35)
      }
    }

    Rectangle {
      width: root.knob
      height: root.knob
      radius: root.rounded ? height / 2 : 0
      x: root.inset + root.step * root.position
      y: root.inset
      color: root.position > 0
        ? Style.selectedStateColor(root.foreground, root.accent)
        : Qt.darker(root.foreground, 1.25)

      Behavior on x { NumberAnimation { duration: Style.duration(140); easing.type: Easing.OutCubic } }
      Behavior on color { ColorAnimation { duration: Style.duration(120) } }
    }
  }

  Row {
    // Taller than the track, so each position is easy to hit.
    anchors.centerIn: parent
    height: root.height + Style.space(12)

    Repeater {
      model: 3
      delegate: MouseArea {
        required property int index
        width: root.width / 3
        height: parent.height
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        Accessible.role: Accessible.RadioButton
        Accessible.checked: root.position === index
        Accessible.name: String(root.names[index] || "")
        onContainsMouseChanged: {
          if (containsMouse)
            root.hoveredPosition = index
          else if (root.hoveredPosition === index)
            root.hoveredPosition = -1
        }
        onClicked: if (!root.busy && root.position !== index) root.selected(index)
      }
    }
  }
}

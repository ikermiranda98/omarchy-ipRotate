import QtQuick
import Quickshell
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Top card. Each control sits next to what it changes: the power switch with
// the WARP state, and the button for a new IP with the address in use.
// Clicking the address copies it. The planet is the one in the menu bar and
// goes through the same states.
BorderSurface {
  id: root

  property bool powerOn: false
  property bool connected: false
  property bool loaded: false
  // Rotating or turning on, until the result is known.
  property bool working: false
  property bool turningOff: false
  property bool powerBusy: false
  property bool rotateBusy: false
  // Switched on, but without a connection for a while.
  property bool lost: false
  property bool canPower: false
  property bool canRotate: false
  property bool animate: true
  property string egressV6: ""
  property string egressV4: ""
  property string lastRotationText: ""
  property string failedText: ""
  property color urgent: Commons.Color.urgent
  property color foreground: Commons.Color.popups.text
  property color tone: Commons.Color.accent
  property var strings: null

  signal powerRequested(bool on)
  signal rotateRequested()

  readonly property string address: egressV6 !== "" ? egressV6 : egressV4
  readonly property bool hasAddress: address !== "" && (connected || rotateBusy)
  readonly property bool canCopy: hasAddress && !working
  readonly property color dim: Util.alpha(foreground, 0.6)
  property bool copied: false

  function t(key) { return strings ? strings.t(key) : "" }
  function celebrate() { planet.celebrate() }
  function shake() { planet.shake() }

  implicitHeight: content.implicitHeight + Style.space(16)
  radius: Style.cornerRadius
  color: Util.alpha(root.connected ? root.tone : root.foreground, root.connected ? 0.09 : 0.04)
  borderSpec: Border.flat(Util.alpha(root.connected ? root.tone : root.foreground, root.connected ? 0.3 : 0.12), 1)

  Behavior on color { ColorAnimation { duration: Style.duration(200) } }

  Column {
    id: content
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.verticalCenter: parent.verticalCenter
    anchors.leftMargin: Style.space(12)
    anchors.rightMargin: Style.space(12)
    spacing: Style.space(2)

    Item {
      width: parent.width
      height: Math.max(stateText.implicitHeight, powerSwitch.implicitHeight, Style.space(28))

      PlanetIcon {
        id: planet
        anchors.left: parent.left
        anchors.verticalCenter: parent.verticalCenter
        markSize: Style.space(18)
        width: Style.space(20)
        height: width
        animate: root.animate && root.visible && !Style.reduceMotion
        working: root.working
        satelliteColor: root.tone
        tint: root.working ? root.foreground
          : root.failedText !== "" || root.lost ? root.urgent
          : root.connected ? root.tone
          : Util.alpha(root.foreground, 0.45)
        Behavior on tint { ColorAnimation { duration: Style.duration(280) } }
      }

      Text {
        id: stateText
        anchors.left: planet.right
        anchors.leftMargin: Style.space(9)
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(implicitWidth, powerSwitch.x - x - Style.space(8))
        elide: Text.ElideRight
        textFormat: Text.PlainText
        text: root.working ? root.t(root.rotateBusy ? "status.rotating" : "status.connecting")
          : root.turningOff ? root.t("status.switching")
          : !root.loaded ? root.t("status.loading")
          : root.connected ? root.t("status.on")
          : root.lost ? root.t("status.lost")
          : root.powerOn ? root.t("status.connecting")
          : root.t("status.off")
        color: root.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.title
        font.weight: Font.DemiBold
      }

      Text {
        id: ageText
        anchors.left: stateText.right
        anchors.leftMargin: Style.space(8)
        anchors.baseline: stateText.baseline
        width: Math.min(implicitWidth, Math.max(0, powerSwitch.x - x - Style.space(8)))
        elide: Text.ElideRight
        visible: root.connected && !root.working && !root.turningOff && text !== ""
        textFormat: Text.PlainText
        text: root.lastRotationText
        color: root.dim
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
      }

      ToggleSwitch {
        id: powerSwitch
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        checked: root.powerOn
        busy: root.powerBusy || !root.canPower
        opacity: root.canPower || root.powerBusy ? 1 : 0.45
        cursorRing: false
        rounded: Style.cornerRadius > 0
        foreground: root.foreground
        accent: root.tone
        onToggled: root.powerRequested(!root.powerOn)
        Accessible.role: Accessible.CheckBox
        Accessible.checked: root.powerOn
        Accessible.name: root.t(root.powerOn ? "action.off" : "action.on")
      }
    }

    Item {
      id: addressRow
      readonly property real room: rotateButton.x - copyGlyph.implicitWidth - Style.space(16)
      width: parent.width
      height: rotateButton.height

      // A long address shrinks to fit before anything is cut.
      TextMetrics {
        id: fullSize
        font.family: Style.font.family
        font.pixelSize: Style.font.title
        text: addressText.text
      }

      Text {
        id: addressText
        anchors.left: parent.left
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(implicitWidth, addressRow.room)
        textFormat: Text.PlainText
        text: root.hasAddress ? root.address
          : root.loaded && !root.powerOn && !root.working ? root.t("status.noaddress") : ""
        color: !root.canCopy ? Util.alpha(root.foreground, 0.45)
          : addressMouse.containsMouse ? root.foreground : Util.alpha(root.foreground, 0.88)
        font.family: Style.font.family
        font.pixelSize: !root.hasAddress ? Style.font.bodySmall
          : Math.max(Style.font.bodySmall - 1, Math.min(Style.font.title,
              Math.floor(Style.font.title * addressRow.room / Math.max(1, fullSize.advanceWidth))))
        elide: Text.ElideMiddle
      }

      Text {
        id: copyGlyph
        visible: root.canCopy
        anchors.left: addressText.right
        anchors.leftMargin: Style.space(8)
        anchors.verticalCenter: addressText.verticalCenter
        textFormat: Text.PlainText
        text: root.copied ? "󰄬" : "󰆏"
        color: root.copied ? root.tone : root.dim
        opacity: root.copied || addressMouse.containsMouse ? 1 : 0.6
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
      }

      MouseArea {
        id: addressMouse
        visible: root.canCopy
        anchors.left: parent.left
        anchors.right: copyGlyph.right
        height: parent.height
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        Accessible.role: Accessible.Button
        Accessible.name: root.t("status.copy")
        onClicked: {
          Quickshell.clipboardText = root.address
          root.copied = true
          copiedTimer.restart()
        }
      }

      ActionButton {
        id: rotateButton
        // Centred under the switch, so both controls share one column.
        x: Math.min(parent.width - width + Style.space(6), powerSwitch.x + (powerSwitch.width - width) / 2)
        anchors.verticalCenter: parent.verticalCenter
        label: root.t("action.rotate")
        icon: "󰑐"
        tone: root.connected ? root.tone : root.foreground
        enabled: root.canRotate
        spinning: root.rotateBusy && root.working
        onActivated: root.rotateRequested()
      }
    }

    Text {
      visible: root.failedText !== ""
      width: parent.width
      textFormat: Text.PlainText
      text: root.failedText
      color: root.urgent
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
      wrapMode: Text.WordWrap
    }
  }

  Timer {
    id: copiedTimer
    interval: 1400
    onTriggered: root.copied = false
  }
}

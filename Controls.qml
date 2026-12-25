import QtQuick
import QtQuick.Controls as QQC
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Popup content for the ipRotate bar widget: status and address, the rotate
// button and the excluded apps. Kept separate from
// BarWidget.qml so it can be rendered for screenshots and validation.
Item {
  id: root

  property var backend: null
  readonly property Item searchFocusItem: appList.inputItem

  // Set by the bar widget, so the panel and the bar always agree.
  property bool rotationFailed: false
  property bool lost: false
  property bool animate: true
  property bool working: rotateBusy || (busyAction === "on" && !connected)

  signal closeRequested()

  readonly property var status: (backend && backend.status) ? backend.status : ({})
  readonly property bool hasStatus: backend ? !!backend.statusLoaded : false
  readonly property bool busy: backend ? !!backend.busy : false
  readonly property string busyAction: root.busy ? String(backend.busyAction || "") : ""
  readonly property bool connected: status.warp_connected === true
  readonly property bool powerOn: hasStatus && (status.service_active === true || connected)
  readonly property bool scriptAvailable: !(backend && backend.error === "script-not-found")
  readonly property bool rotateBusy: busyAction === "rotate" || (backend ? !!backend.rotating : false)
  readonly property bool canPower: hasStatus && !busy && !rotateBusy && scriptAvailable
  readonly property bool canRotate: canPower && powerOn

  readonly property var allApps: (backend && backend.apps) ? backend.apps : []
  readonly property bool appsLoaded: backend ? !!backend.appsLoaded : false

  readonly property string setupState: String(status.setup || "")
    || (backend && backend.setupAsked ? "missing" : "")
  readonly property string failureText: {
    var failure = backend && backend.failure ? backend.failure : null
    // The status card already tells when a new IP fails.
    if (!failure || failure.action === "rotate")
      return ""
    if (failure.error === "busy")
      return strings.t("error.busy")
    var name = failure.target
    for (var i = 0; i < root.allApps.length; i++)
      if (root.allApps[i].id === failure.target)
        name = String(root.allApps[i].name || name)
    return strings.t("error." + failure.action).replace("%1", name)
  }

  readonly property color fg: Commons.Color.popups.text
  readonly property color accent: Commons.Color.accent
  readonly property color urgent: Commons.Color.urgent
  readonly property color positive: "#9ece6a"

  // Refreshed while visible so "5 min ago" does not go stale.
  property double now: Date.now()

  readonly property string lastRotationText: {
    var epoch = Number(root.status.last_rotate || 0)
    if (!root.hasStatus)
      return ""
    if (epoch <= 0)
      return ""
    var minutes = Math.max(0, Math.floor((root.now / 1000 - epoch) / 60))
    if (minutes < 1)
      return strings.t("rotation.now")
    if (minutes < 60)
      return strings.t("rotation.minutes").replace("%1", minutes)
    if (minutes < 60 * 24)
      return strings.t("rotation.hours").replace("%1", Math.floor(minutes / 60))
    return strings.t("rotation.days").replace("%1", Math.floor(minutes / (60 * 24)))
  }

  implicitWidth: Style.space(340)
  implicitHeight: contentColumn.implicitHeight

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  function focusSearch() {
    root.now = Date.now()
    root.searchFocusItem.forceActiveFocus()
  }

  function resetSearch() {
    if (root.backend)
      root.backend.failure = null
    appList.reset()
  }

  Timer {
    interval: 20000
    repeat: true
    running: root.visible
    onTriggered: root.now = Date.now()
  }

  onStatusChanged: root.now = Date.now()

  Connections {
    target: root.backend
    ignoreUnknownSignals: true
    function onRotationFinished(ok) {
      if (ok)
        statusCard.celebrate()
      else
        statusCard.shake()
    }
  }

  Flickable {
    id: flick
    width: parent.width
    height: root.height > 0 ? root.height : root.implicitHeight
    contentWidth: width
    contentHeight: contentColumn.implicitHeight
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    interactive: contentHeight > height

    QQC.ScrollBar.vertical: QQC.ScrollBar {
      policy: QQC.ScrollBar.AsNeeded
      width: Style.space(4)
    }

    Column {
      id: contentColumn
      width: flick.width
      spacing: Style.space(10)

      StatusCard {
        id: statusCard
        width: parent.width
        strings: strings
        loaded: root.hasStatus
        powerOn: root.powerOn
        connected: root.connected
        powerBusy: root.busyAction === "on" || root.busyAction === "off"
        rotateBusy: root.rotateBusy
        working: root.working
        turningOff: root.busyAction === "off"
        lost: root.lost
        animate: root.animate
        canPower: root.canPower
        canRotate: root.canRotate
        egressV6: root.status.egress_v6 ? String(root.status.egress_v6) : ""
        egressV4: root.status.egress_v4 ? String(root.status.egress_v4) : ""
        lastRotationText: root.lastRotationText
        failedText: root.rotationFailed ? strings.t("bar.failed") : ""
        urgent: root.urgent
        foreground: root.fg
        tone: root.positive
        onPowerRequested: function(on) { if (root.backend) root.backend.power(on) }
        onRotateRequested: if (root.backend) root.backend.rotate()
      }

      LinkRow {
        visible: root.setupState !== ""
        width: parent.width
        glyph: "󰚰"
        text: strings.t(root.setupState === "missing" ? "setup.missing" : "setup.update")
        actionText: strings.t("setup.action")
        foreground: root.fg
        accent: root.accent
        enabled: !root.busy && !root.rotateBusy
        onActivated: if (root.backend) root.backend.setup()
      }

      Text {
        visible: root.failureText !== ""
        width: parent.width
        textFormat: Text.PlainText
        text: root.failureText
        color: root.urgent
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
        wrapMode: Text.WordWrap
      }

      AppList {
        id: appList
        width: parent.width
        backend: root.backend
        strings: strings
        apps: root.allApps
        warpOn: root.powerOn
        appsLoaded: root.appsLoaded
        busy: root.busy || root.rotateBusy
        fg: root.fg
        accent: root.accent
        onCloseRequested: root.closeRequested()
      }
    }
  }
}

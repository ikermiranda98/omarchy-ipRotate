import QtQuick
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Menu-bar entry for ipRotate: a cloud that opens the ipRotate card on click.
// Shows the excluded-app count as a badge on the icon while WARP is connected.
BarWidget {
  id: root
  moduleName: "omarchy-rotate"

  property bool popupOpen: false

  readonly property var status: (backend && backend.status) ? backend.status : ({})
  readonly property bool statusLoaded: backend ? !!backend.statusLoaded : false
  readonly property bool connected: status.warp_connected === true
  readonly property bool serviceActive: status.service_active === true
  readonly property int excludedCount: typeof status.excluded_count === "number" ? status.excluded_count : 0
  readonly property string barGlyph: (!statusLoaded || connected) ? "󰅟" : "󰅤"

  function close() {
    popupOpen = false
  }

  function open() {
    popupOpen = true
  }

  function togglePopup() { popupOpen = !popupOpen }

  visible: true
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  // `omarchy-shell omarchy-rotate open|close|toggle|refresh|rotate`
  // and the shell's summon/hide routing both land here.
  Commons.ShellIpc {
    target: "omarchy-rotate"

    function open() { root.open() }
    function close() { root.close() }
    function toggle() { root.togglePopup() }
    function refresh() { backend.refreshFull() }
    function rotate() { backend.rotate() }
  }

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  Backend {
    id: backend
  }

  Timer {
    id: focusSearchTimer
    interval: 160
    onTriggered: {
      if (root.popupOpen)
        controls.focusSearch()
    }
  }

  onPopupOpenChanged: {
    if (popupOpen)
      backend.clearResult()
    else
      controls.resetSearch()
    backend.setForeground(popupOpen)
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    centerFigures: false
    text: root.barGlyph
    active: root.statusLoaded && !root.connected
    tooltipText: {
      if (!backend.ready || !root.statusLoaded)
        return strings.t("tooltip.loading")
      if (backend.busy)
        return strings.t("tooltip.busy")
      var parts = []
      if (root.connected)
        parts.push(strings.t("tooltip.connected"))
      else if (root.serviceActive)
        parts.push(strings.t("tooltip.disconnected"))
      else
        parts.push(strings.t("tooltip.serviceStopped"))
      var n = root.excludedCount
      if (n > 0)
        parts.push(strings.tn("tooltip.excluded", n).arg(Commons.I18n.formatNumber(n)))
      return parts.join(" · ")
    }
    onPressed: function(mouseButton) {
      root.togglePopup()
    }
  }

  BorderSurface {
    id: countBadge
    visible: root.statusLoaded && root.connected && root.excludedCount > 0
    anchors.right: parent.right
    anchors.bottom: parent.bottom
    width: Math.max(height, countBadgeText.implicitWidth + Style.space(4))
    height: Math.max(Style.space(11), countBadgeText.implicitHeight)
    radius: height / 2
    color: Commons.Color.accent
    borderSpec: Border.flat(Commons.Color.popups.background, 1)
    z: 2

    Text {
      id: countBadgeText
      anchors.centerIn: parent
      textFormat: Text.PlainText
      text: root.excludedCount > 99 ? "99+" : Commons.I18n.formatNumber(root.excludedCount)
      color: Commons.Color.popups.background
      font.family: root.bar ? root.bar.fontFamily : Style.font.family
      font.pixelSize: Math.max(7, Style.font.caption - 2)
      font.bold: true
    }
  }

  KeyboardPanel {
    id: popup
    anchorItem: root
    bar: root.bar
    owner: root
    open: root.popupOpen
    focusTarget: controls.searchFocusItem
    contentWidth: popup.fittedContentWidth(Style.space(380))
    contentHeight: popup.fittedContentHeight(controls.implicitHeight, Style.space(680))

    onOpenChanged: {
      if (open)
        focusSearchTimer.restart()
      else
        focusSearchTimer.stop()
    }

    Controls {
      id: controls
      width: parent.width
      height: parent.height
      backend: backend
      onCloseRequested: root.close()
    }
  }
}

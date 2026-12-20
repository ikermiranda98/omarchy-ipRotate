import QtQuick
import QtQuick.Controls as QQC
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Popup content for the ipRotate bar widget. Kept separate from
// BarWidget.qml so it can be rendered for screenshots and validation.
Item {
  id: root

  property var backend: null
  property string filterText: ""
  property int selectedIndex: 0
  property string selectedId: ""
  property bool navActive: false
  readonly property alias searchFocusItem: filterInput

  readonly property bool selectionVisible: filterInput.activeFocus
    && filteredApps.length > 0
    && (filterNeedle !== "" || navActive)

  signal closeRequested()

  readonly property var status: (backend && backend.status) ? backend.status : ({})
  readonly property bool hasStatus: backend ? !!backend.statusLoaded : false
  readonly property bool busy: backend ? !!backend.busy : false
  readonly property bool refreshing: backend ? !!backend.refreshing : false
  readonly property bool connected: status.warp_connected === true
  readonly property bool serviceActive: status.service_active === true
  readonly property bool powerOn: hasStatus && (serviceActive || connected)
  readonly property bool blockKnown: status.v4_block_active === true || status.v4_block_active === false
  readonly property bool blockActive: status.v4_block_active === true
  readonly property bool quotaLimited: status.quota_limited === true
  readonly property string egressV6: status.egress_v6 ? String(status.egress_v6) : ""
  readonly property string egressV4: status.egress_v4 ? String(status.egress_v4) : ""
  readonly property bool hasEgress: egressV6 !== "" || egressV4 !== ""
  readonly property var apps: (backend && backend.apps) ? backend.apps : []
  readonly property bool appsLoaded: backend ? !!backend.appsLoaded : false
  readonly property string filterNeedle: filterText.trim().toLowerCase()
  readonly property bool scriptAvailable: !(backend && backend.error === "script-not-found")

  readonly property var filteredApps: {
    var list = root.apps || []
    var needle = root.filterNeedle
    if (!needle)
      return list
    var out = []
    for (var i = 0; i < list.length; i++) {
      var app = list[i]
      var haystack = (String(app.name || "") + " " + String(app.id || "") + " " + String(app.comment || "")).toLowerCase()
      if (haystack.indexOf(needle) !== -1)
        out.push(app)
    }
    return out
  }

  readonly property int excludedCount: {
    if (root.hasStatus && typeof root.status.excluded_count === "number")
      return root.status.excluded_count
    var n = 0
    for (var i = 0; i < root.apps.length; i++)
      if (root.apps[i].excluded)
        n++
    return n
  }

  readonly property color fg: Commons.Color.popups.text
  readonly property color accent: Commons.Color.accent
  readonly property color urgent: Commons.Color.urgent
  readonly property color warning: Commons.Color.warning
  readonly property color dim: Qt.rgba(fg.r, fg.g, fg.b, 0.58)
  readonly property color faint: Qt.rgba(fg.r, fg.g, fg.b, 0.28)

  readonly property string statusText: {
    if (!root.hasStatus)
      return strings.t("status.loading")
    if (root.connected)
      return strings.t("status.connected")
    if (root.status.service_active === false)
      return strings.t("status.serviceStopped")
    if (root.status.warp_state === "disconnected")
      return strings.t("status.disconnected")
    return strings.t("status.unknown")
  }

  readonly property color statusDotColor: {
    if (!root.hasStatus)
      return root.dim
    if (root.connected)
      return root.accent
    if (root.status.service_active === false || root.status.warp_state === "disconnected")
      return root.urgent
    return root.warning
  }

  readonly property string blockValue: {
    if (!root.hasStatus)
      return strings.t("status.loading")
    if (root.blockActive)
      return strings.t("details.blockOn")
    if (root.status.v4_block_active === false)
      return strings.t("details.blockOff")
    return strings.t("details.blockUnknown")
  }

  readonly property string egressLabel: {
    if (root.egressV6 !== "")
      return strings.t("egress.v6")
    if (root.egressV4 !== "")
      return strings.t("egress.v4")
    return strings.t("egress.label")
  }

  readonly property string egressValue: root.egressV6 !== "" ? root.egressV6
    : root.egressV4 !== "" ? root.egressV4 : strings.t("egress.none")

  readonly property string feedbackText: {
    if (!root.backend)
      return ""
    if (root.busy)
      return root.busyMessage()
    if (root.backend.error !== "")
      return root.backend.error === "script-not-found" ? strings.t("error.helper") : strings.t("error.generic")
    if ((root.backend.action || "") !== "")
      return root.actionResultText()
    return ""
  }

  readonly property string feedbackDetail: {
    if (!root.backend || root.busy)
      return ""
    if (root.backend.error !== "")
      return root.backend.error === "script-not-found" ? "" : String(root.backend.error)
    if ((root.backend.action || "") !== "" && !root.backend.actionOk)
      return String(root.backend.actionMessage || "")
    return ""
  }

  readonly property bool feedbackError: {
    if (root.busy || !root.backend)
      return false
    if (root.backend.error !== "")
      return true
    return (root.backend.action || "") !== "" && !root.backend.actionOk
  }

  readonly property color feedbackColor: root.busy ? root.dim : root.feedbackError ? root.urgent : root.accent

  implicitWidth: Style.space(380)
  implicitHeight: Math.min(contentColumn.implicitHeight, Style.space(620))

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  function focusSearch() {
    filterInput.forceActiveFocus()
    filterInput.cursorPosition = filterInput.length
  }

  function resetSearch() {
    root.filterText = ""
    root.selectedIndex = 0
    root.selectedId = ""
    root.navActive = false
    filterInput.text = ""
  }

  function moveSelection(delta) {
    var list = root.filteredApps
    var count = list.length
    if (count === 0) {
      root.selectedIndex = 0
      root.selectedId = ""
      return
    }
    var next = Math.max(0, Math.min(count - 1, root.selectedIndex + delta))
    root.selectedIndex = next
    root.selectedId = String(list[next].id || "")
    root.navActive = true
    root.ensureSelectedVisible(next)
  }

  function syncSelection() {
    var list = root.filteredApps
    if (list.length === 0) {
      root.selectedIndex = 0
      root.selectedId = ""
      return
    }
    var found = -1
    if (root.selectedId !== "") {
      for (var i = 0; i < list.length; i++) {
        if (String(list[i].id || "") === root.selectedId) {
          found = i
          break
        }
      }
    }
    if (found === -1) {
      root.selectedIndex = Math.max(0, Math.min(root.selectedIndex, list.length - 1))
      root.selectedId = String(list[root.selectedIndex].id || "")
    } else {
      root.selectedIndex = found
      if (root.selectionVisible)
        root.ensureSelectedVisible(found)
    }
  }

  function ensureSelectedVisible(index) {
    Qt.callLater(function() {
      var item = appsRepeater.itemAt(index)
      if (!item)
        return
      var margin = Style.space(6)
      var top = item.y
      var bottom = top + item.height
      var viewTop = appsFlick.contentY
      var viewBottom = viewTop + appsFlick.height
      if (top < viewTop + margin) {
        appsFlick.contentY = Math.max(0, top - margin)
      } else if (bottom > viewBottom - margin) {
        var maxY = Math.max(0, appsFlick.contentHeight - appsFlick.height)
        appsFlick.contentY = Math.min(maxY, bottom - appsFlick.height + margin)
      }
    })
  }

  function toggleSelectedApp() {
    if (!root.selectionVisible || root.busy || !root.backend)
      return
    var list = root.filteredApps
    if (root.selectedIndex < 0 || root.selectedIndex >= list.length)
      return
    var app = list[root.selectedIndex]
    root.selectedId = String(app.id || "")
    root.backend.setAppExcluded(app.id, !app.excluded)
    root.focusSearch()
  }

  onFilterTextChanged: {
    root.selectedIndex = 0
    root.selectedId = ""
    root.navActive = false
    appsFlick.contentY = 0
  }

  onFilteredAppsChanged: root.syncSelection()

  function appName(id) {
    if (!id)
      return ""
    var list = root.apps || []
    for (var i = 0; i < list.length; i++) {
      if (list[i].id === id)
        return list[i].name || id
    }
    return String(id)
  }

  function busyMessage() {
    if (!root.backend)
      return ""
    var action = root.backend.busyAction || ""
    if (action === "rotate")
      return strings.t("busy.rotate")
    if (action === "on")
      return strings.t("busy.on")
    if (action === "off")
      return strings.t("busy.off")
    if (action === "app")
      return strings.t("busy.app").arg(root.appName(root.backend.busyApp))
    return strings.t("busy.generic")
  }

  function actionResultText() {
    if (!root.backend)
      return ""
    var action = root.backend.action || ""
    var ok = !!root.backend.actionOk
    if (action === "rotate")
      return ok ? strings.t("action.rotate.ok") : strings.t("action.rotate.fail")
    if (action === "on")
      return ok ? strings.t("action.on.ok") : strings.t("action.on.fail")
    if (action === "off")
      return ok ? strings.t("action.off.ok") : strings.t("action.off.fail")
    if (action === "app") {
      var name = root.appName(root.backend.actionApp)
      if (!ok)
        return strings.t("action.app.fail").arg(name)
      return root.backend.actionExcluded
        ? strings.t("action.app.excluded").arg(name)
        : strings.t("action.app.included").arg(name)
    }
    return ok ? strings.t("action.generic.ok") : strings.t("action.generic.fail")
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

    HoverHandler { id: flickHover }

    QQC.ScrollBar.vertical: QQC.ScrollBar {
      policy: QQC.ScrollBar.AsNeeded
      active: flick.moving || flickHover.hovered
      width: Style.space(4)
    }

    Column {
      id: contentColumn
      width: flick.width
      spacing: Style.space(10)

      Item {
        id: headerRow
        width: parent.width
        height: Math.max(badge.height, nameColumn.implicitHeight, rotateButton.implicitHeight, powerButton.visible ? powerButton.implicitHeight : 0)

        BorderSurface {
          id: badge
          anchors.left: parent.left
          anchors.verticalCenter: parent.verticalCenter
          width: Style.space(44)
          height: Style.space(44)
          radius: Style.cornerRadius
          color: Style.normalFillFor(root.fg, root.accent)
          borderSpec: Border.controlSpec("normal", root.fg, root.accent)

          Text {
            anchors.centerIn: parent
            textFormat: Text.PlainText
            text: root.connected || !root.hasStatus ? "󰇧" : "󰇨"
            color: root.connected ? root.accent : root.hasStatus ? root.urgent : root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.display
          }
        }

        Column {
          id: nameColumn
          anchors.left: badge.right
          anchors.leftMargin: Style.space(10)
          anchors.right: rotateButton.left
          anchors.rightMargin: Style.space(10)
          anchors.verticalCenter: parent.verticalCenter
          spacing: Style.space(3)

          Text {
            width: parent.width
            textFormat: Text.PlainText
            text: strings.t("title")
            color: root.fg
            font.family: Style.font.family
            font.pixelSize: Style.font.title
            font.bold: true
            elide: Text.ElideRight
          }

          Row {
            spacing: Style.space(5)
            width: parent.width

            Rectangle {
              width: Style.space(7)
              height: width
              radius: width / 2
              anchors.verticalCenter: parent.verticalCenter
              color: root.statusDotColor
            }

            Text {
              width: parent.width - Style.space(12)
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: root.statusText
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              elide: Text.ElideRight
            }
          }
        }

        Button {
          id: rotateButton
          anchors.right: powerButton.visible ? powerButton.left : parent.right
          anchors.rightMargin: powerButton.visible ? Style.space(8) : 0
          anchors.verticalCenter: parent.verticalCenter
          iconText: "󰁪"
          bordered: true
          foreground: root.fg
          accent: root.accent
          tooltipText: strings.t("action.rotate.tooltip")
          enabled: !root.busy && root.scriptAvailable
          opacity: enabled ? 1 : 0.45
          iconSpinning: root.busy && root.backend && root.backend.busyAction === "rotate"
          onClicked: {
            if (root.backend)
              root.backend.rotate()
            root.focusSearch()
          }
        }

        Button {
          id: powerButton
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          visible: root.hasStatus && root.powerOn
          iconText: "󰐥"
          bordered: true
          foreground: root.fg
          accent: root.accent
          tooltipText: strings.t("action.power.tooltip")
          enabled: !root.busy && root.scriptAvailable
          opacity: enabled ? 1 : 0.45
          onClicked: {
            if (root.backend)
              root.backend.power(false)
            root.focusSearch()
          }
        }
      }

      Column {
        id: feedbackColumn
        width: parent.width
        spacing: Style.space(3)
        visible: root.feedbackText !== ""

        Row {
          width: parent.width
          spacing: Style.space(6)

          Rectangle {
            width: Style.space(6)
            height: width
            radius: width / 2
            color: root.feedbackColor
            anchors.verticalCenter: parent.verticalCenter
          }

          Text {
            width: parent.width - Style.space(12)
            textFormat: Text.PlainText
            text: root.feedbackText
            color: root.feedbackError ? root.urgent : root.busy ? root.dim : root.fg
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }
        }

        Text {
          visible: root.feedbackDetail !== ""
          width: parent.width
          textFormat: Text.PlainText
          text: root.feedbackDetail
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
          maximumLineCount: 3
          elide: Text.ElideRight
        }
      }

      BorderSurface {
        id: infoCard
        width: parent.width
        height: infoColumn.implicitHeight + Style.spacing.md * 2
        radius: Style.cornerRadius
        color: Style.normalFillFor(root.fg, root.accent)
        borderSpec: Border.controlSpec("normal", root.fg, root.accent)

        Column {
          id: infoColumn
          anchors.left: parent.left
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          anchors.leftMargin: Style.spacing.rowPaddingX
          anchors.rightMargin: Style.spacing.rowPaddingX
          spacing: Style.space(4)

          Item {
            width: parent.width
            height: Math.max(blockLabel.implicitHeight, blockValueText.implicitHeight)

            Text {
              id: blockLabel
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: strings.t("details.block")
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }

            Text {
              id: blockValueText
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: root.blockValue
              color: root.blockActive ? root.accent : root.blockKnown ? root.dim : root.faint
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              font.bold: root.blockActive
            }
          }

          Item {
            width: parent.width
            height: Math.max(egressLabelText.implicitHeight, egressValueText.implicitHeight)

            Text {
              id: egressLabelText
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: root.egressLabel
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }

            Text {
              id: egressValueText
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              width: Math.min(implicitWidth, parent.width - egressLabelText.width - Style.space(8))
              textFormat: Text.PlainText
              text: root.egressValue
              color: root.hasEgress ? root.fg : root.faint
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              horizontalAlignment: Text.AlignRight
              elide: Text.ElideMiddle
            }
          }

          Item {
            visible: root.quotaLimited
            width: parent.width
            height: visible ? quotaText.implicitHeight : 0

            Text {
              id: quotaText
              width: parent.width
              textFormat: Text.PlainText
              text: strings.t("status.quota")
              color: root.warning
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
          }
        }
      }

      Column {
        id: appsSection
        width: parent.width
        spacing: Style.space(6)

        Item {
          width: parent.width
          height: Math.max(appsSectionIcon.implicitHeight, Math.max(appsTitleText.implicitHeight, appsCountText.implicitHeight))

          Text {
            id: appsSectionIcon
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: "󰀻"
            color: root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.body
          }

          Text {
            id: appsTitleText
            anchors.left: appsSectionIcon.right
            anchors.leftMargin: Style.space(6)
            anchors.right: appsCountText.left
            anchors.rightMargin: Style.space(8)
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: strings.t("apps.title")
            color: root.fg
            font.family: Style.font.family
            font.pixelSize: Style.font.subtitle
            font.bold: true
            elide: Text.ElideRight
          }

          Text {
            id: appsCountText
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: root.excludedCount > 0
              ? strings.tn("apps.count", root.excludedCount).arg(Commons.I18n.formatNumber(root.excludedCount))
              : strings.t("apps.none")
            color: root.excludedCount > 0 ? root.accent : root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
          }
        }

        Text {
          width: parent.width
          textFormat: Text.PlainText
          text: strings.t("apps.description")
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }

        Item {
          id: searchBox
          width: parent.width
          height: Math.max(Style.space(Style.spacing.controlHeight + Style.spacing.sm * 2), filterInput.implicitHeight)

          TextField {
            id: filterInput
            anchors.fill: parent
            leftPadding: searchIcon.width + Style.spacing.rowPaddingX + Style.space(6)
            rightPadding: searchClear.visible ? searchClear.width + Style.space(8) : Style.spacing.rowPaddingX
            foreground: root.fg
            accent: root.accent
            font.family: Style.font.family
            font.pixelSize: Style.font.body
            placeholderText: strings.t("apps.searchPlaceholder")
            selectByMouse: true
            focus: true
            cursorDelegate: Rectangle {
              width: 2
              radius: 1
              color: root.accent
              visible: filterInput.cursorVisible
            }
            onTextChanged: if (text !== root.filterText) root.filterText = text
            onAccepted: root.toggleSelectedApp()
            Keys.onUpPressed: function(event) {
              root.moveSelection(-1)
              event.accepted = true
            }
            Keys.onDownPressed: function(event) {
              root.moveSelection(1)
              event.accepted = true
            }
            Keys.onEscapePressed: function(event) {
              if (text !== "") {
                root.filterText = ""
                root.selectedIndex = 0
                root.navActive = false
                text = ""
                forceActiveFocus()
              } else {
                root.closeRequested()
              }
              event.accepted = true
            }
          }

          Text {
            id: searchIcon
            anchors.left: parent.left
            anchors.leftMargin: Style.spacing.rowPaddingX
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: "󰍉"
            color: filterInput.activeFocus ? root.fg : root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.body
          }

          Item {
            id: searchClear
            visible: filterInput.text !== ""
            width: Style.space(22)
            height: parent.height
            anchors.right: parent.right
            anchors.rightMargin: Style.space(6)

            Text {
              anchors.centerIn: parent
              textFormat: Text.PlainText
              text: "✕"
              color: searchClearMouse.containsMouse ? root.fg : root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }

            MouseArea {
              id: searchClearMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: {
                root.filterText = ""
                filterInput.text = ""
                filterInput.forceActiveFocus()
              }
            }
          }
        }

        Flickable {
          id: appsFlick
          width: parent.width
          height: Math.min(appsColumn.implicitHeight, Style.space(248))
          visible: root.appsLoaded && root.filteredApps.length > 0
          contentWidth: width
          contentHeight: appsColumn.implicitHeight
          clip: true
          boundsBehavior: Flickable.StopAtBounds
          flickableDirection: Flickable.VerticalFlick
          interactive: contentHeight > height

          QQC.ScrollBar.vertical: QQC.ScrollBar {
            policy: QQC.ScrollBar.AsNeeded
            width: Style.space(4)
          }

          WheelScroll {
            flickable: appsFlick
            stepHeight: Style.space(56)
          }

          Column {
            id: appsColumn
            width: appsFlick.width
            spacing: Style.space(4)

            Repeater {
              id: appsRepeater
              model: root.filteredApps
              delegate: Toggle {
                id: appToggle
                required property var modelData
                required property int index
                width: appsColumn.width
                label: String(modelData.name || modelData.id || "")
                description: String(modelData.comment || "")
                checked: !!modelData.excluded
                hasCursor: root.selectionVisible && index === root.selectedIndex
                foreground: root.fg
                accent: root.accent
                fontFamily: Style.font.family
                enabled: !root.busy
                opacity: root.busy ? 0.55 : 1
                onClicked: {
                  if (root.busy || !root.backend)
                    return
                  root.backend.setAppExcluded(modelData.id, !modelData.excluded)
                  root.focusSearch()
                }

                Rectangle {
                  anchors.fill: parent
                  radius: appToggle.radius
                  color: "transparent"
                  border.color: root.accent
                  border.width: Style.space(1)
                  antialiasing: true
                  visible: appToggle.hasCursor
                  z: 2
                }
              }
            }
          }
        }

        Text {
          width: parent.width
          visible: !root.appsLoaded || root.filteredApps.length === 0
          textFormat: Text.PlainText
          text: !root.appsLoaded ? strings.t("apps.loading") : strings.t("apps.empty")
          color: root.dim
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
          font.italic: true
        }

        Text {
          width: parent.width
          textFormat: Text.PlainText
          text: strings.t("apps.footer")
          color: root.faint
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
        }
      }
    }
  }
}

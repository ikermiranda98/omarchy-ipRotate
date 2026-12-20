import QtQuick
import QtQuick.Controls as QQC
import Quickshell
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Popup content for the ipRotate bar widget. Kept separate from
// BarWidget.qml so it can be rendered for screenshots and validation.
Item {
  id: root

  property var backend: null
  property string filterText: ""
  property string filterMode: "all"
  property bool historyExpanded: false
  property int cooldownLeft: 0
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
  readonly property string filterNeedle: root.foldText(filterText.trim())
  readonly property bool scriptAvailable: !(backend && backend.error === "script-not-found")
  readonly property var history: Array.isArray(status.history) ? status.history : []
  readonly property bool hasHistory: history.length > 0
  readonly property bool hasLastRotation: Number(status.last_rotate || 0) > 0

  readonly property var filteredApps: {
    var list = root.apps || []
    var excludedOnly = root.filterMode === "excluded"
    var needle = root.filterNeedle
    var terms = needle !== "" ? needle.split(/\s+/) : []
    var out = []
    for (var i = 0; i < list.length; i++) {
      var app = list[i]
      if (excludedOnly && !app.excluded)
        continue
      if (terms.length > 0) {
        var haystack = root.foldText([
          String(app.name || ""),
          String(app.id || ""),
          String(app.comment || ""),
          app.kind === "plugin" ? "plugin" : "app"
        ].join(" "))
        var matched = true
        for (var j = 0; j < terms.length; j++) {
          if (haystack.indexOf(terms[j]) === -1) {
            matched = false
            break
          }
        }
        if (!matched)
          continue
      }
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

  readonly property string feedbackColor: root.busy ? root.dim : root.feedbackError ? root.urgent : root.accent

  readonly property string lastRotationText: {
    var epoch = Number(root.status.last_rotate || 0)
    if (epoch > 0) {
      var date = new Date(epoch * 1000)
      if (!isNaN(date.getTime()))
        return Qt.formatDateTime(date, "yyyy-MM-dd HH:mm:ss")
    }
    return strings.t("details.never")
  }

  implicitWidth: Style.space(380)
  implicitHeight: Math.min(contentColumn.implicitHeight, Style.space(620))

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  function focusSearch() {
    filterInput.forceActiveFocus()
    filterInput.cursorPosition = filterInput.length
  }

  function resetSearch() {
    root.filterText = ""
    root.filterMode = "all"
    root.selectedIndex = 0
    root.selectedId = ""
    root.navActive = false
    root.historyExpanded = false
    filterInput.text = ""
  }

  function foldText(value) {
    var text = String(value === undefined || value === null ? "" : value).toLowerCase()
    try {
      if (typeof text.normalize === "function")
        text = text.normalize("NFD").replace(/[\u0300-\u036f]/g, "")
    } catch (e) {}
    return text
      .replace(/á/g, "a").replace(/à/g, "a").replace(/ä/g, "a").replace(/â/g, "a").replace(/ã/g, "a").replace(/å/g, "a")
      .replace(/é/g, "e").replace(/è/g, "e").replace(/ë/g, "e").replace(/ê/g, "e")
      .replace(/í/g, "i").replace(/ì/g, "i").replace(/ï/g, "i").replace(/î/g, "i")
      .replace(/ó/g, "o").replace(/ò/g, "o").replace(/ö/g, "o").replace(/ô/g, "o").replace(/õ/g, "o").replace(/ø/g, "o")
      .replace(/ú/g, "u").replace(/ù/g, "u").replace(/ü/g, "u").replace(/û/g, "u")
      .replace(/ñ/g, "n").replace(/ç/g, "c").replace(/ý/g, "y").replace(/ÿ/g, "y")
      .replace(/ß/g, "ss").replace(/æ/g, "ae").replace(/œ/g, "oe").replace(/ł/g, "l").replace(/đ/g, "d")
  }

  function formatDuration(total) {
    var seconds = Math.max(0, Math.floor(Number(total) || 0))
    var minutes = Math.floor(seconds / 60)
    var rest = seconds % 60
    function pad(value) { return value < 10 ? "0" + value : String(value) }
    if (minutes >= 60) {
      var hours = Math.floor(minutes / 60)
      minutes = minutes % 60
      return pad(hours) + ":" + pad(minutes) + ":" + pad(rest)
    }
    return pad(minutes) + ":" + pad(rest)
  }

  function formatHistoryTime(entry) {
    var epoch = Number(entry && entry.at || 0)
    if (epoch > 0) {
      var date = new Date(epoch * 1000)
      if (!isNaN(date.getTime()))
        return Qt.formatDateTime(date, "dd/MM HH:mm")
    }
    return String(entry && entry.time || "")
  }

  function historyDetail(entry) {
    if (!entry)
      return ""
    if (entry.from && entry.to)
      return String(entry.from) + " → " + String(entry.to)
    if (entry.from)
      return String(entry.from)
    if (entry.detail)
      return String(entry.detail)
    return ""
  }

  function syncCooldown() {
    var left = Number(root.status.cooldown_remaining || 0)
    if (!isFinite(left) || left < 0)
      left = 0
    root.cooldownLeft = Math.floor(left)
  }

  function iconSource(icon) {
    var value = String(icon || "")
    if (value.indexOf("file://") === 0 || value.indexOf("image://") === 0)
      return value
    if (value.charAt(0) === "/")
      return Util.fileUrl(value)
    if (value !== "") {
      var resolved = Quickshell.iconPath(value, true)
      if (resolved)
        return resolved
    }
    return Quickshell.iconPath("application-x-executable", true) || ""
  }

  function setFilterMode(mode) {
    var next = String(mode || "all")
    if (next !== "all" && next !== "excluded")
      next = "all"
    if (root.filterMode === next)
      return
    root.filterMode = next
    root.selectedIndex = 0
    root.selectedId = ""
    root.navActive = false
    appsFlick.contentY = 0
    root.focusSearch()
  }

  function moveSelectionTo(index) {
    var list = root.filteredApps
    var count = list.length
    if (count === 0) {
      root.selectedIndex = 0
      root.selectedId = ""
      return
    }
    var next = Math.max(0, Math.min(count - 1, index))
    root.selectedIndex = next
    root.selectedId = String(list[next].id || "")
    root.navActive = true
    root.ensureSelectedVisible(next)
  }

  function moveSelection(delta) {
    var list = root.filteredApps
    var count = list.length
    if (count === 0) {
      root.moveSelectionTo(0)
      return
    }
    if (!root.selectionVisible) {
      root.moveSelectionTo(delta < 0 ? count - 1 : 0)
      return
    }
    root.moveSelectionTo(root.selectedIndex + delta)
  }

  function pageStep() {
    var rowHeight = Math.max(1, Style.space(58))
    return Math.max(1, Math.floor(appsFlick.height / rowHeight))
  }

  function toggleApp(app) {
    if (!app || root.busy || !root.backend)
      return
    root.selectedId = String(app.id || "")
    if (String(app.kind || "app") === "plugin")
      root.backend.setPluginExcluded(app.id, !app.excluded)
    else
      root.backend.setAppExcluded(app.id, !app.excluded)
    root.focusSearch()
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
    if (!root.selectionVisible)
      return
    var list = root.filteredApps
    if (root.selectedIndex < 0 || root.selectedIndex >= list.length)
      return
    root.toggleApp(list[root.selectedIndex])
  }

  onFilterTextChanged: {
    root.selectedIndex = 0
    root.selectedId = ""
    root.navActive = false
    appsFlick.contentY = 0
  }

  onStatusChanged: root.syncCooldown()

  Component.onCompleted: root.syncCooldown()

  Timer {
    interval: 1000
    repeat: true
    running: root.cooldownLeft > 0
    onTriggered: root.cooldownLeft = Math.max(0, root.cooldownLeft - 1)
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
    if (action === "app" || action === "plugin") {
      return strings.t("busy.app").arg(root.appName(root.backend.busyApp))
    }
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
    if (action === "app" || action === "plugin") {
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

          Item {
            width: parent.width
            height: Math.max(lastRotationLabel.implicitHeight, lastRotationValue.implicitHeight)

            Text {
              id: lastRotationLabel
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: strings.t("details.lastRotation")
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }

            Text {
              id: lastRotationValue
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              width: Math.min(implicitWidth, parent.width - lastRotationLabel.width - Style.space(8))
              textFormat: Text.PlainText
              text: root.lastRotationText
              color: root.hasLastRotation ? root.fg : root.faint
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              horizontalAlignment: Text.AlignRight
              elide: Text.ElideRight
            }
          }

          Item {
            width: parent.width
            height: Math.max(cooldownLabel.implicitHeight, cooldownValue.implicitHeight)

            Text {
              id: cooldownLabel
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: strings.t("details.cooldown")
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }

            Text {
              id: cooldownValue
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: root.cooldownLeft > 0
                ? root.formatDuration(root.cooldownLeft)
                : strings.t("details.ready")
              color: root.cooldownLeft > 0 ? root.warning : root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
              font.bold: root.cooldownLeft > 0
            }
          }

          Item {
            width: parent.width
            height: Math.max(historyToggleLabel.implicitHeight, historyToggleText.implicitHeight)

            Text {
              id: historyToggleLabel
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: strings.t("details.history")
              color: root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }

            Text {
              id: historyToggleText
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: root.hasHistory
                ? (root.historyExpanded
                  ? strings.t("details.historyHide") + " ▴"
                  : strings.t("details.historyShow").arg(root.history.length) + " ▾")
                : strings.t("details.historyEmpty")
              color: root.hasHistory
                ? (historyMouse.containsMouse ? root.fg : root.accent)
                : root.faint
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }

            MouseArea {
              id: historyMouse
              anchors.fill: parent
              hoverEnabled: true
              enabled: root.hasHistory
              cursorShape: root.hasHistory ? Qt.PointingHandCursor : Qt.ArrowCursor
              onClicked: root.historyExpanded = !root.historyExpanded
            }
          }

          Column {
            id: historyList
            visible: root.historyExpanded && root.hasHistory
            width: parent.width
            spacing: Style.space(3)

            Repeater {
              model: root.history

              delegate: Column {
                id: historyEntry
                required property var modelData
                width: historyList.width
                spacing: Style.space(1)

                Item {
                  width: parent.width
                  height: Math.max(historyDot.height, historyTime.implicitHeight, historyState.implicitHeight)

                  Rectangle {
                    id: historyDot
                    anchors.verticalCenter: parent.verticalCenter
                    width: Style.space(5)
                    height: width
                    radius: width / 2
                    color: modelData.ok ? root.accent : root.urgent
                  }

                  Text {
                    id: historyTime
                    anchors.left: historyDot.right
                    anchors.leftMargin: Style.space(5)
                    anchors.verticalCenter: parent.verticalCenter
                    textFormat: Text.PlainText
                    text: root.formatHistoryTime(modelData)
                    color: root.dim
                    font.family: Style.font.family
                    font.pixelSize: Style.font.caption
                  }

                  Text {
                    id: historyState
                    anchors.left: historyTime.right
                    anchors.leftMargin: Style.space(5)
                    anchors.verticalCenter: parent.verticalCenter
                    textFormat: Text.PlainText
                    text: modelData.ok ? strings.t("history.ok") : strings.t("history.fail")
                    color: modelData.ok ? root.accent : root.urgent
                    font.family: Style.font.family
                    font.pixelSize: Style.font.caption
                    font.bold: true
                  }
                }

                Text {
                  visible: text !== ""
                  width: parent.width
                  leftPadding: Style.space(10)
                  textFormat: Text.PlainText
                  text: root.historyDetail(modelData)
                  color: root.fg
                  font.family: Style.font.family
                  font.pixelSize: Style.font.caption
                  elide: Text.ElideMiddle
                }
              }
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
            Keys.priority: Keys.BeforeItem
            Keys.onPressed: function(event) {
              if (event.key === Qt.Key_Up) {
                root.moveSelection(-1)
                event.accepted = true
              } else if (event.key === Qt.Key_Down) {
                root.moveSelection(1)
                event.accepted = true
              } else if (event.key === Qt.Key_PageUp) {
                root.moveSelection(-root.pageStep())
                event.accepted = true
              } else if (event.key === Qt.Key_PageDown) {
                root.moveSelection(root.pageStep())
                event.accepted = true
              } else if (event.key === Qt.Key_Home) {
                root.moveSelectionTo(0)
                event.accepted = true
              } else if (event.key === Qt.Key_End) {
                root.moveSelectionTo(root.filteredApps.length - 1)
                event.accepted = true
              } else if (event.key === Qt.Key_Escape) {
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

        Row {
          id: filterRow
          width: parent.width

          ButtonGroup {
            id: filterGroup
            options: [
              { value: "all", label: strings.t("apps.filter.all") },
              { value: "excluded", label: strings.t("apps.filter.excluded") }
            ]
            value: root.filterMode
            foreground: root.fg
            accent: root.accent
            fontFamily: Style.font.family
            fontSize: Style.font.caption
            focusable: false
            onChanged: function(value) { root.setFilterMode(String(value)) }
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
              delegate: BorderSurface {
                id: appRow
                required property var modelData
                required property int index

                readonly property bool selectedCursor: root.selectionVisible && index === root.selectedIndex
                readonly property bool hot: rowMouse.containsMouse || selectedCursor
                readonly property var rowBorderSpec: Border.controlSpec(hot ? "hover-cursor" : "normal", root.fg, root.accent)

                width: appsColumn.width
                implicitHeight: Math.max(Style.space(54), rowContent.implicitHeight + Style.spacing.huge)
                radius: Style.cornerRadius
                color: Style.controlFill(false, hot, root.fg, root.accent)
                borderSpec: rowBorderSpec
                enabled: !root.busy
                opacity: root.busy ? 0.55 : 1

                Row {
                  id: rowContent
                  anchors.left: parent.left
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  anchors.leftMargin: appRow.borderLeft + Style.spacing.rowPaddingX
                  anchors.rightMargin: appRow.borderRight + Style.spacing.rowPaddingX
                  spacing: Style.spacing.rowPaddingX

                  Item {
                    id: appIconBox
                    width: Style.space(26)
                    height: Style.space(26)
                    anchors.verticalCenter: parent.verticalCenter

                    Image {
                      id: appIcon
                      anchors.fill: parent
                      source: root.iconSource(modelData.icon)
                      sourceSize.width: Style.space(24) * 2
                      sourceSize.height: Style.space(24) * 2
                      asynchronous: true
                      cache: true
                      fillMode: Image.PreserveAspectFit
                      smooth: true
                    }

                    Text {
                      anchors.centerIn: parent
                      visible: appIcon.status !== Image.Ready
                      textFormat: Text.PlainText
                      text: modelData.kind === "plugin" ? "󰌷" : "󰀻"
                      color: root.dim
                      font.family: Style.font.family
                      font.pixelSize: Style.font.body
                    }
                  }

                  Column {
                    width: rowContent.width - appIconBox.width - appToggle.width - rowContent.spacing * 2
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: Style.spacing.xs

                    Row {
                      width: parent.width
                      spacing: Style.space(5)

                      Text {
                        id: appNameText
                        width: parent.width - (appKindBadge.visible ? appKindBadge.implicitWidth + parent.spacing : 0)
                        textFormat: Text.PlainText
                        text: String(modelData.name || modelData.id || "")
                        color: root.fg
                        font.family: Style.font.family
                        font.pixelSize: Style.font.subtitle
                        font.bold: true
                        elide: Text.ElideRight
                      }

                      Text {
                        id: appKindBadge
                        visible: String(modelData.kind || "app") === "plugin"
                        textFormat: Text.PlainText
                        text: strings.t("apps.plugin")
                        color: root.dim
                        font.family: Style.font.family
                        font.pixelSize: Style.font.caption
                        anchors.verticalCenter: parent.verticalCenter
                      }
                    }

                    Text {
                      width: parent.width
                      visible: text !== ""
                      textFormat: Text.PlainText
                      text: String(modelData.comment || "")
                      color: Qt.darker(root.fg, 1.5)
                      font.family: Style.font.family
                      font.pixelSize: Style.font.caption
                      wrapMode: Text.WordWrap
                      maximumLineCount: 2
                      elide: Text.ElideRight
                    }
                  }

                  ToggleSwitch {
                    id: appToggle
                    checked: !!modelData.excluded
                    rounded: Style.cornerRadius > 0
                    foreground: root.fg
                    accent: root.accent
                    interactive: false
                    anchors.verticalCenter: parent.verticalCenter
                  }
                }

                Rectangle {
                  anchors.fill: parent
                  radius: appRow.radius
                  color: "transparent"
                  border.color: root.accent
                  border.width: Style.space(1)
                  antialiasing: true
                  visible: appRow.selectedCursor
                  z: 2
                }

                MouseArea {
                  id: rowMouse
                  anchors.fill: parent
                  hoverEnabled: true
                  cursorShape: Qt.PointingHandCursor
                  onClicked: root.toggleApp(modelData)
                }
              }
            }
          }
        }

        Text {
          width: parent.width
          visible: !root.appsLoaded || root.filteredApps.length === 0
          textFormat: Text.PlainText
          text: !root.appsLoaded
            ? strings.t("apps.loading")
            : (root.filterMode === "excluded" && root.filterNeedle === "" && root.apps.length > 0)
              ? strings.t("apps.emptyExcluded")
              : strings.t("apps.empty")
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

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
  property bool historyExpanded: false
  property bool networkExpanded: true
  property bool copiedEgress: false
  property int selectedIndex: 0
  property string selectedId: ""
  readonly property alias searchFocusItem: filterInput

  readonly property bool searchingApps: root.filterNeedle !== ""
  readonly property bool selectionVisible: filterInput.activeFocus
    && root.searchingApps
    && filteredApps.length > 0

  signal closeRequested()

  readonly property var status: (backend && backend.status) ? backend.status : ({})
  readonly property bool hasStatus: backend ? !!backend.statusLoaded : false
  readonly property bool busy: backend ? !!backend.busy : false
  readonly property bool connected: status.warp_connected === true
  readonly property bool serviceActive: status.service_active === true
  readonly property bool powerOn: hasStatus && (serviceActive || connected)
  readonly property bool blockKnown: status.v4_block_active === true || status.v4_block_active === false
  readonly property bool blockActive: status.v4_block_active === true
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
    var needle = root.filterNeedle
    var terms = needle !== "" ? needle.split(/\s+/) : []
    if (terms.length === 0)
      return list.slice()
    var ranked = []
    for (var i = 0; i < list.length; i++) {
      var app = list[i]
      var score = root.appMatchScore(app, needle, terms)
      if (score < 0)
        continue
      ranked.push({
        app: app,
        score: score,
        excluded: !!app.excluded,
        nameKey: root.foldText(app.name || app.id || ""),
        idKey: root.foldText(app.id || ""),
        order: i
      })
    }
    ranked.sort(function(a, b) {
      if (a.excluded !== b.excluded)
        return a.excluded ? -1 : 1
      if (a.score !== b.score)
        return a.score - b.score
      if (a.nameKey !== b.nameKey)
        return a.nameKey < b.nameKey ? -1 : 1
      if (a.idKey !== b.idKey)
        return a.idKey < b.idKey ? -1 : 1
      return a.order - b.order
    })
    var out = []
    for (var j = 0; j < ranked.length; j++)
      out.push(ranked[j].app)
    return out
  }

  readonly property var excludedApps: {
    var list = root.apps || []
    var out = []
    for (var i = 0; i < list.length; i++) {
      if (list[i].excluded)
        out.push(list[i])
    }
    return out
  }

  // Without a search query only excluded apps are listed; while searching,
  // every matching app is shown, ranked by relevance.
  readonly property var visibleApps: root.searchingApps ? root.filteredApps : root.excludedApps

  readonly property color fg: Commons.Color.popups.text
  readonly property color accent: Commons.Color.accent
  readonly property color urgent: Commons.Color.urgent
  readonly property color positive: "#9ece6a"
  readonly property color secondary: Qt.rgba(fg.r, fg.g, fg.b, 0.7)
  readonly property color muted: Qt.rgba(fg.r, fg.g, fg.b, 0.42)
  readonly property color dim: Qt.rgba(fg.r, fg.g, fg.b, 0.58)
  readonly property color faint: Qt.rgba(fg.r, fg.g, fg.b, 0.28)

  readonly property string blockValue: {
    if (!root.hasStatus)
      return strings.t("status.loading")
    if (root.blockActive)
      return strings.t("details.blockOn")
    if (root.status.v4_block_active === false)
      return strings.t("details.blockOff")
    return strings.t("details.blockUnknown")
  }

  readonly property string egressValue: root.egressV6 !== "" ? root.egressV6
    : root.egressV4 !== "" ? root.egressV4 : strings.t("egress.none")

  readonly property string egressLabel: root.egressV6 !== ""
    ? strings.t("egress.currentIpv6")
    : root.egressV4 !== ""
      ? strings.t("egress.currentIpv4")
      : strings.t("egress.current")

  readonly property string lastRotationText: {
    var epoch = Number(root.status.last_rotate || 0)
    if (epoch > 0) {
      var date = new Date(epoch * 1000)
      if (!isNaN(date.getTime()))
        return Qt.formatDateTime(date, "yyyy-MM-dd HH:mm:ss")
    }
    return strings.t("details.never")
  }

  implicitWidth: Style.space(340)
  implicitHeight: Math.min(contentColumn.implicitHeight, Style.space(860))

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  function focusSearch() {
    filterInput.forceActiveFocus()
    filterInput.cursorPosition = filterInput.length
  }

  function resetSearch() {
    root.filterText = ""
    root.selectedIndex = 0
    root.selectedId = ""
    root.historyExpanded = false
    root.networkExpanded = true
    root.copiedEgress = false
    filterInput.text = ""
  }

  function hasWordPrefix(text, needle) {
    if (needle === "")
      return false
    var words = text.split(/[^a-z0-9]+/)
    for (var i = 0; i < words.length; i++) {
      if (words[i] !== "" && words[i].indexOf(needle) === 0)
        return true
    }
    return false
  }

  function termMatchRank(term, name, id, comment) {
    if (name === term || id === term)
      return 0
    if (name.indexOf(term) === 0 || id.indexOf(term) === 0)
      return 1
    if (root.hasWordPrefix(name, term) || root.hasWordPrefix(id, term))
      return 2
    if (name.indexOf(term) !== -1)
      return 3
    if (id.indexOf(term) !== -1)
      return 4
    if (comment.indexOf(term) !== -1)
      return 5
    return 6
  }

  // Lower is better; -1 means the app does not match all query terms.
  function appMatchScore(app, needle, terms) {
    var name = root.foldText(app.name || app.id || "")
    var id = root.foldText(app.id || "")
    var comment = root.foldText(app.comment || "")
    var isPlugin = String(app.kind || "app") === "plugin"
    var haystack = name + " " + id + " " + comment + (isPlugin ? " plugin" : "")
    for (var i = 0; i < terms.length; i++) {
      if (haystack.indexOf(terms[i]) === -1)
        return -1
    }
    if (name === needle || id === needle)
      return 0
    var score = 1
    for (var j = 0; j < terms.length; j++)
      score += root.termMatchRank(terms[j], name, id, comment)
    return score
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
    root.ensureSelectedVisible(next)
  }

  function moveSelection(delta) {
    var list = root.visibleApps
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
    var rowHeight = Math.max(1, Style.space(38))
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
    var list = root.visibleApps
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
    var list = root.visibleApps
    if (root.selectedIndex < 0 || root.selectedIndex >= list.length)
      return
    root.toggleApp(list[root.selectedIndex])
  }

  onFilterTextChanged: {
    root.selectedIndex = 0
    root.selectedId = ""
    appsFlick.contentY = 0
  }

  onVisibleAppsChanged: root.syncSelection()

  Timer {
    id: copyResetTimer
    interval: 1400
    onTriggered: root.copiedEgress = false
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
      x: Style.space(6)
      width: flick.width - Style.space(12)
      spacing: Style.space(12)

      // Top bar: Network disclosure on the left and independent action
      // buttons on the right. New IP appears while WARP is on; the power
      // control is a single icon-only toggle whose tone follows the state.
      Item {
        width: parent.width
        height: Style.space(32)

        BorderSurface {
          id: networkToggle
          anchors.left: parent.left
          anchors.leftMargin: -Style.space(8)
          anchors.verticalCenter: parent.verticalCenter
          width: networkRow.implicitWidth + Style.space(16)
          height: Style.space(32)
          radius: Style.cornerRadius
          color: networkMouse.pressed
            ? Util.alpha(root.fg, 0.1)
            : networkMouse.containsMouse
              ? Util.alpha(root.fg, 0.055)
              : "transparent"
          borderSpec: Border.flat(
            networkMouse.containsMouse || networkMouse.pressed
              ? Util.alpha(root.fg, 0.14)
              : "transparent",
            networkMouse.containsMouse || networkMouse.pressed ? 1 : 0)

          Behavior on color { ColorAnimation { duration: Style.duration(120) } }

          Row {
            id: networkRow
            anchors.centerIn: parent
            spacing: Style.space(7)

            Text {
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: strings.t("network.title")
              color: root.fg
              font.family: Style.font.family
              font.pixelSize: Style.font.title
              font.weight: Font.Medium
            }

            Text {
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: root.networkExpanded ? "▴" : "▾"
              color: root.secondary
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
          }

          MouseArea {
            id: networkMouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: root.networkExpanded = !root.networkExpanded
          }
        }

        Row {
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          spacing: Style.space(8)

          TopSegment {
            visible: !root.hasStatus || root.powerOn
            label: strings.t("action.rotate")
            leadingIcon: "󰁪"
            tone: root.accent
            enabled: !root.busy && root.scriptAvailable
            spinning: root.busy && root.backend && root.backend.busyAction === "rotate"
            onActivated: {
              if (root.backend)
                root.backend.rotate()
              root.focusSearch()
            }
          }

          TopSegment {
            visible: root.hasStatus
            label: ""
            leadingIcon: "󰐥"
            accessibleName: root.powerOn
              ? strings.t("action.off")
              : strings.t("action.on")
            tone: root.powerOn ? root.urgent : root.positive
            emphasized: !root.powerOn
            enabled: !root.busy && root.scriptAvailable
            onActivated: {
              if (root.backend)
                root.backend.power(!root.powerOn)
              root.focusSearch()
            }
          }
        }
      }

      // Network body: egress address, IPv4 block, last rotation and history.
      BorderSurface {
        id: networkCard
        visible: root.networkExpanded
        width: parent.width
        height: visible ? networkColumn.implicitHeight : 0
        radius: Style.cornerRadius
        color: Util.alpha(root.fg, 0.035)
        borderSpec: Border.flat(Util.alpha(root.fg, 0.12), 1)
        clip: true

        Column {
          id: networkColumn
          width: parent.width
          spacing: 0

          // Current egress address with copy shortcut.
          Item {
            width: parent.width
            height: Math.max(ipMeta.implicitHeight, Style.space(28)) + Style.space(24)

            Column {
              id: ipMeta
              anchors.left: parent.left
              anchors.right: copyButton.left
              anchors.leftMargin: Style.space(12)
              anchors.rightMargin: Style.space(8)
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.space(6)

              Text {
                textFormat: Text.PlainText
                text: root.egressLabel
                color: root.muted
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
                font.weight: Font.DemiBold
                font.letterSpacing: 0.6
              }

              Text {
                width: parent.width
                textFormat: Text.PlainText
                text: root.egressValue
                color: root.hasEgress ? root.fg : root.faint
                font.family: Style.font.family
                font.pixelSize: Style.font.subtitle
                font.weight: root.hasEgress ? Font.Medium : Font.Normal
                elide: Text.ElideMiddle
              }
            }

            Button {
              id: copyButton
              anchors.right: parent.right
              anchors.rightMargin: Style.space(8)
              anchors.verticalCenter: parent.verticalCenter
              width: Style.space(28)
              height: Style.space(28)
              iconText: root.copiedEgress ? "󰄵" : "󰆏"
              tooltipText: strings.t("action.copy")
              bordered: false
              foreground: root.copiedEgress ? root.accent : root.secondary
              accent: root.accent
              horizontalPadding: 0
              verticalPadding: 0
              iconSize: Style.font.body
              enabled: root.hasEgress
              opacity: enabled ? 0.9 : 0.35
              onClicked: {
                if (!root.hasEgress)
                  return
                Quickshell.clipboardText = root.egressValue
                root.copiedEgress = true
                copyResetTimer.restart()
              }
            }
          }

          Rectangle {
            width: parent.width
            height: Math.max(1, Style.space(1))
            color: Util.alpha(root.fg, 0.1)
          }

          // IPv4 block and last rotation share one split row.
          Item {
            width: parent.width
            height: Math.max(blockColumn.implicitHeight, lastRotationColumn.implicitHeight)
              + Style.space(20)

            Item {
              id: blockCell
              width: Math.round((parent.width - Style.space(1)) * 0.4)
              height: parent.height

              Column {
                id: blockColumn
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: Style.space(12)
                anchors.rightMargin: Style.space(8)
                anchors.verticalCenter: parent.verticalCenter
                spacing: Style.space(4)

                Text {
                  textFormat: Text.PlainText
                  text: strings.t("details.block")
                  color: root.secondary
                  font.family: Style.font.family
                  font.pixelSize: Style.font.bodySmall
                }

                Row {
                  spacing: Style.space(5)

                  Rectangle {
                    width: Style.space(6)
                    height: width
                    radius: width / 2
                    anchors.verticalCenter: parent.verticalCenter
                    color: root.blockActive ? root.positive
                      : root.blockKnown ? root.dim : root.faint
                  }

                  Text {
                    anchors.verticalCenter: parent.verticalCenter
                    textFormat: Text.PlainText
                    text: root.blockValue
                    color: root.blockActive ? root.positive
                      : root.blockKnown ? root.secondary : root.faint
                    font.family: Style.font.family
                    font.pixelSize: Style.font.body
                    font.weight: Font.Medium
                  }
                }
              }
            }

            Rectangle {
              id: statDivider
              anchors.left: blockCell.right
              width: Math.max(1, Style.space(1))
              height: parent.height
              color: Util.alpha(root.fg, 0.1)
            }

            Item {
              anchors.left: statDivider.right
              anchors.right: parent.right
              height: parent.height

              Column {
                id: lastRotationColumn
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: Style.space(12)
                anchors.rightMargin: Style.space(12)
                anchors.verticalCenter: parent.verticalCenter
                spacing: Style.space(4)

                Text {
                  textFormat: Text.PlainText
                  text: strings.t("details.lastRotation")
                  color: root.secondary
                  font.family: Style.font.family
                  font.pixelSize: Style.font.bodySmall
                }

                Text {
                  width: parent.width
                  textFormat: Text.PlainText
                  text: root.lastRotationText
                  color: root.hasLastRotation ? root.fg : root.faint
                  font.family: Style.font.family
                  font.pixelSize: Style.font.body
                  font.weight: root.hasLastRotation ? Font.Medium : Font.Normal
                  elide: Text.ElideRight
                }
              }
            }
          }

          Rectangle {
            width: parent.width
            height: Math.max(1, Style.space(1))
            color: Util.alpha(root.fg, 0.1)
          }

          BorderSurface {
            width: parent.width
            height: Style.space(36)
            radius: Style.cornerRadius
            color: historyMouse.containsMouse && root.hasHistory
              ? Style.hoverFillFor(root.fg, root.accent)
              : "transparent"
            borderSpec: Border.none()

            Text {
              anchors.left: parent.left
              anchors.leftMargin: Style.space(12)
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: strings.t("details.history")
              color: root.hasHistory ? root.secondary : root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.body
            }

            Row {
              anchors.right: parent.right
              anchors.rightMargin: Style.space(12)
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.space(6)

              Text {
                anchors.verticalCenter: parent.verticalCenter
                textFormat: Text.PlainText
                text: root.hasHistory
                  ? (root.historyExpanded
                    ? strings.t("details.historyHide")
                    : strings.t("details.historyShow").arg(root.history.length))
                  : strings.t("details.historyEmpty")
                color: root.hasHistory
                  ? (historyMouse.containsMouse ? root.fg : root.accent)
                  : root.faint
                font.family: Style.font.family
                font.pixelSize: Style.font.body
                font.weight: root.hasHistory ? Font.Medium : Font.Normal
              }

              Text {
                visible: root.hasHistory
                anchors.verticalCenter: parent.verticalCenter
                textFormat: Text.PlainText
                text: root.historyExpanded ? "▴" : "▾"
                color: root.accent
                font.family: Style.font.family
                font.pixelSize: Style.font.caption
              }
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
            spacing: Style.space(6)

            Repeater {
              model: root.history

              delegate: Column {
                required property var modelData
                width: historyList.width
                spacing: Style.space(1)

                Item {
                  width: parent.width
                  height: Math.max(historyDot.height, historyTime.implicitHeight, historyState.implicitHeight)

                  Rectangle {
                    id: historyDot
                    anchors.left: parent.left
                    anchors.leftMargin: Style.space(12)
                    anchors.verticalCenter: parent.verticalCenter
                    width: Style.space(5)
                    height: width
                    radius: width / 2
                    color: modelData.ok ? root.accent : root.urgent
                  }

                  Text {
                    id: historyTime
                    anchors.left: historyDot.right
                    anchors.leftMargin: Style.space(6)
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
                    anchors.leftMargin: Style.space(6)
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
                  leftPadding: Style.space(23)
                  rightPadding: Style.space(12)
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

          Item {
            visible: root.historyExpanded && root.hasHistory
            width: parent.width
            height: Style.space(8)
          }
        }
      }

      // Apps & plugins search section: section title, search field and rows.
      Item {
        width: parent.width
        height: appsBody.implicitHeight

        Column {
          id: appsBody
          anchors.left: parent.left
          anchors.right: parent.right
          anchors.top: parent.top
          spacing: Style.space(10)

          Text {
            leftPadding: Style.space(1)
            textFormat: Text.PlainText
            text: strings.t("apps.sectionTitle")
            color: root.muted
            font.family: Style.font.family
            font.pixelSize: Style.font.caption
            font.weight: Font.DemiBold
            font.letterSpacing: 0.6
          }

          Item {
            width: parent.width
            height: Style.space(36)

            TextField {
              id: filterInput
              anchors.fill: parent
              leftPadding: Style.space(34)
              rightPadding: searchClear.visible ? searchClear.width + Style.space(8) : Style.space(10)
              foreground: root.fg
              accent: root.accent
              placeholderTextColor: root.muted
              font.family: Style.font.family
              font.pixelSize: Style.font.body
              verticalAlignment: TextInput.AlignVCenter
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
              anchors.leftMargin: Style.space(11)
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: "󰍉"
              color: filterInput.activeFocus ? root.fg : root.secondary
              font.family: Style.font.family
              font.pixelSize: Style.font.body
            }

            Item {
              id: searchClear
              visible: filterInput.text !== ""
              width: Style.space(22)
              height: parent.height
              anchors.right: parent.right
              anchors.rightMargin: Style.space(7)

              Text {
                anchors.centerIn: parent
                textFormat: Text.PlainText
                text: "✕"
                color: searchClearMouse.containsMouse ? root.fg : root.secondary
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
            height: visible ? Math.min(appsColumn.implicitHeight, Style.space(204)) : 0
            visible: root.appsLoaded && root.visibleApps.length > 0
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
              stepHeight: Style.space(46)
            }

            Column {
              id: appsColumn
              width: appsFlick.width
              spacing: Style.space(6)

              Repeater {
                id: appsRepeater
                model: root.visibleApps
                delegate: BorderSurface {
                  id: appRow
                  required property var modelData
                  required property int index

                  readonly property bool selectedCursor: root.selectionVisible && index === root.selectedIndex
                  readonly property bool hot: rowMouse.containsMouse || selectedCursor
                  readonly property bool excluded: !!modelData.excluded

                  width: appsColumn.width
                  height: Style.space(42)
                  radius: Style.cornerRadius
                  color: hot
                    ? Style.hoverFillFor(root.fg, root.accent)
                    : excluded
                      ? Util.alpha(root.accent, 0.05)
                      : Util.alpha(root.fg, 0.03)
                  borderSpec: Border.flat(
                    appRow.selectedCursor
                      ? root.accent
                      : hot
                        ? Util.alpha(root.fg, 0.18)
                        : Util.alpha(root.fg, 0.1),
                    1)
                  enabled: !root.busy
                  opacity: root.busy ? 0.55 : 1

                  Row {
                    id: rowContent
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.leftMargin: Style.space(10)
                    anchors.rightMargin: Style.space(10)
                    spacing: Style.space(10)

                    BorderSurface {
                      id: appIconBox
                      width: Style.space(24)
                      height: width
                      radius: Math.min(Style.cornerRadius, Style.space(6))
                      color: appRow.excluded
                        ? Util.alpha(root.accent, 0.14)
                        : Util.alpha(root.fg, 0.055)
                      borderSpec: Border.none()
                      anchors.verticalCenter: parent.verticalCenter

                      Image {
                        id: appIcon
                        anchors.fill: parent
                        anchors.margins: Style.space(3)
                        source: root.iconSource(modelData.icon)
                        sourceSize.width: Style.space(18) * 2
                        sourceSize.height: Style.space(18) * 2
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
                        color: appRow.excluded ? root.accent : root.secondary
                        font.family: Style.font.family
                        font.pixelSize: Style.font.bodySmall
                      }
                    }

                    Row {
                      id: appNameRow
                      width: Math.max(0, rowContent.width - appIconBox.width - appToggle.width - rowContent.spacing * 2)
                      anchors.verticalCenter: parent.verticalCenter
                      spacing: Style.space(5)

                      Text {
                        width: Math.max(0, appNameRow.width - (appKindBadge.visible ? appKindBadge.width + appNameRow.spacing : 0))
                        textFormat: Text.PlainText
                        text: String(modelData.name || modelData.id || "")
                        color: appRow.excluded ? root.fg : Util.alpha(root.fg, 0.9)
                        font.family: Style.font.family
                        font.pixelSize: Style.font.body
                        font.weight: Font.Medium
                        elide: Text.ElideRight
                      }

                      BorderSurface {
                        id: appKindBadge
                        visible: String(modelData.kind || "app") === "plugin"
                        width: appKindText.implicitWidth + Style.space(6)
                        height: appKindText.implicitHeight + Style.space(2)
                        radius: Style.space(4)
                        color: Util.alpha(root.fg, 0.07)
                        borderSpec: Border.none()
                        anchors.verticalCenter: parent.verticalCenter

                        Text {
                          id: appKindText
                          anchors.centerIn: parent
                          textFormat: Text.PlainText
                          text: strings.t("apps.plugin")
                          color: root.secondary
                          font.family: Style.font.family
                          font.pixelSize: Style.font.caption
                        }
                      }
                    }

                    ToggleSwitch {
                      id: appToggle
                      checked: !!modelData.excluded
                      trackHeight: Math.max(18, Math.round(Style.spacing.controlHeight * 0.75))
                      rounded: Style.cornerRadius > 0
                      foreground: root.fg
                      accent: root.accent
                      interactive: false
                      anchors.verticalCenter: parent.verticalCenter
                    }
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
            visible: root.searchingApps && (!root.appsLoaded || root.filteredApps.length === 0)
            horizontalAlignment: Text.AlignHCenter
            topPadding: Style.space(12)
            bottomPadding: Style.space(12)
            textFormat: Text.PlainText
            text: !root.appsLoaded
              ? strings.t("apps.loading")
              : strings.t("apps.empty")
            color: root.dim
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
            font.italic: true
          }
        }
      }
    }
  }
}

import QtQuick
import QtQuick.Controls as QQC
import Quickshell
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Apps and plugins kept out of WARP: excluded ones are listed, and typing
// searches everything installed. Once excluded, Chrome gets a row that folds
// open to edit the sites that still use WARP.
Column {
  id: root

  property var backend: null
  property var strings: null
  property var apps: []
  property bool appsLoaded: false
  property bool busy: false
  property bool warpOn: false
  property color fg: Commons.Color.popups.text
  property color accent: Commons.Color.accent
  readonly property color secondary: Util.alpha(fg, 0.7)
  readonly property color muted: Util.alpha(fg, 0.45)
  readonly property color dim: Util.alpha(fg, 0.6)

  property string filterText: ""
  property int selectedIndex: 0
  property string selectedId: ""
  readonly property alias inputItem: filterInput
  // Set when Chrome is excluded from this panel, to open its row next.
  property bool openChromeNext: false
  // Chrome was just switched off from its own row: keep the row until the
  // panel closes, so the switch does not vanish under the pointer.
  property bool keepChrome: false
  readonly property var chromeApp: {
    var list = root.apps || []
    for (var i = 0; i < list.length; i++)
      if (list[i].excluded && root.isChrome(list[i].id)) return list[i]
    for (var j = 0; root.keepChrome && j < list.length; j++)
      if (list[j].id === chromeRow.appId) return list[j]
    return null
  }
  readonly property string filterNeedle: root.foldText(filterText.trim())
  readonly property bool searchingApps: root.filterNeedle !== ""
  readonly property bool selectionVisible: filterInput.activeFocus
    && root.searchingApps
    && filteredApps.length > 0

  signal closeRequested()

  spacing: Style.space(8)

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

  // Without a search query only excluded apps are listed, with Chrome in its
  // own row; while searching, every match is shown, ranked by relevance.
  readonly property var visibleApps: root.searchingApps ? root.filteredApps
    : root.excludedApps.filter(function(app) { return !root.isChrome(app.id) })

  // Whether Chrome's row belongs in the list. The list must depend on this and
  // not on chromeRow.visible, which stays false while the list itself is hidden:
  // with Chrome as the only excluded app neither of them would ever show.
  readonly property bool chromeListed: root.chromeApp !== null && !root.searchingApps

  function isChrome(id) {
    return id === "google-chrome.desktop" || id === "com.google.Chrome.desktop"
  }

  onChromeAppChanged: {
    if (root.chromeApp !== null)
      chromeRow.appId = String(root.chromeApp.id)
    if (root.chromeApp === null) {
      chromeRow.expanded = false
    } else if (root.openChromeNext) {
      root.openChromeNext = false
      root.filterText = ""
      filterInput.text = ""
      chromeRow.open()
    }
  }

  // A change of Chrome that failed: show its row, which says why.
  Connections {
    target: root.backend
    ignoreUnknownSignals: true
    function onSiteResult(action, site, error) {
      if (action !== "mode" || error === "")
        return
      root.openChromeNext = false
      root.keepChrome = true
      root.filterText = ""
      filterInput.text = ""
    }
  }

  function reset() {
    root.openChromeNext = false
    root.keepChrome = false
    chromeRow.expanded = false
    chromeRow.reset()
    root.filterText = ""
    root.selectedIndex = 0
    root.selectedId = ""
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
    else {
      root.openChromeNext = root.isChrome(app.id) && !app.excluded
      if (root.isChrome(app.id)) {
        chromeRow.appId = String(app.id)
        root.backend.setChromeMode(app.id, app.excluded ? "off" : "sites")
      } else
        root.backend.setAppExcluded(app.id, !app.excluded)
    }
    filterInput.forceActiveFocus()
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

  Item {
    width: parent.width
    height: Style.space(34)

    TextField {
      id: filterInput
      anchors.fill: parent
      leftPadding: searchPrefix.x + searchPrefix.width + Style.space(8)
      rightPadding: searchClear.visible ? searchClear.width + Style.space(8) : Style.space(10)
      foreground: root.fg
      accent: root.accent
      placeholderTextColor: root.muted
      font.family: Style.font.family
      font.pixelSize: Style.font.body
      verticalAlignment: TextInput.AlignVCenter
      placeholderText: root.strings.t("apps.searchPlaceholder")
      selectByMouse: true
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
        if (event.key === Qt.Key_Backtab || event.key === Qt.Key_Tab) {
          if (chromeRow.visible && chromeRow.unfolded) chromeRow.inputItem.forceActiveFocus()
          event.accepted = true
        } else if (event.key === Qt.Key_Up) {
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

    FieldPrefix {
      id: searchPrefix
      x: Style.space(11)
      anchors.verticalCenter: parent.verticalCenter
      glyph: "󰍉"
      count: root.excludedApps.length
      active: filterInput.activeFocus
      description: root.strings.t("apps.count").replace("%1", root.excludedApps.length)
      foreground: root.fg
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
    height: visible ? Math.min(appsColumn.implicitHeight, Style.space(chromeRow.unfolded ? 360 : 212)) : 0
    visible: root.appsLoaded && (root.visibleApps.length > 0 || root.chromeListed)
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
      spacing: Style.space(5)

      ChromeSites {
        id: chromeRow
        visible: root.chromeListed
        width: parent.width
        backend: root.backend
        strings: root.strings
        excluded: root.chromeApp !== null && !!root.chromeApp.excluded
        appName: root.chromeApp ? String(root.chromeApp.name || "Google Chrome") : ""
        appIcon: root.chromeApp ? root.iconSource(root.chromeApp.icon) : ""
        warpOn: root.warpOn
        busy: root.busy
        foreground: root.fg
        accent: root.accent
        onCloseRequested: root.closeRequested()
        onSwitchedOff: root.keepChrome = true
        onLeaveRequested: filterInput.forceActiveFocus()
      }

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
          height: Style.space(38)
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
                  text: root.strings.t("apps.plugin")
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
    visible: !root.appsLoaded || (root.visibleApps.length === 0 && !root.chromeListed)
    horizontalAlignment: Text.AlignHCenter
    topPadding: Style.space(12)
    bottomPadding: Style.space(12)
    textFormat: Text.PlainText
    text: !root.appsLoaded
      ? root.strings.t("apps.loading")
      : root.searchingApps
        ? root.strings.t("apps.empty")
        : root.strings.t("apps.none")
    color: root.dim
    font.family: Style.font.family
    font.pixelSize: Style.font.bodySmall
    font.italic: true
  }
}

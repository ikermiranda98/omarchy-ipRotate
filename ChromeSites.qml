import QtQuick
import Quickshell
import qs.Commons
import qs.Ui
import qs.Commons as Commons

// Chrome's row in the excluded list, with a switch of three positions: not
// excluded, only the listed sites use WARP, or all of Chrome excluded. Only the
// middle one uses the list, so only there the row folds open to edit it; the
// list is kept in the others.
BorderSurface {
  id: root

  property var backend: null
  property var strings: null
  property string appId: "google-chrome.desktop"
  property string appName: "Google Chrome"
  property string appIcon: ""
  property bool warpOn: false
  property bool excluded: true
  property bool busy: false
  property bool expanded: false
  property color foreground: Commons.Color.popups.text
  property color accent: Commons.Color.accent
  property color urgent: Commons.Color.urgent

  readonly property alias inputItem: input
  readonly property var sites: backend && backend.sites ? backend.sites : []
  readonly property var siteIcons: backend && backend.siteIcons ? backend.siteIcons : ({})
  readonly property string sitesState: backend ? String(backend.sitesState || "") : ""
  readonly property bool siteBusy: backend ? backend.busy && backend.busyAction === "site" : false
  readonly property var modes: ["off", "sites", "full"]
  readonly property int mode: !excluded ? 0 : backend && backend.sitesPaused ? 2 : 1
  // Position just chosen, shown while the change is being applied.
  property int wantedMode: -1
  readonly property int shownMode: wantedMode >= 0 ? wantedMode : mode
  readonly property color dim: Util.alpha(foreground, 0.6)
  readonly property bool unfolded: expanded && shownMode === 1
  readonly property bool sitesOff: shownMode === 1 && sites.length > 0 && !warpOn
  // The rule does not match the position, so listed sites may not load or may
  // use the wrong connection.
  readonly property bool broken: wantedMode < 0 && sites.length > 0
    && (sitesState === "rule-missing" && mode !== 0 || sitesState === "proxy-down")
  // Shown under the header in any position, folded or not.
  readonly property string notice: modeError !== "" ? modeError : broken ? t("sites.warnBroken") : ""
  readonly property bool alert: sitesOff || broken
  // Pointing at another position previews what it does; the current one keeps
  // showing the real state.
  readonly property int previewMode: modeSwitch.hoveredPosition === shownMode ? -1 : modeSwitch.hoveredPosition

  property string modeError: ""
  property string errorText: ""
  property string flashSite: ""
  property string clipboardSite: ""

  signal closeRequested()
  signal leaveRequested()
  signal switchedOff()

  implicitHeight: header.height
    + (notice !== "" ? noticeText.implicitHeight + Style.space(8) : 0)
    + (unfolded ? body.implicitHeight + Style.space(8) : 0)
  height: implicitHeight
  clip: true
  radius: Style.cornerRadius
  color: headerMouse.containsMouse && !unfolded
    ? Style.hoverFillFor(root.foreground, root.accent)
    : shownMode > 0 ? Util.alpha(root.accent, 0.05) : Util.alpha(root.foreground, 0.03)
  borderSpec: Border.flat(Util.alpha(root.foreground, headerMouse.containsMouse || unfolded ? 0.18 : 0.1), 1)

  Behavior on height {
    enabled: !Style.reduceMotion
    NumberAnimation { duration: Style.duration(160); easing.type: Easing.OutCubic }
  }

  function t(key) { return root.strings ? root.strings.t(key) : key }

  // Loose match only to offer a suggestion; the backend validates for real.
  function domainFrom(text) {
    var value = String(text || "").trim()
    if (value.length > 2000 || /\s/.test(value))
      return ""
    var match = value.match(/^https?:\/\/(?:www\.)?([a-z0-9-]+(?:\.[a-z0-9-]+)+)(?:[:\/?#]|$)/i)
    if (!match || /\.\d+$/.test(match[1]))
      return ""
    return match[1].toLowerCase()
  }

  // A stable colour per site, for the letter shown until its icon arrives.
  function siteColor(site) {
    var hash = 7
    for (var i = 0; i < site.length; i++)
      hash = (hash * 31 + site.charCodeAt(i)) % 360
    return Qt.hsla(hash / 360, 0.6, 0.68, 1)
  }

  function covered(domain) {
    for (var i = 0; i < root.sites.length; i++) {
      var site = root.sites[i]
      if (domain === site || domain.slice(-(site.length + 1)) === "." + site)
        return true
    }
    return false
  }

  function open() {
    // Offer a link the user has just copied.
    var domain = root.domainFrom(Quickshell.clipboardText)
    root.clipboardSite = domain !== "" && !root.covered(domain) ? domain : ""
    root.expanded = true
    // The row may only just be becoming visible.
    Qt.callLater(function() { if (root.expanded) input.forceActiveFocus() })
  }

  onUnfoldedChanged: {
    if (root.unfolded)
      return
    input.text = ""
    root.errorText = ""
    root.clipboardSite = ""
    if (input.activeFocus)
      root.leaveRequested()
  }

  function reset() {
    root.modeError = ""
    root.wantedMode = -1
  }

  function setMode(position) {
    if (root.busy || !root.backend)
      return
    root.modeError = ""
    root.wantedMode = position
    if (position === 0)
      root.switchedOff()
    root.backend.setChromeMode(root.appId, root.modes[position])
  }

  function add(text) {
    var value = String(text || "").trim()
    if (value === "" || root.busy || !root.backend)
      return
    root.errorText = ""
    root.backend.addSite(value)
  }

  function remove(site) {
    if (root.busy || !root.backend)
      return
    root.errorText = ""
    root.backend.removeSite(site)
  }

  function errorMessage(code, site) {
    var known = ["site-invalid", "site-duplicate", "sites-needs-setup", "sites-proxy-failed", "sites-too-many"]
    var key = known.indexOf(code) !== -1 ? code : "site-failed"
    return root.t("sites.error." + key).replace("%1", site)
  }

  Connections {
    target: root.backend
    ignoreUnknownSignals: true
    function onBusyChanged() {
      if (!root.backend.busy)
        root.wantedMode = -1
    }
    function onSiteResult(action, site, error) {
      if (error !== "") {
        if (action === "mode")
          root.modeError = root.errorMessage(error, site)
        else
          root.errorText = root.errorMessage(error, site)
        return
      }
      root.errorText = ""
      if (action === "add") {
        input.text = ""
        root.flashSite = site
        flashTimer.restart()
        if (root.clipboardSite !== "" && root.covered(root.clipboardSite))
          root.clipboardSite = ""
      } else if (action === "mode" && site === "sites" && root.sites.length === 0 && !root.expanded) {
        root.open()
      }
    }
  }

  Timer { id: flashTimer; interval: 1400; onTriggered: root.flashSite = "" }

  Item {
    id: header
    width: parent.width
    height: Style.space(42)
    opacity: root.busy && !root.siteBusy && root.wantedMode < 0 ? 0.55 : 1

    MouseArea {
      id: headerMouse
      anchors.fill: parent
      visible: root.shownMode === 1
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      Accessible.role: Accessible.Button
      Accessible.name: root.t(root.unfolded ? "sites.collapse" : "sites.expand")
      onClicked: {
        if (root.unfolded)
          root.expanded = false
        else
          root.open()
      }
    }

    BorderSurface {
      id: iconBox
      anchors.left: parent.left
      anchors.leftMargin: Style.space(10)
      anchors.verticalCenter: parent.verticalCenter
      width: Style.space(24)
      height: width
      radius: Math.min(Style.cornerRadius, Style.space(6))
      color: root.shownMode > 0 ? Util.alpha(root.accent, 0.14) : Util.alpha(root.foreground, 0.055)
      borderSpec: Border.none()

      Image {
        anchors.fill: parent
        anchors.margins: Style.space(3)
        source: root.appIcon
        sourceSize.width: Style.space(36)
        sourceSize.height: Style.space(36)
        asynchronous: true
        fillMode: Image.PreserveAspectFit
      }
    }

    Column {
      anchors.left: iconBox.right
      anchors.leftMargin: Style.space(10)
      anchors.right: chevron.visible ? chevron.left : modeSwitch.left
      anchors.rightMargin: Style.space(6)
      anchors.verticalCenter: parent.verticalCenter
      spacing: Style.space(1)

      Text {
        width: parent.width
        textFormat: Text.PlainText
        text: root.appName
        color: root.foreground
        font.family: Style.font.family
        font.pixelSize: Style.font.body
        font.weight: Font.Medium
        elide: Text.ElideRight
      }

      Text {
        width: parent.width
        textFormat: Text.PlainText
        text: root.previewMode >= 0 ? root.t("mode." + root.modes[root.previewMode])
          : root.broken ? root.t("sites.attention")
          : root.shownMode !== 1 ? root.t("mode." + root.modes[root.shownMode])
          : root.sitesOff ? root.t("sites.warnOff")
          : root.sites.length === 0 ? root.t("sites.summaryNone")
          : root.sites.length === 1 ? root.t("sites.summaryOne").replace("%1", root.sites[0])
          : root.t("sites.summaryMany").replace("%1", root.sites.length)
        color: root.alert && root.previewMode < 0 ? root.urgent : root.dim
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
        elide: Text.ElideRight
      }
    }

    Text {
      id: chevron
      visible: root.shownMode === 1
      anchors.right: modeSwitch.left
      anchors.rightMargin: Style.space(10)
      anchors.verticalCenter: parent.verticalCenter
      textFormat: Text.PlainText
      text: "󰅀"
      rotation: root.unfolded ? 180 : 0
      color: headerMouse.containsMouse ? root.foreground : root.dim
      font.family: Style.font.family
      font.pixelSize: Style.font.title
      Behavior on rotation { NumberAnimation { duration: Style.duration(160) } }
    }

    TriSwitch {
      id: modeSwitch
      anchors.right: parent.right
      anchors.rightMargin: Style.space(10)
      anchors.verticalCenter: parent.verticalCenter
      position: root.shownMode
      busy: root.busy
      trackHeight: Math.max(18, Math.round(Style.spacing.controlHeight * 0.75))
      foreground: root.foreground
      accent: root.accent
      names: root.modes.map(function(mode) { return root.t("mode." + mode) })
      onSelected: function(position) { root.setMode(position) }
    }
  }

  Text {
    id: noticeText
    visible: root.notice !== ""
    anchors.top: header.bottom
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.leftMargin: Style.space(10)
    anchors.rightMargin: Style.space(10)
    textFormat: Text.PlainText
    text: root.notice
    color: root.urgent
    font.family: Style.font.family
    font.pixelSize: Style.font.bodySmall
    wrapMode: Text.WordWrap
  }

  Column {
    id: body
    anchors.top: noticeText.visible ? noticeText.bottom : header.bottom
    anchors.topMargin: noticeText.visible ? Style.space(8) : 0
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.leftMargin: Style.space(10)
    anchors.rightMargin: Style.space(10)
    // Stays while the row is still closing.
    visible: root.unfolded || root.height > root.implicitHeight
    enabled: root.unfolded
    spacing: Style.space(6)

    Text {
      width: parent.width
      textFormat: Text.PlainText
      text: root.t("sites.hint")
      color: root.dim
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
      wrapMode: Text.WordWrap
    }

    Item {
      width: parent.width
      height: Style.space(32)

      TextField {
        id: input
        anchors.fill: parent
        leftPadding: sitePrefix.x + sitePrefix.width + Style.space(8)
        foreground: root.foreground
        accent: root.accent
        placeholderTextColor: Util.alpha(root.foreground, 0.45)
        placeholderText: root.t("sites.placeholder")
        verticalAlignment: TextInput.AlignVCenter
        selectByMouse: true
        maximumLength: 4000
        inputMethodHints: Qt.ImhUrlCharactersOnly | Qt.ImhNoAutoUppercase
        Accessible.name: root.t("sites.placeholder")
        onTextEdited: root.errorText = ""
        onAccepted: root.add(text)
        Keys.onEscapePressed: {
          if (text !== "") {
            text = ""
            root.errorText = ""
          } else {
            root.expanded = false
          }
        }
        Keys.onTabPressed: root.leaveRequested()
        Keys.onBacktabPressed: root.leaveRequested()
      }

      FieldPrefix {
        id: sitePrefix
        x: Style.space(10)
        anchors.verticalCenter: parent.verticalCenter
        glyph: "󰌷"
        count: root.sites.length
        spinning: root.siteBusy
        active: input.activeFocus
        description: root.t("sites.count").replace("%1", root.sites.length)
        foreground: root.foreground
      }
    }

    Text {
      visible: root.errorText !== ""
      width: parent.width
      textFormat: Text.PlainText
      text: root.errorText
      color: root.urgent
      font.family: Style.font.family
      font.pixelSize: Style.font.bodySmall
      wrapMode: Text.WordWrap
    }

    // One click for the link that is already on the clipboard.
    LinkRow {
      visible: root.clipboardSite !== ""
        && input.text === "" && root.errorText === ""
      width: parent.width
      glyph: "󰅇"
      text: root.t("sites.fromClipboard").replace("%1", root.clipboardSite)
      actionText: root.t("sites.add")
      foreground: root.foreground
      accent: root.accent
      enabled: !root.busy
      onActivated: root.add(root.clipboardSite)
    }

    Column {
      visible: root.sites.length > 0
      width: parent.width
      spacing: Style.space(2)

      Repeater {
        model: root.sites

        delegate: Rectangle {
          id: row
          required property var modelData
          readonly property string site: String(modelData)
          readonly property string iconPath: String(root.siteIcons[site] || "")
          readonly property bool flash: root.flashSite.split(", ").indexOf(site) !== -1

          width: parent.width
          height: Style.space(30)
          radius: Style.cornerRadius
          color: flash ? Util.alpha(root.accent, 0.22)
            : rowHover.hovered ? Util.alpha(root.foreground, 0.07) : "transparent"

          Behavior on color { ColorAnimation { duration: Style.duration(250) } }
          HoverHandler { id: rowHover }

          Item {
            id: avatar
            anchors.left: parent.left
            anchors.leftMargin: Style.space(4)
            anchors.verticalCenter: parent.verticalCenter
            width: Style.space(20)
            height: width

            Rectangle {
              anchors.fill: parent
              visible: favicon.status !== Image.Ready
              radius: Math.min(Style.cornerRadius, Style.space(5))
              color: Util.alpha(root.siteColor(row.site), 0.2)

              Text {
                anchors.centerIn: parent
                textFormat: Text.PlainText
                text: row.site.charAt(0).toUpperCase()
                color: root.siteColor(row.site)
                font.family: Style.font.family
                font.pixelSize: Style.font.bodySmall
                font.weight: Font.Bold
              }
            }

            Image {
              id: favicon
              anchors.fill: parent
              source: row.iconPath !== "" ? Util.fileUrl(row.iconPath) : ""
              sourceSize.width: Style.space(40)
              sourceSize.height: Style.space(40)
              asynchronous: true
              cache: false
              smooth: true
              mipmap: true
              fillMode: Image.PreserveAspectFit
            }
          }

          Text {
            anchors.left: avatar.right
            anchors.leftMargin: Style.space(10)
            anchors.right: removeButton.left
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: row.site
            color: root.foreground
            font.family: Style.font.family
            font.pixelSize: Style.font.body
            elide: Text.ElideMiddle
          }

          Item {
            id: removeButton
            anchors.right: parent.right
            width: Style.space(34)
            height: parent.height
            opacity: root.busy ? 0.35 : 1

            Text {
              anchors.centerIn: parent
              textFormat: Text.PlainText
              text: "󰅖"
              color: removeMouse.containsMouse ? root.urgent : root.dim
              font.family: Style.font.family
              font.pixelSize: Style.font.title
            }

            MouseArea {
              id: removeMouse
              anchors.fill: parent
              enabled: !root.busy
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              Accessible.role: Accessible.Button
              Accessible.name: root.t("sites.remove").replace("%1", row.site)
              onClicked: root.remove(row.site)
            }
          }
        }
      }
    }
  }
}

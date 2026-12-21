import QtQuick

// bko-rescue has ended (or said something this GUI doesn't understand):
// what happened in words, the last lines of its stderr, and Restart,
// Reboot or Text console.  Reboot asks first (Cancel focused, Esc is
// Cancel); only its Reboot calls bridge.reboot().
Frame {
    id: d
    property var f: bridge.fatal
    property bool asking: false
    property int focusAfter: 0
    title: asking ? "Reboot this computer now?"
         : f.ended ? (f.code === 0 && !f.fault ? "bko-rescue has finished" : "bko-rescue has stopped")
                   : "Stopping bko-rescue"
    keyLine: asking ? "Tab: next | Enter: press | Esc: cancel"
                    : "Tab: next | Enter: press | r: restart | b: reboot | t: text console"
    buttons: asking ? [
        { label: "Reboot", key: null, act: "reboot-now" },
        { label: "Cancel", key: null, act: "cancel", primary: true }
    ] : [
        { label: "Restart", key: "r", act: "restart" },
        { label: "Reboot", key: "b", act: "reboot" },
        { label: "Text console", key: "t", act: "console" }
    ]
    focusButton: asking ? 1 : focusAfter
    function ask(on) {
        focusAfter = 1   // back on Reboot after Cancel
        asking = on
        Qt.callLater(startFocus)
    }
    pressHook: function (b) {
        if (b.act === "restart") bridge.restart()
        else if (b.act === "reboot") ask(true)
        else if (b.act === "reboot-now") bridge.reboot()
        else if (b.act === "cancel") ask(false)
        else bridge.textConsole()
        return true
    }
    escapeHook: function () {
        if (asking) ask(false)
        return true
    }
    PText {
        width: parent.width
        visible: d.asking
        objectName: "rebootWords"
        text: "Nothing has been written to the disks by this screen."
              + (d.f.ended ? "" : "  bko-rescue ends first (it wipes its files).")
    }
    Notice { text: d.asking ? "" : (d.f.fault || "") }
    PText {
        width: parent.width
        visible: !d.asking
        objectName: "endWords"
        text: d.f.ended ? "bko-rescue " + d.f.words + "."
                        : (d.f.restarting ? "Restarting once bko-rescue has ended (it wipes its files first)."
                                          : "Waiting for bko-rescue to end (it wipes its files first).")
    }
    PText {
        width: parent.width
        visible: !d.asking && d.f.ended === true
        color: Theme.muted
        text: "Restart begins again from the first screen.  Reboot restarts this computer.  Text console leaves the graphical screens."
    }
    PText {
        width: parent.width
        visible: !d.asking && (d.f.stderr || "").length > 0
        color: Theme.muted
        font.pixelSize: Theme.small
        text: "The last lines bko-rescue wrote:"
    }
    // The end of stderr is what matters (a panic's message): shown first,
    // the rest above it by arrows, PgUp, PgDn, Home, End or the mouse.
    Rectangle {
        visible: !d.asking && (d.f.stderr || "").length > 0
        width: parent.width
        height: Math.min(errText.implicitHeight + 2 * Theme.gap, Theme.px(260))
        radius: Theme.px(6)
        color: "#F9FAFB"
        border.width: errFlick.activeFocus ? Theme.ring : 1
        border.color: errFlick.activeFocus ? Theme.accent : Theme.border
        Flickable {
            id: errFlick
            objectName: "stderrView"
            anchors.fill: parent
            anchors.margins: Theme.gap
            clip: true
            contentWidth: width
            contentHeight: errText.implicitHeight
            readonly property real endY: Math.max(0, contentHeight - height)
            boundsBehavior: Flickable.StopAtBounds
            activeFocusOnTab: true
            onEndYChanged: contentY = endY
            Component.onCompleted: contentY = endY
            function by(dy) { contentY = Math.max(0, Math.min(endY, contentY + dy)) }
            Keys.onPressed: (e) => {
                const line = errText.font.pixelSize * 1.4, page = height - line
                if (e.key === Qt.Key_Up) by(-line)
                else if (e.key === Qt.Key_Down) by(line)
                else if (e.key === Qt.Key_PageUp) by(-page)
                else if (e.key === Qt.Key_PageDown) by(page)
                else if (e.key === Qt.Key_Home) contentY = 0
                else if (e.key === Qt.Key_End) contentY = endY
                else return
                e.accepted = true
            }
            PText {
                id: errText
                width: errFlick.width
                wrapMode: Text.WrapAnywhere
                font.family: Theme.mono
                font.pixelSize: Theme.small
                text: d.f.stderr || ""
            }
        }
    }
}

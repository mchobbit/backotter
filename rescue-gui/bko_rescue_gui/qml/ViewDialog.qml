import QtQuick
import QtQuick.Controls.Basic as C

// Lines that never wrap (the plan, the log): arrows, PgUp, PgDn, Home and
// End scroll; so does the mouse.
Frame {
    id: d
    scrollBody: false
    keyLine: "Arrows, PgUp, PgDn, Home, End: scroll | Tab: next | Enter: close"
    focusItem: view
    // Read once: each `msg.lines` would convert the whole list again.
    readonly property var lines: msg.lines || []
    readonly property int longest: {
        let n = 0
        for (let i = 0; i < lines.length; i++) n = Math.max(n, lines[i].length)
        return n
    }
    Item {
        id: view
        objectName: "view"
        width: parent.width
        height: Math.max(Theme.px(120), d.room)
        activeFocusOnTab: true
        FontMetrics { id: fm; font.family: Theme.mono; font.pixelSize: Theme.body }
        function by(dx, dy) {
            flick.contentX = Math.max(0, Math.min(flick.contentWidth - flick.width, flick.contentX + dx))
            flick.contentY = Math.max(0, Math.min(flick.contentHeight - flick.height, flick.contentY + dy))
        }
        Keys.onPressed: (e) => {
            // Whole rows, so that a page starts with a whole line.
            const line = flick.rowH, page = Math.max(1, Math.floor(flick.height / line) - 1) * line
            if (e.key === Qt.Key_Up) view.by(0, -line)
            else if (e.key === Qt.Key_Down) view.by(0, line)
            else if (e.key === Qt.Key_Left) view.by(-fm.advanceWidth("M") * 8, 0)
            else if (e.key === Qt.Key_Right) view.by(fm.advanceWidth("M") * 8, 0)
            else if (e.key === Qt.Key_PageUp) view.by(0, -page)
            else if (e.key === Qt.Key_PageDown) view.by(0, page)
            else if (e.key === Qt.Key_Home) { flick.contentX = 0; flick.contentY = 0 }
            else if (e.key === Qt.Key_End) flick.contentY = Math.max(0, flick.contentHeight - flick.height)
            else if (e.key === Qt.Key_Return || e.key === Qt.Key_Enter) { const b = d.findAct("ok"); if (b) d.press(b) }
            else return
            e.accepted = true
        }
        Rectangle {
            anchors.fill: parent
            radius: Theme.px(6)
            color: "#F9FAFB"
            border.width: view.activeFocus ? Theme.ring : 1
            border.color: view.activeFocus ? Theme.accent : Theme.border
        }
        // A ListView, not one Text: the log may be ~50k lines, and only
        // the rows on screen are made and drawn.  Its width is the
        // longest line's, measured once.
        ListView {
            id: flick
            objectName: "viewLines"
            anchors.fill: parent
            anchors.margins: Theme.gap
            clip: true
            model: d.lines
            readonly property real rowH: Math.ceil(fm.height)
            contentWidth: Math.max(width, d.longest * fm.advanceWidth("M") + Theme.gap)
            flickableDirection: Flickable.HorizontalAndVerticalFlick
            boundsBehavior: Flickable.StopAtBounds
            reuseItems: true
            C.ScrollBar.vertical: C.ScrollBar { policy: flick.contentHeight > flick.height + 1 ? C.ScrollBar.AlwaysOn : C.ScrollBar.AlwaysOff }
            // Room under the last line for the bar, which lies on the lines.
            footer: Item { width: 1; height: sideways.policy === C.ScrollBar.AlwaysOn ? sideways.height : 0 }
            C.ScrollBar.horizontal: C.ScrollBar { id: sideways; objectName: "viewSideways"; policy: flick.contentWidth > flick.width + 1 ? C.ScrollBar.AlwaysOn : C.ScrollBar.AlwaysOff }
            delegate: PText {
                required property string modelData
                width: flick.contentWidth
                height: flick.rowH
                wrapMode: Text.NoWrap
                font.family: Theme.mono
                text: modelData
            }
        }
    }
}

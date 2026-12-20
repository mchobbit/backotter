import QtQuick
import QtQuick.Controls.Basic as C

// Lines that never wrap (the plan, the log): arrows, PgUp, PgDn, Home and
// End scroll; so does the mouse.
Frame {
    id: d
    scrollBody: false
    keyLine: "Arrows, PgUp, PgDn, Home, End: scroll | Tab: next | Enter: close"
    focusItem: view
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
            const line = fm.height, page = flick.height - line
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
        Flickable {
            id: flick
            anchors.fill: parent
            anchors.margins: Theme.gap
            clip: true
            contentWidth: lines.implicitWidth
            contentHeight: lines.implicitHeight
            boundsBehavior: Flickable.StopAtBounds
            C.ScrollBar.vertical: C.ScrollBar { policy: flick.contentHeight > flick.height + 1 ? C.ScrollBar.AlwaysOn : C.ScrollBar.AlwaysOff }
            C.ScrollBar.horizontal: C.ScrollBar { policy: flick.contentWidth > flick.width + 1 ? C.ScrollBar.AlwaysOn : C.ScrollBar.AlwaysOff }
            PText {
                id: lines
                wrapMode: Text.NoWrap
                font.family: Theme.mono
                text: (d.msg.lines || []).join("\n")
            }
        }
    }
}

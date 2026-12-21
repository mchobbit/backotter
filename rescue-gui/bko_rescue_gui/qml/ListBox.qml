import QtQuick
import QtQuick.Controls.Basic

// A bordered list: rows are strings, or [tag, desc] pairs whose tags are
// lined up (a tag may hold newlines).  Arrows, PgUp, PgDn, Home and End
// move the focus row; Enter (or a double-click) is `activated`.  With
// `radio` the chosen row follows the focus and is marked.
Item {
    id: box
    property var rows: []
    property bool radio: false
    property int current: -1
    property var blockedRows: []
    property int maxRows: Theme.compact ? 6 : 9
    signal activated(int row)
    signal moved(int row)

    activeFocusOnTab: true
    width: parent ? parent.width : 0
    implicitHeight: Math.min(list.contentHeight, list.rowH * maxRows) + 2 * Theme.ring + 2
    height: implicitHeight

    FontMetrics { id: fm; font.family: Theme.mono; font.pixelSize: Theme.body }
    readonly property real charW: fm.advanceWidth("M")
    readonly property real tagW: {
        let n = 0
        for (let i = 0; i < rows.length; i++) {
            const r = rows[i]
            if (typeof r !== "string")
                for (const l of String(r[0]).split("\n")) n = Math.max(n, l.length)
        }
        return n * charW
    }

    function setCurrent(i) {
        if (rows.length === 0) return
        i = Math.max(0, Math.min(rows.length - 1, i))
        if (i === current) return
        current = i
        list.positionViewAtIndex(i, ListView.Contain)
        moved(i)
    }
    function pageRows() { return Math.max(1, Math.floor(list.height / list.rowH) - 1) }

    Keys.onPressed: (e) => {
        let to = null
        if (e.key === Qt.Key_Up) to = current < 0 ? 0 : current - 1
        else if (e.key === Qt.Key_Down) to = current < 0 ? 0 : current + 1
        else if (e.key === Qt.Key_PageUp) to = current - pageRows()
        else if (e.key === Qt.Key_PageDown) to = (current < 0 ? 0 : current) + pageRows()
        else if (e.key === Qt.Key_Home) to = 0
        else if (e.key === Qt.Key_End) to = rows.length - 1
        else if (e.key === Qt.Key_Return || e.key === Qt.Key_Enter) { box.activated(current); e.accepted = true; return }
        if (to !== null) { setCurrent(to); e.accepted = true }
    }

    Rectangle {
        anchors.fill: parent
        radius: Theme.px(6)
        color: Theme.card
        border.width: box.activeFocus ? Theme.ring : 1
        border.color: box.activeFocus ? Theme.accent : Theme.border
    }
    ListView {
        id: list
        property real rowH: fm.height + Theme.gap * 1.25
        anchors.fill: parent
        anchors.margins: Theme.ring + 1
        clip: true
        model: box.rows.length
        currentIndex: box.current
        boundsBehavior: Flickable.StopAtBounds
        keyNavigationEnabled: false
        ScrollBar.vertical: ScrollBar { policy: list.contentHeight > list.height + 1 ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff }
        delegate: Rectangle {
            id: rowItem
            required property int index
            readonly property var modelData: box.rows[index]
            readonly property bool isPair: typeof modelData !== "string"
            readonly property bool blocked: box.blockedRows.indexOf(index) >= 0
            readonly property bool isCurrent: index === box.current
            width: list.width
            height: Math.max(list.rowH, line.implicitHeight + Theme.gap)
            color: isCurrent ? Theme.chosen : (ma.containsMouse ? Theme.hover : "transparent")
            Rectangle {
                visible: rowItem.isCurrent && box.activeFocus
                width: Theme.px(3); height: parent.height
                color: Theme.accent
            }
            Row {
                id: line
                x: Theme.gap * 1.5
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.gap * 1.5
                Rectangle {
                    visible: box.radio
                    anchors.verticalCenter: parent.verticalCenter
                    width: Theme.px(14); height: width; radius: width / 2
                    color: Theme.card
                    border.width: rowItem.isCurrent ? Theme.px(4) : 1
                    border.color: rowItem.isCurrent ? Theme.accent : Theme.muted
                }
                PText {
                    visible: rowItem.isPair
                    width: box.tagW
                    wrapMode: Text.NoWrap
                    font.family: Theme.mono
                    text: rowItem.isPair ? rowItem.modelData[0] : ""
                }
                PText {
                    width: list.width - x - Theme.gap * 3
                    wrapMode: Text.WrapAnywhere
                    font.family: Theme.mono
                    color: rowItem.blocked ? Theme.muted : Theme.text
                    text: rowItem.isPair ? rowItem.modelData[1] : rowItem.modelData
                }
            }
            MouseArea {
                id: ma
                anchors.fill: parent
                hoverEnabled: true
                onClicked: { box.forceActiveFocus(Qt.MouseFocusReason); box.setCurrent(rowItem.index) }
                onDoubleClicked: { box.setCurrent(rowItem.index); box.activated(rowItem.index) }
            }
        }
    }
}

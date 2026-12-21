import QtQuick

// Rows whose Space cycles their choices (Advanced's filesystems); the
// first choice is what it was.  A click focuses a row; a click on the
// focused row cycles it.  The row's note shows under the list.
Frame {
    id: d
    property var rowsIn: msg.rows || []
    property var choice: rowsIn.map(r => r.start || 0)
    property int current: 0
    keyLine: "Arrows: row | Space: change | Tab: next | Enter: OK | Esc: back"
    payload: function () { return { choices: d.choice.slice() } }
    focusItem: box
    function cycle(i) {
        const n = (rowsIn[i].choices || []).length
        if (n < 2) return
        const c = d.choice.slice()
        c[i] = (c[i] + 1) % n
        d.choice = c
    }
    function stateOf(i) {
        const n = (rowsIn[i].choices || []).length
        if (n < 2) return d.msg.cant || ""
        return d.choice[i] === 0 ? (d.msg.as_was || "") : (d.msg.changed || "")
    }
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    Item {
        id: box
        objectName: "cycle"
        width: parent.width
        height: col.implicitHeight + 2 * Theme.gap
        activeFocusOnTab: true
        Keys.onPressed: (e) => {
            if (e.key === Qt.Key_Up) d.current = Math.max(0, d.current - 1)
            else if (e.key === Qt.Key_Down) d.current = Math.min(d.rowsIn.length - 1, d.current + 1)
            else if (e.key === Qt.Key_Space) d.cycle(d.current)
            else if (e.key === Qt.Key_Return || e.key === Qt.Key_Enter) d.ok()
            else return
            e.accepted = true
        }
        Rectangle {
            anchors.fill: parent
            radius: Theme.px(6)
            color: Theme.card
            border.width: box.activeFocus ? Theme.ring : 1
            border.color: box.activeFocus ? Theme.accent : Theme.border
        }
        Column {
            id: col
            x: Theme.ring + 1; y: Theme.gap
            width: parent.width - 2 * (Theme.ring + 1)
            Repeater {
                model: d.rowsIn
                Rectangle {
                    required property var modelData
                    required property int index
                    width: col.width
                    height: line.implicitHeight + Theme.gap
                    color: index === d.current ? Theme.chosen : "transparent"
                    Row {
                        id: line
                        x: Theme.gap * 1.5
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: Theme.gap * 2
                        PText {
                            wrapMode: Text.NoWrap
                            font.family: Theme.mono
                            text: modelData.label + ((modelData.choices || [])[d.choice[index]] || "")
                        }
                        PText {
                            wrapMode: Text.NoWrap
                            color: Theme.muted
                            font.pixelSize: Theme.small
                            anchors.verticalCenter: parent.verticalCenter
                            text: d.stateOf(index)
                        }
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: {
                            box.forceActiveFocus(Qt.MouseFocusReason)
                            if (d.current === index) d.cycle(index)
                            else d.current = index
                        }
                    }
                }
            }
        }
    }
    PText {
        width: parent.width
        visible: text.length > 0
        color: Theme.muted
        text: d.rowsIn.length ? (d.rowsIn[d.current].note || "") : ""
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

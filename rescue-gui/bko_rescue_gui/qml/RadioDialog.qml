import QtQuick

// Radio: the choice follows the focus.  A live one (the keyboard) tells
// bko-rescue each move; `try_it` is a field to try the choice in, whose
// text is thrown away.
Frame {
    id: d
    keyLine: "Arrows: choose | Tab: next | Enter: OK | Esc: back"
    payload: function () { return { pick: list.current >= 0 ? list.current : null } }
    focusItem: list
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    ListBox {
        id: list
        radio: true
        rows: d.msg.items || []
        current: (d.msg.chosen === null || d.msg.chosen === undefined) ? -1 : d.msg.chosen
        blockedRows: (d.msg.blocked || []).map(b => b[0])
        onActivated: d.ok()
        onMoved: (row) => bridge.moved(row)
    }
    // Why the row with the focus can't be chosen (bko-rescue refuses it
    // with the same words).
    PText {
        objectName: "blockedWhy"
        width: parent.width
        visible: text.length > 0
        color: Theme.danger
        text: {
            for (const b of (d.msg.blocked || [])) if (b[0] === list.current) return String(b[1])
            return ""
        }
    }
    Row {
        visible: d.msg.try_it !== null && d.msg.try_it !== undefined
        width: parent.width
        spacing: Theme.gap
        PText {
            anchors.verticalCenter: parent.verticalCenter
            wrapMode: Text.NoWrap
            text: d.msg.try_it || ""
        }
        BkoField { width: Theme.px(320); objectName: "tryIt" }
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

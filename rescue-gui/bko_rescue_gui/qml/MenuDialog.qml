import QtQuick

// Menu: Enter (or a double-click) on the list picks the row with the focus.
Frame {
    id: d
    keyLine: "Arrows: move | Enter: choose | Tab: next | Esc: back"
    payload: function () { return { pick: list.current } }
    focusItem: list
    focusButton: (msg.focus_button === null || msg.focus_button === undefined) ? -1 : msg.focus_button
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    ListBox {
        id: list
        rows: d.msg.items || []
        current: d.msg.start || 0
        onActivated: d.ok()
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

import QtQuick

// Choose: a radio list and a field to type instead.  OK answers what was
// typed when the field holds something and the focus isn't on the list,
// else the row chosen.
Frame {
    id: d
    keyLine: "Arrows: choose | Tab: next | Enter: OK | Esc: back"
    function pickOf() { return list.current >= 0 ? list.current : null }
    payload: function () {
        return (field.text.length > 0 && !list.activeFocus) ? { typed: field.text } : { pick: pickOf() }
    }
    focusItem: msg.focus_field ? field : list
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    ListBox {
        id: list
        radio: true
        rows: d.msg.items || []
        current: (d.msg.chosen === null || d.msg.chosen === undefined) ? -1 : d.msg.chosen
        onActivated: { bridge.answer("ok", { pick: d.pickOf() }); d.sent() }
    }
    Paragraphs { width: parent.width; text: d.msg.between || "" }
    BkoField {
        id: field
        objectName: "field"
        width: parent.width
        text: d.msg.value || ""
        maximumLength: 256
        onAccepted: d.ok()
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

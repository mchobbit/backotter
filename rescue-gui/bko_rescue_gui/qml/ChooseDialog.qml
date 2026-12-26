import QtQuick

// Choose: a radio list and a field to type instead.  OK answers what was
// typed when the field holds something and was the last of the two to
// have the focus (a click on OK takes the focus from both), else the row
// chosen.  The row goes along either way: bko-rescue takes it when what
// was typed is blank, as the TUI does.
Frame {
    id: d
    keyLine: "Arrows: choose | Tab: next | Enter: OK | Esc: back"
    property string lastPart: msg.focus_field ? "field" : "list"
    function pickOf() { return list.current >= 0 ? list.current : null }
    payload: function () {
        const p = { pick: pickOf() }
        if (lastPart === "field" && field.text.length > 0) p.typed = field.text
        return p
    }
    focusItem: msg.focus_field ? field : list
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    ListBox {
        id: list
        objectName: "chooseList"
        radio: true
        rows: d.msg.items || []
        current: (d.msg.chosen === null || d.msg.chosen === undefined) ? -1 : d.msg.chosen
        onActiveFocusChanged: if (activeFocus) d.lastPart = "list"
        onActivated: { bridge.answer("ok", { pick: d.pickOf() }); d.sent() }
    }
    Paragraphs { width: parent.width; text: d.msg.between || "" }
    BkoField {
        id: field
        objectName: "field"
        width: parent.width
        text: d.msg.value || ""
        maximumLength: 256
        onActiveFocusChanged: if (activeFocus) d.lastPart = "field"
        onAccepted: d.ok()
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

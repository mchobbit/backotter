import QtQuick

// A password: the field shows dots, and is cleared once the answer is
// sent.  The secret goes from the field to the pipe; nothing keeps it.
Frame {
    id: d
    payload: function () { return { secret: field.text } }
    focusItem: field
    onSent: field.clear()
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    BkoField {
        id: field
        objectName: "field"
        secret: true
        width: parent.width
        onAccepted: d.ok()
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

import QtQuick

// One line of text, the whole row or a short field after its words.
Frame {
    id: d
    payload: function () { return { text: field.text } }
    focusItem: field
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    Row {
        width: parent.width
        spacing: Theme.gap
        PText {
            id: label
            visible: !!d.msg.label
            anchors.verticalCenter: parent.verticalCenter
            wrapMode: Text.NoWrap
            text: d.msg.label ? d.msg.label[0] : ""
        }
        BkoField {
            id: field
            objectName: "field"
            cells: d.msg.label ? d.msg.label[1] : 0
            width: d.msg.label ? implicitWidth : parent.width
            text: d.msg.value || ""
            maximumLength: d.msg.max || 256
            onAccepted: d.ok()
        }
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

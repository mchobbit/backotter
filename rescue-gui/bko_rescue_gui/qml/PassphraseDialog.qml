import QtQuick

// A password field per label; Enter moves to the next, on the last one it
// is OK.  Every field is cleared once the answer is sent.
Frame {
    id: d
    property var labels: msg.labels || []
    payload: function () {
        const s = []
        for (let i = 0; i < rep.count; i++) s.push(rep.itemAt(i).field.text)
        return { secrets: s }
    }
    focusItem: rep.count > 0 && rep.itemAt(0) ? rep.itemAt(0).field : null
    onSent: { for (let i = 0; i < rep.count; i++) rep.itemAt(i).field.clear() }
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    Column {
        width: parent.width
        spacing: Theme.gap
        Repeater {
            id: rep
            model: d.labels
            Column {
                required property var modelData
                required property int index
                property alias field: f
                width: parent.width
                spacing: Theme.px(4)
                PText { width: parent.width; text: modelData }
                BkoField {
                    id: f
                    objectName: "pass" + index
                    secret: true
                    width: parent.width
                    onAccepted: {
                        if (index + 1 < rep.count) rep.itemAt(index + 1).field.forceActiveFocus(Qt.TabFocusReason)
                        else d.ok()
                    }
                }
            }
        }
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

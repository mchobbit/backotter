import QtQuick

// Review: each disk to be erased with a field for its serial's last six,
// ticked once it matches (display-only; bko-rescue checks).  Every answer
// carries what was typed, so Commands and Back keep it.
Frame {
    id: d
    keyLine: "Type the serials | Tab: next | Enter on a button: press | Esc: back"
    payload: function () {
        const t = []
        for (let i = 0; i < rep.count; i++) t.push(rep.itemAt(i).field.text)
        return { typed: t }
    }
    focusItem: rep.count > 0 && rep.itemAt(0) ? rep.itemAt(0).field : null
    // The rows' text in one column, so the fields line up.
    FontMetrics { id: fm; font.family: Theme.mono; font.pixelSize: Theme.body }
    readonly property real textW: {
        let n = 0
        for (const r of (msg.rows || [])) n = Math.max(n, String(r.text || "").length)
        return Math.ceil(n * fm.advanceWidth("M"))
    }
    Paragraphs { width: parent.width; text: d.msg.text || "" }
    Rectangle {
        width: parent.width
        height: rows.implicitHeight + 2 * Theme.gap
        radius: Theme.px(6)
        color: Theme.card
        border.width: 1
        border.color: Theme.border
        Column {
            id: rows
            x: Theme.gap * 1.5; y: Theme.gap
            width: parent.width - 3 * Theme.gap
            spacing: Theme.gap
            Repeater {
                id: rep
                model: d.msg.rows || []
                Row {
                    required property var modelData
                    required property int index
                    property alias field: f
                    readonly property bool ok: bridge.matches(f.text, modelData.expect || "")
                    spacing: Theme.gap * 1.5
                    PText {
                        anchors.verticalCenter: parent.verticalCenter
                        width: Math.min(d.textW, rows.width - f.width - Theme.px(20) - 3 * Theme.gap)
                        wrapMode: Text.NoWrap
                        elide: Text.ElideRight
                        font.family: Theme.mono
                        color: Theme.danger
                        text: modelData.text
                    }
                    BkoField {
                        id: f
                        objectName: "serial" + index
                        cells: modelData.width || 6
                        maximumLength: 64
                        text: (d.msg.typed || [])[index] || ""
                        onAccepted: {
                            if (index + 1 < rep.count) rep.itemAt(index + 1).field.forceActiveFocus(Qt.TabFocusReason)
                            else f.nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
                        }
                    }
                    PText {
                        anchors.verticalCenter: parent.verticalCenter
                        width: Theme.px(20)
                        color: Theme.matched
                        font.weight: Font.Bold
                        text: parent.ok ? "\u2713" : ""
                    }
                }
            }
        }
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
    Notice {
        text: d.msg.blocked || ""
    }
}

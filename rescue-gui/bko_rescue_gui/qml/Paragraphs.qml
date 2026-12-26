import QtQuick

// A dialog's text: paragraphs split at blank lines, each in the sans or,
// when lined up with spaces, the monospace (ui.md, open question 2).
Column {
    id: root
    property string text: ""
    property color color: Theme.text
    spacing: Theme.gap
    visible: text.length > 0
    Repeater {
        model: root.text.length ? root.text.split(/\n[ \t]*\n/) : []
        PText {
            width: root.width
            text: modelData
            color: root.color
            font.family: bridge.isMono(modelData) ? Theme.mono : Theme.sans
        }
    }
}

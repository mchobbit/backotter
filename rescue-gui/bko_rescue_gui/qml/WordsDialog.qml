import QtQuick

// The recovery key's words: four rows of three numbered fields, in clear,
// letters only.  After `unique` letters the completion shows on the line
// under them and Space takes it (display-only help: bko-rescue completes
// and checks again).
Frame {
    id: d
    property var wordList: msg.list || []
    property int count: msg.count || 12
    property int unique: msg.unique || 4
    property int wordMax: msg.word_max || 8
    property int focusWord: -1
    keyLine: "Tab: next | Space: take the completion | Enter: OK | Esc: back"
    payload: function () {
        const s = []
        for (let i = 0; i < rep.count; i++) s.push(rep.itemAt(i).field.text.toLowerCase())
        return { secrets: s }
    }
    focusItem: rep.count > 0 && rep.itemAt(0) ? rep.itemAt(0).field : null

    function completion(t) {
        t = t.toLowerCase()
        if (t.length < unique) return null
        let found = null
        for (const w of wordList) {
            if (w.startsWith(t)) {
                if (found !== null) return null
                found = w
            }
        }
        return found === null ? "" : found
    }
    function lineFor(i) {
        if (i < 0 || i >= rep.count || !rep.itemAt(i)) return ""
        const t = rep.itemAt(i).field.text.toLowerCase()
        const c = completion(t)
        if (c === null) return ""
        if (c === "") return "Word " + (i + 1) + " isn't one of the recovery words."
        if (c === t) return ""
        return "Word " + (i + 1) + ": " + t + " -> " + c + ".  Space takes it."
    }

    Paragraphs { width: parent.width; text: d.msg.text || "" }
    Grid {
        id: grid
        columns: 3
        columnSpacing: Theme.gap * 3
        rowSpacing: Theme.gap
        Repeater {
            id: rep
            model: d.count
            Row {
                required property int index
                property alias field: f
                spacing: Theme.gap
                PText {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Theme.px(26)
                    horizontalAlignment: Text.AlignRight
                    wrapMode: Text.NoWrap
                    color: Theme.muted
                    text: String(index + 1)
                }
                BkoField {
                    id: f
                    objectName: "word" + index
                    cells: d.wordMax
                    maximumLength: d.wordMax
                    // In clear: no mouse selection, so no copy of a word.
                    selectByMouse: false
                    validator: RegularExpressionValidator { regularExpression: /[A-Za-z]*/ }
                    onActiveFocusChanged: if (activeFocus) d.focusWord = index
                    onTextEdited: if (text !== text.toLowerCase()) text = text.toLowerCase()
                    onAccepted: d.ok()
                    Keys.onSpacePressed: (e) => {
                        const c = d.completion(text)
                        if (c) text = c
                        if (index + 1 < rep.count) rep.itemAt(index + 1).field.forceActiveFocus(Qt.TabFocusReason)
                        e.accepted = true
                    }
                }
            }
        }
    }
    PText {
        id: compLine
        objectName: "completion"
        width: parent.width
        color: Theme.muted
        text: d.focusWord >= 0 && rep.itemAt(d.focusWord) ? (rep.itemAt(d.focusWord).field.text, d.lineFor(d.focusWord)) : ""
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

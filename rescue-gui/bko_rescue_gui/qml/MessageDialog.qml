import QtQuick

// Text and its buttons; the focus starts on `focus` (a fix is never the
// default).  With `esc_back` Esc answers Back with no Back drawn.
Frame {
    id: d
    keyLine: "Tab: next | Enter: press" + ((msg.esc_back || findAct("back")) ? " | Esc: back" : "")
    focusButton: msg.focus || 0
    escapeHook: function () {
        if (msg.esc_back) { d.back(); return true }
        return false
    }
    Paragraphs { width: parent.width; text: d.msg.text || "" }
}

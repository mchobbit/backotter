import QtQuick

// Yes or no, then any more buttons.  The focus starts on No with
// `no_first`; Esc is No with `esc_no`, else Back where there is one.
Frame {
    id: d
    keyLine: "Tab: next | Enter: press | Esc: " + (msg.esc_no ? "no" : "back")
    buttons: [
        { label: msg.yes || "Yes", key: null, act: msg.no_first ? "yes-plain" : "yes" },
        { label: msg.no || "No", key: null, act: msg.no_first ? "no-first" : "no-plain" }
    ].concat(msg.buttons || [])
    focusButton: msg.no_first ? 1 : 0
    pressHook: function (b) {
        if (b.act.indexOf("yes") === 0 || b.act.indexOf("no") === 0) {
            bridge.answer("ok", { yes: b.act.indexOf("yes") === 0 })
            return true
        }
        return false
    }
    escapeHook: function () {
        if (msg.esc_no) { bridge.answer("ok", { yes: false }); return true }
        return false
    }
    Paragraphs { width: parent.width; text: d.msg.text || "" }
}

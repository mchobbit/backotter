import QtQuick

// A gauge under some text, ticked by bko-rescue.  Nothing has the focus at
// first, so Enter does nothing until Tab reaches a button; the letters
// work.  `hidden` buttons (Restore's l for the log) are drawn small under
// the gauge: with a mouse, a key that isn't drawn can't be found.
Frame {
    id: d
    property var prog: bridge.progress
    keyLine: {
        let s = "Tab: buttons"
        for (const b of (msg.hidden || []).concat(msg.buttons || []))
            if (b.key) s += " | " + b.key + ": " + b.label.toLowerCase()
        return s
    }
    Paragraphs { width: parent.width; text: d.prog.text || "" }
    Rectangle {
        objectName: "gauge"
        visible: d.prog.pct >= 0
        width: parent.width
        height: Theme.px(10)
        radius: height / 2
        color: "#E5E7EB"
        Rectangle {
            width: parent.width * Math.max(0, Math.min(100, d.prog.pct)) / 100
            height: parent.height
            radius: parent.radius
            color: Theme.accent
            Behavior on width { NumberAnimation { duration: 150 } }
        }
    }
    PText {
        objectName: "tickLine"
        width: parent.width
        visible: text.length > 0
        color: Theme.muted
        font.family: Theme.mono
        text: d.prog.line || ""
    }
    // Once bko-rescue said done, a press would answer a dialog that has
    // ended: the buttons and letters rest until the next dialog.
    enabled: !d.prog.done
    ButtonRow {
        visible: (d.msg.hidden || []).length > 0
        width: parent.width
        buttons: d.msg.hidden || []
        compactSize: true
        onPressed: (b) => d.press(b)
    }
    Paragraphs { width: parent.width; text: d.msg.after || "" }
}

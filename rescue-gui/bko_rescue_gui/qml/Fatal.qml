import QtQuick

// bko-rescue has ended (or said something this GUI doesn't understand):
// what happened in words, the last lines of its stderr, and Restart,
// Reboot or Text console.
Frame {
    id: d
    property var f: bridge.fatal
    title: f.ended ? (f.code === 0 && !f.fault ? "bko-rescue has finished" : "bko-rescue has stopped")
                   : "Stopping bko-rescue"
    keyLine: "Tab: next | Enter: press | r: restart | b: reboot | t: text console"
    buttons: [
        { label: "Restart", key: "r", act: "restart" },
        { label: "Reboot", key: "b", act: "reboot" },
        { label: "Text console", key: "t", act: "console" }
    ]
    focusButton: 0
    pressHook: function (b) {
        if (b.act === "restart") bridge.restart()
        else if (b.act === "reboot") bridge.reboot()
        else bridge.textConsole()
        return true
    }
    Notice { text: d.f.fault || "" }
    PText {
        width: parent.width
        objectName: "endWords"
        text: d.f.ended ? "bko-rescue " + d.f.words + "." : "Waiting for bko-rescue to end."
    }
    PText {
        width: parent.width
        visible: d.f.ended === true
        color: Theme.muted
        text: "Restart begins again from the first screen.  Reboot restarts this computer.  Text console leaves the graphical screens."
    }
    PText {
        width: parent.width
        visible: (d.f.stderr || "").length > 0
        color: Theme.muted
        font.pixelSize: Theme.small
        text: "The last lines bko-rescue wrote:"
    }
    Rectangle {
        visible: (d.f.stderr || "").length > 0
        width: parent.width
        height: Math.min(errText.implicitHeight + 2 * Theme.gap, Theme.px(260))
        radius: Theme.px(6)
        color: "#F9FAFB"
        border.width: 1
        border.color: Theme.border
        clip: true
        PText {
            id: errText
            x: Theme.gap; y: Theme.gap
            width: parent.width - 2 * Theme.gap
            wrapMode: Text.WrapAnywhere
            font.family: Theme.mono
            font.pixelSize: Theme.small
            text: d.f.stderr || ""
        }
    }
}

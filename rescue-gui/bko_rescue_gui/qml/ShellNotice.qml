import QtQuick

// The app asked for a shell, which the graphical screens don't have.
Frame {
    id: d
    title: "No shell here"
    keyLine: "Tab: next | Enter: press | Esc: back"
    buttons: [
        { label: "Text console", key: "t", act: "console" },
        { label: "Back", key: null, act: "back" }
    ]
    focusButton: 1
    pressHook: function (b) {
        if (b.act === "console") bridge.textConsole()
        else bridge.shellBack()
        return true
    }
    PText {
        width: parent.width
        text: "The shell isn't in the graphical screens.  Text console opens one; Back returns here."
    }
}

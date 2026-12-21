import QtQuick

// Why the last answer didn't go on: dark red on light red.
Rectangle {
    id: n
    property string text: ""
    property color fg: Theme.danger
    property color bg: Theme.dangerBg
    visible: text.length > 0
    width: parent ? parent.width : 0
    height: visible ? t.implicitHeight + 2 * Theme.gap : 0
    radius: Theme.px(6)
    color: bg
    PText {
        id: t
        x: Theme.gap * 1.5
        y: Theme.gap
        width: n.width - 3 * Theme.gap
        text: n.text
        color: n.fg
    }
}

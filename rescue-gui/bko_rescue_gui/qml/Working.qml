import QtQuick

// Laid over the screen while bko-rescue works between an answer and its
// next dialog (after 400 ms), and while it starts.
Rectangle {
    id: w
    property string text: "Working\u2026"
    color: "#CCF3F4F6"
    Rectangle {
        anchors.centerIn: parent
        width: label.implicitWidth + 2 * Theme.pad
        height: label.implicitHeight + 2 * Theme.pad
        radius: Theme.radius
        color: Theme.card
        border.width: 1
        border.color: Theme.border
        PText {
            id: label
            anchors.centerIn: parent
            wrapMode: Text.NoWrap
            font.pixelSize: Theme.title
            color: Theme.muted
            text: w.text
        }
    }
    MouseArea { anchors.fill: parent; hoverEnabled: true }
}

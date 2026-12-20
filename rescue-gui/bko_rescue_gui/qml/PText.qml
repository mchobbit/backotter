import QtQuick

// Every text the skin draws: PlainText always, so a disk label's "<b>"
// is never read as markup (QML's AutoText would).
Text {
    textFormat: Text.PlainText
    color: Theme.text
    font.family: Theme.sans
    font.pixelSize: Theme.body
    wrapMode: Text.Wrap
}

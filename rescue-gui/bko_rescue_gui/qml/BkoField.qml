import QtQuick
import QtQuick.Controls.Basic

// A one-line text field.  `cells` sets its width in monospace characters
// (0: as wide as it is put).
TextField {
    id: f
    property int cells: 0
    property bool secret: false
    FontMetrics { id: fm; font: f.font }
    font.family: Theme.mono
    font.pixelSize: Theme.body
    color: Theme.text
    selectByMouse: true
    activeFocusOnTab: true
    padding: Theme.compact ? 4 : Theme.px(6)
    leftPadding: Theme.px(8)
    rightPadding: Theme.px(8)
    implicitWidth: cells > 0 ? Math.ceil(fm.advanceWidth("M") * (cells + 1)) + leftPadding + rightPadding : Theme.px(200)
    echoMode: secret ? TextInput.Password : TextInput.Normal
    inputMethodHints: secret ? (Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase | Qt.ImhHiddenText)
                             : (Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase)
    background: Rectangle {
        implicitHeight: Theme.compact ? 26 : Theme.px(34)
        radius: Theme.px(6)
        color: Theme.card
        border.width: f.activeFocus ? Theme.ring : 1
        border.color: f.activeFocus ? Theme.accent : Theme.border
    }
}

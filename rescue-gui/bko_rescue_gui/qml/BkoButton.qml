import QtQuick
import QtQuick.Controls.Basic

// A button: the `ok` one filled with the accent, the others outlined; a
// 2 px accent ring when it has the focus; its letter shown after it.
Button {
    id: b
    property var spec: ({})
    property bool primary: spec.primary === true || spec.act === "ok" || spec.act === "yes" || spec.act === "no-first" || spec.act === "restart"
    property bool compactSize: false
    text: spec.label || ""
    activeFocusOnTab: true
    focusPolicy: Qt.StrongFocus
    topPadding: compactSize ? Theme.px(3) : (Theme.compact ? 6 : Theme.px(9))
    bottomPadding: topPadding
    leftPadding: compactSize ? Theme.px(8) : (Theme.compact ? 12 : Theme.px(18))
    rightPadding: leftPadding
    Keys.onReturnPressed: b.clicked()
    Keys.onEnterPressed: b.clicked()
    contentItem: Row {
        spacing: Theme.px(6)
        PText {
            text: b.text
            wrapMode: Text.NoWrap
            color: b.primary ? "#FFFFFF" : (b.compactSize ? Theme.accent : Theme.text)
            font.weight: Font.DemiBold
            font.pixelSize: b.compactSize ? Theme.small : Theme.body
        }
        PText {
            visible: !!b.spec.key
            anchors.verticalCenter: parent.verticalCenter
            text: b.spec.key || ""
            wrapMode: Text.NoWrap
            // White on the accent (#DBEAFE was about 4.25:1 at 13 px).
            color: b.primary ? "#FFFFFF" : Theme.muted
            font.family: Theme.mono
            font.pixelSize: Theme.small
        }
    }
    background: Rectangle {
        implicitHeight: b.compactSize ? Theme.px(26) : (Theme.compact ? 30 : Theme.px(38))
        radius: Theme.px(6)
        color: b.primary ? (b.down ? Theme.accentDown : Theme.accent)
                         : (b.compactSize ? "transparent" : (b.down ? Theme.chosen : (b.hovered ? Theme.hover : Theme.card)))
        border.width: b.primary || b.compactSize ? 0 : 1
        border.color: Theme.border
        opacity: b.enabled ? 1 : 0.5
        Rectangle {
            anchors.fill: parent
            anchors.margins: -Theme.ring - 1
            radius: parent.radius + Theme.ring + 1
            color: "transparent"
            border.width: Theme.ring
            border.color: Theme.accent
            visible: b.activeFocus
        }
    }
}

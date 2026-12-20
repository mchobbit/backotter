import QtQuick
import QtQuick.Controls.Basic

// Every dialog's card: the title, the body (a dialog's own items, which
// scroll when they don't fit), the notice, the buttons.  Handles Esc and
// the buttons' letters; a dialog sets `payload` (what OK carries),
// `focusItem` or `focusButton`, and `keyLine`.
FocusScope {
    id: frame
    property var msg: ({})
    property var chrome: msg.chrome || ({})
    property string title: chrome.title || ""
    property var buttons: msg.buttons || []
    property var hidden: msg.hidden || []
    property string notice: bridge.notice !== "" ? bridge.notice : (msg.notice || "")
    property string keyLine: "Tab: next | Enter: OK" + (findAct("back") ? " | Esc: back" : "")
    property var payload: function () { return ({}) }
    property var escapeHook: null      // function() -> true when it handled Esc
    property var pressHook: null   // function(button) -> true when it handled it
    property Item focusItem: null
    property int focusButton: -1
    property bool scrollBody: true
    property bool compactButtons: false
    readonly property real room: card.maxH - chromeH
    default property alias content: body.data
    signal sent()

    // Every answer goes through here, so Review's carry `typed` and a
    // secret is read from its field only for OK.
    function press(b) {
        if (pressHook && pressHook(b)) return
        if (b.act === "yes" || b.act === "no") {
            bridge.answer("ok", { yes: b.act === "yes" })
        } else {
            const p = (b.act === "ok" || msg.type === "review") ? payload() : ({})
            bridge.press(b, p)
        }
        sent()
    }
    function ok() { bridge.answer("ok", payload()); sent() }
    function back() { bridge.answer("back", msg.type === "review" ? payload() : ({})); sent() }
    function findAct(act) {
        for (const b of buttons) if (b.act === act) return b
        return null
    }
    function doEscape() {
        if (escapeHook && escapeHook()) return
        const b = findAct("back")
        if (b) press(b)
    }
    function startFocus() {
        if (focusButton >= 0 && buttonRow.focusButton(focusButton)) return
        if (focusItem) focusItem.forceActiveFocus(Qt.TabFocusReason)
        else frame.forceActiveFocus()
    }
    Component.onCompleted: Qt.callLater(startFocus)

    Keys.onPressed: (e) => {
        if (e.key === Qt.Key_Escape) { doEscape(); e.accepted = true; return }
        if (e.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) return
        const t = e.text.toLowerCase()
        if (t.length === 1 && t >= "a" && t <= "z") {
            for (const b of buttons.concat(hidden))
                if (b.key === t) { press(b); e.accepted = true; return }
        }
    }

    // Keep the focused item in view when Tab moves into the scrolled part.
    Connections {
        target: frame.Window.window
        function onActiveFocusItemChanged() {
            const it = frame.Window.activeFocusItem
            if (!it || !frame.scrollBody || !flick.interactive) return
            let p = it
            while (p && p !== body) p = p.parent
            if (!p) return
            const y = it.mapToItem(body, 0, 0).y
            if (y < flick.contentY) flick.contentY = Math.max(0, y - Theme.gap)
            else if (y + it.height > flick.contentY + flick.height)
                flick.contentY = Math.min(flick.contentHeight - flick.height, y + it.height - flick.height + Theme.gap)
        }
    }

    readonly property real chromeH: 2 * Theme.pad + titleText.implicitHeight + Theme.gap * 2
                                   + (noticeBox.visible ? noticeBox.height + Theme.gap * 2 : 0)
                                   + Theme.gap * 2 + buttonRow.height
    readonly property real natural: chromeH + body.implicitHeight

    Rectangle {
        id: card
        readonly property real maxH: frame.height - 2 * Theme.margin
        anchors.centerIn: parent
        width: Math.min(frame.width - 2 * Theme.margin, Theme.cardMax)
        height: Math.min(maxH, frame.natural)
        color: Theme.card
        radius: Theme.radius
        border.width: 1
        border.color: Theme.border

        PText {
            id: titleText
            x: Theme.pad; y: Theme.pad
            width: card.width - 2 * Theme.pad
            text: frame.title
            font.pixelSize: Theme.title
            font.weight: Font.DemiBold
        }
        Flickable {
            id: flick
            anchors.top: titleText.bottom
            anchors.topMargin: Theme.gap * 2
            anchors.bottom: noticeBox.visible ? noticeBox.top : buttonRow.top
            anchors.bottomMargin: Theme.gap * 2
            x: Theme.pad
            width: card.width - 2 * Theme.pad
            contentWidth: width
            contentHeight: body.implicitHeight
            clip: interactive
            interactive: frame.scrollBody && contentHeight > height + 1
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar { visible: flick.interactive }
            Column {
                id: body
                width: flick.width - (flick.interactive ? Theme.gap * 2 : 0)
                spacing: Theme.gap * 1.5
            }
        }
        Notice {
            id: noticeBox
            anchors.bottom: buttonRow.top
            anchors.bottomMargin: Theme.gap * 2
            x: Theme.pad
            width: card.width - 2 * Theme.pad
            text: frame.notice
        }
        ButtonRow {
            id: buttonRow
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.pad
            x: Theme.pad
            width: card.width - 2 * Theme.pad
            buttons: frame.buttons
            compactSize: frame.compactButtons
            onPressed: (b) => frame.press(b)
        }
    }
}

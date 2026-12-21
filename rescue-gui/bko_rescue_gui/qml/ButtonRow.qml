import QtQuick

// The buttons, right-aligned in the struct's order; a row that can't fit
// wraps.
Item {
    id: row
    property var buttons: []
    property bool compactSize: false
    signal pressed(var button)
    property real natural: 0
    implicitHeight: flow.implicitHeight
    height: implicitHeight
    function recalc() {
        let w = 0
        for (let i = 0; i < rep.count; i++) {
            const it = rep.itemAt(i)
            if (it) w += it.implicitWidth
        }
        natural = w + Math.max(0, rep.count - 1) * flow.spacing
    }
    function focusButton(i) {
        const it = rep.itemAt(i)
        if (it) it.forceActiveFocus(Qt.TabFocusReason)
        return !!it
    }
    Flow {
        id: flow
        anchors.right: parent.right
        width: Math.min(row.width, row.natural + 1)
        spacing: Theme.gap * 1.5
        Repeater {
            id: rep
            model: row.buttons
            onItemAdded: (index, item) => { item.implicitWidthChanged.connect(row.recalc); row.recalc() }
            onItemRemoved: row.recalc()
            BkoButton {
                spec: modelData
                objectName: "button:" + (modelData.act || "")
                compactSize: row.compactSize
                onClicked: row.pressed(modelData)
            }
        }
    }
}

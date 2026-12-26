import QtQuick
import QtQuick.Window
import QtQuick.Controls.Basic

// The window: the top bar, the dry run's ribbon, the dialog bko-rescue
// sent (or the shell notice, or the end screen), the key line.
ApplicationWindow {
    id: win
    width: 1024
    height: 768
    visible: false
    color: Theme.window
    title: "BackOtter rescue"
    onHeightChanged: Theme.winHeight = height
    Component.onCompleted: { Theme.winHeight = height; win.load() }
    onClosing: (close) => { close.accepted = false; bridge.close() }

    // Set by load(): each read of bridge.dialog converts the whole message
    // again (a view's may be megabytes), so it is read once there.
    property var chrome: ({})
    property string loadedFor: ""

    readonly property var files: ({
        menu: "MenuDialog.qml", radio: "RadioDialog.qml", choose: "ChooseDialog.qml",
        input: "InputDialog.qml", password: "PasswordDialog.qml", words: "WordsDialog.qml",
        passphrase: "PassphraseDialog.qml", question: "QuestionDialog.qml",
        message: "MessageDialog.qml", view: "ViewDialog.qml", progress: "ProgressDialog.qml",
        review: "ReviewDialog.qml", cycle: "CycleDialog.qml"
    })

    function load() {
        const v = bridge.view
        let key = v, file = "", props = ({}), dlg = null
        if (v === "dialog") {
            dlg = bridge.dialog
            key = "dialog:" + dlg.id
            file = files[dlg.type] || ""
            props = { msg: dlg }
        } else if (v === "shell") {
            file = "ShellNotice.qml"
        } else if (v === "fatal") {
            file = "Fatal.qml"
        }
        chrome = (dlg && dlg.chrome) ? dlg.chrome : ({})
        if (key === loadedFor) return
        loadedFor = key
        loader.source = ""
        if (file !== "") loader.setSource(file, props)
        loader.forceActiveFocus()
    }
    Connections {
        target: bridge
        function onViewChanged() { win.load() }
        function onDialogChanged() { win.load() }
    }

    header: Column {
        width: win.width
        Rectangle {
            width: parent.width
            height: Theme.bar
            color: Theme.topBar
            PText {
                anchors.verticalCenter: parent.verticalCenter
                x: Theme.margin
                wrapMode: Text.NoWrap
                color: "#FFFFFF"
                font.weight: Font.DemiBold
                text: "BackOtter rescue"
            }
            PText {
                anchors.verticalCenter: parent.verticalCenter
                anchors.right: parent.right
                anchors.rightMargin: Theme.margin
                wrapMode: Text.NoWrap
                color: "#E5E7EB"
                text: win.chrome.screen || ""
            }
        }
        Rectangle {
            objectName: "ribbon"
            visible: (win.chrome.banner || "").length > 0
            width: parent.width
            height: visible ? ribbonText.implicitHeight + Theme.gap * 1.5 : 0
            color: Theme.ribbonBg
            border.width: 1
            border.color: "#FCD34D"
            PText {
                id: ribbonText
                anchors.centerIn: parent
                wrapMode: Text.NoWrap
                color: Theme.ribbon
                font.weight: Font.DemiBold
                text: win.chrome.banner || ""
            }
        }
    }

    Loader {
        id: loader
        objectName: "loader"
        anchors.fill: parent
        focus: true
        enabled: !bridge.busy
        opacity: bridge.busy ? 0.6 : 1
    }

    Working {
        anchors.fill: parent
        visible: bridge.working || bridge.view === "starting"
        text: bridge.view === "starting" ? "Starting\u2026" : "Working\u2026"
    }

    footer: Rectangle {
        width: win.width
        height: keys.implicitHeight + Theme.gap * 1.5
        color: Theme.window
        PText {
            id: keys
            objectName: "keyLine"
            anchors.verticalCenter: parent.verticalCenter
            x: Theme.margin
            width: parent.width - 2 * Theme.margin
            wrapMode: Text.NoWrap
            elide: Text.ElideRight
            color: Theme.muted
            font.pixelSize: Theme.small
            text: win.chrome.keys ? win.chrome.keys : (loader.item && loader.item.keyLine !== undefined ? loader.item.keyLine : "")
        }
    }
}

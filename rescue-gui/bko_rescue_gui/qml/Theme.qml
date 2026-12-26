pragma Singleton
import QtQuick

// The look (docs/design/ui.md, "The look"): flat, light, an 8 px grid.
// Designed at 1024x768; compact at 800x600; scaled up to 3x past 768 rows.
QtObject {
    property real winHeight: 768
    readonly property bool compact: winHeight < 700
    readonly property real s: Math.min(3, Math.max(1, winHeight / 768))
    function px(v) { return Math.round(v * s) }

    readonly property color window: "#F3F4F6"
    readonly property color card: "#FFFFFF"
    readonly property color border: "#D1D5DB"
    readonly property color topBar: "#1F2937"
    readonly property color text: "#111827"
    readonly property color muted: "#4B5563"
    readonly property color accent: "#2563EB"
    readonly property color accentDown: "#1D4ED8"
    readonly property color chosen: "#DBEAFE"
    readonly property color hover: "#F9FAFB"
    readonly property color danger: "#B91C1C"
    readonly property color dangerBg: "#FEE2E2"
    readonly property color ribbon: "#92400E"
    readonly property color ribbonBg: "#FEF3C7"
    readonly property color matched: "#15803D"

    readonly property string sans: "Noto Sans"
    readonly property string mono: "Noto Sans Mono"

    readonly property int body: compact ? 13 : px(15)
    readonly property int small: compact ? 11 : px(13)
    readonly property int title: compact ? 18 : px(22)
    readonly property int gap: compact ? 6 : px(8)
    readonly property int pad: compact ? 16 : px(24)
    readonly property int margin: compact ? 16 : px(32)
    readonly property int radius: px(8)
    readonly property int cardMax: px(960)
    readonly property int bar: compact ? 36 : px(44)
    readonly property int ring: px(2)
}

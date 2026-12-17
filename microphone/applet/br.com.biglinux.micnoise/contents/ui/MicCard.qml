/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

Card {
    id: card

    required property PlasmoidItem applet
    // What keeps only-my-voice off, in words; "" when it can be turned on.
    property string voiceReason: ""
    property bool showSettings: false
    readonly property var mic: applet.mic
    readonly property bool controllable: mic !== null && mic.audioAvailable && !applet.busy
    readonly property bool filterOn: mic !== null && mic.micEnabled

    function fallbackText(word) {
        if (word === "voxlock-plugin-missing") return i18nd("biglinux-microphone", "Other voices get through: Only my voice is not installed (the voxlock-native package).")
        if (word === "voxlock-voice-missing") return i18nd("biglinux-microphone", "Other voices get through: no voice is recorded for Only my voice.")
        return ""
    }
    function echoText(mode) {
        if (mode === "on") return i18nd("biglinux-microphone", "Always")
        if (mode === "off") return i18nd("biglinux-microphone", "Off")
        return i18nd("biglinux-microphone", "Automatic")
    }

    CardHeader {
        Layout.fillWidth: true
        iconName: "audio-input-microphone-symbolic"
        tint: card.applet.attention ? Kirigami.Theme.neutralTextColor
            : card.filterOn ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
        title: i18nd("biglinux-microphone", "Microphone filter")
        subtitle: card.applet.stateText

        // Kept in place while idle, so nothing moves when an action starts.
        PlasmaComponents.BusyIndicator {
            running: card.applet.busy || card.applet.loading
            opacity: running ? 1 : 0
            implicitWidth: Kirigami.Units.iconSizes.smallMedium
            implicitHeight: implicitWidth
        }
        SyncedSwitch {
            applet: card.applet
            value: card.filterOn
            enabled: card.controllable
            Accessible.name: i18nd("biglinux-microphone", "Microphone filter")
            Accessible.description: i18nd("biglinux-microphone", "Turning this off pauses the effects without erasing your preferences.")
            onToggled: card.applet.setMicrophone("mic", checked ? "on" : "off")
        }
    }

    Kirigami.InlineMessage {
        text: card.mic !== null ? card.fallbackText(card.mic.fallback) : ""
        visible: text.length > 0
        type: Kirigami.MessageType.Information
        Layout.fillWidth: true
    }

    // A microphone with its own chain ignores the settings shown here.
    PlasmaComponents.Label {
        visible: card.filterOn && card.mic.ownSettings
        text: i18nd("biglinux-microphone", "This microphone's own settings")
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }

    PlasmaComponents.ToolButton {
        visible: card.filterOn && !card.mic.ownSettings
        text: i18nd("biglinux-microphone", "More settings")
        icon.name: card.showSettings ? "arrow-up" : "arrow-down"
        Accessible.checkable: true
        Accessible.checked: card.showSettings
        onClicked: card.showSettings = !card.showSettings
    }

    ColumnLayout {
        visible: card.showSettings && card.filterOn && !card.mic.ownSettings
        enabled: card.controllable
        spacing: Kirigami.Units.mediumSpacing
        Layout.fillWidth: true

        Kirigami.Separator { Layout.fillWidth: true }

        RowLayout {
            Layout.fillWidth: true
            PlasmaComponents.Label {
                text: i18nd("biglinux-microphone", "Reduce background noise")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
            SyncedSwitch {
                applet: card.applet
                value: card.mic !== null && card.mic.denoiserEnabled
                Accessible.name: i18nd("biglinux-microphone", "Reduce background noise")
                onToggled: card.applet.setMicrophone("denoiser", checked ? "on" : "off")
            }
        }

        PlasmaComponents.TabBar {
            id: models
            Accessible.name: i18nd("biglinux-microphone", "Reduce background noise")
            visible: card.mic !== null && card.mic.denoiserEnabled
            Layout.fillWidth: true
            readonly property int saved: card.mic !== null && card.mic.model === "dpdfnet" ? 1 : 0
            currentIndex: saved
            onSavedChanged: currentIndex = saved
            Connections {
                target: card.applet
                function onBusyChanged() {
                    if (!card.applet.busy) models.currentIndex = models.saved
                }
            }
            PlasmaComponents.TabButton {
                text: i18nd("biglinux-microphone", "Light")
                onClicked: if (models.saved !== 0) card.applet.setMicrophone("model", "dfn3")
            }
            PlasmaComponents.TabButton {
                text: i18nd("biglinux-microphone", "High quality")
                onClicked: if (models.saved !== 1) card.applet.setMicrophone("model", "dpdfnet")
            }
        }

        RowLayout {
            visible: card.mic !== null && card.mic.denoiserEnabled
            Layout.fillWidth: true
            PlasmaComponents.Label { text: i18nd("biglinux-microphone", "Intensity") }
            PlasmaComponents.Slider {
                id: intensity
                // No stepSize: the theme would draw a tick for each step.
                from: 0
                to: 100
                readonly property int saved: card.mic !== null ? card.mic.intensity : 100
                value: saved
                Layout.fillWidth: true
                Accessible.name: i18nd("biglinux-microphone", "Intensity")
                // Without a step size the arrows would jump ten points.
                function nudge(by) {
                    value = Math.max(from, Math.min(to, Math.round(value) + by))
                    settle.restart()
                }
                Keys.onLeftPressed: nudge(mirrored ? 5 : -5)
                Keys.onRightPressed: nudge(mirrored ? -5 : 5)
                function follow() { value = Qt.binding(() => intensity.saved) }
                // Each change is a command that publishes it: wait until the
                // slider rests.
                onMoved: settle.restart()
                onPressedChanged: if (!pressed && settle.running) settle.restart()
                Timer {
                    id: settle
                    interval: 400
                    onTriggered: {
                        // Kept until it can be sent, so no other change drops it.
                        if (intensity.pressed || card.applet.busy) restart()
                        else if (Math.round(intensity.value) !== intensity.saved)
                            card.applet.setMicrophone("mic-intensity", Math.round(intensity.value))
                        // Back where it was: follow the saved value again.
                        else intensity.follow()
                    }
                }
                Connections {
                    target: card.applet
                    function onBusyChanged() {
                        if (!card.applet.busy && !settle.running) intensity.follow()
                    }
                }
            }
            PlasmaComponents.Label {
                text: Math.round(intensity.value) + "%"
                horizontalAlignment: Text.AlignRight
                Layout.minimumWidth: Kirigami.Units.gridUnit * 2.5
            }
        }

        RowLayout {
            Layout.fillWidth: true
            readonly property string reason: card.mic !== null && !card.mic.onlyMyVoice ? card.voiceReason : ""
            ColumnLayout {
                spacing: 0
                Layout.fillWidth: true
                PlasmaComponents.Label {
                    text: i18nd("biglinux-microphone", "Only my voice")
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
                PlasmaComponents.Label {
                    text: parent.parent.reason
                    visible: text.length > 0
                    opacity: 0.75
                    font: Kirigami.Theme.smallFont
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }
            SyncedSwitch {
                applet: card.applet
                value: card.mic !== null && card.mic.onlyMyVoice
                enabled: parent.reason.length === 0
                Accessible.name: i18nd("biglinux-microphone", "Only my voice")
                Accessible.description: parent.reason
                onToggled: card.applet.setMicrophone("only-my-voice", checked ? "on" : "off")
            }
        }

        RowLayout {
            Layout.fillWidth: true
            PlasmaComponents.Label {
                text: i18nd("biglinux-microphone", "Reduce room echo")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
            PlasmaComponents.Label {
                text: card.mic !== null ? card.echoText(card.mic.echo) : ""
                opacity: 0.75
            }
        }
    }
}

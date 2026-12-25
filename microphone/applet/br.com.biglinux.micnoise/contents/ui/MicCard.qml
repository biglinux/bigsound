/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

Card {
    id: card

    required property PlasmoidItem applet
    readonly property var mic: applet.mic
    readonly property bool controllable: mic !== null && mic.audioAvailable && !applet.busy
    readonly property bool filterOn: mic !== null && mic.micEnabled
    readonly property Item toggle: filter

    function fallbackText(word) {
        if (word === "voxlock-plugin-missing") return i18nd("biglinux-microphone", "Other voices get through: Only my voice is not installed (the voxlock-native package).")
        if (word === "voxlock-voice-missing") return i18nd("biglinux-microphone", "Other voices get through: no voice is recorded for Only my voice.")
        return ""
    }

    CardHeader {
        Layout.fillWidth: true
        iconName: "audio-input-microphone-symbolic"
        tint: card.applet.micAttention ? Kirigami.Theme.neutralTextColor
            : card.filterOn ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
        title: i18nd("biglinux-microphone", "Microphone filter")
        subtitle: card.applet.micText

        // Kept in place while idle, so nothing moves when an action starts.
        PlasmaComponents.BusyIndicator {
            running: card.applet.busy || card.applet.loading
            opacity: running ? 1 : 0
            implicitWidth: Kirigami.Units.iconSizes.smallMedium
            implicitHeight: implicitWidth
        }
        SyncedSwitch {
            id: filter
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
}

/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

// BigSound's enhancements of the device the person hears.
Card {
    id: card

    required property PlasmoidItem applet
    readonly property var output: applet.output

    visible: output !== null

    // A profile reads on screen as BigSound's window titles it.
    function profileTitle(name) {
        switch (name) {
        case "Laptop Speaker": return i18nd("biglinux-microphone", "Laptop speakers")
        case "Headphones": return i18nd("biglinux-microphone", "Headphones")
        case "Bluetooth": return i18nd("biglinux-microphone", "Bluetooth speaker")
        case "HDMI / TV": return i18nd("biglinux-microphone", "TV or monitor")
        case "BigSound": return i18nd("biglinux-microphone", "Speakers")
        case "original": return i18nd("biglinux-microphone", "Original sound (no enhancements)")
        }
        return name
    }

    Kirigami.InlineMessage {
        text: i18nd("biglinux-microphone", "Some audio filters are not ready. Open settings to check them.")
        visible: card.output !== null && card.output.keptOut
        type: Kirigami.MessageType.Warning
        Layout.fillWidth: true
    }

    RowLayout {
        Layout.fillWidth: true
        ColumnLayout {
            spacing: 0
            Layout.fillWidth: true
            PlasmaComponents.Label {
                text: i18nd("biglinux-microphone", "Turn on enhancements")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
            PlasmaComponents.Label {
                text: {
                    if (card.output === null) return ""
                    const profile = card.profileTitle(card.output.profile)
                    return profile.length > 0 ? card.output.device + " · " + profile : card.output.device
                }
                textFormat: Text.PlainText
                opacity: 0.75
                font: Kirigami.Theme.smallFont
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
            PlasmaComponents.Label {
                text: i18nd("biglinux-microphone", "One switch for all speakers and headphones.")
                opacity: 0.75
                font: Kirigami.Theme.smallFont
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }
        SyncedSwitch {
            applet: card.applet
            value: card.output !== null && card.output.processing
            enabled: !card.applet.busy
            Accessible.name: i18nd("biglinux-microphone", "Turn on enhancements")
            onToggled: card.applet.setProcessing(checked)
        }
    }
}

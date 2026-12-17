/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.extras as PlasmaExtras
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

// The tray draws the title and its buttons; this holds the two cards.
PlasmaExtras.Representation {
    id: popup

    required property PlasmoidItem applet

    Layout.minimumWidth: Kirigami.Units.gridUnit * 18
    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
    Layout.minimumHeight: Kirigami.Units.gridUnit * 18
    Layout.preferredHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2
    collapseMarginsHint: true

    function failureText(kind) {
        switch (kind) {
        case "saved": return i18nd("biglinux-microphone", "The change is saved, but the microphones do not follow it yet.")
        case "busy": return i18nd("biglinux-microphone", "Another program is changing the settings. Try again.")
        case "package": return i18nd("biglinux-microphone", "It needs the voxlock-native package, which is not installed.")
        case "slow": return i18nd("biglinux-microphone", "This computer is too slow to use it without delaying the voice.")
        case "record": return i18nd("biglinux-microphone", "Record your voice first.")
        case "filter": return i18nd("biglinux-microphone", "Some audio filters are not ready. Open settings to check them.")
        case "unread": return i18nd("biglinux-microphone", "The change was made, but its result could not be read. Open settings for details.")
        case "failed": return i18nd("biglinux-microphone", "The change could not be applied. Your previous choices have been kept where possible. Open settings for details.")
        }
        return ""
    }

    PlasmaComponents.ScrollView {
        id: scroll
        anchors.fill: parent
        PlasmaComponents.ScrollBar.horizontal.policy: PlasmaComponents.ScrollBar.AlwaysOff
        contentWidth: availableWidth

        Item {
            width: scroll.availableWidth
            implicitHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2

            ColumnLayout {
                id: column
                x: Kirigami.Units.largeSpacing
                y: Kirigami.Units.largeSpacing
                width: parent.width - Kirigami.Units.largeSpacing * 2
                spacing: Kirigami.Units.largeSpacing

                Kirigami.InlineMessage {
                    text: popup.failureText(popup.applet.failure)
                    visible: text.length > 0
                    type: popup.applet.failure === "saved" ? Kirigami.MessageType.Information : Kirigami.MessageType.Warning
                    Layout.fillWidth: true
                }
                MicCard {
                    applet: popup.applet
                    voiceReason: popup.applet.voiceAvailability === "ready" || popup.applet.voiceAvailability === "unknown"
                        ? "" : popup.failureText(popup.applet.voiceAvailability)
                    Layout.fillWidth: true
                }
                HearingCard { applet: popup.applet; Layout.fillWidth: true }
                OutputCard { applet: popup.applet; Layout.fillWidth: true }
                PlasmaComponents.Button {
                    text: i18nd("biglinux-microphone", "Open settings…")
                    icon.name: "preferences-desktop-sound"
                    Layout.fillWidth: true
                    onClicked: popup.applet.openSettings()
                }
            }
        }
    }
}

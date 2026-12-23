/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasmoid
import org.kde.plasma.extras as PlasmaExtras
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

// The two cards, under a title and its button where the tray draws none.
PlasmaExtras.Representation {
    id: popup

    required property PlasmoidItem applet

    Layout.minimumWidth: Kirigami.Units.gridUnit * 18
    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
    Layout.minimumHeight: Kirigami.Units.gridUnit * 12
    Layout.preferredHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2
    collapseMarginsHint: true

    header: PlasmaExtras.PlasmoidHeading {
        visible: !(Plasmoid.containmentDisplayHints & PlasmaCore.Types.ContainmentDrawsPlasmoidHeading)
        contentItem: RowLayout {
            Kirigami.Heading {
                text: "BigSound"
                Layout.fillWidth: true
            }
            PlasmaComponents.ToolButton {
                text: i18nd("biglinux-microphone", "Open settings…")
                icon.name: "configure"
                display: PlasmaComponents.AbstractButton.IconOnly
                onClicked: popup.applet.openSettings()
                PlasmaComponents.ToolTip { text: parent.text }
            }
        }
    }

    // A control that goes while it has the focus keeps it unseen, or leaves it
    // on what held it with nothing named: it moves to the first control.
    readonly property Item focused: Window.activeFocusItem
    property Item lastFocused: null
    onFocusedChanged: Qt.callLater(keepFocus)
    function holdsFirst(item) {
        for (let held = micCard.toggle.parent; held !== null; held = held.parent)
            if (held === item) return true
        return false
    }
    function keepFocus() {
        // A change disables the control that asked for it, and gives it back.
        if (applet.busy || focused === null) return
        const gone = lastFocused === null || !lastFocused.visible
        if (!focused.visible || (gone && holdsFirst(focused))) micCard.toggle.forceActiveFocus(Qt.TabFocusReason)
        else if (!holdsFirst(focused)) lastFocused = focused
    }
    Connections {
        target: popup.applet
        function onBusyChanged() { Qt.callLater(popup.keepFocus) }
    }

    function failureText(kind) {
        switch (kind) {
        case "saved": return i18nd("biglinux-microphone", "The change is saved, but the microphones do not follow it yet.")
        case "busy": return i18nd("biglinux-microphone", "Another program is changing the settings. Try again.")
        case "outdated": return i18nd("biglinux-microphone", "BigSound was updated. Restart the sound service to finish the update.")
        case "restart": return i18nd("biglinux-microphone", "The sound service did not restart.")
        case "filter": return popup.applet.notReadyText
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

                MicCard { id: micCard; applet: popup.applet; Layout.fillWidth: true }
                // Under the first control, where the tray sends Tab: above it
                // the button is out of the keyboard's reach.
                Kirigami.InlineMessage {
                    text: popup.failureText(popup.applet.failure)
                    onTextChanged: if (text.length > 0) Accessible.announce(text, Accessible.Assertive)
                    visible: text.length > 0
                    type: popup.applet.failure === "saved" ? Kirigami.MessageType.Information : Kirigami.MessageType.Warning
                    Layout.fillWidth: true
                    // An action list, even of hidden actions, leaves room for a button.
                    actions: ["outdated", "restart"].includes(popup.applet.failure) ? [restart] : []
                    Kirigami.Action {
                        id: restart
                        text: i18nd("biglinux-microphone", "Restart the sound service")
                        onTriggered: popup.applet.restartSoundService()
                    }
                }
                HearingCard { applet: popup.applet; Layout.fillWidth: true }
            }
        }
    }
}

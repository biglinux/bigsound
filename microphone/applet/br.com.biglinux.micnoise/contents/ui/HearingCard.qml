/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

// Removing noise from what the person hears, sound by sound, as BigSound's
// window does: the filter keeps voices only, so it is never put on everything
// that plays.
Card {
    id: card

    required property PlasmoidItem applet
    readonly property var hearing: applet.hearing
    readonly property var sounds: hearing !== null ? hearing.rows : []
    // Off, the filter takes no noise out of anything it is given.
    readonly property bool voiceDenoise: applet.mic === null || applet.mic.voiceDenoise
    readonly property bool anyDenoised: voiceDenoise && sounds.some(entry => entry.denoised)

    // The rows are kept and updated in place, so a switch keeps the focus.
    ListModel { id: rows }
    function sync() {
        const list = card.sounds
        for (let i = rows.count - 1; i >= 0; i--)
            if (!list.some(entry => entry.key === rows.get(i).key)) rows.remove(i)
        list.forEach((entry, at) => {
            let from = at
            while (from < rows.count && rows.get(from).key !== entry.key) from++
            if (from === rows.count) {
                rows.insert(at, entry)
            } else {
                if (from !== at) rows.move(from, at, 1)
                rows.set(at, entry)
            }
        })
    }
    onSoundsChanged: sync()
    Component.onCompleted: sync()

    CardHeader {
        Layout.fillWidth: true
        iconName: "audio-headphones-symbolic"
        tint: card.anyDenoised ? Kirigami.Theme.highlightColor : Kirigami.Theme.textColor
        title: i18nd("biglinux-microphone", "Remove noise from what you hear")
        subtitle: i18nd("biglinux-microphone", "Only voices are kept: use it for calls, classes and videos, not for music.")
    }

    // The filter's noise removal is shared by every program: say so before it
    // is turned on. The switches below stay the programs' own saved choices.
    Kirigami.InlineMessage {
        text: i18nd("biglinux-microphone", "Noise removal for what you hear is off. Turning a program on turns it on again, also for the programs chosen before.")
        visible: !card.voiceDenoise && card.sounds.length > 0
        type: Kirigami.MessageType.Information
        Layout.fillWidth: true
        actions: Kirigami.Action {
            text: i18nd("biglinux-microphone", "Turn it on")
            enabled: !card.applet.busy
            onTriggered: card.applet.turnNoiseRemovalOn()
        }
    }

    Kirigami.InlineMessage {
        text: card.applet.notReadyText
        visible: card.hearing !== null && card.hearing.broken && card.anyDenoised
        type: Kirigami.MessageType.Warning
        Layout.fillWidth: true
    }

    PlasmaComponents.Label {
        text: card.applet.hearingFailed ? i18nd("biglinux-microphone", "Could not read what is playing. Open settings for details.")
            : i18nd("biglinux-microphone", "Nothing is playing now. Start a call or a video and it shows here.")
        visible: card.applet.hearingFailed || (card.hearing !== null && card.sounds.length === 0)
        opacity: 0.75
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.smallSpacing
    }

    Repeater {
        model: rows
        delegate: ColumnLayout {
            id: row
            required property string key
            required property string program
            required property string name
            required property int serial
            required property int number
            required property string media
            required property bool remembered
            required property bool denoised
            required property bool offerAlways
            // A remembered program that plays nothing: its switch forgets it.
            readonly property bool playing: serial >= 0
            readonly property string title: number > 0
                ? i18nd("biglinux-microphone", "%1 – audio %2", name, number) : name
            spacing: Kirigami.Units.smallSpacing
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing

            RowLayout {
                spacing: Kirigami.Units.smallSpacing
                Layout.fillWidth: true

                Kirigami.Icon {
                    // Only an icon name: a program could pass off a path as its own.
                    source: /^[A-Za-z0-9._-]+$/.test(row.program) ? row.program : "applications-multimedia"
                    fallback: "applications-multimedia"
                    implicitWidth: Kirigami.Units.iconSizes.smallMedium
                    implicitHeight: implicitWidth
                }
                ColumnLayout {
                    spacing: 0
                    Layout.fillWidth: true
                    PlasmaComponents.Label {
                        text: row.title
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                    PlasmaComponents.Label {
                        text: !row.playing ? i18nd("biglinux-microphone", "Not playing now")
                            : row.media !== "" ? row.media : i18nd("biglinux-microphone", "Playing")
                        textFormat: Text.PlainText
                        opacity: 0.75
                        font: Kirigami.Theme.smallFont
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
                SyncedSwitch {
                    applet: card.applet
                    value: row.denoised
                    // Turning on needs the microphone status, which says
                    // whether the filter's noise removal is on.
                    enabled: !card.applet.busy && (row.denoised || card.applet.mic !== null)
                    Accessible.name: i18nd("biglinux-microphone", "Remove noise from what you hear") + ": " + row.title
                        + (row.media !== "" ? ", " + row.media : "")
                    onToggled: {
                        if (row.playing) card.applet.setStreamNoise(row.program, row.serial, checked)
                        else card.applet.setProgramNoise(row.program, checked)
                    }
                }
            }
            RowLayout {
                visible: row.offerAlways
                spacing: 0
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.iconSizes.smallMedium + Kirigami.Units.smallSpacing

                PlasmaComponents.CheckBox {
                    id: always
                    checked: row.remembered
                    enabled: !card.applet.busy && (row.remembered || card.applet.mic !== null)
                    Accessible.name: alwaysText.text
                    onToggled: card.applet.setProgramNoise(row.program, checked)
                    Connections {
                        target: card.applet
                        function onBusyChanged() {
                            if (!card.applet.busy) always.checked = Qt.binding(() => row.remembered)
                        }
                    }
                }
                // Apart from the box, whose own text reads a program's name as
                // markup and "&" as a shortcut.
                PlasmaComponents.Label {
                    id: alwaysText
                    text: i18nd("biglinux-microphone", "Always in %1", row.name)
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    enabled: always.enabled
                    Accessible.ignored: true
                    Layout.fillWidth: true
                    TapHandler { onTapped: always.click() }
                }
            }
        }
    }
}

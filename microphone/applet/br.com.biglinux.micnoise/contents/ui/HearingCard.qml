/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents
import org.kde.kirigami as Kirigami

// Removing noise from what the person hears, program by program: the filter
// keeps voices only, so it is never put on everything that plays.
Card {
    id: card

    required property PlasmoidItem applet
    readonly property var hearing: applet.hearing
    readonly property var programs: hearing !== null ? hearing.programs : []
    // Off, the filter takes no noise out of anything it is given.
    readonly property bool voiceDenoise: applet.mic === null || applet.mic.voiceDenoise
    readonly property bool anyDenoised: voiceDenoise && programs.some(entry => entry.denoised)

    // The rows are kept and updated in place, so a switch keeps the focus.
    ListModel { id: rows }
    function sync() {
        const list = card.programs
        for (let i = rows.count - 1; i >= 0; i--)
            if (!list.some(entry => entry.program === rows.get(i).program)) rows.remove(i)
        list.forEach((entry, at) => {
            let from = at
            while (from < rows.count && rows.get(from).program !== entry.program) from++
            if (from === rows.count) {
                rows.insert(at, entry)
            } else {
                if (from !== at) rows.move(from, at, 1)
                rows.set(at, entry)
            }
        })
    }
    onProgramsChanged: sync()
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
        visible: !card.voiceDenoise && card.programs.length > 0
        type: Kirigami.MessageType.Information
        Layout.fillWidth: true
        actions: Kirigami.Action {
            text: i18nd("biglinux-microphone", "Turn it on")
            enabled: !card.applet.busy
            onTriggered: card.applet.turnNoiseRemovalOn()
        }
    }

    Kirigami.InlineMessage {
        text: i18nd("biglinux-microphone", "Some audio filters are not ready. Open settings to check them.")
        visible: card.hearing !== null && card.hearing.broken && card.anyDenoised
        type: Kirigami.MessageType.Warning
        Layout.fillWidth: true
    }

    PlasmaComponents.Label {
        text: i18nd("biglinux-microphone", "Nothing is playing now. Start a call or a video and it shows here.")
        visible: card.hearing !== null && card.programs.length === 0
        opacity: 0.75
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.smallSpacing
    }

    Repeater {
        model: rows
        delegate: RowLayout {
            id: row
            required property string program
            required property string name
            required property bool playing
            required property bool remembered
            required property bool denoised
            required property bool byWindow
            spacing: Kirigami.Units.smallSpacing
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing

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
                    text: row.name
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                }
                PlasmaComponents.Label {
                    text: {
                        // The window's choice ends with it; the program's stays.
                        if (row.byWindow) return row.remembered
                            ? i18nd("biglinux-microphone", "Chosen in BigSound's window. The program stays chosen.")
                            : i18nd("biglinux-microphone", "Chosen in BigSound's window")
                        return row.playing ? i18nd("biglinux-microphone", "Playing")
                            : i18nd("biglinux-microphone", "Not playing now")
                    }
                    opacity: 0.75
                    font: Kirigami.Theme.smallFont
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }
            SyncedSwitch {
                applet: card.applet
                value: row.denoised
                // Turning on needs the microphone status, which says whether
                // the filter's noise removal is on.
                enabled: !card.applet.busy && !row.byWindow && (row.denoised || card.applet.mic !== null)
                Accessible.name: i18nd("biglinux-microphone", "Remove noise from what you hear") + ": " + row.name
                onToggled: card.applet.setProgramNoise(row.program, checked)
            }
        }
    }
}

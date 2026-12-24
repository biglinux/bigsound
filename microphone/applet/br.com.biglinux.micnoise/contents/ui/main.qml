/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasma5support as Plasma5Support
import "../code/status.js" as Status

PlasmoidItem {
    id: root

    // What the last status said; null until one is read.
    property var mic: null
    property bool statusFailed: false
    // The programs whose noise can be removed; null until the popup reads them.
    property var hearing: null
    property string hearingText: ""
    property bool hearingFailed: false
    property string failure: ""
    property bool busy: false
    // The change that runs, the last one, how it went, and the reads the
    // controls wait for.
    property string running: ""
    property string changed: ""
    // {program, serial, enabled, always} when it is of noise removal.
    property var changedProgram: null
    property int exitCode: 0
    // A read the controls waited for never answered.
    property bool unread: false
    property var awaited: ({})
    property bool watcherDisabled: false
    property int watcherBackoff: 1000
    // Reads asked for while one ran: that one may predate the change.
    property var readAgain: ({})
    // The source each read last ran as, and when.
    property var asked: ({})

    readonly property bool loading: mic === null && !statusFailed
    readonly property bool attention: statusFailed || (mic !== null && Status.needsAttention(mic))
    readonly property bool anyEnabled: mic !== null && (mic.micEnabled || mic.outputEnabled)
    readonly property string iconName: attention ? "bigsound-noise-attention" : (anyEnabled ? "bigsound-noise" : "bigsound-noise-off")
    readonly property bool micAttention: statusFailed || (mic !== null && Status.micNeedsAttention(mic))
    readonly property string notReadyText: i18nd("biglinux-microphone", "Some audio filters are not ready. Open settings to check them.")
    // One line that says what the microphone filter is doing.
    readonly property string micText: {
        if (statusFailed) return i18nd("biglinux-microphone", "Could not read the microphone status. Open settings for details.")
        if (mic === null) return ""
        if (micAttention) return notReadyText
        if (!mic.micEnabled) return i18nd("biglinux-microphone", "Off")
        if (!mic.micPresent) return i18nd("biglinux-microphone", "No microphone connected")
        if (!mic.micRunning) return i18nd("biglinux-microphone", "Records without filters")
        return i18nd("biglinux-microphone", "Cleans your voice for calls and recordings")
    }
    // The same away from the card's title, what is heard included.
    readonly property string stateText: {
        if (attention && !micAttention) return notReadyText
        if (mic === null || micAttention || mic.micEnabled) return micText
        return mic.outputEnabled ? i18nd("biglinux-microphone", "Microphone filter off. Noise is removed from what you hear.")
            : i18nd("biglinux-microphone", "Microphone filter off")
    }

    readonly property string microphoneCli: "/usr/bin/biglinux-microphone-cli"
    readonly property string bigsoundCli: "/usr/bin/bigsound"
    readonly property string statusCommand: microphoneCli + " status"
    readonly property string programsCommand: bigsoundCli + " voice status --json"
    // kstart returns once the window started, so the source ends and the
    // next Open settings… runs again, raising the window already open.
    readonly property string openConfigCommand: "kstart -- /usr/bin/bigsound-app"
    // WirePlumber loads the scripts an update installed. The command ends once
    // bigsound-sync.service, which follows WirePlumber's restart, published the
    // settings again, so the state read after it is not the restart's.
    readonly property string restartCommand: "systemctl --user restart wireplumber.service && systemctl --user start bigsound-sync.service"
    // The state is read when the applet loads, when the saved settings change,
    // when a filter fails or is reset, when an action finishes and when the
    // popup opens. A program that starts to play and a microphone unplugged
    // change none of these files: the open popup asks again.
    // A filter that fails leaves a file in the faults folder, and Try again
    // makes one there. The settings are replaced through temporary ones beside them, and the locks
    // are touched on every save, so only their names are watched. Missing
    // optional tools stop this lane; other failures back off instead of
    // spawning every 100 ms.
    readonly property string watchCommand: "sh -c 'command -v inotifywait >/dev/null 2>&1 || exit 78; c=\"${XDG_CONFIG_HOME:-$HOME/.config}\"; f=\"$XDG_RUNTIME_DIR/bigsound/faults\"; test -d \"$c/biglinux-microphone\" || exit 75; set -- \"$c/biglinux-microphone\"; test -d \"$c/bigsound\" && set -- \"$@\" \"$c/bigsound\"; test -d \"$f\" && set -- \"$@\" \"$f\"; exec inotifywait -q --include \"/(settings[.]json|enabled|device-controls[.]json|microphone-chains[.]json|voice-programs[.]json|faults/[^/.]+)$\" -e close_write,moved_to,create,delete --format=%f \"$@\" 2>/dev/null'"

    Plasmoid.icon: iconName
    // Active while everything is off too: the tray hides a passive applet, and
    // with it the icon whose middle click turns the filter on.
    Plasmoid.status: attention ? PlasmaCore.Types.NeedsAttentionStatus : (mic !== null ? PlasmaCore.Types.ActiveStatus : PlasmaCore.Types.PassiveStatus)
    toolTipMainText: "BigSound"
    toolTipSubText: stateText

    // Read `command` now, or once more after the read that runs; how many
    // answers come until the one asked for.
    function read(command) {
        const last = asked[command]
        if (last !== undefined && executable.connectedSources.indexOf(last.source) !== -1) {
            if (Date.now() - last.at < 10000) {
                readAgain[command] = true
                return 2
            }
            lose(command)
            // The answer lost never comes: the read below is the one awaited.
            if (awaited[command] !== undefined) awaited[command] = 1
        }
        // The engine gives a source asked for again as it ends its old result:
        // the same command under another name runs.
        const source = last !== undefined && last.source === command ? command + " " : command
        asked[command] = { source: source, at: Date.now() }
        executable.exec(source)
        return 1
    }
    function refresh() {
        read(statusCommand)
        if (expanded) read(programsCommand)
    }
    // Run one change; the controls wait for it.
    function change(command, program) {
        if (busy) return
        busy = true
        failure = ""
        changedProgram = program === undefined ? null : program
        unread = false
        running = command
        changed = command
        stuck.interval = 60000
        stuck.restart()
        executable.exec(command)
    }
    // The change ran. The controls follow only once the state read after it is
    // in, so none of them shows the old value in between.
    function finished(code) {
        exitCode = code
        running = ""
        const reads = expanded ? [statusCommand, programsCommand] : [statusCommand]
        const waiting = {}
        // A read already running may have the old state: the one after counts.
        for (const command of reads) waiting[command] = read(command)
        awaited = waiting
        stuck.interval = 10000
        stuck.restart()
        // The filter of what is heard loads or goes after the change.
        if (changedProgram !== null) settled.restart()
    }
    function answered(command) {
        if (awaited[command] === undefined || --awaited[command] > 0) return
        delete awaited[command]
        if (Object.keys(awaited).length === 0) release()
    }
    function release() {
        stuck.stop()
        awaited = {}
        let kind = changedProgram === null ? Status.actionFailure(exitCode)
            : Status.programFailure(exitCode, changedProgram, hearing !== null ? hearing.programs : null)
        if (kind === "" && unread) kind = "unread"
        if (kind === "failed" && changed === restartCommand) kind = "restart"
        busy = false
        failure = kind
    }
    // A command that never ends must not leave the controls disabled.
    function giveUp() {
        if (running.length > 0) {
            executable.disconnectSource(running)
            running = ""
            exitCode = -1
            release()
            refresh()
            return
        }
        for (const command in awaited) lose(command)
        unread = true
        release()
    }
    // What a read that never answered would have said is not known: the old
    // state must not pass for the one after the change.
    function lose(command) {
        executable.disconnectSource(asked[command].source)
        delete readAgain[command]
        if (command === statusCommand) {
            mic = null
            statusFailed = true
        } else if (command === programsCommand) {
            hearing = null
            hearingText = ""
            hearingFailed = true
        }
    }
    function setMicrophone(key, value) { change(microphoneCli + " set " + key + " " + value) }
    function toggleMicrophone() {
        if (mic !== null && mic.audioAvailable) setMicrophone("mic", mic.micEnabled ? "off" : "on")
    }
    // Saved, though the filter does not follow it yet, is its exit status 16.
    function turnNoiseRemovalOn() {
        change(microphoneCli + " set output-voices on", { program: "", serial: -1, enabled: true, always: false })
    }
    // Turning noise removal on for something also turns the shared filter's on.
    function withFilter(command, enabled) {
        return enabled && !mic.voiceDenoise ? command + " && " + microphoneCli + " set output-voices on" : command
    }
    // One sound, until it ends, as the Voice button of BigSound's window does.
    function setStreamNoise(program, serial, enabled) {
        // Without the microphone status it is not known whether the filter
        // takes noise out, so nothing is turned on.
        if (enabled && mic === null) return
        change(withFilter(bigsoundCli + " voice stream " + Number(serial) + (enabled ? " on" : " off"), enabled),
            { program: program, serial: serial, enabled: enabled, always: false })
    }
    // Every sound of a program, now and next time.
    function setProgramNoise(program, enabled) {
        if (enabled && mic === null) return
        const word = Status.shellWord(program)
        let command = ""
        if (enabled) {
            // The program is saved first: one that is refused, such as past the
            // limit of remembered programs, leaves the shared filter as it was.
            command = withFilter(bigsoundCli + " voice remember -- " + word, true)
        } else {
            // The sounds clean now stay so until they end.
            command = bigsoundCli + " voice forget --keep-playing -- " + word
        }
        change(command, { program: program, serial: -1, enabled: enabled, always: true })
    }
    function restartSoundService() { change(restartCommand) }
    function openSettings() {
        executable.exec(openConfigCommand)
        expanded = false
    }
    function startWatch() {
        if (!watcherDisabled && watcher.connectedSources.length === 0) watcher.connectSource(watchCommand)
    }
    function received(command, code, stdout) {
        if (command === statusCommand) {
            const state = code === 0 ? Status.parseMicrophone(stdout) : null
            statusFailed = state === null
            mic = state
        } else if (command === programsCommand) {
            if (code !== 0 || stdout !== hearingText) {
                hearingText = code === 0 ? stdout : ""
                hearing = code === 0 ? Status.parsePrograms(stdout) : null
                hearingFailed = hearing === null
            }
        } else if (command === running) {
            finished(code)
            return
        }
        answered(command)
    }

    Plasma5Support.DataSource {
        id: executable
        engine: "executable"
        connectedSources: []
        function exec(command) {
            if (connectedSources.indexOf(command) === -1) connectSource(command)
        }
        onNewData: function(sourceName, data) {
            disconnectSource(sourceName)
            const command = sourceName.trim()
            root.received(command, data["exit code"], data["stdout"])
            if (root.readAgain[command]) {
                delete root.readAgain[command]
                root.read(command)
            }
        }
    }
    Plasma5Support.DataSource {
        id: watcher
        engine: "executable"
        connectedSources: []
        onNewData: function(sourceName, data) {
            disconnectSource(sourceName)
            const code = data["exit code"]
            if (code === 78) { root.watcherDisabled = true; return }
            if (code === 0) {
                root.watcherBackoff = 1000
                root.refresh()
                // A file of the faults folder: no setting's name starts so.
                if (/^(reset-|[0-9])/.test(data["stdout"])) settled.restart()
                respawn.interval = 250
            } else {
                respawn.interval = root.watcherBackoff
                root.watcherBackoff = Math.min(root.watcherBackoff * 2, 60000)
            }
            respawn.restart()
        }
    }
    // A save while the watch was away raises no event: read the state again.
    Timer { id: respawn; repeat: false; onTriggered: { root.startWatch(); root.refresh() } }
    // A failed filter is marked, and a changed one loaded or gone, a moment
    // after the file that told of it.
    Timer { id: settled; interval: 2000; onTriggered: root.refresh() }
    // At login the sound service may answer only after the first read.
    Timer { interval: 15000; running: true; onTriggered: if (root.attention) root.refresh() }
    Timer {
        interval: 3000
        repeat: true
        running: root.expanded
        onTriggered: root.refresh()
    }
    Timer { id: stuck; repeat: false; onTriggered: root.giveUp() }
    // The gear at the top of the popup, and "configure" in the menu, open
    // BigSound's window, where every other setting is.
    PlasmaCore.Action {
        id: configureAction
        text: i18nd("biglinux-microphone", "Open settings…")
        icon.name: "configure"
        onTriggered: root.openSettings()
    }
    Component.onCompleted: {
        Plasmoid.setInternalAction("configure", configureAction)
        refresh()
        startWatch()
    }
    // A failure met while closed, such as a middle click's, shows on opening.
    onExpandedChanged: {
        if (root.expanded) refresh()
        else if (!busy) failure = ""
    }

    compactRepresentation: CompactRepresentation { applet: root }
    fullRepresentation: FullRepresentation { applet: root }
}

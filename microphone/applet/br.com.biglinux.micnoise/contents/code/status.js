/* SPDX-License-Identifier: GPL-3.0-or-later */
// What the applet reads from the commands it runs. No Qt and no words for the
// screen here, so Node tests it as it is (plasmoid_status.test.cjs).

// `biglinux-microphone-cli status`; null when it cannot be read.
function parseMicrophone(stdout) {
    try {
        var data = JSON.parse(stdout)
        if (typeof data.mic_enabled !== "boolean" || typeof data.output_enabled !== "boolean")
            return null
        var settings = data.settings || {}
        return {
            micEnabled: data.mic_enabled,
            outputEnabled: data.output_enabled,
            audioAvailable: data.audio_available === true,
            micFault: typeof data.mic_fault === "string" ? data.mic_fault : "",
            outputReady: data.output_running === true,
            micRunning: data.mic_running === true,
            // No microphone is there to filter: PipeWire tells its state.
            micPresent: typeof data.mic_state === "string",
            // WirePlumber runs BigSound's scripts, which tell this always.
            hosted: typeof data.canceller === "object" && data.canceller !== null,
            fallback: typeof data.model_fallback === "string" ? data.model_fallback : "",
            // Whether the filter of what the person hears takes noise out.
            voiceDenoise: ((settings.output_filter || {}).noise_reduction || {}).enabled !== false
        }
    } catch (error) {
        return null
    }
}

// `bigsound voice status --json`: the programs whose noise can be removed, and
// one row per sound they play; null when it cannot be read.
function parsePrograms(stdout) {
    try {
        var data = JSON.parse(stdout)
        if (typeof data.filter !== "string" || !Array.isArray(data.programs))
            return null
        var programs = data.programs.map(function (entry) {
            return {
                program: String(entry.program),
                name: String(entry.name || entry.program),
                remembered: entry.remembered === true,
                streams: (entry.streams || []).map(function (stream) {
                    return {
                        serial: Number(stream.serial),
                        media: String(stream.media || ""),
                        cleaned: stream.cleaned === true
                    }
                }).filter(function (stream) {
                    // The number goes into a command: only a whole one does.
                    return Number.isSafeInteger(stream.serial) && stream.serial >= 0
                })
            }
        })
        return {
            broken: data.filter === "fault" || data.filter === "failed" || data.filter === "not-loaded",
            programs: programs,
            rows: programRows(programs)
        }
    } catch (error) {
        return null
    }
}

// One row per sound, and one for a remembered program that plays nothing.
// Sounds that would read the same are told apart by a number counted per name,
// as BigSound's window does with a browser's tabs.
function programRows(programs) {
    var alike = Object.create(null)
    var numbers = Object.create(null)
    function reading(program, stream) { return program.name + "\n" + stream.media }
    programs.forEach(function (program) {
        program.streams.forEach(function (stream) {
            alike[reading(program, stream)] = (alike[reading(program, stream)] || 0) + 1
        })
    })
    var rows = []
    programs.forEach(function (program) {
        var base = { program: program.program, name: program.name, remembered: program.remembered }
        function row(extra) { rows.push(Object.assign({}, base, extra)) }
        if (program.streams.length === 0) {
            if (program.remembered)
                row({ key: "p:" + program.program, serial: -1, number: 0, media: "",
                    denoised: true, offerAlways: false })
            return
        }
        var anyCleaned = program.streams.some(function (stream) { return stream.cleaned })
        program.streams.forEach(function (stream, at) {
            var number = 0
            if (alike[reading(program, stream)] > 1) {
                number = (numbers[program.name] || 0) + 1
                numbers[program.name] = number
            }
            row({ key: "s:" + stream.serial, serial: stream.serial, number: number, media: stream.media,
                denoised: stream.cleaned,
                // Once, under the program's last sound.
                offerAlways: at === program.streams.length - 1 && (program.remembered || anyCleaned) })
        })
    })
    return rows
}

// `text` as one word of the shell the commands run in: a program names itself.
function shellWord(text) {
    return "'" + String(text).replace(/'/g, "'\\''") + "'"
}

// Whether the microphone's filter cannot run, and whether anything the person
// turned on is not happening.
function micNeedsAttention(mic) {
    return !mic.audioAvailable || !mic.hosted || mic.micFault.length > 0
}
function needsAttention(mic) {
    return micNeedsAttention(mic) || (mic.outputEnabled && !mic.outputReady)
}

// What a command that ended with `code` did; "" when it worked.
function actionFailure(code) {
    switch (code) {
    case 0: return ""
    // `bigsound`: WirePlumber runs the scripts of the version before an update.
    case 3: return "outdated"
    case 15: return "busy"
    // Saved, but the microphones do not follow it yet.
    case 16: return "saved"
    default: return "failed"
    }
}

// The same for a change of noise removal. `changed` is {program, serial,
// enabled, always}: serial is the one sound changed, or -1; `programs` is what
// was read after it, null when nothing was.
function programFailure(code, changed, programs) {
    // Saved, but the filter does not follow it yet.
    if (code === 16) return "filter"
    var program = (programs || []).filter(function (entry) { return entry.program === changed.program })[0]
    // The sound ended before the change: its row is gone, nothing to say.
    if (programs !== null && changed.serial >= 0
            && !(program && program.streams.some(function (stream) { return stream.serial === changed.serial })))
        return ""
    // `voice remember` also exits 1 with the program remembered all the same,
    // when the filter cannot follow.
    if (code === 1 && changed.enabled && changed.always && program && program.remembered) return "filter"
    return actionFailure(code)
}

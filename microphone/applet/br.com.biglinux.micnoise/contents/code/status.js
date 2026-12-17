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
        var noise = settings.noise_reduction || {}
        var echo = settings.echo_cancel || {}
        return {
            micEnabled: data.mic_enabled,
            outputEnabled: data.output_enabled,
            audioAvailable: data.audio_available === true,
            micFault: typeof data.mic_fault === "string" ? data.mic_fault : "",
            outputReady: data.output_running === true,
            micRunning: data.mic_running === true,
            fallback: typeof data.model_fallback === "string" ? data.model_fallback : "",
            // The settings below are those every microphone without its own
            // chain follows.
            ownSettings: data.mic_own_settings === true,
            denoiserEnabled: noise.enabled === true,
            model: modelWord(noise.model),
            intensity: typeof noise.strength === "number" ? Math.round(noise.strength * 100) : 100,
            onlyMyVoice: noise.only_my_voice === true,
            echo: typeof echo.mode === "string" ? echo.mode : "auto",
            // Whether the filter of what the person hears takes noise out.
            voiceDenoise: ((settings.output_filter || {}).noise_reduction || {}).enabled !== false
        }
    } catch (error) {
        return null
    }
}

// The model ids of the settings, in the words `set model` takes.
function modelWord(id) {
    if (id === 11) return "dfn3"
    if (id === 13) return "dpdfnet"
    return ""
}

// `bigsound status --json`; null when it cannot be read, or without a device
// to say anything about.
function parseOutput(stdout) {
    try {
        var data = JSON.parse(stdout)
        if (typeof data.processing !== "boolean" || !data.device)
            return null
        return {
            processing: data.processing,
            device: String(data.device_description || data.device),
            profile: String(data.profile || ""),
            keptOut: data.kept_out === true
        }
    } catch (error) {
        return null
    }
}

// `biglinux-microphone-cli voice-print show`: whether only-my-voice can be
// turned on, or what keeps it off.
function parseVoicePrint(stdout) {
    try {
        var data = JSON.parse(stdout)
        if (data.installed !== true) return "package"
        if (data.realtime === false) return "slow"
        if (data.voice !== true) return "record"
        return data.realtime === true ? "ready" : "unknown"
    } catch (error) {
        return "unknown"
    }
}

// `bigsound voice status --json`: the programs whose noise can be removed;
// null when it cannot be read.
function parsePrograms(stdout) {
    try {
        var data = JSON.parse(stdout)
        if (typeof data.filter !== "string" || !Array.isArray(data.programs))
            return null
        return {
            broken: data.filter === "fault" || data.filter === "failed" || data.filter === "not-loaded",
            programs: data.programs.map(function (entry) {
                // A choice for one sound in BigSound's window wins over the
                // program's: only the window changes it then.
                var byWindow = entry.window_choice === true
                return {
                    program: String(entry.program),
                    name: String(entry.name || entry.program),
                    playing: entry.playing === true,
                    remembered: entry.remembered === true,
                    denoised: byWindow ? entry.cleaned === true : entry.remembered === true,
                    byWindow: byWindow
                }
            })
        }
    } catch (error) {
        return null
    }
}

// `text` as one word of the shell the commands run in: a program names itself.
function shellWord(text) {
    return "'" + String(text).replace(/'/g, "'\\''") + "'"
}

// Whether something the person turned on is not happening.
function needsAttention(mic) {
    return !mic.audioAvailable || mic.micFault.length > 0 || (mic.outputEnabled && !mic.outputReady)
}

// What a command that ended with `code` did; "" when it worked.
function actionFailure(code) {
    switch (code) {
    case 0: return ""
    case 10: return "package"
    case 11: return "slow"
    case 12: return "record"
    case 15: return "busy"
    // Saved, but the microphones do not follow it yet.
    case 16: return "saved"
    default: return "failed"
    }
}

// The same for turning noise removal of `changed.program` on or off, with the
// programs as read after it.
function programFailure(code, changed, programs) {
    // Saved, but the filter does not follow it yet.
    if (code === 16) return "filter"
    // `voice remember` also exits 1 with the program remembered all the same,
    // when the filter cannot follow.
    var kept = programs.some(function (entry) {
        return entry.program === changed.program && entry.remembered
    })
    if (code === 1 && changed.enabled && kept) return "filter"
    return actionFailure(code)
}

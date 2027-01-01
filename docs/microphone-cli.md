# biglinux-microphone-cli

The command line of the microphone filter. BigSound's window and `bigsound`
run it for every change of a microphone's chain; it is also the way to read
and change the settings by hand. `biglinux-microphone-cli help` prints the
same commands with their arguments.

The settings live in `$XDG_CONFIG_HOME/biglinux-microphone/settings.json`
(`~/.config` when unset), written under `settings.lock` beside it; a
microphone's own chain lives in BigSound's
`$XDG_CONFIG_HOME/bigsound/microphone-chains.json`, under BigSound's lock.
A change saves first, then publishes the microphones' entries into
BigSound's mirror, which WirePlumber's script plays.

## Commands

| Command | What it does |
| --- | --- |
| `settings` (or none) | Prints the saved settings as JSON |
| `status` | Prints one JSON line with the microphone and voice filter switches |
| `show` | Prints the settings every microphone without its own chain follows, in the words `set` takes |
| `render [<key> <value>]...` | Prints the capture entry those settings would play, changing nothing |
| `set <key> <value>...` | Changes the settings, all or none, saves and publishes them |
| `microphone show <key>...` | Prints each microphone's chain, its own or the shared one |
| `microphone render <key> [<setting> <value>]...` | Prints the entry the microphone would play, changing nothing |
| `microphone set <key> <setting> <value>...` | Changes the microphone's own chain, starting from the shared settings, and publishes it |
| `microphone reset <key>` | The microphone follows the shared settings again |
| `apply` | Publishes the saved settings again and starts the level daemon |
| `autostart` | What the user unit runs as WirePlumber starts: retires what older releases left, then `apply` |
| `calibrate [quick\|position] [<microphone>]` | Sets a microphone's volume while someone speaks and saves where it landed ([Calibrate](#calibrate)) |
| `level-range <low%> <high%>\|off [<microphone>]` | Sets by hand the range the level daemon moves the capture volume in; `off` drops the range |
| `automatic-volume on\|off [<microphone>]` | Evens out the loudness of the voice and lets the level daemon keep it inside what the microphone takes while a program records, or leaves the volume where it is |
| `listen-back <microphone>` | Plays the microphone through the output in use two seconds late, until standard input closes |
| `defaults` | Puts every shared setting back to a first start's and publishes them; the calibrations and the chains of single microphones stay |
| `voice-print show\|record <microphone>\|delete` | VoxLock's recorded voice and whether VoxLock runs here ([Voice print](#voice-print)) |
| `doctor` | Checks the installation end to end; exits 1 when a check fails |
| `agc` | Internal: the level daemon `biglinux-microphone-agc.service` runs |

`<key>` of a microphone is the one BigSound's WirePlumber script gives it:
`<node.name>::<active port>`, or the `node.name` alone. `<microphone>` is a
`node.name`; the commands that show it in brackets take the default microphone
without it.

`show` adds two readings to the settings: `dfn3-tuned` says whether DFN3 is
chosen with `dfn-snr-gate`, `dfn-post-filter` or `dfn-startup-mute` off their
defaults, and `limiter` whether the limiter at the end of each chain holds the
peaks at -1 dBFS, which a file edited by hand can leave off.

## Exit status

| Status | Meaning |
| --- | --- |
| 0 | Done |
| 1 | Refused or failed; the line on standard error says why, and a refused change saved nothing |
| 10 | `set only-my-voice on` without the `voxlock-native` package |
| 11 | `set only-my-voice on` on a computer that does not run VoxLock in real time |
| 12 | `set only-my-voice on` before a voice is recorded |
| 13 | `voice-print record` heard less than 3 s of voice; the earlier voice stays |
| 14 | `voice-print record` was cancelled; the earlier voice stays |
| 15 | Another program holds the lock of the settings, or another `calibrate` runs: nothing was saved, try again. A `calibrate` that could not save may have changed the microphone's volume already, and says so |
| 16 | The settings are saved, but the microphones do not follow them yet; `apply` publishes them again |
| 17 | A settings file cannot be read: nothing changed; mend the file the line on standard error names, or move it away |
| 18 | Another program is recording the voice: nothing changed, try again when it ends |

## The keys `set` writes

Switches take `on` or `off`; percentages 0 to 100. Each key writes one
field of `settings.json`; `microphone set` takes the chain keys only (marked
*chain*).

| Key | Field | Values |
| --- | --- | --- |
| `mic` | `mic_bypass` (inverted); turning it on also turns `noise_reduction.enabled` on when no effect would run | switch |
| `denoiser` *chain* | `noise_reduction.enabled`; on also clears `mic_bypass` | switch |
| `model` *chain* | `noise_reduction.model`; another model also sets `noise_reduction.voice_sensitivity` to its own, 3 for `dfn3` and `voice-isolator` and 1 for `dpdfnet`, unless `voice-sensitivity` comes after it. `voice-isolator` (Maximum) is refused without its plugin, from the optional `voice-isolator-native` package, or on a processor without AVX2 and FMA; it plays only while the noise filter is on, `dfn3` in its place otherwise. `voice-isolator-vulkan` is the same on a graphics card, refused also without F16C or a card that has Vulkan 1.3 | `dfn3`, `dpdfnet`, `voice-isolator`, `voice-isolator-vulkan` |
| `only-my-voice` *chain* | `noise_reduction.only_my_voice`: VoxLock after the noise filter, or alone while it is off; on also clears `mic_bypass` | switch (statuses 10 to 12) |
| `mic-intensity` *chain* | `noise_reduction.strength` | percentage |
| `silence-gate` | `noise_reduction.silence_depth`, 0 to 40 dB | percentage |
| `silence-curve` | `noise_reduction.silence_curve_db` | 10 dB values separated by commas, or `off` |
| `voice-gate-depth` | `noise_reduction.voice_gate_depth_db` | 1 to 60 dB |
| `voice-sensitivity` *chain* | `noise_reduction.voice_sensitivity` | 1 (keeps quiet voices) to 5 |
| `pause-in-silence` *chain* | `noise_reduction.pause_in_silence`: `voice-isolator` and `voice-isolator-vulkan` rest from a second after the last speech until the next; the other models ignore it | switch |
| `dfn-post-filter` | `noise_reduction.post_filter_beta` | 0 to 1 |
| `dfn-snr-gate` | `noise_reduction.min_snr_override_db` | -40 to 0 dB, or `auto` |
| `dfn-startup-mute` | `noise_reduction.startup_mute_ms` | 0 to 1000 ms |
| `echo` | `echo_cancel.mode`; other than `off` clears `mic_bypass` | `auto`, `on`, `off` |
| `compressor` *chain* | `compressor.enabled` | switch |
| `compressor-intensity` *chain* | `compressor.intensity` | percentage |
| `mic-equalizer` *chain* | `equalizer.enabled`; on also clears `mic_bypass` | switch |
| `mic-eq-preset` *chain* | `equalizer.preset` and its points; `custom` plays `equalizer.custom` | a preset's name, or `custom` |
| `mic-eq-points` *chain* | `equalizer.points` and `equalizer.custom`, preset `custom` | twelve points separated by commas, each `frequency/width/gain` (Hz, Q, dB) |
| `mic-eq-auto-volume` *chain* | `equalizer.auto_volume`: the preamp takes back the loudness the points add | switch |
| `mic-eq-automatic` *chain* | `equalizer.automatic`: while `mic-equalizer` is off, each microphone plays the curve learned from the voice on it | switch |
| `output-voices` | `output_filter.noise_reduction.enabled`: the voice filter of the sound you hear | switch |
| `output-model` | `output_filter.noise_reduction.model` | `dfn3`, `dpdfnet` |
| `output-intensity` | `output_filter.noise_reduction.strength` | percentage |
| `output-channels` | `output_filter.channel_mode` | `stereo`, `mono` |
| `equalizer` | `output_filter.equalizer.enabled` | switch |
| `eq-preset` | `output_filter.equalizer.preset` and its points; turns it on | a preset's name |
| `output-filter-notice` | `ui.output_filter_notice`, whether the window explained the voice filter | switch |

Written by other commands: `mic_calibration.devices.<node.name>` by
`calibrate` (the everyday volume and the voice it heard), `level-range`
(`min_volume`, `max_volume`) and `automatic-volume` (`automatic`).

## Calibrate

`calibrate` listens until it hears 3 seconds of voice and the volume has
reached the voice's level, then writes the volume the microphone ended at.
`quick`, the default, starts a round and sets the everyday volume. `position`
measures another place the same person speaks from and widens the range the
automatic level works in.

- It measures with the noise filter at 100 % and the voice detector muting
  what it takes for no voice. With the switch `mic` off it plays that filter
  alone, since the person records without effects.
- It brings the voice toward -9 dBFS and never lets its loudest frame pass
  -7 dBFS: past that the volume only goes down.
- A pause ends nothing while the volume still has a way to go: the pass waits
  for more voice, 20 seconds at most. A gap between words, the detector
  closing or a frame 20 dB under the voice moves nothing. Only 1.5 seconds of
  that quieter voice, counted across pauses, become the voice's new level.
- SIGTERM or Ctrl+C cancels it and tries to restore the volume of the
  microphone it started on. After SIGKILL or a power loss the volume stays
  where the pass had it.

It prints one JSON line per step:

```text
{"step":"measuring","filtered":true}
{"step":"listening","voice_seconds":1.2,"wanted_seconds":3.0,"progress":0.41}
```

`filtered` is false where the microphone's graph cannot run (a pro-audio
profile, a refused plugin), so other sounds count too. `listening` comes at
each tenth of a second of voice or hundredth of the pass, and `progress`
reaches 1 as the volume is set.

## Voice print

`voice-print show` prints one JSON object: `installed` (the `voxlock-native`
package), `realtime` with `cpu_seconds_per_minute` and `realtime_limit`,
`voice` (one is recorded) and `error`, why a measurement did not run.

`voice-print record` counts the 50 ms stretches in which it hears someone
speaking: the peak at least 6 dB above the noise, with the rhythm of
syllables. A steady noise never counts, but another person or a TV does. It
stops at 6 s of voice or 20 s of sound and prints one JSON line per step:

| `step` | Other fields |
| --- | --- |
| `preparing` | |
| `listening`, twice a second | `voice_seconds`, `wanted_seconds`, `elapsed_seconds`, `limit_seconds`, `too_quiet` |
| `saved` | `voice_seconds` |
| `failed` | `cause`, and `voice_seconds` or `message` where they apply |

SIGTERM, Ctrl+C or a closed standard input cancels it. The new voice replaces
the file at once, readable by its owner alone. A recording that fails leaves
the earlier voice as it was, with one exception: a `message` that the
microphones still play as during the recording says that their filters did not
come back, and a recording that had heard enough voice was saved by then.
`voice-print delete` turns `only-my-voice` off in every chain before it deletes
the file.

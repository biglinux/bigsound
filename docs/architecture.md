# BigSound architecture

How the parts of BigSound fit together: who processes the sound, who keeps
the settings, and how the window stays current without polling. The crate
map is in [CONTRIBUTING.md](../CONTRIBUTING.md#crate-map), and what each
module does to the sound is in [processing.md](processing.md).

## The problem

A typical audio processor creates a virtual output, and each application
has to play into it. When the person switches headphones in the sound menu,
the application follows and loses the processing.

BigSound puts the chain inside the output device itself. The output chosen
in the sound menu stays the output, and everything that plays on it goes
through the chain.

## The parts

```text
                    ~/.config/bigsound (files, under .lock)
                     ▲
 bigsound (CLI) ─────┤        bigsound sync (bigsound-sync.service,
 bigsound-app        │          at each WirePlumber start)
   bigsound-core     │
   bigsound-audio ───┴──────────► bigsound-devices metadata
                                  (enabled, entries, revision)
                                              │
                    PipeWire ◄── WirePlumber + bigsound/processing.lua
                                  (puts on each output the graph and
                                   the controls of its entry; publishes
                                   listening in the bigsound metadata)
 mixer pages ─ bigsound-audio

 $XDG_RUNTIME_DIR/bigsound/faults ──► bigsound-faults.path
                                      └► bigsound notify-faults
                                         (notification, while a mark stands)
```

- **WirePlumber** loads the script `bigsound/processing.lua` and the
  configuration `80-bigsound.conf`. The script is the only one that writes
  graphs and controls into the converters of the outputs. While the
  `enabled` key of the `bigsound-devices` metadata is `true`, it puts into
  the converter of each ALSA and Bluetooth output the filter graph that the
  device's `device.<key>` entry names, and then the controls of that entry.
  The key is the output's `node.name`, `::` and the name of the card's
  active route (`Route`), the same one pipewire-pulse shows as the active
  port. Switching the connector (headphones in place of the speaker)
  switches the key, and the script applies the entry of the new one.
  WirePlumber keeps this metadata in its state directory, and the script
  touches no converter before it reads it. A converter the script sees for
  the first time with processing off, or on a device in Original sound,
  loses any graph PipeWire kept from before. The graph takes slot
  `audioconvert.filter-graph.7` of the converter, and the delay of several
  outputs (below) takes `audioconvert.filter-graph.8`. PipeWire keeps the
  graph descriptions of a converter in a table of 9 slots indexed by that
  number, from 0 to 8, and runs the highest number first. WirePlumber's
  `node.filter-graph.rules` number theirs from 0, and BigSound takes the
  last two. After it applies, the script states in the `bigsound` metadata,
  in `listening`, which output is the default, by key, the graph it has and
  the profile Automatic picks for it.
- **Automatic** is decided by the script, also with no BigSound program
  running. Each output plays the profile of the last rule in the
  `bigsound.rules` section that matches it, by the node's properties, by the
  active route and by what the person said about it (headphones or a speaker:
  the `output.<key>` entry of `bigsound-devices`). An output no rule matches
  plays Original sound, and `listening` says it is `unknown`, so the window
  asks about it; one that a `node.software-dsp.rules` filter of WirePlumber
  processes plays Original sound too. The profile comes from the
  `bigsound.profiles` section, which holds each bundled profile as
  `bigsound-core` builds it into an entry; a cargo test checks that both match.
  The person's own profile of the same name, the `profile.<name>` entry, plays
  in its place. An entry the person chose (`chosen`) always applies. An entry
  written for the Automatic profile (`automatic`) applies while the rules pick
  that same profile; after that, the script plays the profile the rules pick
  now.
- **The files in `~/.config/bigsound`** hold the state: whether processing
  is on, what each device plays and what the person said about each output,
  the person's own profiles and the **Voice** programs. The
  `bigsound-devices` metadata is their mirror for the script. It holds
  `enabled`; the entry of each device where the person left a setting or a
  choice (at most the 16 of `device-controls.json`: the graph, the head
  model, the angle, the value of each control and whether the person chose
  the profile); what the person said about each output; the person's own
  profiles under a bundled one's name (`profile.<name>`); the programs
  remembered in **Voice** (`voice.program.<program>`); and `revision`. A
  device without an entry plays what Automatic picks.
- **bigsound-core** is the library with the BigSound state that does not
  depend on a service. It reads and writes the files of
  `~/.config/bigsound`, validates the profiles, bundled and the person's
  own, gives the value of each control, builds the entry of each device and
  says what to write or delete in `bigsound-devices`. Only the `sound`
  module talks to PipeWire, through the `bigsound-audio` connection.
  `bigsound-audio` does not depend on `bigsound-core`, so another program
  can link only the graph reader. Every program that changes the files goes
  through the same function. It locks `~/.config/bigsound/.lock`, reads the
  files again, applies the change, writes what changed by atomic replacement
  and returns the mirror writes to the program, which publishes them before
  it unlocks. If publishing fails, the files go back to what they were. Each
  change adds one to `revision`, written last, so that whoever follows the
  metadata knows another program changed the state. The same files
  published again also add one when the mirror changes (bundled profiles
  the package changed, a mirror WirePlumber lost). A JSON file of a newer
  version than the program knows is refused, and nothing is written.
- **bigsound** (the command line) and **bigsound-app** (the window) link
  `bigsound-core` and `bigsound-audio` and do the work on their own, through
  the same functions. They read the files and `listening` to show the state.
  They change the files under the lock (`bigsound-core::change`), publish
  the mirror through `bigsound-core::sound` (`Sound`) and wait for
  WirePlumber to receive it. The refusals the person can resolve (no device
  in use, BigSound's configuration not loaded in WirePlumber, a file of a
  newer version, the lock held by another program) each have their own
  type, which the window states in its own words. Neither of them asks a
  service. A SOFA file becomes a head model in a child process: `bigsound`
  itself, with the internal subcommand `build-head-model`, found next to the
  program that starts it (`/usr/bin`, or `target/release` in the tests). It
  reads the file, limits its own memory and CPU time, confines itself with
  Landlock to writing only in the new folder where it builds the sets, gives
  up the right to open sockets with a seccomp filter and is killed after two
  minutes. The sets move into place with a single `rename` only when all of
  them are ready (`bigsound-core::heads`).
- **No BigSound process stays running.** WirePlumber is the only one that
  stays. Two systemd user units do the rest, and neither runs on the login
  screen (`ConditionUser=!@system`). `bigsound-sync.service` runs `bigsound
  sync` at each WirePlumber start (`WantedBy=`, `PartOf=` and
  `After=wireplumber.service`), at login and after a restart. It waits up
  to 30 s for WirePlumber to create BigSound's metadata, publishes the
  mirror of the files again under the lock (a mirror WirePlumber lost,
  files changed while it was stopped, bundled profiles the package
  changed), turns the **Voice** filter on or off according to the
  remembered programs and exits. `bigsound-faults.path` is the other one;
  see [Plugin faults](#plugin-faults).
- **The LADSPA plugins** (BigBass, BigClarity, BigSpace, BigCross, BigEq and
  BigLoud) process the sound inside PipeWire, one node each for both
  channels; BigBass, BigClarity, BigEq and BigLoud's true-peak detector
  compute the two channels with the same instructions. The HRTF uses
  PipeWire's built-in convolver and mixer.
- **bigsound-app** reads and changes the state as the command line does.
  The Programs, Sound outputs, Microphones and Devices pages read and write
  volumes and targets directly in PipeWire, through the `bigsound-audio`
  crate. A SOFA file is built outside the main loop, by the same child
  process as on the command line.

PipeWire loads the plugins of a device graph only from its LADSPA path. So
the package installs the plugins in `/usr/lib/ladspa`.

## The metadata

Two WirePlumber metadata objects carry everything between the programs and
the scripts. Every key sits on subject 0, and the values other than single
words are JSON. The names are constants of `bigsound_core::metadata` and
`bigsound_core::voice`.

An output's `<key>` is its `node.name`, `::` and the active `Route` of its
card, such as
`alsa_output.pci-0000_00_1f.3.analog-stereo::analog-output-headphones`, or
the `node.name` alone where the card has no `Route` for it. It is the
`<sink>::<active port>` a PulseAudio client builds. A microphone's key is
built the same way.

`bigsound-devices` holds what the programs ask for. WirePlumber keeps it
across restarts. Only BigSound's programs write it, under the lock of the
files, except for the fault marks, which the script writes too.

| Entry | Value | Read as |
|---|---|---|
| `enabled` | `true` or `false` | Processing of the outputs; absent means off |
| `device.<key>` | `{"graph", "model", "azimuth", "elevation", "voicing", "params", "chosen" or "automatic"}` | What an output plays: `graph` is `chain`, `original` or `limiter`, `params` maps `<node>:<control>` to a value |
| `output.<key>` | `{"headphone", "speaker"}` | What the person said the output is |
| `profile.<name>` | an output's entry without `chosen` or `automatic` | The person's own profile under a bundled one's name |
| `multi-output` | `{"outputs", "sync_ms"}` | [Several outputs at once](#several-outputs-at-once) |
| `voice.program.<program>` | `1` | A program remembered in **Voice** |
| `microphone` | `1` | The microphones take their graphs; absent or anything else takes them out |
| `capture`, `capture.<key>` | `{"graph", "model", "params", "canceller", "fallback", "for-leveling", "calibrating"}` | What every microphone plays, and one with a chain of its own; `graph` is `voice` or `original` |
| `leveling` | `{"<node.name>": <bool>}` | Microphones whose automatic volume differs from the default: on, except in a pro-audio profile |
| `echo-cancel` | `{"mode": "auto", "on" or "off"}` | When the echo canceler loads |
| `canceller-restart` | a new value | Loads the canceler again: its plugin saw the reference arrive late, which only a new load realigns |
| `voice-filter` | `{"model", "channels", "description", "params"}` | The filter **Voice** sends streams through; `channels` is `mono` or `stereo` |
| `fault.<label>` | `1` | A failed plugin, by its LADSPA label ([Plugin faults](#plugin-faults)) |
| `revision` | a count | Written last in each change |

`bigsound` holds what is true now. It does not survive a WirePlumber
restart, and the script writes all of it but the last three rows.

| Entry | Value | Tells |
|---|---|---|
| `scripts` | a number | What the loaded scripts can be asked for ([The chain](#the-chain)) |
| `device-caps` | the `bigsound.device-caps` section | The limits of each kind of output |
| `listening` | `{"key", "description", "graph", "automatic", "unknown", "multichannel", "surround", "fault"}` | The default output and what its converter holds: `graph` is `<model>@<azimuth>,<elevation>`, `limiter`, `original`, or `off` while processing is off. Absent while the default is no ALSA or Bluetooth output |
| `capturing` | `{"<key>": {"graph", "model", "fault", "canceller", "fallback", "calibrating", "hardware_volume"}}` | What each microphone holds: `canceller` when its graph runs in the echo canceler, `fallback` why it is not the graph the person chose. Absent while the microphones' switch is off |
| `canceller` | `{"loaded", "reason", "fault"}` | Whether the echo canceler is loaded; the reason is `on`, `speakers`, `off`, `headphones`, `fault`, `no-microphone` or `failed` |
| `cleaning` | `{"loaded", "reason", "fault"}` | Whether the voice filter is loaded; the reason is `chosen`, `none`, `fault` or `failed` |
| `tap` | `{"node", "token"}` | The output whose sound the window's equalizer reads ([Level meters](#level-meters)) |
| `voice.stream.<object.serial>` | `1` or `0` | The window's choice for one stream |
| `voice.kept.<object.serial>` | `1` or `0` | The same, from `bigsound voice stream` |

## The chain

```text
applications ─► BigBass ─► BigClarity ─► BigSpace ─► BigCross ─► HRTF ─► BigEq ─► Correction ─► BigLoud ─► hardware
```

The correction is two nodes of the `big_correction` label, which lives in
the same library as BigEq (`libbig_eq.so`), one per channel
(`correction_l` and `correction_r`). Its controls go into each device's
entry like those of the other modules. With a correction: the preamp and
the four fields of each band. Without one: only the preamp and the gains at
0 dB, which is enough for the bands to settle flat whatever shape they
hold. The profiles bundled in the configuration carry these flat values
too, for a device that goes back to playing the Automatic profile. The
correction lives in `corrections`, in the device's entry in
`device-controls.json` (`bigsound_core::correction`), and
`bigsound_core::equalizer_apo` reads the Equalizer APO file.

During the hearing test, the window writes into the metadata, without
touching the files, the entry of the output in use with every module
neutral. It keeps the same head model and angle (the graph does not
reload) and plays no correction, headphone or hearing. The tones
(`AudioCommand::HearingTone`, from −80 to −20 dBFS, on one channel only)
reach one ear only that way. At the end, or on cancel, the window writes
the entry from the files again. If the window crashes during the test, the
next change by any program, or the `bigsound sync` of the next WirePlumber
start, writes the entry from the files.

Each processed output has its own copy of the chain, with the controls of
its profile, in case an application plays directly on it. With no BigSound
program running, the script keeps applying what is in the metadata. A
device that comes back, or a switched connector, receives the entry written
before. A device never seen before receives the profile Automatic picks for
it.

A loaded graph starts with the values in the configuration text. So the
script sends the controls of the entry in a second `Props` update, right
after the one that loads the graph: PipeWire drops controls that arrive in
the same update as the graph. After that, only the controls that changed
go out. The gains of the HRTF mixers change in up to 16 steps of 15 ms,
because a mixer that jumps from one gain to another clicks. A new entry
stops the remaining steps and continues from where they are. Changing the
head model, the angle or the HRTF mode loads the graph again, with the
impulse response files of the new model, angle and voicing; with the HRTF
off its convolvers load a silent response, which costs nothing.

The device applies the system volume itself, in the hardware mixer when
there is one, once. The graph does not apply the volume again.

The `bigsound.device-caps` section limits, by the output's `device.api`,
what the graph receives, whatever the entry or the profile. Each control in
`max` stays at most at its value, each one in `min` at least at its value,
and `original` is the graph that Original sound loads. Bluetooth codecs
clip a full-scale signal (SBC and aptX above 0 and −0.5 dBTP, AAC above
−1.5 dBTP). So a Bluetooth output keeps the limiter on, with the ceiling at
−1.5 dB at most, and in Original sound it keeps the limiter graph. The
script publishes the section in the `bigsound` metadata, in `device-caps`,
and `bigsound status`, the window and `bigsound doctor` use it to say what
the graph actually has.

WirePlumber keeps the scripts it loaded until it restarts, so after an update
the programs may be newer than them. The script publishes the version of what
the programs may ask of it, `scripts`, in the `bigsound` metadata
(`SCRIPTS_VERSION`, in `processing.lua` and in `metadata.rs`). Raise both when
a program asks something that the scripts of earlier releases ignore: a graph
they do not know, an entry they do not read. With a lower version, or none,
the window's banner, `bigsound status` and `bigsound doctor` ask for the sound
service to be restarted.

## Original sound

A device in Original sound (the `original` profile) does not load the
chain. Its entry in `bigsound-devices` names the `original` graph. The
script takes the graph out of the converter, or never puts it there, and
sends no control. On a Bluetooth device the script loads instead the
`bigsound.limiter-graph` section of the configuration: only BigLoud, with
the limiter at −1.5 dB. Each mirror write puts the entries before
`enabled`, and WirePlumber keeps them when it restarts. So a device in
Original sound never receives the chain, not even for an instant, not even
when it comes back with no BigSound program running.

The command line and the window refuse to change the controls while the
device in use is in Original sound. The Automatic rules pick Original sound
for a card in the pro-audio profile (`device.profile.pro` on the node),
unless the person said what it is, for a Bluetooth device in a call, and
for an output no rule knows.

An output whose only port is mono, as WirePlumber's
`node.features.audio.mono` makes it, plays the graph with that channel fed
to every input: the converter would leave the others silent.

An output of more than two channels plays Original sound whatever its entry
names, and `listening` tells it as `multichannel`. The chain is stereo:
PipeWire's converter would run it once per pair of channels, and the pairs,
each with its own dynamics, would lose their balance.

## 5.1 and 7.1 on headphones

A stereo output that Automatic takes for a headphone, whatever profile it
plays, shows itself as 7.1 while its graph holds an HRTF voicing. The
`bigsound.surround-graph` section goes in front of its graph then and puts
the side and rear channels around the listener; `listening` tells it as
`surround`. No virtual output is made: a second one would show in every
sound menu and take a volume of its own.

The change is made on the node as it is, with its name, its volume and its
place as the default. The script removes the output's links, suspends the
node, gives its ALSA device the eight channels in `Props`, sets its ports anew
through WirePlumber's session item and asks for the links again. While
the ports are missing, about 20 ms, WirePlumber chooses no default output
and links nothing: an output without ports is no candidate, and the sound
would jump to another one.

pipewire-pulse tells programs the channels of the device, not of the ports, and
browsers and games send what they read there. So an ALSA headphone opens its
device through the PCM `bigsound71` of
`configs/alsa/70-bigsound-surround.conf`, which has eight channels and plays
the first two: the graph has mixed the others into them by then. ALSA finds no
PCM of ours behind the prefix of a UCM profile, so a rule in `80-bigsound.conf`
opens the plain `hw:` device of UCM headphones without that prefix. A Bluetooth
headphone and an ALSA one still behind a prefix get only the eight ports:
programs read two channels of them, and those that send more are placed all the
same.

The card's `Route` keeps two volumes, so a mixer that lists every channel
shows the headphone's other six at 0 %. Nothing plays quieter for it: the
graph has placed them in the front pair before the volume.

A device that does not open that way, as when the ALSA file is not
installed, fails once: the script puts the output back in stereo and leaves
it there while its node lives. While several outputs play at once, headphones
stay stereo too: a program sends the channels of the output in use, and a
stereo output beside it would get the front pair alone.

## Several outputs at once

Playing in more than one place creates no virtual output. The script
`bigsound/multi-output.lua` reads the `multi-output` entry of
`bigsound-devices`, `{"outputs": [<node.name>...], "sync_ms": <ms>}`. The
entry exists while the person has chosen two outputs or more
(`multi_output` in `device-controls.json`, up to 8, with the sync offset
from −200 to 200 ms). Each playback stream WirePlumber linked to the
default output receives from the script a link from each port to the port
of the same channel of each other chosen output. A stream with its own
target (`target.object` in the `default` metadata, which the Programs page
and `state-stream.lua` write, or in its properties) stays on its target
only. The links follow streams, outputs and the default output. Without
the entry, the script removes only the links it made.

While the entry exists, each output that plays along has PipeWire's
built-in `delay` (the `bigsound.sync-graph` section) in its converter. The
delay sits in a slot of its own, `audioconvert.filter-graph.8`, above
BigSound's graph, which keeps running: loading the delay does not reload
the chain. The delay of each output is the latency of the slowest one minus
its own, read from the `Latency` param of the input ports (the latency up
to the hardware). It adds `sync_ms` on the outputs that are not the
default, subtracts what all of them would wait, and stops at `max-delay`
(0.5 s). The script reads the latency again when the params of a port
change, without a timer. A new latency or `sync_ms` changes only the
`Delay (s)` control. The `delay` reports no latency of its own, so the delay
does not feed back into the calculation. A converter the script sees for
the first time at a WirePlumber start loses any delay left from before.

The reported latency is the one PipeWire knows: the card's buffer and the
Bluetooth codec delay that BlueZ declares. Nobody reports what the speaker
or the TV adds after that, and the sync offset exists for that.

## The echo cancellation reference

The microphone filter's echo cancellation uses what the speaker plays as
its reference, read from the device's monitor. The monitor sits before
BigSound's graph. With the nonlinear modules (synthetic bass, treble
enhancement, compressor), that reference does not match the sound that
comes out, and part of the echo returns to the call.

So the same graph also runs on the canceler's reference stream
(`echo-cancel-sink`) while processing is on. It uses the entry of the
device the stream is linked to, or of the default output while it is linked
to no output (another application's filter, or nothing yet). Without echo
cancellation this stream does not exist, and nothing changes. The
measurement of the echo removed in each case is in
[VALIDATION.md](VALIDATION.md#echo-canceler-reference).

## The chosen device without ports

At the start of the session, the login screen's PipeWire can still hold a
card while the person's PipeWire starts, and the node that card creates
comes without ports. WirePlumber then plays elsewhere for the whole
session, with the person's choice still standing. The script
`bigsound/reopen-chosen.lua`, on any desktop, checks once per WirePlumber
start the output and the input that `default.configured.audio.sink` and
`default.configured.audio.source` name. 2 s after the node appears, if it
is still there without ports, the script sets the card to the `off` profile
and returns it to the profile it was in. Neither change is saved, so
WirePlumber never stores the card as off. The script does not touch a card
with ports.

## Voice in programs

No BigSound process stays running for **Voice**. The rules live in
`bigsound-core` (`voice`), which the window and the command use:

- A remembered program (`voice-programs.json`) becomes the entry
  `voice.program.<program>` = `1` of the `bigsound-devices` mirror, written
  with the file, under the same lock (`Sound::change`). WirePlumber keeps
  the mirror across restarts.
- A choice for a stream (a tab) goes into the `bigsound` metadata, which
  does not survive a WirePlumber restart. The window writes
  `voice.stream.<object.serial>` = `1` or `0`, which lasts only while it is
  open: it deletes its entries when the stream ends and when it closes.
  `bigsound voice stream`, which the applet runs, writes
  `voice.kept.<object.serial>` and removes the window's entry; the window
  never touches it, and refuses to write it while the scripts loaded in
  WirePlumber are those of an earlier release (see `scripts` above). The
  script deletes both entries of each stream that ends, so a window that did
  not close leaves none behind.

The script `bigsound/voice-cleanup.lua` reads these entries when WirePlumber
links a stream (the stream's entry outweighs the program's), and sends the
chosen streams to the voice filter's `output-biglinux` output. A stream's
`voice.stream` entry outweighs its `voice.kept` one.

`processing.lua` loads the filter inside WirePlumber while a program is
remembered or a stream is chosen, and while the `voice-filter` entry that
the microphone filter publishes in the mirror allows it (its main switch
on). There are two objects. The first is the output `output-biglinux`, a
`support.null-audio-sink` node of the script itself. Behind it sits a
`libpipewire-module-filter-chain` as a `LocalModule`. It reads the output's
monitor, runs the voice graph of the chosen model (the same as in
`bigsound.capture-graphs`, mixed down to one channel in mono, or run once
per side in stereo) with the controls of the entry, and plays on the device
in use. Another model, channel mode or control reloads only the chain,
after 500 ms without change. The output stays, and so do the streams inside
it, because Chromium pauses the page when the output disappears. With
nothing chosen, both go.

A fault mark on a plugin of the graph refuses the chain. The canary counts
each load and each start of it as `voice-filter` and marks the model after
two that did not run for 5 s, because a crash inside WirePlumber leaves no
file. Refused or not loaded, the chain takes the output with it, and the
streams play without the filter on the device in use. `processing.lua`
states in `cleaning`, in the `bigsound` metadata, whether the filter is
loaded and why. The window, `bigsound voice status`, `bigsound status` and
`bigsound doctor` read it there. The filter's settings (model, intensity,
channels) still belong to the microphone filter. The window and `bigsound
voice set` run the `biglinux-microphone-cli set` next to the program, which
writes and publishes the entry again.

Moving the stream through the `default` metadata would make WirePlumber
remember the target per application, and every browser tab would follow.
So BigSound does the routing with its own metadata.

## The microphone filter

The microphone noise filter, called "the microphone app" in the code, lives in
the same repository and the same package, with its own processes and settings:

```text
 BigSound window          Plasma applet   bigsound voice / Voice in Programs
          │                       │                    │
          └──────────► biglinux-microphone-cli ◄───────┘
                       (microphone and voice
                        filter settings, reconciliation)
                                  │ ~/.config/biglinux-microphone
                                  │   settings.json
                                  ├──► capture, microphone, echo-cancel and
                                  │    voice-filter in bigsound-devices
                                  ▼
     biglinux-microphone-cli agc (-agc), on demand

 WirePlumber + bigsound/processing.lua (loads the echo canceler and the
                                        voice filter)
              + biglinux/echo-cancel-routing.lua
              + biglinux/output-filter-not-default.lua
```

- **`biglinux-microphone.service`** runs `biglinux-microphone-cli autostart`
  at each WirePlumber start (`WantedBy=wireplumber.service`), and never for
  a system or login-screen account (`ConditionUser=!@system`). The command
  retires what old versions left in the account, publishes the settings and
  starts the automatic level unit, the only part of the filter that keeps
  running. A change made in the window, in the applet or with
  `biglinux-microphone-cli set` applies in the same command, which then
  publishes the microphones' entries (see "The filter inside the
  microphones").
- **The echo canceler runs inside WirePlumber.** The command publishes the
  `echo-cancel` entry (the mode), and `processing.lua` loads
  `libpipewire-module-echo-cancel` as a `LocalModule` when the mode is `on`,
  or `auto` with an output the microphone hears: not with headphones or a
  headset, by the form factor or the port of the output in use. It captures
  the default microphone as a smart filter (`filter.smart.target`) and
  reloads when the output, the port or the microphone change, after 500 ms
  without change, so that it estimates the echo's delay on the new path. A
  change of WirePlumber's `node.features.audio.*` settings reloads it too:
  WirePlumber then lays out every stream again, and the canceler's mono
  streams would keep only the left channel. A GTCRN crash brings down
  WirePlumber, which restarts through its unit. The canary counts each load
  and marks `fault.spa_aec_gtcrn` after two that did not run for 5 s, and
  with the mark the canceler does not load. `processing.lua` states in
  `canceller`, in the `bigsound` metadata, whether the canceler is loaded
  and why.
- **The WirePlumber policy** links the canceler's capture to the
  microphone whose smart filter is `echo-cancel-source`, pins the
  canceler's reference to a physical output, and keeps the
  `output-biglinux` output filter from becoming the default output. Capture
  and reference are linked only while a program records from the canceler,
  directly or through a loopback or filter: the microphone closes with the
  last one, whatever records another microphone or only shows a level. While
  the canceler runs, whoever records from that microphone records from
  `echo-cancel-source`, and `processing.lua` puts the microphone's graph on
  its converter, after the cancellation: one graph per microphone, in a
  single node.
- **The window is BigSound's.** The **Speak** page and the ⌄ of each microphone
  read and change everything through the `biglinux-microphone-cli` next to the
  program. The Plasma applet runs the same command (`status` and `set`),
  removes noise from what plays with `bigsound voice status --json`, `stream`,
  `remember` and `forget` (turning the voice filter's noise reduction on with
  `set output-voices on` when it was off), and its settings button runs
  `bigsound-app`. The applet and the name of the voice filter's output
  translate through the `biglinux-microphone` domain, separate from `bigsound`.
- **Voice** uses the voice filter `processing.lua` loads (see "Voice in
  programs"), whether the microphone filter's main switch is on or not.

The settings live in `~/.config/biglinux-microphone/settings.json`, and a lock
file beside it serializes the writers. A file that does not parse is reported
and left as it is, and one that names a model the filter does not know plays
DFN3. Three readings stay apart: what the person saved, what applies (the main
switch turned off changes nothing saved) and what the graph reports it runs.
[microphone-cli.md](microphone-cli.md) lists every command, setting and exit
status of `biglinux-microphone-cli`.

## The microphones' data loop

PipeWire runs the processing of each device in a data loop, a realtime
thread. With a single loop, a graph that runs late on a microphone delays
every output. The file
`/usr/share/pipewire/pipewire.conf.d/60-bigsound-capture-loop.conf` creates
a second loop, `data-loop.capture` (PipeWire shows the name cut to
`data-loop.captu`), and puts the ALSA microphones on it (`media.class`
`Audio/Source` with `device.api` `alsa`). Every node that names no loop
goes to `data-loop.0`, the `data.rt` class. Without this rule, PipeWire
1.6.10 put the outputs' timer and the `Dummy-Driver` on the microphones'
loop. A graph that links a microphone to an output (the echo canceler's
reference, hearing your own voice) keeps following the microphone, which
drives the graph. Bluetooth microphones are WirePlumber nodes and stay on
its loop.

PipeWire reads the file when it starts. Installing or changing the file
takes effect from the next PipeWire start (log out and back in, or
`systemctl --user restart pipewire.service`).

## The filter inside the microphones

The noise filter runs inside the converter of each microphone, like the
chain on the outputs. `processing.lua` acts while the `microphone` key of
`bigsound-devices` is `1`. Each ALSA microphone receives the `voice` graph
of the `bigsound.capture-graphs` section for the chosen noise model, with
VoxLock after it for Only my voice (on a mono microphone; on a stereo one,
both channels are summed, filtered once and copied back). It carries the
whole chain of the microphone app: noise model, Only my voice, equalizer
and BigLoud as compressor and limiter. The two high-pass filters and PipeWire's
own `noisegate` stay open: no setting moves them. Then come the controls of the microphone's
`capture.<key>` entry, with the key built like that of the outputs, or of
the `capture` entry, which applies to every microphone without an entry of
its own. A setting of the app reaches the graph as a control, without
reloading it; another model, or a voice gate switched on or off, loads the
graph again. The noise models and VoxLock load as `<label>_deferred` of
their packages: each runs on a worker thread of its own, so a model late
under load delays the voice instead of cutting the audio: the worker plays
silence only while its delay grows, keeps that delay while the load returns,
and gives it back in quiet stretches once it has kept up for 5 s. Under a
load that leaves too little CPU for long, short gaps remain, and VoxLock
rests its separator, letting other voices through, until its worker catches
up. Fault marks and the canary name them by the plain label, which their
fault files hold.

The microphone app writes these keys. `pipeline::capture` of
`biglinux-microphone` builds them from `settings.json`, and
`biglinux-microphone-cli` publishes them after each change of the settings,
through `Sound::change_mirror` of `bigsound-core`. It does so under the lock
of BigSound's files and after releasing the lock of its own settings. The
two are never held together, and the settings are read again under
BigSound's lock, so whoever publishes last has read the newest file.
`bigsound sync` publishes them again at each WirePlumber start.
`biglinux-microphone` depends on `bigsound-core`, which never depends on it
in return; `bigsound-cli` reaches the renderer through it.

A microphone can have its own chain: noise filter, model, intensity,
equalizer, compressor and voice detection. Echo cancellation, the voice
gate's depth and the main switch still belong to the app. `microphone-chains.json` in `~/.config/bigsound`
holds, by microphone key, the whole chain of each microphone that has one,
in the sections of `settings.json` (`noise_reduction`, `compressor` and
`equalizer`). A microphone without one follows the app, and the `gate`,
`hpf` and `deesser` sections of an older file are ignored. The file
belongs to BigSound (version, lock, atomic replacement), and its content to
the microphone app. The app builds one `capture.<key>` entry per stored
chain and deletes the others, whether the microphones are on or not.
`biglinux-microphone-cli microphone set <key> <setting> <value>...` changes
a chain. It starts from the app's settings when the microphone still
follows the app. `microphone reset <key>` goes back to the app. Both write
the file and publish under BigSound's lock. `microphone show` states each
chain in the words of `set`, and `microphone render` prints the entry a
setting would produce, without writing anything. BigSound's window
publishes that entry at each step of a dragged control and writes when the
control stops. A change in the app rebuilds the `capture` entry and leaves
the microphones' own entries as they are.

The app's settings, which every microphone without its own chain follows,
change through `biglinux-microphone-cli set <setting> <value>...`, which
accepts several pairs and writes all of them or none. `show` states them in the
words of `set`: the main switch `mic`, the echo cancellation mode `echo` and
the chain, which holds the voice gate's `voice-sensitivity`. `dfn3-tuned` says
whether DFN3 is chosen with `dfn-snr-gate` or `dfn-post-filter` off its
default, and `limiter` whether the limiter at the end of each chain holds the
peaks at −1 dBFS, which hand-edited settings can leave off. `render` prints the
`capture` entry a setting would produce, without writing anything. Speak uses
them, as the ⌄ of each microphone uses its own.

The volume of each microphone also belongs to the app, which stores it by
`node.name`. `calibrate` listens to the person speak and sets the volume:
[microphone-cli.md](microphone-cli.md#calibrate) says how it measures and what
it prints. It publishes the microphone's chain marked `"calibrating": true`
and measures once the script echoes the mark in `capturing`, or, when no echo
comes within 3 seconds (a WirePlumber started before an update), from the
graph `capturing` tells. A setting saved meanwhile puts the microphone's own
chain back and fails the pass. `level-range` bounds the automatic level by
hand, `automatic-volume` says whether it moves the volume at all, and
`listen-back` plays the microphone on the output in use two seconds later.
The ⌄ of a microphone runs these commands with its `node.name`.
`microphone_leveling` of `bigsound-core` reads from `settings` whether a
measurement happened, whether the volume is automatic and what the range is.

The level daemon (`biglinux-microphone-agc.service`) follows only the
microphone in use, while a program records from it. It sleeps until the graph,
the settings file or its own audio gives it something to do, reads volume and
mute from the microphone's `Props` and writes through WirePlumber, which
keeps the policy of the ALSA mixer: with `wpctl`, or with `pactl` where the
channels differ, since `wpctl` writes one volume to all of them.

The voice's loudness is Even out's ride's to set: `processing.lua` turns
`bigloud:ride` on for each microphone whose volume is automatic, which the app
tells in the `leveling` entry where it differs from the default. With every
filter off the `capture` entry then still asks for the voice graph, marked
`for-leveling`, and the script loads it only where the volume is automatic.
The master switch alone gives the original sound.

The daemon only keeps the voice inside what the microphone's converter takes,
so it judges the voice as it was before the ride. It undoes the ride and Even
out on the sound it already records (`EvenUndo` in `big-loud`). How far Even out's ride moves the
voice cannot be worked out from that sound, so BigLoud tells it:
`processing.lua` sets each microphone's `bigloud:even_tap` to a hash of its
`node.name`, and BigLoud writes the decibels under that token in
`$XDG_RUNTIME_DIR/bigsound/even-out` (`big-tap`), one store a run.

PipeWire applies its own part of a microphone's volume (`softVolumes` in the
microphone's `Props`) after the filter graph, except where the graph runs in
the echo canceler: raised past the microphone's own range, it undoes what Even
out did and clips. So while the ride plays before it, the daemon and a
calibration pass never set more than 100%, and a microphone with no volume of
its own stays at 100%: the ride raises a soft voice instead. A mixer with
coarse steps leaves PipeWire the remainder, which the daemon trims past 0.5
dB. The card says whether it has one (`route.hw-volume` of its Route), which
`capturing` passes on as `hardware_volume`; where the card does not say, a
volume under 100% that PipeWire applies whole tells it has none.

Without the noise filter the microphone plays its noise, and the daemon
would take that noise for part of the voice. Its own recording then runs DFN3
at full strength (`audioconvert.filter-graph.0` of the `pw-cat` stream), and
so does a calibration pass. Programs still record the microphone unfiltered.

DFN3 reads the level of a sound as well as its shape: a voice that peaks
under about −30 dBFS, as from a microphone left low, it takes for noise and
removes. So each `dfn3` graph raises the sound 18 dB before it and lowers it
as much after (`louder` and `quieter`), and the daemon's recording, which
also hears the volume, 24 dB. DPDFNet needs neither.

The daemon's rules (`agc/input_level.rs`):

- Two frames of speech over −3 dBFS within a second overload the converter:
  the volume falls 6 dB at once, and rises no further than that until the
  recording ends or somebody sets it. In a graph that mixes two channels down
  the bar is −9 dBFS, since a voice that arrives in one is halved.
- A voice whose loudest second of the last minute of speech peaks under
  −30 dBFS is too faint for the converter: the volume rises toward −15 dBFS,
  3 dB each half a second at most. Somebody farther away, or a television
  between two sentences, does not lower that loudest second, so neither raises
  anything. A mixer that answers none of four raises goes back to where it was.
  With a mixer of coarse steps, the first step past −15 dBFS ends the rise.
- Between the two nothing moves.
- A recording starts from 50% or more, or from less where **Adjust volume** or
  an earlier overload found that the voice fits there.
- Where no graph plays, as on a microphone the filters do not reach, the volume
  alone sets the loudness: it keeps the peaks from −13 to −6 dBFS, up to 300%.
- Limits somebody drew bind each of them.

Speech is told by its rhythm, and nothing recognizes who speaks. The daemon
also learns the tone of the voice on each microphone, for **Automatic tone**,
from speech within 7 dB of the loudest, and keeps it in `voice-curves.json` in
the state folder, mode 0600; it reads the file as each capture starts, so
deleting it forgets the voice.

A volume write that fails, as when a busy machine keeps the command over 3 s,
rests the daemon for 5 s; it then goes on from the volume the microphone
reports. After somebody sets the volume by hand, the daemon leaves it there
until the recording ends, unless the voice overloads the converter; a
microphone with no volume of its own goes back to 100% after 3 s, since the
ride needs all of it.

Browsers and Electron programs also move the microphone's volume, up when
only a distant voice speaks. `60-bigsound-keep-microphone-volume.conf`, in
`pipewire-pulse.conf.d`, gives their recording client the PipeWire quirk
`block-source-volume`, so only the person and BigSound set it. The gain a
browser applies to the sound it already recorded is its own and stays.

Without `settings.json`, the default settings apply: the DFN3 filter turns
on for every microphone, also for someone who never had the filter package.
With noise reduction, the other effects and the automatic volume off, no graph
loads. `bigsound sync` deletes a chosen default microphone that names
`mic-biglinux`, a source of earlier releases.

A microphone in a pro-audio profile gets no graph (`bigsound.capture-rules`).
With the switch off, the script touches the converter of no microphone,
except to remove a graph it put there itself. It states in `capturing`, in
the `bigsound` metadata, what each microphone has.

## Only my voice (VoxLock)

**Only my voice** (`only-my-voice`, `noise_reduction.only_my_voice`) is a
switch of a microphone's chain, apart from the noise filter: the
`voxlock_native_raw_deferred` plugin of the optional `voxlock-native` package,
which keeps one person's voice and removes the other voices. It does not remove
the noise. With the noise filter on, it runs after it: the `dfn3-voxlock`,
`dpdfnet-voxlock`, `voice-isolator-voxlock` and `voice-isolator-vulkan-voxlock`
graphs of `bigsound.capture-graphs` put VoxLock between the denoiser and the
gate. With the filter off, the `voxlock` graph puts it in the denoiser's place.
Its `Raw` input takes the microphone, the mixdown of a stereo one: as it
arrives when VoxLock runs alone, and after a denoiser the denoiser's
`(delayed)` copy of its input, delayed by the worker's queue as the denoiser's
output is, so it leads that output by the model's delay. Right after the
worker's delay changes (the worker fell behind, or caught up in a pause) the
gate looks one lead across the change, which its 320 ms hold bridges in the
middle of speech. The plugin's voice gate listens there, lowers the pauses and
lets the network rest. After a denoiser, `Raw lead` is the denoiser's delay
without its gate (DFN3 1919 samples, DPDFNet 2880, the Voice Isolator 3007) and
VoxLock runs the gate the person chose for the model in the denoiser's place,
whose own gate stays off: its look-ahead would add to the delay, where `Raw
lead` and VoxLock's own 36 ms already cover the 66 ms (3168 samples) the voice
gate waits to decide. The plugin has no attenuation limit, so the intensity
(`mic-intensity`) reaches the denoiser alone. The programs' **Voice** filter
has no such switch.

The voice lives in `~/.local/share/voxlock-native/voice.f32` (raw f32,
16 kHz, mono, 3 to 30 s), which the plugin reads when an instance starts.
Without the file, it would learn whoever spoke first. So
`biglinux-microphone-cli set only-my-voice on` (and `microphone set <key>
only-my-voice on`) refuses, with the cause on the error line and an exit
code of its own: without the package (`voxlock-not-installed`, 10), on a
computer that cannot separate in real time (`voxlock-not-realtime`, 11) and
with no recorded voice (`voxlock-no-voice`, 12). A setting that already
has it on without the plugin or without the voice plays the noise filter
alone, as chosen. The microphone's entry states the reason in `fallback`
(`voxlock-plugin-missing` or `voxlock-voice-missing`), which the script
repeats in `capturing` and the app's `status` shows in `model_fallback`.

Whether the computer separates in real time is measured once, outside the
audio: `voxlock-isolate` of the package separates 6 s of noise on one thread,
and its CPU time becomes CPU seconds per minute of sound, where up to 48
counts as real time. The number is kept with the size and date of the plugin,
so a package update measures again.

`voice-print record` records the voice without the microphone's filters: the
microphone's entry says `original` meanwhile, and no microphone plays VoxLock.
The publication that follows loads the graphs again, which is when the plugin
reads the new voice. `voice-print delete` turns Only my voice off in every
chain and publishes before it deletes the file.
[microphone-cli.md](microphone-cli.md#voice-print) says what each prints and
when a recording counts.

A plugin fault follows the path of the others: the
`fault.voxlock_native_raw` mark, the microphone without a filter, and
**Try again**. `bigsound doctor` does not count the missing plugin as a
problem.

## Nothing runs while nothing changes

The command line runs only while it does what it was asked, and `bigsound
sync` only at each WirePlumber start. `bigsound notify-faults` runs only
while a plugin fault or its notification lasts, waiting on inotify and the
bus. Apart from that, only systemd watches the faults folder. The
WirePlumber script reacts to changes of this metadata, of the cards'
routes and of the default output. Its only timer is the one for the HRTF
gain steps, which exists only while they change. `multi-output.lua` has no
timer: it reacts to the links, nodes and ports that appear and disappear,
to the default output and to the port params of the outputs that play
together.

In the graph its `bigsound-audio` connection already reads, the window
follows `revision` in `bigsound-devices`, `listening` and `device-caps` in
the `bigsound` metadata, and the plugin fault files through inotify. When
one changes, it reads the files and the `bigsound` metadata again, each
object on a connection of its own, because a read that stays open can miss
a change made while another program links the object. The node of the
device in use (whether it plays, the type of output) comes with each read
of the graph. None of this has a timer.

No lock, file read or round trip to PipeWire waits on the GTK thread.
Everything runs on a GIO thread and comes back through the main loop, and a
read older than one already requested is dropped. Writes go into a queue,
one at a time and in the order the person made them, each reading the
files and `listening` again under the lock, and consecutive movements of a
slider become a single write. While the person drags a slider, the window
writes the entry of the device in use directly into the mirror, and the
sound follows the drag. The files are written, under the lock, when the
slider rests for 300 ms. If a write fails, the window says why, the mirror
entry goes back to what the files hold and the controls go back to the last
state read.

A profile reaches the graph in a single write of the device's entry. If
that write fails, the files go back to what they were, and the confirmed
controls and profile stay.

## Level meters

The meters of the mixer pages exist only for the strips of the page in
view, on an output that plays or an input that some program records. With
the window minimized or on another page, no meter exists and nothing is
measured.

Each reading carries the largest sample since the previous one, so no peak
is lost between two readings. The "too loud" mark (`ClipMarks`, in
`bigsound-audio`) lights up when a reading reaches 0.999 of full scale and
stays lit until the window clears it. The window computes it from the
readings: nothing changes on the audio thread, and no timer runs for it.
The monitor of an output sits before the chain, so the mark only tells
something about an input or an output in Original sound. The numbers are
in [VALIDATION.md](VALIDATION.md#cost-at-rest).

The equalizer of an output draws what the output plays after the chain,
which no stream can hear. While its page shows, the window writes the
`tap` entry of the `bigsound` metadata, the output's `node.name` and a
token of its own; `processing.lua` sets that output's `bigloud:tap` to the
token and every other graph's to 0. BigLoud, the last node, then writes
each frame it plays and the deepest gain its limiter took into a ring in
`$XDG_RUNTIME_DIR/bigsound/tap` (`big-tap`), two stores a frame and no
system call; the window maps the ring, reads it every 40 ms and takes its
spectrum. Leaving the page removes the entry. A microphone's equalizer reads
the microphone's own tap, which hears it after its graph.

## Plugin faults

A plugin catches its own internal errors: the instance that fails passes the
sound through unprocessed, and the device keeps playing. While the instance
exists, a file in `$XDG_RUNTIME_DIR/bigsound/faults/` holds the plugin's
name. The window and `bigsound status` show the faults whose process still
runs. The systemd unit `bigsound-faults.path` watches the folder and, while
it holds any file, keeps `bigsound notify-faults` running. That command
deletes the files of processes that have already ended. With the window
closed (the name `com.bigcommunity.BigSound` without an owner on the bus),
it sends one desktop notification per failing module, once while the fault
lasts. The notification stays while the mark stays (see below). Its **Try
again** button clears the marks and withdraws it; the faults standing then
are not marked again while their graphs reload, and an instance that fails
again writes its file anew and is. When no fault and no notification remain,
the command exits. systemd checks the folder again at that moment, so a
fault that arrives while it exits starts it again. Clicking the notification
opens the window through `systemd-run`, outside the unit.

`bigsound notify-faults` also marks the failed plugin in
`bigsound-devices`, as `fault.<label>` (the plugin's LADSPA label, such as
`big_loud` or `deep_filter_net3_rs_mono`), under the lock of the files.
While the mark exists, `processing.lua` loads no graph with the plugin. An
output plays in Original sound (on Bluetooth, the limiter, unless it is
the marked plugin), a microphone gets no graph, and `listening` and
`capturing` name the plugin in `fault`. The mark stays until the person
runs `bigsound reset-faults` or uses **Try again**, in the window or in the
notification, which make the same change (`bigsound_core::faults::reset`).
A plugin that brings down PipeWire leaves no file. For that case, the
script counts in WirePlumber's `bigsound-canary` state, written at once,
the first time a program is about to record a microphone with the graph,
and subtracts the count 5 seconds later. Two starts in a row that did not
reach 5 seconds mark the plugin on the third. The canceler and the voice
filter run inside WirePlumber, and their starts count the same way. The
optional plugins, Voice Isolator and VoxLock, are judged first, once a run
before any graph loads: the mark goes to one that stopped twice, in a
microphone's graph or in the canceler's, and every other count goes with it.

## Where the data lives

| File | Content |
|---|---|
| `~/.config/bigsound/.lock` | the lock every program that changes the files of this folder holds while it changes them |
| `~/.config/bigsound/enabled` | `0` when the person turned processing off |
| `~/.config/bigsound/profiles/` | the person's own profiles, each in a file |
| `~/.config/bigsound/device-controls.json` | settings per device, for the 16 most recent, with each one's headphone correction and hearing adjustment; what the person said about each output (headphones, a device to record with, a question dismissed), for the 32 most recent; and the outputs that play at the same time, with the sync offset. The file of an earlier version is kept beside it as `device-controls.version-<n>.json` |
| `~/.config/bigsound/voice-programs.json` | programs remembered in **Voice** |
| `~/.local/share/bigsound/hrtf/<sha256>/` | head models built from SOFA files |
| `~/.local/state/wireplumber/bigsound-devices` | the copy WirePlumber keeps of the `bigsound-devices` metadata: `enabled`, the entry of each device, what the person said about each output, `revision`, and the `microphone` key with the `capture` entry for every microphone and the `capture.<key>` entries for each one |
| `/usr/share/bigsound/profiles/` | profiles bundled in the package |
| `/usr/share/bigsound/hrir/` | impulse responses of the KU100 and the KEMAR |
| `~/.config/biglinux-microphone/settings.json` | settings of the microphone filter |
| `$XDG_STATE_HOME/biglinux-microphone/voice-curves.json`, in `~/.local/state` by default | the average voice heard on each microphone, with and without the echo canceler, and the equalizer points learned from it; mode 0600, sent nowhere; deleting it makes them be learned again |
| `~/.local/share/voxlock-native/voice.f32` | the voice recorded for Only my voice, for the owner only; the `voxlock-native` plugin reads it |
| `~/.cache/biglinux-microphone/voxlock-speed.json` | the VoxLock real-time measurement on this computer, measured again when the plugin changes |

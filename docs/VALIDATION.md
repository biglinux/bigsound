# BigSound validation

What each test proves, what it cannot prove, and how the numbers in the
documentation were measured. [CONTRIBUTING.md](../CONTRIBUTING.md#validate-a-change)
says what to run for a change.

No test touches the sound, the settings or the desktop of the person who runs
it. The ones that need sound start a PipeWire, a WirePlumber and a
pipewire-pulse of their own on a private D-Bus, with the hardware monitors off
and fake devices.

## What each test proves

`scripts/validate.sh` runs the first group, except `scripts/test-miri.sh` and
the scan for private data: run `python3 scripts/check-publication.py .
--history` too, as CI does.
`BIGSOUND_TEST_SESSION=1` adds the second, which needs `pactl`, `pw-cli`,
`pw-link`, `pw-dump`, `pw-cat` and `dbus-run-session`. The third needs a hidden
desktop ([below](#the-window-test)).

| Test | Proves | Cannot prove |
|---|---|---|
| `cargo test --workspace` | Settings, files, locks, the entries written to the metadata, the parsers, the confined child process that reads a SOFA file, and each module against the figures in [processing.md](processing.md) | Anything PipeWire or WirePlumber does |
| `crates/qa/tests` | The whole chain at 8 to 384 kHz with every profile: no allocation while it runs, peaks under the ceiling, recovery from invalid samples, and the blend of every HRTF set | The HRTF stage of the real graph, which PipeWire runs |
| `scripts/test-ladspa.py` | The built plugins through the LADSPA ABI: invalid rates, buffers in place, irregular blocks | Hosts that pass invalid pointers |
| `bigsound-qa` | The chain keeps up under load; prints the real-time factor, the 99th percentile and the slowest block | A real-time guarantee on another machine |
| `scripts/test-install.sh` | The package's install script on a scratch root, upgrade included | A real upgrade |
| `node --test microphone/applet/plasmoid_status.test.cjs` | What the applet reads from the commands and which files it watches | The applet inside Plasma |
| `cargo audit`, `cargo deny`, `scripts/check-publication.py` | Known advisories, licenses and sources; no key or private name in the files and the history, and no private address in the files | The absence of a secret of an unknown shape |
| `scripts/test-miri.sh` | The microphone's settings types run in Miri without undefined behavior; needs a nightly toolchain with Miri | The code that calls into a C library |
| `scripts/test-session.py` | The `bigsound` command with nothing else running: every control and profile in the live graph, presets, writes that fail and roll back, 26 reconnections, the recorded output against the shipped impulse responses, corrections, Original sound bit for bit, plugin faults, and the units under a private systemd | Real Bluetooth, HDMI or ALSA devices |
| `scripts/test-routing.py` | Sound follows the device chosen in the sound menu, each with its own profile; 7.1 on headphones, several outputs at once, **Voice** by program and by tab, the echo canceler's reference | How a real headphone opens as 7.1; the delay a device adds beyond what it reports |
| `scripts/test-capture.py` | The microphones' graphs, the echo canceler, the automatic volume, calibration and the recorded voice, with fake microphones that play speech | Intelligibility and echo in a room |
| `live_session`, `hang_up`, `slow_server` (`scripts/audio-session.sh`) | The connection to PipeWire: writes against `pactl`, a restart, a server that stops answering | |
| `scripts/test-gui.py` | Every page and dialog of the window, driven through accessibility and real input, each change checked in the files and in PipeWire | A screen reader's reading, radios and lists that offer it no action |

The sizes and limits those tests hold are in the tests: each says what it
expects and where the figure comes from.

`BIGSOUND_STRESS_SECONDS=600` makes `bigsound-qa` run longer, in seconds of
simulated sound for each rate and block size. `python3
scripts/stress-under-load.py target/release/bigsound-qa 600` runs it beside
four load processes, in a systemd scope held to 2 CPUs and 1.5 GiB.

`BIGSOUND_SADIE_DIR=<folder>` points the SOFA tests at the two SADIE II files
[make-hrir.py](#hrtf-impulse-responses) reads. Without it they say they were
skipped.

## The window test

It drives the real window, so it runs only inside a hidden Wayland session,
never on your desktop. It refuses to start unless `WAYLAND_DISPLAY` names that
session's compositor and `GUI_SESSION_RUNTIME` its private runtime directory.
Any headless compositor serves, with a session bus and an accessibility
(AT-SPI) bus of its own; the wheel, drag and click journeys also need it to
offer EIS under KWin's interface, as KWin and big-compositor do.

```bash
cargo build --release --workspace --locked
python3 scripts/test-gui.py --target target/release --theme light
cargo test -p bigsound-app --locked -- --ignored
```

The last line runs the widgets' own tests that need a display.

The window test needs `big-shot` for the captures, `libei`, a C compiler with
the PipeWire headers, PyGObject with `Atspi-2.0` and the `pt_BR.UTF-8` locale.
The captures go to `validation-output/gui`, or to the folder in `--capture`.

`scripts/fake-card.c` gives the private PipeWire three sound cards as a session
manager exports them: an internal card, a graphics card's HDMI and a Bluetooth
headphone. At 1280x720 pixels, the smallest screen BigSound supports, every
journey also proves the window fits.

## What to check by hand

No test here replaces these, on a real computer, before a stable release:

- Listen at the same loudness with and without processing, on speakers and
  headphones: voices, percussion, heavy bass, hard-panned channels, mono and
  silence.
- Connect and disconnect Bluetooth, USB and HDMI; suspend and resume; restart
  PipeWire and WirePlumber.
- Record with an internal, a USB and a webcam microphone, with each noise
  model: clipping, dropouts, processor use, delay and echo on speakers.
- Use the applet in Plasma, and the window with the keyboard, large text and
  Orca.
- Install, upgrade and remove the package on a clean system.

A plugin that loads is not proof that it cleans the voice. Listen to the
recording.

## Cost of processing in the device

Processing adds no node: the graph runs in the output's converter. The figures
are the processor time of the main `pipewire` process, from `/proc/<pid>/stat`,
with a null output playing.

| Processor | Playing | Processing on | Off |
|---|---|---|---|
| i5-13400 | 200 Hz tone | 3.2 % of one core | 0.17 % |
| i3-2375M (1.5 GHz) | music, Natural depth | 5.6 % of one core | |
| i3-2375M (1.5 GHz) | music, depth Off | 4.7 % of one core | |

The equalizer and the correction, timed through their LADSPA entry points on
blocks of 1024 samples on the i5-13400: BigEq takes 1.6 ns per stereo frame
flat, 32 ns with six points and 52 ns with twelve; the correction takes 38 ns
per sample with 10 bands.

Turning processing on or off swaps the graph at once, which clicks.

## Original sound

`scripts/test-session.py` times the switch with a 441 Hz tone playing: the
converter held no graph 0.06 s after `profile apply original`, and the whole
graph 0.06 s after `profile apply BigSound`. The output went silent for 46 to
89 ms.

## Echo canceler reference

The canceler's reference comes from the output's monitor, before the device's
graph, so BigSound runs the same graph in the reference stream. How much echo a
linear canceler removes with each reference, with a 512-tap NLMS filter adapting
for 20 s on a speech-like signal and a noise floor of -80 dBFS:

| Processing | Reference | Echo removed |
|---|---|---|
| off | monitor | 53.3 dB |
| on, Laptop Speaker | monitor, without the graph | 5.3 dB |
| on, Laptop Speaker | reference stream with the graph | 63.5 dB |

The noise floor bounds the figures. The microphone filter's own canceler was
not measured this way: the private session has no room for the echo to cross.

## Cost at rest

Measured over 60 s in a hidden session, from `/proc/PID/task/*/stat`, the
context switches and the frames the window commits:

- Nothing playing, on any page: no frames and at most three wakeups a minute.
- A meter in view, with sound: the main thread wakes 25 times a second, and the
  window draws only while the level moves, up to about 8 % of one core.
- Another page, or the window minimized: no meter exists, and the cost is back
  to the first line.
- The equalizer or Listen drawing what plays: 2.8 % of one core, 0.23 % of it in
  the thread that computes the spectrum.

## HRTF impulse responses

`data/hrir/` holds, for each of the two head models, one intense and one
separated set per speaker angle (azimuth 15 to 90° in steps of 5 and 47°,
elevation -15, 0, 15 and 30°), and one set for the sides and one for the rears
of 7.1. They come from the SADIE II D1 (Neumann KU100) and D2 (KEMAR) responses;
[data/hrir/NOTICE](../data/hrir/NOTICE) has the source, the license and the
modifications. SADIE II measures no elevation of -20, -10, 10, 20 or 40°, so the
grid takes the measured ones.

To build them again, extract `D1_HRIR_SOFA.zip` and `D2_HRIR_SOFA.zip` of Zenodo
record 12092466 into an empty folder and run, with numpy and h5py (about ten
minutes):

```bash
python3 -I scripts/make-hrir.py D1_HRIR_SOFA/D1_48K_24bit_256tap_FIR_SOFA.sofa \
    D2_HRIR_SOFA/D2_48K_24bit_256tap_FIR_SOFA.sofa
```

The script checks the files' sha256, prints how far each set is from its
targets and writes the same bytes for the same input; `--check` fails when the
result differs from `data/hrir/`.

How the sets are shaped:

- Each is moved in time, its four paths together, so that the direct sound,
  99 samples late, cancels least against it. `crates/qa/tests/hrtf_blend.rs`
  holds the blend of every set at 25, 50 and 75 %.
- Above 250 Hz the intense set ends 5 ms after its peak: a longer tail is heard
  as an echo. Below 250 Hz a separate correction keeps the bass in balance.
- At 47° the intense sets stay within 4.1 dB (KU100) and 4.4 dB (KEMAR) of the
  targets from 30 Hz to 16 kHz; over the whole grid, within 5.2 and 8.2 dB. The
  widest and the most tilted angles are the farthest.
- Only 48 kHz files ship: PipeWire's convolver resamples them to the rate of
  the graph.

A person's SOFA file goes through the same steps in Rust
(`crates/core/src/hrir.rs`). On the SADIE II files that port reproduces the
shipped sets to within -144 dB of each file's peak, the rounding of the 32-bit
files:

```bash
BIGSOUND_SADIE_DIR=<folder with the two .sofa files> \
    cargo test -p bigsound-core --locked -- --include-ignored sadie_sets_match_bundled
```

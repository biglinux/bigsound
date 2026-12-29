# Troubleshooting

When the sound does not seem processed, or the window does not show the
controls, these steps tell you where the problem is.

## The sound service stopped

If PipeWire, which carries the sound from programs to the speakers and
headphones, is not running, a banner at the top of every page says **The
sound service stopped**, and the pages show only a dash in the list.
**Restart the sound service** restarts PipeWire, pipewire-pulse and
WirePlumber through your user's systemd, as `systemctl --user restart
pipewire.service pipewire-pulse.service wireplumber.service` does;
meanwhile the banner says **Restarting the sound service…**. A restart that
fails says what to do next, with systemd's own words to copy and a button
to the support report. When PipeWire comes back, through the button or by itself, the window comes back with it,
without being opened again.

## The sound service keeps restarting

When WirePlumber, which chooses where the sound plays, crashes 3 times or
more in one minute, the banner says how many times it went down in the last
minute, and the list says "Unstable" next to the output in Listen and the
microphone in Speak. The window sees WirePlumber leave and return through PipeWire itself, without
polling anything. **Restart the sound service** restarts the three
services. If WirePlumber keeps crashing after that, the banner says it
keeps going down after restarting, with **Ask an AI for help**, which
opens the text for an AI assistant (see
[Report a problem](#report-a-problem)). The warning goes away when
WirePlumber runs one full minute without crashing.

## The enhancements were not loaded

If WirePlumber runs without BigSound's configuration, Listen's banner says
the sound service has not loaded BigSound's configuration: the sound plays
without enhancements and the voice cannot be highlighted. It is the same
point `bigsound doctor` shows in `wireplumber.configuration`. **Restart the
sound service** restarts WirePlumber, which reads the configuration again.

## The window cannot read the settings

If the window cannot read BigSound's settings, it shows **Could not read
BigSound's settings** in place of the controls, with the reason, what to
do, and the **Try again** and **Support report…** buttons. The sound keeps
playing as it was. A newer BigSound that saved the settings before a
downgrade is one reason: update it again. A damaged file is another: the
reason names it. It is in `~/.config/bigsound`; fix it, or move it to
another folder, which takes what it kept back to the defaults, and choose
**Try again**.

## No sound comes out

The first card of **Listen** says why there is no sound when the computer
sees the reason: no sound device, a card that is off, nothing plugged in
where the output plays, the output muted or at 0%, or the only program that
plays muted or at 0%. Each reason comes with the button that fixes it, and the
[window guide](window.md#listen) lists them all. Without any of these
reasons, the line does not appear, and with nothing playing the meter says
**Nothing playing**.

To find out whether the sound reaches you, use **Test the sound**, on the
row of the output in use in Sound outputs:
it plays a short sound at a moderate volume and asks **Did you hear the
sound?**. If you answer **No** and the computer sees no reason, it really
is playing: check that the TV, the speaker or the headphones are on with
their volume up, or use **Try another device**, which opens the **Choose
another** list.

## No sound on an output or input

A card does one job at a time, its profile, and the profile decides which
outputs and inputs it offers. When the profile is the reason there is no
sound, Sound outputs and Microphones show the card in **Cards to check**,
with the cause and a button: **Turn on** for a card that is off, or **Use**
followed by the profile that fixes it, named by its use ("Use Sound and
microphone"):

| The window says | What happens |
|---|---|
| This sound output is off. / This sound input is off. | the card's mode gives no output or no input |
| It only records now, so it plays no sound. / It only plays now, so it records no sound. | the card's mode gives only the other direction |
| It is set for conversation, so the sound is simpler. | a Bluetooth device in call mode (HSP/HFP), seen from Sound outputs |
| Nothing is plugged in where it plays now. | the card says nothing is plugged in for the mode, such as an HDMI port with no screen |

**Turn on** and **Use** choose, among the card's other modes that are
available and give sound in that direction, the one the card itself puts
first (the highest priority); between two with the same priority, the one
with the lower number. For a Bluetooth device in conversation, the line
appears only when the card puts a mode above the conversation one, and
**Use** turns off the headphones' microphone.

Bluetooth headphones that play music in high fidelity (A2DP) keep the
microphone off. They do not appear in Cards to check: Microphones shows
them in **Record from**, below the inputs, as "Microphone of …" with the
line "Off so the music plays better" and the **Use this microphone**
button, which puts the headphones in conversation mode.

The change is the same as the mode of a card in Devices: it applies at once
and you can undo it there. The line goes away only when PipeWire shows the
new profile. A card that is off with no available profile that gives sound,
such as a video card with no screen plugged in, does not appear: there is
nothing to offer.

## What is being processed

`bigsound status` shows the current state:

```text
processing: on
device: Áudio interno Estéreo analógico [alsa_output.pci-0000_00_1f.3.analog-stereo]
key: alsa_output.pci-0000_00_1f.3.analog-stereo::analog-output-headphones
graph: live
limiter: off
profile: Headphones
choice: automatic
```

- `processing` says whether processing is on.
- `device` is the processed device, with the `node.name` in brackets;
  `key` adds the socket in use, and names the output in `bigsound device`
  and `bigsound headphone-correction`.
  `device: none` means the default output is neither a sound card nor a
  Bluetooth device, such as a filter or a network output; BigSound does not
  process those outputs.
- `graph: live` says the device's graph has already run. A graph reports
  its controls only after it plays something, so before the first sound it
  shows `not seen running yet`.
- `graph: kept out` says a plugin marked as failed keeps the graph off the
  device, and which one (see [A module failed](#a-module-failed)).
- `limiter` gives the ceiling, and says when it is kept for Bluetooth.
- `profile` ends in `(adjusted)` when a control differs from the profile.
- With the microphone switch on, one `microphone` line per ALSA microphone
  says what it records: `filtered, noise model dfn3`,
  `no filters (original)`, or `no filters:` with the marked plugin that
  takes the filters away. A microphone with Only my voice on that plays
  without it ends in `without only my voice:` with the reason: the
  `voxlock-native` package is not installed, or no voice is recorded.

## A module failed

If a module fails (an internal error caught inside the plugin), it lets the
sound through without processing, and the plugin stays marked: no device
loads a graph with it until you try again. The output in use plays without
BigSound's processing (on Bluetooth, with the limiter only), and a
microphone records without its filters. `bigsound status` shows
`graph: kept out` or the `microphone` line with the plugin, and the window
shows a banner that names the module, with **Try again**.

With the window closed, the desktop shows the **Listen** notification: "An
enhancement stopped working on a device: its sound plays without it." It
comes once per module that fails and does not repeat while the failure
lasts. A click on it opens the window, and its **Try again** button clears
the marks like the window's. It stays while the mark stays, and goes away
when you try again or close it. With the window open there is no
notification: the window itself shows the failure. `bigsound notify-faults`
sends it; the `bigsound-faults.path` unit starts that command when a fault
file appears, and it ends when there is neither a failure nor a
notification. `systemctl --user status bigsound-faults.path` shows whether
the unit is on.

To load the graph again, use **Try again**, or in the terminal:

```sh
bigsound reset-faults
```

If the plugin fails again, it is marked again. If the failure comes back,
report the problem with the output of `bigsound doctor`.

## Check the installation

`bigsound doctor` checks, without changing anything:

- whether WirePlumber's script and configuration are installed, and whether
  an old copy in `~/.config` or `~/.local/share` hides them (without
  `HOME`, it warns that it could not look in those folders);
- whether the plugins load from the path the graph uses, and whether they
  are on the LADSPA path of PipeWire and WirePlumber;
- whether WirePlumber loaded BigSound's configuration; without it no device
  is processed, and the doctor suggests
  `systemctl --user restart wireplumber.service`;
- whether PipeWire and WirePlumber load LADSPA plugins in a graph: without
  the `filter-graph/libspa-filter-graph-plugin-ladspa.so` file in the SPA
  plugin folder each one uses (`/usr/lib/spa-0.2` on BigLinux and Arch), no
  device is processed, and the doctor asks you to install the
  `pipewire-audio` package;
- whether the graph of the device in use ran with the profile's controls,
  or which controls ended up different, and whether the device plays
  without the graph;
- whether a module failed, and of which controls;
- with processing on, each processed device (the ALSA and Bluetooth
  outputs), on one line.

The line of a device that plays gives the format it was opened in, the
dropouts (cycles PipeWire did not finish in time, heard as cuts) since it
started playing, and the audio processing load (*DSP load*: how much of
each cycle's time the graph used):

```text
ok       device Áudio interno Estéreo analógico [alsa_output.pci-0000_00_1f.3.analog-stereo]: S32LE, 2 channels, 48000 Hz; 24 dropouts since it started, none during the check; DSP load 3 %
```

To measure, the doctor runs `pw-top --batch-mode --iterations 5`, which
takes about 2 seconds, and only when a processed device plays. Old dropouts
are not a problem: starting to play, changing the sample rate or a past
moment of a busy machine leave a few. The line turns into `problem` when
the count grows during the measurement, because each extra dropout is a cut
in the sound right now. A stopped device shows as `asleep, nothing to
measure`.

The first two lines are not checks: they give the versions and the system,
for whoever helps you.

```text
version  BigSound 26.12.29-0300, PipeWire 1.6.10, WirePlumber 0.5.20
system   BigLinux, Linux 7.2.15-2-big, desktop KDE
```

`system` gives the `PRETTY_NAME` from `/etc/os-release`, the kernel version
and the `XDG_CURRENT_DESKTOP` variable. After them, each line starts with
`ok` or `problem`. The command ends with status 1 when it finds a problem;
the [command line reference](command-line.md#exit-status) lists the
statuses.

## JamesDSP or EasyEffects is running

Both change the sound of the whole system, so their effects add up with
BigSound's. When one of them runs as the window opens, a dialog says so: turn
it off while you use BigSound. **Remove JamesDSP** opens the system's
installer to remove it, where it came from a package. **Don't warn again**
keeps the dialog away for that program; to see it again, delete
`~/.config/bigsound/quiet-jamesdsp` or `~/.config/bigsound/quiet-easyeffects`.

## What is happening?

**Something wrong with the sound?**, in the main menu, opens a dialog for what only
you notice; what BigSound detects by itself already shows at the top of
the page. It lists symptoms in the
words of the person who has them, one open at a time:

| Symptom | What it opens |
|---|---|
| I cannot hear any sound | what applies now (whether there is an output, whether it is muted or at 0%), **See where the sound plays and the volume**, which opens Listen, and **Test**, which plays a short sound on the output in use |
| My voice is too low on a call, or it distorts | the microphone level compared with the card level, and **Adjust volume for my voice** |
| The other person hears an echo | **Reduce the echo, in Speak** |
| The volume changes a lot from one video to the next | **Steady volume, in Adjust to my taste** |
| I cannot make out what people say | **Make voices clearer, in Adjust to my taste** |
| The voices do not match the lips | **Sync with the picture**, which opens the page of the output in use |
| The Bluetooth headphones sound muffled | **See the headphones' mode in Devices** |
| My microphone does not work | what applies now (whether there is a microphone, whether it is muted or at 0%), **See the microphone in Speak** and **Hear my voice** |
| The sound stutters or takes a moment to start | **Measure 5 seconds** (see below) |
| I hear from one side only | **Play the same sound on both sides**, which opens Devices at "All outputs in mono" |
| One program has no sound | **See the program in Programs** |
| The TV or the monitor (HDMI) does not appear | **See the card's mode in Devices** |
| The sound stopped after suspending the computer | **Restart the sound service**, which restarts PipeWire, pipewire-pulse and WirePlumber: programs stop playing for a moment |
| The sound comes out of the wrong place | the explanation and the way to Programs |
| The volume is too low even at 100% | the explanation and the way to the volume in Listen |

When there is a button, such as **Unmute**, the answer changes as soon as
the sound service changes. The dialog reads what the window already reads
from PipeWire, and only while it is open. A line with an arrow opens that
page of the window and closes the dialog.

**Measure 5 seconds** watches the sound for five seconds; let what usually
fails play. Then it says in one sentence what was late. If the output in
use is a sound card that was late, or whose chip may switch off when it
stays silent, it offers two fixes, each with **Try it**:

- **Do not let the speaker switch itself off**
  (`session.suspend-timeout-seconds = 0`);
- **Make the sound steadier (with a little delay)**
  (`api.alsa.headroom = 1024`), except where the sound service already
  keeps more, as in a virtual machine.

After asking, BigSound writes the rule in a file of its own,
`~/.config/wireplumber/wireplumber.conf.d/52-bigsound-awake-<node>.conf` or
`51-bigsound-headroom-<node>.conf`, and restarts WirePlumber, which silences
the sound for a moment. **Undo**, or **Remove** in **Rules BigSound wrote**
in the support report, deletes the file and restarts WirePlumber again. A
file of this kind edited by hand no longer belongs to BigSound: BigSound
neither changes it nor lists it. Closing the dialog stops a measurement in
progress.

At the end, **None of this solved it?** leads to
[Ask an AI for help](#ask-an-ai-for-help).

## Report a problem

Open an issue at <https://github.com/biglinux/bigsound/issues> with the
model of the sound device and the output of these two commands. The output
of `bigsound doctor` already includes the versions, the system and the
names of your sound devices, and nothing else from your machine.

```sh
bigsound doctor
journalctl --user -u bigsound-sync -u bigsound-faults -n 50
```

For a problem with a microphone, send the output of
`biglinux-microphone-cli doctor` too, and say:

- how the microphone connects: USB, analog, Bluetooth or webcam;
- the noise reduction chosen, and whether **Light** has the problem too;
- whether it happens with a single program recording, and only while the
  computer is busy or on battery;
- for an echo, whether it goes away with headphones.

Read a log before you publish it: the lines of other programs can carry names
and folders. Send a recording of your voice only if you mean to share it.

Without a terminal, **Support report…** in the window's main menu runs
`bigsound doctor --json`, the same checks in an object the window reads
(see [The JSON report](command-line.md#the-json-report)). The dialog opens
with **Copy** in the header and three rows:

- **Where the sound goes** writes each path, from the program to the
  speaker or the headphones, with the names the sound service uses.
- **Rules BigSound wrote** says how many there are ("None now", "1 rule")
  and lists each one with **Remove**, which asks first, deletes the rule's
  file and restarts WirePlumber.
- **Technical details** gives what the doctor found. While it checks, about
  2 seconds and up to about 11, the window keeps responding. The page shows
  at the top **All good with the sound** or how many points there are to
  check ("2 points to check"), each point in a plain sentence in your
  language, the microphone in use and, at the bottom, the text report, the
  same as that of `bigsound doctor`.

When the window can fix a point, the sentence comes with a button:

| Check | The button |
|---|---|
| `daemon.fault`, `daemon.failed-modules`, and `device.graph` with the graph `missing` or `mismatched` | **Reload** turns processing off and on, which loads the graphs again |
| `wireplumber.configuration`, `device.graph` with the graph `unexpected`, and `microphone.echo-canceler` or `voice.filter` that did not load | **Restart the sound service** |
| `device.fault`, `microphone.capturing`, and `microphone.echo-canceler` or `voice.filter` refused by a mark | **Try again** clears the marks of the plugins that failed, and the graphs load again |

After the button the window checks again; **Check again** also runs the
check one more time. WirePlumber takes a moment to come back after a
restart, and a check made before that still shows the problem. A check the
window does not know shows with the doctor's line, in English.

**Copy** puts the text report on the clipboard, exactly as Technical
details shows it. Before it appears, the text loses what identifies you or
the machine, like the text for the AI, below. If the doctor does not run,
or ends some other way, the page says why. Closing the dialog before the
end stops the check.

### Ask an AI for help

**Ask an AI for help**, at the end of "What is happening?" and in the banner
when restarting did not help, and the **No one to help right now?** line of the
report open **Copy for an AI assistant**. The dialog puts together a text
to paste into an AI site and shows all of it before copying: the request,
what you notice (the symptom open in "What is happening?", when you came
from there), how many times WirePlumber crashed in the last minute, when it
crashed, the system and the versions, the diagnosis points with a problem,
the devices (the default output and input, the mode of each card, the rate
and the quantum), the state of the units (`pipewire`, `pipewire-pulse`,
`wireplumber` and BigSound's), the plugin failures and the last warning and
error lines of the PipeWire and WirePlumber journal since the computer
started.

The text has 6000 characters at most, to fit in a conversation; when it
goes over, the oldest journal lines go first. Before it appears, these are
removed from it:

| What is removed | What takes its place |
|---|---|
| IPv4 and IPv6 addresses | `[IP removed]` |
| MAC and Bluetooth addresses, also inside names such as `bluez_output.AA_BB_…` | `[MAC removed]` |
| the computer name | `[computer]` |
| your user name and the words of your real name | `[user]` |
| your home folder, and that of any user in `/home` | `~` |
| device serial numbers | `[serial number removed]` |

A word of your real name shorter than three letters, such as "Li", stays:
read the text before you copy it.

**Copy** copies exactly what is on the screen and turns into **Copied**.
BigSound sends nothing anywhere: the clipboard is the only way out, and you
are the one who pastes the text into the site. The doctor, `systemctl` and
`journalctl` run only while the dialog is open.

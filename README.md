# BigSound

Fuller, clearer sound on any BigLinux speaker or headphones, and a noise-free microphone, without switching outputs.

![BigSound on Listen: the speakers playing a call, their volume, Adjust to my hearing, Equalizer, Optimized for Laptop speakers and Night mode](assets/screenshots/main-light.png)

- Bass that small speakers can play and crisper treble, tuned to the kind of
  device: laptop, headphones, Bluetooth, TV or loudspeakers.
- On headphones, the sound comes from two speakers in front of you, not from
  inside your head.
- Even volume across music, videos and calls, without clipping.
- A night mode that lowers explosions and sudden bursts and keeps voices in
  front.
- The microphone without background noise or echo before any program records
  the voice, and the voice of a class or call without noise, in that program
  only.
- Each program's volume and output, the devices, and a guide for when the
  sound fails, in one window.

BigSound processes the sound inside the device you pick in the system's sound
menu. It creates no other output: browsers, players, games and calls go
through it with no setup.

## Install

```sh
sudo pacman -S bigsound
```

The package enables BigSound's units for every user, and the sound is
processed from the next login on. To start now, without logging out:

```sh
systemctl --user daemon-reload
systemctl --user start bigsound-faults.path
systemctl --user restart pipewire.service pipewire-pulse.service wireplumber.service
```

Requirements: PipeWire 1.6.10 or newer, WirePlumber 0.5.20, GTK 4.24,
libadwaita 1.10, libmysofa, FFTW and the noise reduction models of
`speech-enhancement-native`; the package installs what is missing. The
optional `voxlock-native` adds **Only my voice** to the microphone. The
optional `voice-isolator-native` adds **Maximum**, a noise filter quality
that keeps your voice alone, on a processor with AVX2 and FMA.

The `bigsound` package replaces `biglinux-noise-reduction-pipewire` and
`biglinux-microphone`: the microphone's noise filter comes with it, with the
settings already in `~/.config/biglinux-microphone`.

To build and install from source, see
[CONTRIBUTING.md](CONTRIBUTING.md#install-your-copy).

### Stable and testing

BigLinux publishes each version in its testing repository first, and in the
stable one after it was used there. A version is the date and time it was built,
so the higher one is the newer BigSound. Fixes go into the next version, never
into one already published.

### Remove or go back

```sh
sudo pacman -R bigsound
```

Log out and back in, and the sound plays with no processing. Your settings stay
in your home for a later install. To leave nothing behind, delete:

| Folder or files | What it keeps |
|---|---|
| `~/.config/wireplumber/wireplumber.conf.d/5?-bigsound-*.conf` | the names, the steadier sound and the outputs kept on, which work without BigSound too |
| `~/.config/bigsound` | each device's settings and your profiles |
| `~/.config/biglinux-microphone` | the microphone filter's settings |
| `~/.local/share/bigsound` | the head models you imported |
| `~/.local/share/voxlock-native` | your recorded voice, of **Only my voice** |
| `~/.local/state/biglinux-microphone` | what the automatic volume and equalizer learned of your voice |
| `~/.local/state/wireplumber/bigsound-*` | the sound service's copy of the settings, and its count of plugin starts |
| `~/.cache/biglinux-microphone` | how fast this processor runs **Only my voice** |

To go back to an earlier version, install its package from pacman's cache:

```sh
sudo pacman -U /var/cache/pacman/pkg/bigsound-VERSION-x86_64.pkg.tar.zst
```

An earlier version does not read or change a settings file that a newer one
saved in a new format, and says so. Update again, or move that file out of
`~/.config/bigsound` to start it afresh.

## Use

1. Use the sound as usual. With processing on, the default, the device in use
   already plays through BigSound.
2. Open **BigSound** from the applications menu; it opens on **Listen**.
   When something keeps the sound from playing, such as a muted device or
   the volume at 0 %, Listen's first card says why and offers the button
   that fixes it; a stopped sound service is said at the top of every page.
3. Switch speakers or headphones in the system's sound menu, or with
   **Choose another** in Listen. BigSound applies the new device's profile at
   once.
4. In **Listen**, adjust the result, the equalizer and your headphones'
   correction, and keep it all with **Save as profile…** in the main menu.
5. In **Speak**, pick the microphone, turn on **Reduce background noise**
   with its AI model, **Light** (DFN3), **High quality** (DPDFNet) or
   **Maximum** (Voice Isolator, an optional package), and turn on **Only my
   voice**, which records your voice once and keeps other voices out.
   With **Adjust the volume automatically** on, your voice is recorded at an
   even loudness, near the microphone or far from it.
6. In **Programs**, change each program's volume and device, and turn on
   **Voice** to clean up the voice of a program or tab.
7. In **Devices**, see the sound cards and the Bluetooth headphones, with
   their profiles and codecs.

To record or stream with a device, or to listen without processing, choose
**Original sound (no enhancements)** with **Change**, under the first card of Listen:
BigSound leaves that device's sound as it is, with no delay.

| Shortcut | Opens |
|---|---|
| `Ctrl+1` | Listen |
| `Ctrl+2` | Speak |
| `Ctrl+3` | Programs |
| `Ctrl+4` | Devices |
| `F10` | the main menu |
| `Esc` or `Alt+←` | back from a subpage |

Processing, profiles and the voice can also be controlled from the terminal:

```sh
bigsound status
bigsound disable
bigsound enable
bigsound profile list
bigsound profile apply Headphones
bigsound profile auto
bigsound voice status
```

`bigsound --help` lists the other commands, and the [command line
reference](docs/user/en/command-line.md) explains each one. The microphone
filter has its own: `biglinux-microphone-cli help`. The **BigSound** applet,
in the Plasma system tray, works without opening the window: it turns the
microphone filter on and off (also with a middle click on its icon) and
removes noise from what you hear, sound by sound. Its settings button opens
the window.

The guides describe each part in detail:

- [The window, page by page](docs/user/en/window.md)
- [Profiles](docs/user/en/profiles.md): optimization per device, depth, head
  model, SOFA files and your own profiles
- [Voice in programs](docs/user/en/clearer-voice.md)
- [Diagnosis](docs/user/en/troubleshooting.md): when the sound fails
- [The microphone's command line](docs/microphone-cli.md)

## Help

When the sound fails, open **Something wrong with the sound?** in the main menu
(☰): pick what you notice and see what to do. **Copy for an AI assistant**
prepares a summary of the system, with no personal data, to paste into an AI
site. The [diagnosis guide](docs/user/en/troubleshooting.md) explains each
case.

To report a problem, open an issue at
<https://github.com/biglinux/bigsound/issues> with the text of **Support
report…**, in the main menu, or with the output of these commands:

```sh
bigsound doctor
biglinux-microphone-cli doctor
journalctl --user -u bigsound-sync -u bigsound-faults -u 'biglinux-microphone*' -n 50
```

## Contribute

Fixes and improvements are welcome as pull requests.
[CONTRIBUTING.md](CONTRIBUTING.md) explains how to build, validate and send a
change, and the [documentation index](docs/README.md) leads to the
architecture and the processing of each module.

## License

The code is GPL-3.0-or-later; see [LICENSE](LICENSE). The SADIE II impulse
responses in `data/hrir/` are Apache-2.0; see
[data/hrir/NOTICE](data/hrir/NOTICE). The automatic voice equalizer was
measured on [LibriSpeech](https://www.openslr.org/12), CC BY 4.0. The model
contracts the microphone filter ported are MIT; see
[crates/biglinux-microphone/LICENSE-MIT](crates/biglinux-microphone/LICENSE-MIT).

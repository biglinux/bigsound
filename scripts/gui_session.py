"""The window's private session: its sound, the fake devices and the window started in it."""
import json
import math
import os
import shutil
import struct
import subprocess
import time
import wave
from pathlib import Path

import gi
import private_session

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
from gui_atspi import accessible, actionable, press, scroll_to, unnamed_controls, wait_for

APP_ID = 'com.bigcommunity.BigSound'
SINK = 'alsa_output.fake_internal.analog-stereo'
SOURCE = 'alsa_input.fake_internal.analog-stereo'
HDMI = 'alsa_output.fake_hdmi.hdmi-stereo'
BLUETOOTH = 'bluez_output.fake_bluetooth.1'
# The desktop entry of Plasma's Bluetooth settings, which the session installs as a
# launcher that leaves this file.
BLUETOOTH_SETTINGS = 'kcm_bluetooth.desktop'
BLUETOOTH_OPENED = 'bluetooth-opened'
# What BigDesktop offers in its session alone.
BIG_BLUETOOTH_SETTINGS = 'br.com.biglinux.BigShell.Bluetooth.desktop'
BIG_BLUETOOTH_OPENED = 'big-bluetooth-opened'


def linked_to(run, stream, *sinks):
    """One pw-dump shows a link from the stream of application `stream` into
    each node of `sinks`."""
    found = json.loads(run(['pw-dump']))
    names = {o['id']: o['info']['props'] for o in found if o['type'].endswith('Node')}
    reached = {names.get(o['info']['input-node-id'], {}).get('node.name') for o in found
               if o['type'].endswith('Link')
               and names.get(o['info']['output-node-id'], {}).get('application.name') == stream}
    return set(sinks) <= reached


def told(session, metadata, key):
    """Entry `key` of `metadata` as JSON: pw-dump shows an untyped entry as text."""
    value = session.metadata(metadata).get(key)
    return json.loads(value) if isinstance(value, str) else value


def noise_filter(choice):
    """Turn Speak's noise filter off with its switch for `choice`
    'Desligado', else on with the quality `choice` ('Leve', 'Alta
    qualidade')."""
    switch = wait_for(lambda: actionable('Reduzir ruído de fundo', 'switch', showing=False), 'the noise filter')
    scroll_to(switch)
    if (choice == 'Desligado') == switch.get_state_set().contains(Atspi.StateType.CHECKED):
        press('Reduzir ruído de fundo', 'switch')
    if choice != 'Desligado':
        press(choice, 'radio button')


class Gui:
    """The app in the private session: commands, page views and captures."""

    def __init__(self, session, capture, theme):
        self.session, self.capture, self.theme = session, capture, theme

    def run(self, argv):
        return self.session.run(*argv).strip()

    def cli(self, *arguments):
        return self.run([str(self.session.target / 'bigsound'), *arguments])

    def view(self, action):
        self.run(['gapplication', 'action', APP_ID, action])
        time.sleep(.8)

    def shot(self, name):
        path = self.capture / f'{name}-{self.theme}.png'
        self.run(['big-shot', '--fullscreen', '--no-pointer', '-o', str(path)])
        unnamed = unnamed_controls()
        assert not unnamed, (name, unnamed)
        return path


def prepare(source, target, work, theme):
    """The private session for the app: audio, XDG directories, BigSound's
    profiles, its catalog and its icons, and a launcher under the desktop
    entries of Plasma's and BigDesktop's Bluetooth settings. The desktop is
    Plasma whatever the host runs. Its file dialogs open in
    `work/Downloads`."""
    for d in ('config', 'data', 'cache', 'state', 'Downloads'):
        (work / d).mkdir(mode=0o700)
    (work / 'config/user-dirs.dirs').write_text(f'XDG_DOWNLOAD_DIR="{work / "Downloads"}"\n', encoding='utf-8')
    # No transitions: a capture never catches a dialog fading in or a
    # revealer half open.
    (work / 'config/gtk-4.0').mkdir()
    (work / 'config/gtk-4.0/settings.ini').write_text('[Settings]\ngtk-enable-animations=false\n', encoding='utf-8')
    # The compositor's socket lives in the session's own runtime directory.
    wayland = Path(os.environ['WAYLAND_DISPLAY'])
    if not wayland.is_absolute():
        wayland = Path(os.environ['XDG_RUNTIME_DIR']) / wayland
    session = private_session.AudioSession(target, source, work, XDG_CACHE_HOME=str(work / 'cache'),
                                   LC_ALL='pt_BR.UTF-8', LANGUAGE='pt_BR', ADW_DEBUG_COLOR_SCHEME='prefer-' + theme,
                                   GSETTINGS_BACKEND='memory', GTK_USE_PORTAL='0', GIO_USE_VFS='local',
                                   WAYLAND_DISPLAY=str(wayland), XDG_CURRENT_DESKTOP='KDE')
    # PipeWire maps no factory name to audiotestsrc by itself; level_words makes one.
    pipewire_dropins = work / 'config/pipewire/pipewire.conf.d'
    pipewire_dropins.mkdir(parents=True)
    (pipewire_dropins / '50-test-libs.conf').write_text(
        'context.spa-libs = { audiotestsrc = audiotestsrc/libspa-audiotestsrc }\n', encoding='utf-8')
    profiles = work / 'config/bigsound/profiles'
    profiles.mkdir(parents=True)
    for f in (source / 'crates/core/data/profiles').glob('*.json'):
        shutil.copyfile(f, profiles / f.name)
    for entry, opened in ((BLUETOOTH_SETTINGS, BLUETOOTH_OPENED), (BIG_BLUETOOTH_SETTINGS, BIG_BLUETOOTH_OPENED)):
        launcher = work / 'data/applications' / entry
        launcher.parent.mkdir(parents=True, exist_ok=True)
        launcher.write_text('[Desktop Entry]\nType=Application\nName=Bluetooth\nNoDisplay=true\n'
                            f'Exec=touch {work / opened}\n', encoding='utf-8')
    catalog = work / 'data/locale/pt_BR/LC_MESSAGES/bigsound.mo'
    catalog.parent.mkdir(parents=True)
    subprocess.run(['msgfmt', '--check', '-o', str(catalog), str(source / 'crates/gtk-app/po/pt_BR.po')], check=True)
    for kind, file in [('scalable', 'com.bigcommunity.BigSound.svg'), ('symbolic', 'com.bigcommunity.BigSound-symbolic.svg')]:
        dest = work / 'data/icons/hicolor' / kind / 'apps' / file
        dest.parent.mkdir(parents=True)
        shutil.copyfile(source / 'crates/gtk-app/data/icons' / file, dest)
    # This index replaces the system's for hicolor, whose directories also
    # find libadwaita's own icons (scalable/actions): the system's, as it is.
    shutil.copyfile('/usr/share/icons/hicolor/index.theme', work / 'data/icons/hicolor/index.theme')
    return session


# What `voice-print show` prints on a computer that runs VoxLock, no voice
# recorded yet.
VOICE_PRINT = {'installed': True, 'realtime': True, 'cpu_seconds_per_minute': 24.0, 'realtime_limit': 48.0,
               'voice': False, 'error': None}
# What the microphone app's command line reports of a pass that heard speech.
HEARD = {'device': SOURCE, 'description': 'Microfone interno', 'volume': 1.2, 'speech_dbfs': -12.0,
         'noise_dbfs': -70.0, 'heard_speech': True, 'volume_restored': False}
# The stand-in's VoxLock words, which answer from files in @WORK@ (the flags
# work/quiet, work/hold and work/short steer `record`) and leave the rest to @REAL@.
VOXLOCK_STAND_IN = r'''
WORK, REAL = @WORK@, @REAL@
standing_file, chosen = os.path.join(WORK, 'voice-print.json'), os.path.join(WORK, 'voxlock-chosen')
args = sys.argv[1:]


def keep(standing):
    json.dump(standing, open(standing_file + '.new', 'w'))
    os.replace(standing_file + '.new', standing_file)


def record():
    import signal
    import threading
    stop = []
    signal.signal(signal.SIGTERM, lambda *_: stop.append('signal'))
    threading.Thread(target=lambda: (sys.stdin.read(), stop.append('input')), daemon=True).start()

    def step(**line):
        print(json.dumps(line), flush=True)

    def ended(cause, code):
        open(os.path.join(WORK, 'record-ended'), 'w').write(cause)
        sys.exit(code)

    step(step='preparing')
    voice = 0.0
    for line in range(120):
        if stop:
            step(step='failed', cause='cancelled')
            ended('cancelled', 14)
        quiet = os.path.exists(os.path.join(WORK, 'quiet'))
        held = os.path.exists(os.path.join(WORK, 'hold')) and voice >= 4
        if not quiet and not held:
            voice += 0.5
        step(step='listening', voice_seconds=voice, wanted_seconds=6.0, elapsed_seconds=line / 2,
             limit_seconds=20.0, too_quiet=quiet)
        if os.path.exists(os.path.join(WORK, 'short')) and voice >= 2:
            step(step='failed', cause='voice-too-short', voice_seconds=voice)
            ended('voice-too-short', 13)
        if voice >= 6:
            standing = json.load(open(standing_file))
            standing['voice'] = True
            keep(standing)
            step(step='saved', voice_seconds=voice)
            ended('saved', 0)
        time.sleep(.5)
    ended('timeout', 1)


if os.path.exists(standing_file):
    if args == ['voice-print', 'show']:
        print(open(standing_file).read())
        sys.exit(0)
    if args[:2] == ['voice-print', 'record'] and len(args) == 3:
        record()
    if args == ['voice-print', 'delete']:
        standing = json.load(open(standing_file))
        standing['voice'] = False
        keep(standing)
        if os.path.exists(chosen):
            os.remove(chosen)
    # `set` takes word and value pairs; Only my voice is a switch of its own,
    # which the real one refuses without the plugin and a voice.
    sets = dict(zip(args[1::2], args[2::2])) if args[:1] == ['set'] and len(args) % 2 else {}
    if 'only-my-voice' in sets:
        if sets.pop('only-my-voice') == 'on':
            open(chosen, 'w').write('every')
        elif os.path.exists(chosen):
            os.remove(chosen)
        if not sets:
            sys.exit(0)
        sys.argv[1:] = ['set', *(word for pair in sets.items() for word in pair)]
    if args == ['show'] and os.path.exists(chosen):
        shown = json.loads(subprocess.run([REAL, 'show'], capture_output=True, text=True, check=True).stdout)
        shown['chain']['only-my-voice'] = True
        print(json.dumps(shown))
        sys.exit(0)
'''


def app_beside_stand_in(target, work):
    """A copy of the window in `work/bin`, beside every program of `target`
    but the microphone app's command line, whose stand-in runs the real one
    unless `work/heard` exists: then `calibrate` tells it measures, through
    the noise filter unless `work/unfiltered` exists, then 1.2 s of the 3 s of
    speech it wants, listens 20 s, or 5 s through the filter, and saves a pass that heard speech,
    as the real one does, which no fake microphone can give it. VoxLock's words take
    their answers from `work` (see VOXLOCK_STAND_IN): no fake microphone holds
    a voice, and the plugin may not be installed. Returns the window's path."""
    bin_dir = work / 'bin'
    bin_dir.mkdir()
    for program in target.iterdir():
        if program.name not in ('bigsound-app', 'biglinux-microphone-cli'):
            (bin_dir / program.name).symlink_to(program)
    shutil.copy2(target / 'bigsound-app', bin_dir / 'bigsound-app')
    settings = work / 'config/biglinux-microphone/settings.json'
    stand_in = bin_dir / 'biglinux-microphone-cli'
    # Python literals, so a path with a quote in it stays a path.
    voxlock = VOXLOCK_STAND_IN.replace('@WORK@', repr(str(work))).replace(
        '@REAL@', repr(str(target / 'biglinux-microphone-cli')))
    (work / 'voice-print.json').write_text(json.dumps(VOICE_PRINT), encoding='utf-8')
    stand_in.write_text(f'''#!/usr/bin/env python3
import json, os, signal, subprocess, sys, time
{voxlock}
if sys.argv[1:2] == ['calibrate'] and os.path.exists({str(work / 'silent')!r}):
    print('error: the microphone sent no audio', file=sys.stderr)
    sys.exit(1)
if sys.argv[1:2] == ['calibrate'] and os.path.exists({str(work / 'heard')!r}):
    # Each pass leaves a witness: `listening` while it runs, `saved` once it saved.
    witness = os.path.join({str(work)!r}, 'calibration-' + str(os.getpid()))
    open(witness, 'w').write('listening')
    filtered = not os.path.exists({str(work / 'unfiltered')!r})
    print(json.dumps({{'step': 'measuring', 'filtered': filtered}}), flush=True)
    print(json.dumps({{'step': 'listening', 'voice_seconds': 1.2, 'wanted_seconds': 3.0, 'progress': 0.4}}), flush=True)
    time.sleep(5 if filtered else 20)
    print(json.dumps({{'step': 'listening', 'voice_seconds': 3.0, 'wanted_seconds': 3.0, 'progress': 1.0}}), flush=True)
    saved = json.load(open({str(settings)!r})) if os.path.exists({str(settings)!r}) else {{}}
    saved.setdefault('mic_calibration', {{}}).setdefault('devices', {{}})[sys.argv[3]] = {{'volume': 1.2}}
    json.dump(saved, open({str(settings)!r}, 'w'))
    open(witness, 'w').write('saved')
    print(json.dumps({HEARD!r}))
    sys.exit(0)
os.execv({str(target / 'biglinux-microphone-cli')!r}, [sys.argv[0], *sys.argv[1:]])
''', encoding='utf-8')
    stand_in.chmod(0o755)
    return bin_dir / 'bigsound-app'


def launch_window(gui, work):
    """The window beside its stand-in, once its sidebar shows; returns it."""
    app = gui.session.start([str(work / 'bin/bigsound-app')], 'app')
    # Ready once the sidebar shows, with no page asked for: it opens on its own.
    wait_for(lambda: accessible('Ouvir', 'list item'), 'GTK window')
    time.sleep(2)
    return app


def start_app(gui, source, work):
    """Audio with three fake sound cards and the window; returns the app."""
    session, run = gui.session, gui.run
    session.pipewire = session.start_audio()
    # Sound cards with profiles and sockets: an internal card, a
    # graphics card's HDMI and a Bluetooth headphone.
    fake_card = work / 'fake-card'
    subprocess.run(['cc', '-std=gnu11', '-O1', '-o', str(fake_card), str(source / 'scripts/fake-card.c')]
                   + run(['pkg-config', '--cflags', '--libs', 'libpipewire-0.3']).split(), check=True)
    for kind in ('internal', 'hdmi', 'bluetooth'):
        session.start([str(fake_card), kind], 'card-' + kind)
    wait_for(lambda: all(name in run(['pactl', 'list', 'short', 'sinks']) for name in (SINK, HDMI, BLUETOOTH)), 'output devices')
    # WirePlumber takes the default only once its metadata exists.
    wait_for(lambda: run(['pactl', 'set-default-sink', SINK]) == '', 'default output')
    wait_for(lambda: run(['pactl', 'set-default-source', SOURCE]) == '', 'default input')
    wait_for(lambda: 'listening' in session.metadata(), 'BigSound\'s WirePlumber script')
    gui.cli('profile', 'apply', 'BigSound')
    app_beside_stand_in(session.target, work)
    return launch_window(gui, work)


def write_tone(path, seconds=40, amplitude=0.9):
    """A 1 kHz sine at `amplitude` of full scale (0.9 is −0.9 dBFS), stereo,
    48 kHz."""
    rate = 48_000
    period = [round(amplitude * 32767 * math.sin(2 * math.pi * 1000 * n / rate)) for n in range(48)]
    frames = b''.join(struct.pack('<hh', sample, sample) for sample in period)
    with wave.open(str(path), 'wb') as out:
        out.setnchannels(2)
        out.setsampwidth(2)
        out.setframerate(rate)
        out.writeframes(frames * (rate // 48 * seconds))


def loaded_graph(gui):
    """The impulse responses the default device's graph holds, as
    processing.lua names them: `<model>@<azimuth>,<elevation>`."""
    listening = gui.session.metadata().get('listening') or {}
    return listening.get('graph') if listening.get('key', '').startswith(SINK) else None


def mirror(gui):
    """The `bigsound-devices` entries as pw-dump shows them, and the entry of
    the speakers in use, parsed: its writers give it no JSON type."""
    entries = gui.session.metadata('bigsound-devices')
    entry = next((value for key, value in entries.items() if key.startswith(f'device.{SINK}')), None)
    return entries, json.loads(entry) if isinstance(entry, str) else entry


def files(work):
    """What the files under ~/.config/bigsound hold: on/off, the speakers'
    adjustment and the presets by name."""
    config = work / 'config/bigsound'
    enabled = config / 'enabled'
    controls = config / 'device-controls.json'
    adjusted = json.loads(controls.read_text(encoding='utf-8')) if controls.exists() else {}
    speakers = next((device for device in adjusted.get('devices', [])
                     if device.get('device', '').startswith(SINK)), {})
    presets = {json.loads(path.read_text(encoding='utf-8'))['name']: path.name
               for path in (config / 'profiles').glob('99-user-*.json')}
    return {
        'enabled': not enabled.exists() or enabled.read_text(encoding='utf-8').strip() != '0',
        'speakers': speakers,
        'presets': presets,
    }

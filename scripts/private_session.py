"""The private sound session the live tests share, and what they measure in it.

test-routing.py, test-session.py, test-capture.py and the window's tests
(gui_atspi.py) run in it: PipeWire, WirePlumber and pipewire-pulse with
BigSound's drop-in and scripts, on a D-Bus and in folders of their own, with
the hardware monitors off, so nothing reaches the person's sound or files.
"""
import array
import itertools
import json
import math
import os
import random
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

RATE = 48000
# Names WirePlumber gives real outputs: a USB microphone's jack, and a
# receiver on HDMI.
USB_MICROPHONE = 'alsa_output.usb-Generic_USB_Microphone-00.analog-stereo'
RECEIVER = 'alsa_output.pci-0000_01_00.1.hdmi-surround'
# Mirror keys: the microphones' switch, and the entry every microphone without
# one of its own plays.
MICROPHONE_SWITCH = 'microphone'
EVERY_MICROPHONE = 'capture'
# The converter slot of processing.lua's graph (GRAPH_KEY).
CHAIN_GRAPH = 'audioconvert.filter-graph.7'
# A voice: speech at -28 dBFS under noise at -45 dBFS.
VOICE_DB, NOISE_DB = -28, -45
# 2 s of synthetic speech, mono signed 16-bit at 48 kHz, made byte for byte (eSpeak NG 1.52, FFmpeg 9.1) by
#   espeak-ng -v en-us -s 150 --stdout 'Hello. This is a microphone test.' | ffmpeg -nostdin -v error -i - \
#       -af silenceremove=start_periods=1:start_threshold=-40dB -t 2 -ar 48000 -ac 1 -f s16le speech.pcm
SPEECH = Path(__file__).with_name('speech.pcm')


def write_dropin(config_home, data_home, target, root):
    text = (root / 'configs/wireplumber/80-bigsound.conf.in').read_text()
    for name in ('bass', 'clarity', 'space', 'cross', 'eq', 'loud'):
        text = text.replace('__BIG_' + name.upper() + '_SO_PATH__', str(target / f'libbig_{name}.so'))
    text = text.replace('__BIGSOUND_HRIR_DIR__', str(root / 'data/hrir'))
    dropins = config_home / 'wireplumber/wireplumber.conf.d'
    dropins.mkdir(parents=True, exist_ok=True)
    (dropins / '80-bigsound.conf').write_text(text)
    scripts = data_home / 'wireplumber/scripts/bigsound'
    scripts.mkdir(parents=True)
    for script in (root / 'configs/wireplumber/scripts/bigsound').glob('*.lua'):
        shutil.copy(script, scripts)
    # A filter of WirePlumber's own on one output, as a platform's tuning
    # ships one; with no graph it loads nothing.
    (dropins / '85-qa-software-dsp.conf').write_text(
        'node.software-dsp.rules = [ { matches = [ { node.name = "alsa_output.qa-platform-dsp" } ] '
        'actions = { create-filter = { } } } ]\n')
    # CI runners have no sound hardware anyway.
    (dropins / '90-no-hardware.conf').write_text(
        'wireplumber.profiles = { main = { monitor.alsa = disabled monitor.bluez = disabled '
        'monitor.bluez-midi = disabled monitor.alsa-midi = disabled monitor.v4l2 = disabled '
        'monitor.libcamera = disabled } }\n')


def controls_of(node):
    """The BigSound controls the graph of a pw-dump node object reports."""
    controls = {}
    for props in node['info'].get('params', {}).get('Props', []):
        values = props.get('params', [])
        for name, value in zip(values[0::2], values[1::2]):
            if isinstance(name, str) and ':' in name:
                controls[name] = float(value)
    return controls


def private_bus(script):
    """Run `script` again on a private session bus, with the build directory it was given."""
    target = str(Path(sys.argv[1] if len(sys.argv) > 1 else 'target/release').resolve())
    with tempfile.TemporaryDirectory(prefix='bigsound-bus-') as bus_tmp:
        bus_config = Path(bus_tmp) / 'session.conf'
        # No service directories: never activate host services (gvfs,
        # portals, keyrings) from this private bus.
        bus_config.write_text('<busconfig><type>session</type><listen>unix:tmpdir=' + bus_tmp + '</listen>'
                              '<policy context="default"><allow send_destination="*"/>'
                              '<allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
        return subprocess.call(['dbus-run-session', '--config-file', str(bus_config), '--',
                                sys.executable, str(Path(script).resolve()), target, '--private-bus'])


def voice_signal(seconds):
    """SPEECH every 4 s, its voice level (floor_and_voice) at VOICE_DB, under
    white noise, as float32 bytes. The noise filters' voice gates hear
    speech: a buzz or a tone they take for noise."""
    speech = array.array('h', SPEECH.read_bytes())
    voice = array.array('f', bytes(4 * int(seconds * RATE)))
    for n in range(len(voice)):
        if n % (4 * RATE) < len(speech):
            voice[n] = speech[n % (4 * RATE)] / 32768
    gain = 10 ** ((VOICE_DB - floor_and_voice(voice)[1]) / 20)
    rng = random.Random(7)
    noise = 10 ** (NOISE_DB / 20) * math.sqrt(3)
    return array.array('f', (gain * x + rng.uniform(-noise, noise) for x in voice)).tobytes()


def recorded(recorder, path):
    """Stop `recorder` and return the samples of `path` (see AudioSession.record)."""
    recorder.terminate()
    recorder.wait(timeout=5)
    raw = path.read_bytes()
    body = raw[raw.find(b'data') + 8:]
    samples = array.array('f')
    samples.frombytes(body[:len(body) // 4 * 4])
    return samples


def floor_and_voice(samples, floor=0.25):
    """The floor (the `floor` quantile, the lower quartile unless given) and
    the voice (90th percentile) of the levels of `samples` over 100 ms windows
    every 10 ms, in dBFS. A window every 10 ms reads the voice's envelope at
    any phase, so the voice level does not depend on where the recording
    started."""
    window, hop = RATE // 10, RATE // 100
    energy = array.array('d', itertools.accumulate((x * x for x in samples), initial=0.0))
    levels = sorted(10 * math.log10(max((energy[i + window] - energy[i]) / window, 1e-20))
                    for i in range(0, len(samples) - window + 1, hop))
    return levels[int(len(levels) * floor)], levels[len(levels) * 9 // 10]


def hrtf_gains(mode, amount):
    """The gains of the HRTF mixers' inputs (dry, then the set of the
    mode's voicing from the left and right speaker, then the four side and
    rear speakers) at `mode` and `amount`, by `hrtf::blend_gains` and
    `hrtf::surround_gain` in crates/big-bass/src/control.rs with its
    voicing constants."""
    source = (Path(__file__).resolve().parents[1] / 'crates/big-bass/src/control.rs').read_text(encoding='utf-8')
    name = {1: 'SEPARATED', 2: 'INTENSE', 3: 'SEPARATED'}.get(mode)
    if name is None:
        return (1, 0, 0, 0, 0, 0, 0)
    voicing = source.split(f'pub const {name}: Voicing = Voicing {{', 1)[1].split('}', 1)[0]
    fields = dict(line.strip().rstrip(',').split(': ') for line in voicing.strip().splitlines())
    power, cross = float(fields['power']), float(fields['cross'])
    dry, wet = 1 - amount, amount
    scale = math.sqrt(power ** amount / (dry * dry + wet * wet * power + 2 * dry * wet * cross))
    return (dry * scale, wet * scale, wet * scale) + (math.sqrt(power ** amount),) * 4


VOICE_CURVE_DB = (-2.9, -2.5, -1.2, 1.2, 2.4, 2.5, 4.4, 2.1, 2.0, 0.5, 0.1, 0.0)


def internal_controls(params):
    """The graph controls a device entry sets for public parameters.

    The HRTF gains follow the mode and the amount, by the blend rule of
    `crates/big-bass/src/control.rs` (`hrtf::blend_gains`) with the
    voicing constants read from that file; the angle chooses files, no
    control."""
    controls = {}
    for key, value in params.items():
        if key == 'bighrtf:mode':
            gains = hrtf_gains(int(value), params['bighrtf:amount'])
            for side in 'lr':
                for i, gain in enumerate(gains):
                    controls[f'hrtf_{side}:Gain {i + 1}'] = gain
        elif key in ('bighrtf:amount', 'bighrtf:azimuth', 'bighrtf:elevation'):
            continue
        elif key == 'bighrtf:voice':
            # The headphone voicing's curve, the Headphones points of the
            # release before it moved, plays at every depth but Off, with no
            # preamp of its own.
            share = value if int(params['bighrtf:mode']) in (1, 2, 3) else 0.0
            for i, gain in enumerate(VOICE_CURVE_DB):
                controls[f'bigvoice:{i + 1} gain'] = gain * share
        elif key == 'bigeq:auto_volume':
            # The preamp follows the points' loudness while it is on, which
            # bigsound-core computes; off, it is 0 dB.
            if value == 0:
                controls['bigeq:preamp'] = 0.0
        elif key.startswith('bigeq:'):
            # The point's control, `bigeq:3_gain`, is the plugin's port, `3 gain`.
            controls[key.replace('_', ' ', 1)] = value
        else:
            controls[key] = value
    return controls


def wait_for(predicate, what, seconds=15, transient=()):
    """The first true result of `predicate`, polled every 0.1 s; an
    AssertionError after `seconds`. Exceptions in `transient` count as false."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            result = predicate()
            if result:
                return result
        except transient:
            pass
        time.sleep(.1)
    raise AssertionError('timed out: ' + what)


def holds_for(condition, settle, seconds):
    """Whether `condition` comes true within `seconds` and stays true for `settle` seconds."""
    deadline, since = time.monotonic() + seconds, None
    while time.monotonic() < deadline:
        if condition():
            since = since or time.monotonic()
            if time.monotonic() - since >= settle:
                return True
        else:
            since = None
        time.sleep(.1)
    return False


class AudioSession:
    """A private PipeWire, WirePlumber and pipewire-pulse under `tmp`, with
    BigSound's drop-in and script in private XDG directories, and every
    process started in it. `env` adds to the environment or overrides it."""

    def __init__(self, target, root, tmp, **env):
        self.target, self.root, self.tmp = target, root, tmp
        self.children, self.logs = [], []
        # A socket's path holds 107 characters, and `tmp` may be deep. Not
        # /tmp by name: BigSound's units have a private one.
        self.runtime_folder = tempfile.TemporaryDirectory(prefix='bigsound-')
        self.runtime = Path(self.runtime_folder.name)
        # pipewire-pulse stats, then creates, runtime/pulse: a pactl creating it
        # in between makes the server fail with EEXIST.
        (self.runtime / 'pulse').mkdir(mode=0o700)
        self.config = tmp / 'config'
        # Nothing pointing at the user's audio servers, configuration or state.
        outer = {key: value for key, value in os.environ.items()
                 if not key.startswith(('PULSE', 'PIPEWIRE', 'WIREPLUMBER'))}
        # PipeWire loads the plugins of a converter graph only from its
        # LADSPA search path: the built ones, and the microphone's noise
        # filter where its package puts it. WirePlumber keeps defaults and
        # levels in XDG_STATE_HOME: never the person's own.
        # The private Pulse socket by name: libpulse would otherwise also
        # find a server the desktop advertises.
        self.env = dict(outer, XDG_RUNTIME_DIR=str(self.runtime), PIPEWIRE_RUNTIME_DIR=str(self.runtime),
                        PULSE_SERVER='unix:' + str(self.runtime / 'pulse' / 'native'),
                        XDG_CONFIG_HOME=str(self.config), XDG_DATA_HOME=str(tmp / 'data'),
                        XDG_STATE_HOME=str(tmp / 'state'), LC_ALL='C', LADSPA_PATH=f'{target}:/usr/lib/ladspa',
                        DBUS_SYSTEM_BUS_ADDRESS='unix:path=' + str(self.runtime / 'unavailable-system-bus'))
        self.env.update(env)
        write_dropin(self.config, tmp / 'data', target, root)

    def start(self, args, name, env=None):
        """Start `args` in the session, its output appended to `name`.log;
        `env` in place of the session's environment."""
        log = open(self.tmp / (name + '.log'), 'ab')  # noqa: SIM115 (close() closes it)
        self.logs.append(log)
        proc = subprocess.Popen(args, env=env or self.env, stdout=log, stderr=log)
        self.children.append(proc)
        return proc

    def call(self, *args, timeout=15):
        # Callers read the exit status themselves. No terminal answers a
        # command's question, as `bigsound reset` asks one.
        return subprocess.run(args, check=False, env=self.env, stdin=subprocess.DEVNULL,
                              capture_output=True, text=True, timeout=timeout)

    def run(self, *args, ok=True, timeout=15):
        """The output of `args`; with `ok`, an AssertionError when it fails."""
        result = self.call(*args, timeout=timeout)
        if ok and result.returncode:
            raise AssertionError(f'{args} failed: {result.stderr[-1500:]}')
        return result.stdout

    def record(self, node, name, monitor=False):
        """Record `node`, or the monitor of an output, into `name`.wav, mono:
        the recorder and the file, for `recorded`."""
        path = self.tmp / f'{name}.wav'
        options = ['-P', '{ stream.capture.sink = true }'] if monitor else []
        return self.start(['pw-record', '--target', node, *options, '--rate', str(RATE), '--channels', '1',
                           '--format', 'f32', str(path)], name), path

    def stop_wireplumber(self):
        """Stop WirePlumber; PipeWire keeps every node and the graphs in their converters."""
        wireplumber = next(p for p in self.children if p.args == ['wireplumber'] and p.poll() is None)
        wireplumber.terminate()
        wireplumber.wait(timeout=5)

    def start_wireplumber(self):
        self.start(['wireplumber'], 'wireplumber')
        wait_for(lambda: 'Found' in self.run('pw-metadata', '-n', 'bigsound', ok=False), 'WirePlumber back')

    def node_objects(self):
        try:
            dump = json.loads(self.call('pw-dump', timeout=3).stdout or '[]')
        except (subprocess.TimeoutExpired, json.JSONDecodeError):
            return []
        return [o for o in dump if o.get('type') == 'PipeWire:Interface:Node' and o.get('info')]

    def inputs_of(self, name):
        """The audio.channel of each input port of node `name`, sorted, and the number of links into
        them; none while the node is gone, as a canceler being loaded again is."""
        dump = json.loads(self.run('pw-dump', timeout=3))
        node = next((o['id'] for o in dump if o.get('type') == 'PipeWire:Interface:Node' and o.get('info')
                     and o['info']['props'].get('node.name') == name), None)
        if node is None:
            return [], 0
        channels = sorted(o['info']['props'].get('audio.channel') for o in dump
                          if o.get('type') == 'PipeWire:Interface:Port' and o.get('info')
                          and o['info']['props'].get('node.id') == node
                          and o['info']['props'].get('port.direction') == 'in')
        links = sum(1 for o in dump if o.get('type') == 'PipeWire:Interface:Link' and o.get('info')
                    and o['info']['input-node-id'] == node)
        return channels, links

    def serial(self, name):
        return next(o['info']['props']['object.serial'] for o in self.node_objects()
                    if o['info']['props'].get('node.name') == name)

    def node_state(self, name):
        return next((o['info'].get('state') for o in self.node_objects()
                     if o['info']['props'].get('node.name') == name), None)

    def metadata(self, name='bigsound'):
        """The subject-0 entries of metadata object `name`, each value as pw-dump shows it."""
        dump = json.loads(self.run('pw-dump'))
        return next(({e['key']: e['value'] for e in o.get('metadata', []) if e['subject'] == 0} for o in dump
                     if o.get('type') == 'PipeWire:Interface:Metadata'
                     and o.get('props', {}).get('metadata.name') == name), {})

    def voice_entries(self, name):
        """The `voice.` entries of metadata object `name`, each value as text."""
        return {key: str(value) for key, value in self.metadata(name).items() if key.startswith('voice.')}

    def canary_counts(self):
        """The counts processing.lua's canary holds, by plugin or module."""
        state = self.tmp / 'state/wireplumber/bigsound-canary'
        lines = state.read_text(encoding='utf-8').splitlines()[1:] if state.exists() else []
        return {label: int(count) for label, count in (line.split('=', 1) for line in lines)}

    def kill_wireplumber(self):
        """WirePlumber killed as a crash in a module it hosts kills it, then started again; PipeWire stays."""
        wireplumber = next(p for p in self.children if p.args == ['wireplumber'] and p.poll() is None)
        wireplumber.kill()
        wireplumber.wait(timeout=5)
        self.start_wireplumber()

    def start_audio(self):
        """PipeWire, WirePlumber and pipewire-pulse, once pactl reaches them; returns PipeWire."""
        pipewire = self.start(['pipewire'], 'pipewire')
        wait_for(lambda: (self.runtime / 'pipewire-0').exists(), 'private PipeWire socket')
        self.start(['wireplumber'], 'wireplumber')
        self.start(['pipewire-pulse'], 'pipewire-pulse')
        wait_for(lambda: self.call('pactl', 'info').returncode == 0, 'pipewire-pulse')
        return pipewire

    def close(self):
        for proc in reversed(self.children):
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
        for log in self.logs:
            log.close()
        self.runtime_folder.cleanup()

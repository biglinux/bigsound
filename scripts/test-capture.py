#!/usr/bin/env python3
"""The microphones' side of BigSound, in private D-Bus/PipeWire/WirePlumber instances.

PipeWire runs with configs/pipewire/60-bigsound-capture-loop.conf, the
capture data loop, and WirePlumber with BigSound's drop-in and script, as
private_session.py's AudioSession installs them. The microphones are fake:
audiotestsrc and null-audio-sink nodes made through pw-cli, and pipe
sources fed by this test. No node may name an ALSA path: one with
api.alsa.path null once opened the machine's real microphone, so the
session stops when any node has the key.

    test-capture.py <target/release>

Requires pipewire, pipewire-pulse, wireplumber, pactl, pw-cli/pw-dump/
pw-cat/pw-record/pw-metadata, cc and dbus-run-session.
"""
import array
import fcntl
import json
import math
import os
import queue
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from private_session import (
    EVERY_MICROPHONE,
    MICROPHONE_SWITCH,
    NOISE_DB,
    RATE,
    VOICE_DB,
    AudioSession,
    controls_of,
    floor_and_voice,
    holds_for,
    private_bus,
    recorded,
    voice_signal,
    wait_for,
)

QUANTUM = 1024
# A graph slot of its own: processing.lua takes CHAIN_GRAPH out of an
# output it sees while processing is off.
TEST_GRAPH = 'audioconvert.filter-graph.1'
OUTPUT = 'alsa_output.qa-null'
TONE_SOURCE = 'alsa_input.qa-tone'
STALLED = 'qa-stalled-microphone'
STALL_MS = 30
# The plugin's slots (scripts/test-plugins.c).
STALL_SLOT, COUNT_SLOT = 1, 2
SLOT = struct.Struct('<16sQ')
# The loops by their threads' names, which hold 15 characters: the drop-in's
# data-loop.capture reads data-loop.captu.
MAIN_LOOP, CAPTURE_LOOP = 'data-loop.0', 'data-loop.captu'

DEVICES = 'bigsound-devices'
MONO_MIC = 'alsa_input.qa-mono'
STEREO_MIC = 'alsa_input.qa-stereo'
PRO_MIC = 'alsa_input.qa-pro'
LOOPBACK_MIC = 'qa-loopback-mic'
PIPE_MIC = 'alsa_input.qa-pipe'
CARD_MIC = 'alsa_input.fake_internal.analog-stereo'
INTERNAL, JACK = f'{CARD_MIC}::analog-input-internal-mic', f'{CARD_MIC}::analog-input-mic'
ATTENUATION = 'voice:Attenuation Limit (dB)'
RIDE = 'bigloud:ride'
GATE = 'voice:Voice gate depth (dB)'
# The microphone app's default DFN3 attenuation, its intensity at 100 %.
DEFAULT_ATTENUATION = 30.0
DFN3_LABEL = 'deep_filter_net3_rs_mono'
# BigLoud, the compressor and limiter every microphone graph holds.
LOUD_LABEL = 'big_loud'
MARK = f'fault.{DFN3_LABEL}'
# The microphone app's filter source before its filter ran inside each microphone.
RETIRED_SOURCE = 'mic-biglinux'
CANCELER = 'echo-cancel-source'
# The microphone app's level meter (services/audio_monitor/capture.rs).
METER = 'biglinux-microphone.meter.spectrum'
CANCELER_CAPTURE, CANCELER_REFERENCE = 'echo-cancel-capture', 'echo-cancel-sink'
CARD_SINK = 'alsa_output.fake_internal.analog-stereo'
# fake-card's UCM card: a source per microphone, the headset socket's empty.
UCM_SPEAKER = 'alsa_output.fake_ucm.HiFi'
UCM_MIC, UCM_HEADSET_MIC = 'alsa_input.fake_ucm.HiFi', 'alsa_input.fake_ucm.HiFi.2'
ECHO_CANCEL = 'echo-cancel'
GTCRN_LABEL = 'spa_aec_gtcrn'
GTCRN_MARK = f'fault.{GTCRN_LABEL}'
SNR_GATE = 'voice:Min SNR gate (dB)'
VOICE_SINK = 'output-biglinux'
# VoxLock, from the optional voxlock-native package.
VOXLOCK_PLUGIN = Path('/usr/lib/ladspa/libvoxlock.so')
VOXLOCK_LABEL = 'voxlock_native_raw'
VOXLOCK_MARK = f'fault.{VOXLOCK_LABEL}'
# The Voice Isolator, from the optional voice-isolator-native package.
ISOLATOR_PLUGIN = Path('/usr/lib/ladspa/libvoice_isolator.so')
ISOLATOR_LABEL = 'voice_isolator_native'
# A microphone graph of test_exit alone (scripts/test-plugins.c), added to
# the drop-in's.
EXIT_MODEL, EXIT_LABEL = 'qa-exit', 'test_exit'
# A control only VoxLock's graph has.
RAW_LEAD = 'voxlock:Raw lead (samples)'
VOICE_MISSING = 'voxlock-voice-missing'


class Session(AudioSession):
    """A private session with the capture data loop and the test plugin."""

    def __init__(self, target, root, tmp):
        self.plugins_file = tmp / 'test-plugins.bin'
        # processing.lua's info lines say each graph it loads (see graph_loads).
        # The cache holds VoxLock's measurement: never the person's own.
        super().__init__(target, root, tmp, LADSPA_PATH=f'{tmp}:{target}:/usr/lib/ladspa',
                         TEST_PLUGINS_FILE=str(self.plugins_file), WIREPLUMBER_DEBUG='s-bigsound:4',
                         XDG_CACHE_HOME=str(tmp / 'cache'))
        self.plugin = tmp / 'test-plugins.so'
        self.run('cc', '-std=gnu11', '-O2', '-shared', '-fPIC', '-o', str(self.plugin),
                 str(root / 'scripts/test-plugins.c'), timeout=60)
        dropins = self.config / 'pipewire/pipewire.conf.d'
        dropins.mkdir(parents=True)
        shutil.copy(root / 'configs/pipewire/60-bigsound-capture-loop.conf', dropins)
        # PipeWire maps no factory name to audiotestsrc by itself.
        (dropins / '50-test-libs.conf').write_text(
            'context.spa-libs = { audiotestsrc = audiotestsrc/libspa-audiotestsrc }\n', encoding='utf-8')
        (self.config / 'wireplumber/wireplumber.conf.d/85-qa-exit.conf').write_text(
            'bigsound.capture-graphs = { models = { %s = { mono = { nodes = [ { type = ladspa name = voice plugin = "%s" '
            'label = %s } ] inputs = [ "voice:In" ] outputs = [ "voice:Out" ] } } } }\n'
            % (EXIT_MODEL, self.plugin, EXIT_LABEL), encoding='utf-8')
        (self.config / 'wireplumber/wireplumber.conf.d/86-qa-rule.conf').write_text(
            'bigsound.capture-rules = [ { matches = [ { node.name = "%s" } ] actions = { graph = "voice" } } ]\n'
            % TONE_SOURCE, encoding='utf-8')
        (tmp / 'silence.wav').write_bytes(silence_wav(600))
        # The microphone app's policy: the echo canceler's capture and links.
        share = root / 'crates/biglinux-microphone/data/wireplumber'
        for conf in (share / 'wireplumber.conf.d').glob('*.conf'):
            shutil.copy(conf, self.config / 'wireplumber/wireplumber.conf.d')
        scripts = tmp / 'data/wireplumber/scripts/biglinux'
        scripts.mkdir(parents=True)
        for script in (share / 'scripts/biglinux').glob('*.lua'):
            shutil.copy(script, scripts)

    def props_of(self, name):
        return next((o['info']['props'] for o in self.node_objects()
                     if o['info']['props'].get('node.name') == name), None)

    def create(self, **props):
        """A node made by PipeWire's adapter factory, as WirePlumber makes ALSA's, kept after pw-cli exits."""
        text = ' '.join(f'{key} = {json.dumps(value)}' for key, value in props.items())
        self.run('pw-cli', 'create-node', 'adapter', '{ ' + text + ' object.linger = true }')
        wait_for(lambda: self.props_of(props['node.name']), props['node.name'])
        self.assert_no_alsa_path()

    def assert_no_alsa_path(self):
        """No node may reach a real card: a fake one with api.alsa.path opened hw:0 once."""
        for o in self.node_objects():
            props = o['info']['props']
            assert 'api.alsa.path' not in props and not str(props.get('factory.name', '')).startswith('api.alsa'), \
                f'a node that can open a real card: {props.get("node.name")}'

    def set_graph(self, name, graph):
        """Load filter-graph text `graph` into the converter of node `name`."""
        node = self.props_of(name)['object.id']
        self.run('pw-cli', 'set-param', str(node), 'Props', '{ params = [ "%s" %s ] }' % (TEST_GRAPH, json.dumps(graph)))

    def slots(self):
        """Per plugin slot: the thread that ran it last and the samples it ran on."""
        raw = self.plugins_file.read_bytes() if self.plugins_file.exists() else b''
        readings = {}
        for index in range(len(raw) // SLOT.size):
            thread, samples = SLOT.unpack_from(raw, index * SLOT.size)
            readings[index] = (thread.split(b'\0')[0].decode(), samples)
        return readings

    def cli(self, *args):
        """The output of `bigsound args`."""
        return self.run(str(self.target / 'bigsound'), *args).strip()

    def set_entry(self, key, value):
        """Write `value` as JSON to `key` of bigsound-devices, as a writer of BigSound does; None removes it."""
        if value is None:
            self.run('pw-metadata', '-n', DEVICES, '-d', '0', key)
        else:
            self.run('pw-metadata', '-n', DEVICES, '0', key, json.dumps(value), 'Spa:String:JSON')

    def controls(self, name):
        """The graph controls node `name` reports in its Props: none while it holds no graph."""
        return next((controls_of(o) for o in self.node_objects()
                     if o['info']['props'].get('node.name') == name), {})

    def props_param(self, name):
        """Node `name`'s whole Props param, as pw-dump shows it."""
        return next((o['info'].get('params', {}).get('Props') for o in self.node_objects()
                     if o['info']['props'].get('node.name') == name), None)

    def capturing(self):
        return self.metadata().get('capturing')

    def rate_of(self, slot, seconds):
        """Samples per second the plugin in `slot` ran on over `seconds`, and the thread it ran in."""
        before, start = self.slots(), time.monotonic()
        time.sleep(seconds)
        after, end = self.slots(), time.monotonic()
        thread, samples = after.get(slot, ('', 0))
        return (samples - before.get(slot, ('', 0))[1]) / (end - start), thread


def probe_graph(plugin, slot, delay=0, channels=1):
    """test_probe alone, or on the left channel with a copy on the right."""
    probe = ('{ type = ladspa name = probe plugin = "%s" label = test_probe control = { "Slot" = %d "Delay (ms)" = %g } }'
             % (plugin, slot, delay))
    if channels == 1:
        return '{ nodes = [ %s ] inputs = [ "probe:In" ] outputs = [ "probe:Out" ] }' % probe
    return ('{ nodes = [ %s { type = builtin name = copy label = copy } ] '
            'inputs = [ "probe:In" "copy:In" ] outputs = [ "probe:Out" "copy:Out" ] }' % probe)


def check_capture_loop(s):
    """An ALSA-like microphone runs on data-loop.capture; the output, the
    drivers PipeWire makes and the output's graph stay on data-loop.0."""
    s.create(**{'factory.name': 'support.null-audio-sink', 'node.name': OUTPUT, 'media.class': 'Audio/Sink',
                'device.api': 'alsa', 'audio.position': '[ FL FR ]', 'priority.driver': 1009})
    s.create(**{'factory.name': 'audiotestsrc', 'node.name': TONE_SOURCE, 'media.class': 'Audio/Source',
                'device.api': 'alsa', 'node.driver': True, 'audio.position': '[ MONO ]', 'priority.driver': 2009})
    loops = {name: wait_for(lambda name=name: (s.props_of(name) or {}).get('node.loop.name'), f'{name} loop')
             for name in (TONE_SOURCE, OUTPUT, 'Dummy-Driver', 'Freewheel-Driver')}
    expected = {TONE_SOURCE: CAPTURE_LOOP, OUTPUT: MAIN_LOOP, 'Dummy-Driver': MAIN_LOOP,
                'Freewheel-Driver': MAIN_LOOP}
    assert loops == expected, loops
    assert s.props_of(TONE_SOURCE).get('node.loop.class') == 'bigsound.capture'
    assert s.props_of(OUTPUT).get('node.loop.class') == 'data.rt'
    s.set_graph(OUTPUT, probe_graph(s.plugin, COUNT_SLOT, channels=2))
    s.start(['pw-cat', '--playback', '--latency', str(QUANTUM), '--target', OUTPUT,
             str(s.tmp / 'silence.wav')], 'player')
    wait_for(lambda: s.slots().get(COUNT_SLOT, ('', 0))[1] > 0, 'the output graph running')
    assert s.slots()[COUNT_SLOT][0] == MAIN_LOOP, s.slots()
    print(f'Capture loop: {TONE_SOURCE} runs on {CAPTURE_LOOP}; the output, its graph, Dummy-Driver and '
          f'Freewheel-Driver on {MAIN_LOOP}')


def check_stall_isolated(s):
    """A microphone graph that sleeps longer than a cycle on every run
    leaves an output that plays, unlinked from it, consuming in real time."""
    s.run('pw-metadata', '-n', 'settings', '0', 'clock.force-quantum', str(QUANTUM))
    # A null-audio-sink records only as a virtual source, which the rule
    # does not reach, so it names the class itself; an audiotestsrc stops
    # for good after one late cycle.
    s.create(**{'factory.name': 'support.null-audio-sink', 'node.name': STALLED,
                'media.class': 'Audio/Source/Virtual', 'node.loop.class': 'bigsound.capture',
                'audio.position': '[ MONO ]', 'priority.driver': 2009, 'node.pause-on-idle': False})
    s.set_graph(STALLED, probe_graph(s.plugin, STALL_SLOT))
    s.start(['pw-record', '--latency', str(QUANTUM), '--target', STALLED, os.devnull], 'recorder')
    wait_for(lambda: s.slots().get(STALL_SLOT, ('', 0))[1] > 0, 'the microphone graph running')
    unstalled, _ = s.rate_of(COUNT_SLOT, 3)
    s.set_graph(STALLED, probe_graph(s.plugin, STALL_SLOT, STALL_MS))
    time.sleep(1.5)
    stalled_rate, stall_thread = s.rate_of(STALL_SLOT, 6)
    output_rate, output_thread = s.rate_of(COUNT_SLOT, 6)
    print(f'Stall: microphone {stalled_rate:.0f} samples/s on {stall_thread}, output {output_rate:.0f} '
          f'samples/s on {output_thread} ({unstalled:.0f} before the stall)')
    assert (stall_thread, output_thread) == (CAPTURE_LOOP, MAIN_LOOP), (stall_thread, output_thread)
    # The stall holds: the microphone runs at most once per 30 ms.
    assert stalled_rate < .8 * RATE, stalled_rate
    assert output_rate > .99 * RATE, f'the output consumed {output_rate:.0f} of {RATE} samples/s'
    print(f'Stall oracle: a {STALL_MS} ms stall per cycle on the microphone leaves the output at '
          f'{100 * output_rate / RATE:.1f}% of real time')
    # The later checks' microphones share this loop: a stall left running
    # slows them, and pipewire-pulse with them.
    s.set_graph(STALLED, probe_graph(s.plugin, STALL_SLOT))


def pipe_microphone(s):
    """A mono pipe source WirePlumber takes for an ALSA microphone, fed the voice in real time."""
    fifo = s.tmp / 'microphone.fifo'
    s.run('pactl', 'load-module', 'module-pipe-source', f'file={fifo}', f'source_name={PIPE_MIC}',
          'format=float32le', f'rate={RATE}', 'channels=1', 'source_properties=device.api=alsa')
    s.microphone_sound = voice_signal(4)
    block = RATE // 100 * 4

    def feed():
        try:
            with open(fifo, 'wb') as out:
                start, n = time.monotonic(), 0
                while True:
                    sound = s.microphone_sound
                    offset = n * block % len(sound)
                    out.write(sound[offset:offset + block])
                    out.flush()
                    n += 1
                    time.sleep(max(0, start + n / 100 - time.monotonic()))
        except BrokenPipeError:
            return  # the session ended
    threading.Thread(target=feed, daemon=True).start()
    wait_for(lambda: s.props_of(PIPE_MIC), 'pipe microphone')


def recorded_levels(s, name):
    """The floor (lower quartile) and the voice (90th percentile) of 100 ms
    levels, in dBFS, of 8 s recorded from the pipe microphone."""
    recorder, path = s.record(PIPE_MIC, name)
    # A loaded host starts it late: ten seconds of sound, not of the clock.
    wait_for(lambda: path.exists() and path.stat().st_size > RATE * 4 * 10, 'ten seconds recorded', 40)
    samples = recorded(recorder, path)
    # The first second holds the graph's start.
    return floor_and_voice(samples[RATE:RATE * 9])


def microphones(s):
    """The fake microphones, each recorded so its converter runs and reports
    its graph's controls: mono, stereo, one in a pro-audio profile, a pipe
    source and a card with two input sockets."""
    common = {'factory.name': 'audiotestsrc', 'media.class': 'Audio/Source', 'device.api': 'alsa',
              'node.driver': True, 'priority.driver': 2009}
    s.create(**common, **{'node.name': MONO_MIC, 'audio.position': '[ MONO ]', 'audio.channels': 1})
    s.create(**common, **{'node.name': STEREO_MIC, 'audio.position': '[ FL FR ]', 'audio.channels': 2})
    s.create(**common, **{'node.name': PRO_MIC, 'audio.position': '[ MONO ]', 'audio.channels': 1,
                          'device.profile.pro': 'true'})
    pipe_microphone(s)
    card = s.tmp / 'fake-card'
    s.run('cc', '-std=gnu11', '-O1', '-o', str(card), str(s.root / 'scripts/fake-card.c'),
          *s.run('pkg-config', '--cflags', '--libs', 'libpipewire-0.3').split(), timeout=60)
    s.start([str(card), 'internal', 'recording'], 'card')
    wait_for(lambda: s.props_of(CARD_MIC), 'the card microphone')
    s.assert_no_alsa_path()
    for name in (TONE_SOURCE, MONO_MIC, STEREO_MIC, PRO_MIC, CARD_MIC):
        s.start(['pw-record', '--target', name, os.devnull], f'recorder-{name}')
        wait_for(lambda name=name: s.node_state(name) == 'running', f'{name} running')


def check_switch_absent(s):
    """Without the microphone switch, entries for every microphone change
    no source's Props, and processing.lua tells of none."""
    names = (TONE_SOURCE, MONO_MIC, STEREO_MIC, PRO_MIC, PIPE_MIC, CARD_MIC)
    before = {name: s.props_param(name) for name in names}
    for key in (MONO_MIC, STEREO_MIC, PIPE_MIC, INTERNAL):
        s.set_entry(f'capture.{key}', {'graph': 'voice', 'model': 'dfn3', 'params': {ATTENUATION: 20}})
    time.sleep(2)
    after = {name: s.props_param(name) for name in names}
    assert after == before, [name for name in names if after[name] != before[name]]
    assert not any(s.controls(name) for name in names)
    assert s.capturing() is None, s.capturing()
    for key in (MONO_MIC, STEREO_MIC, PIPE_MIC, INTERNAL):
        s.set_entry(f'capture.{key}', None)
    print('Switch absent: entries for every microphone change no Props, and no graph loads')


def check_graph_per_microphone(s):
    """Each microphone plays its own entry: the graph for its channels, then
    the entry's controls; a pro-audio one without an entry plays none."""
    s.set_entry(f'capture.{MONO_MIC}', {'graph': 'voice', 'model': 'dfn3', 'params': {ATTENUATION: 30}})
    s.set_entry(f'capture.{STEREO_MIC}', {'graph': 'original'})
    s.set_entry(MICROPHONE_SWITCH, 1)
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the mono entry in the mono microphone')
    mono = s.controls(MONO_MIC)
    # The graph's own text: the filter alone, its startup mute at 0.
    assert mono['voice:Startup mute (ms)'] == 0 and not any(c.startswith('mixdown:') for c in mono), mono
    assert not s.controls(STEREO_MIC) and not s.controls(PRO_MIC)
    wait_for(lambda: (s.capturing() or {}).get(STEREO_MIC) == {'graph': 'original'}, 'capturing told')
    assert s.capturing()[MONO_MIC] == {'graph': 'voice', 'model': 'dfn3'}, s.capturing()
    s.set_entry(f'capture.{MONO_MIC}', {'graph': 'original'})
    s.set_entry(f'capture.{STEREO_MIC}', {'graph': 'voice', 'params': {GATE: 20}})
    wait_for(lambda: s.controls(STEREO_MIC).get(GATE) == 20, 'the stereo entry in the stereo microphone')
    wait_for(lambda: not s.controls(MONO_MIC), 'no graph in the mono microphone')
    stereo = s.controls(STEREO_MIC)
    assert stereo['mixdown:Gain 1'] == stereo['mixdown:Gain 2'] == .5, stereo
    # No entry: the voice graph as its text holds it, the microphone app's defaults.
    wait_for(lambda: abs(s.controls(TONE_SOURCE).get(ATTENUATION, 0) - DEFAULT_ATTENUATION) < 1e-3, 'the tone source with no entry')
    print('Graph per microphone: each plays its own entry (mono, stereo mixed down, none), one without an '
          'entry the voice graph with the app defaults, a pro-audio one none')


def check_route_rekeys(s):
    """A socket switched on the card's input gives its microphone another key
    and the entry of that key; capturing tells the volume the card has for
    it."""
    s.set_entry(f'capture.{INTERNAL}', {'graph': 'voice', 'params': {ATTENUATION: 12}})
    s.set_entry(f'capture.{JACK}', {'graph': 'original'})
    original = {'graph': 'original', 'hardware_volume': True}
    wait_for(lambda: s.controls(CARD_MIC).get(ATTENUATION) == 12, 'the internal microphone entry')
    s.run('pactl', 'set-source-port', CARD_MIC, 'analog-input-mic')
    wait_for(lambda: not s.controls(CARD_MIC), 'no graph on the jack')
    capturing = wait_for(lambda: (now := s.capturing() or {}).get(JACK) == original and now,
                         'capturing names the jack key')
    assert INTERNAL not in capturing, capturing
    s.run('pactl', 'set-source-port', CARD_MIC, 'analog-input-internal-mic')
    wait_for(lambda: s.controls(CARD_MIC).get(ATTENUATION) == 12, 'the internal microphone entry again')
    print('Route switch: the card microphone takes the entry of <node.name>::<active port> across switches')


def check_noise_floor(s):
    """The pipe microphone recorded without and with the voice graph: the
    noise between the bursts falls, the voice stays."""
    s.set_entry(f'capture.{PIPE_MIC}', {'graph': 'original'})
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC) == {'graph': 'original'}, 'the pipe microphone original')
    floor, voice = recorded_levels(s, 'original')
    # The noise filter alone: the graph's text holds Even out, and the automatic volume rides the voice.
    s.set_entry('leveling', {PIPE_MIC: False})
    s.set_entry(f'capture.{PIPE_MIC}', {'graph': 'voice', 'params': {'bigloud:even': 0}})
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC, {}).get('graph') == 'voice', 'the voice graph')
    filtered_floor, filtered_voice = recorded_levels(s, 'voice')
    print(f'Noise floor: {floor:.1f} -> {filtered_floor:.1f} dBFS; voice {voice:.1f} -> {filtered_voice:.1f} dBFS')
    assert abs(floor - NOISE_DB) < 3 and abs(voice - VOICE_DB) < 3, (floor, voice)
    assert filtered_floor < floor - 20, (floor, filtered_floor)
    # The filter takes 1 to 4 dB off this voice; the noise falls by 150 dB.
    assert abs(filtered_voice - voice) < 6, (voice, filtered_voice)



def check_recording_starts(s):
    """A recording holds what is said from its first half second: the graph
    with the controls the app renders by default, but the noise reduction and
    the voice gate, is silent only while it starts."""
    voice = s.microphone_sound
    entry = json.loads(microphone_cli(s, 'render').stdout)
    entry['params'].update({ATTENUATION: 0, GATE: 0})
    s.microphone_sound = array.array(
        'f', (.1 * math.sin(2 * math.pi * 1000 * n / RATE) for n in range(RATE))).tobytes()
    s.set_entry(f'capture.{PIPE_MIC}', {'graph': 'original'})
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC) == {'graph': 'original'}, 'the pipe microphone original')
    s.set_entry(f'capture.{PIPE_MIC}', entry)
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC, {}).get('graph') == 'voice', 'the voice graph')
    recorder, path = s.record(PIPE_MIC, 'starts')
    wait_for(lambda: path.exists() and path.stat().st_size > RATE * 4 * 3, 'three seconds recorded', 40)
    samples = recorded(recorder, path)
    s.microphone_sound = voice
    s.set_entry(f'capture.{PIPE_MIC}', None)
    window = RATE // 100
    silent = 10 * sum(max(map(abs, samples[n:n + window])) < .001 for n in range(0, len(samples) - window, window))
    print(f'Recording starts: {silent} ms silent')
    assert silent < 500, silent


def check_quiet_voice_kept(s):
    """A voice too quiet for DeepFilterNet3's own scale leaves the filter as
    it came in (oracle: the voice spoken 30 dB louder), and with the automatic
    volume on it plays at the loudness of any other."""
    spoken = s.microphone_sound
    s.set_entry(f'capture.{PIPE_MIC}', {'graph': 'voice', 'model': 'dfn3', 'params': {'bigloud:even': 0}})
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC, {}).get('graph') == 'voice', 'the voice graph')
    quiet = array.array('f', spoken)
    s.microphone_sound = array.array('f', (sample * 10 ** (-30 / 20) for sample in quiet)).tobytes()
    time.sleep(3)
    voice = recorded_levels(s, 'quiet-voice')[1]
    s.set_entry('leveling', None)
    wait_for(lambda: s.controls(PIPE_MIC).get(RIDE) == 1, 'the automatic volume on by default')
    time.sleep(6)
    evened = recorded_levels(s, 'quiet-voice-evened')[1]
    s.microphone_sound = spoken
    print(f'Quiet voice: {VOICE_DB - 30:.1f} dBFS spoken, {voice:.1f} dBFS after the filter, '
          f'{evened:.1f} dBFS with the automatic volume')
    assert abs(voice - (VOICE_DB - 30)) < 6, voice
    assert -26 < evened < -14, evened


def check_gate_switched_live(s):
    """Voice detection switched on and off while the pipe
    microphone records: the denoiser builds its voice gate only as it
    starts, so each switch loads the graph again, and the floor between
    the bursts falls while the gate is on (oracle: the recording)."""
    def entry(depth):
        return {'graph': 'voice', 'model': 'dfn3', 'params': {ATTENUATION: 0, GATE: depth}}

    s.set_entry(f'capture.{PIPE_MIC}', entry(0))
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC, {}).get('graph') == 'voice', 'the voice graph')
    time.sleep(2)
    recorder, path = s.record(PIPE_MIC, 'gate-switched')
    time.sleep(8)
    s.set_entry(f'capture.{PIPE_MIC}', entry(40))
    time.sleep(8)
    s.set_entry(f'capture.{PIPE_MIC}', entry(0))
    time.sleep(9)
    samples = recorded(recorder, path)
    # The graph starts within 2 s of each switch. After a word the gate holds,
    # then takes about a second to close: it is shut for part of each gap
    # alone, which the 10th percentile of 6 s reads.
    floors = [floor_and_voice(samples[RATE * start:RATE * (start + 6)], floor=0.1)[0]
              for start in (2, 10, 18)]
    print('Gate switched while recording: floor ' + ' -> '.join(f'{floor:.1f}' for floor in floors) + ' dBFS')
    assert floors[1] < floors[0] - 20 and floors[2] > floors[1] + 20, floors
    s.set_entry(f'capture.{PIPE_MIC}', None)


def check_switch_off(s):
    """The switch off: every graph this script loaded goes, and it tells of none."""
    s.set_entry(MICROPHONE_SWITCH, 0)
    names = (TONE_SOURCE, MONO_MIC, STEREO_MIC, PIPE_MIC, CARD_MIC)
    wait_for(lambda: not any(s.controls(name) for name in names), 'no graph with the switch off')
    wait_for(lambda: s.capturing() is None, 'capturing gone')
    print('Switch off: no microphone holds a graph')


def microphone_cli(s, *args):
    """`biglinux-microphone-cli args` in the session, with its exit status, stdout and stderr."""
    return s.call(str(s.target / 'biglinux-microphone-cli'), *args, timeout=30)


def as_json(value):
    """A mirror value read as JSON: BigSound writes its entries untyped, so pw-dump and the saved state show
    them as text; text that is no JSON stays text."""
    if not isinstance(value, str):
        return value
    try:
        return json.loads(value)
    except ValueError:
        return value


def every_entry(s):
    """The entry every microphone without one of its own plays, as the mirror holds it."""
    return as_json(s.metadata(DEVICES).get(EVERY_MICROPHONE))


def check_settings_publish(s):
    """A setting the microphone app's command line writes lands in the
    mirror (oracle: the bigsound-devices entries pw-dump shows), and in the
    Props of each microphone without an entry of its own; a microphone's own
    entry goes, as the app is the one writer of these keys."""
    s.set_entry(MICROPHONE_SWITCH, 0)
    s.set_entry(f'capture.{MONO_MIC}', {'graph': 'voice', 'params': {ATTENUATION: 30}})
    # Every effect off: the graph stays for the automatic volume alone, whose ride evens the voice out.
    result = microphone_cli(s, 'set', 'denoiser', 'off', 'compressor', 'off')
    assert 'do not follow' not in result.stderr, result.stderr
    devices, entry = s.metadata(DEVICES), every_entry(s)
    assert str(devices.get(MICROPHONE_SWITCH)) == '1' and entry['graph'] == 'voice' and entry['for-leveling'] is True, devices
    assert not any(key.startswith('capture.') for key in devices), devices
    for name in (MONO_MIC, STEREO_MIC):
        wait_for(lambda name=name: s.controls(name).get(RIDE) == 1 and s.controls(name).get(ATTENUATION) == 0,
                 f'{name} evened out with every effect off')
    assert microphone_cli(s, 'automatic-volume', 'off', STEREO_MIC).returncode == 0
    wait_for(lambda: not s.controls(STEREO_MIC), 'no graph with every effect and the automatic volume off')
    assert s.controls(MONO_MIC).get(RIDE) == 1, s.controls(MONO_MIC)
    assert microphone_cli(s, 'automatic-volume', 'on', STEREO_MIC).returncode == 0
    assert microphone_cli(s, 'automatic-volume', 'off', TONE_SOURCE).returncode == 0
    wait_for(lambda: as_json(s.metadata(DEVICES).get('leveling')) == {TONE_SOURCE: False}, 'the tone source not leveled')
    time.sleep(1)
    assert s.capturing()[TONE_SOURCE]['graph'] == 'voice', 'the rule that asks for the voice graph keeps it'
    assert microphone_cli(s, 'automatic-volume', 'on', TONE_SOURCE).returncode == 0
    for setting in (('denoiser', 'on'), ('compressor', 'on'), ('mic-intensity', '50')):
        result = microphone_cli(s, 'set', *setting)
        assert 'do not follow' not in result.stderr, result.stderr
    entry = every_entry(s)
    assert entry['graph'] == 'voice' and entry['model'] == 'dfn3', entry
    # Half strength takes half the noise's loudness away: 10 log2(1 / 0.5625) dB.
    assert abs(entry['params'][ATTENUATION] - 8.3) < 1e-9, entry
    for name in (MONO_MIC, STEREO_MIC, CARD_MIC):
        wait_for(lambda name=name: abs(s.controls(name).get(ATTENUATION, 0) - 8.3) < 1e-3, f'{name} at half strength')
    assert not s.controls(PRO_MIC), 'the pro-audio microphone keeps its rule'
    print('Publish: a setting written by biglinux-microphone-cli reaches the mirror and every microphone')


def check_volume_after_even_out(s):
    """PipeWire applies a microphone's software volume after its graph (its
    converter's order), so a volume past 100% would undo Even out: the level
    daemon takes it back, and programs record the voice at its loudness."""
    default = ('pw-metadata', '-n', 'default', '0', 'default.configured.audio.source')
    s.run(*default, json.dumps({'name': PIPE_MIC}), 'Spa:String:JSON')
    s.run('pactl', 'set-source-volume', PIPE_MIC, '150%')
    louder = recorded_levels(s, 'past-even-out')[1]
    daemon = s.start([str(s.target / 'biglinux-microphone-cli'), 'agc'], 'agc')
    voice = recorded_levels(s, 'even-out-held')[1]
    volume = s.run('pactl', 'get-source-volume', PIPE_MIC)
    daemon.terminate()
    daemon.wait(timeout=5)
    print(f'Even out: voice {louder:.1f} dBFS at 150%, {voice:.1f} dBFS once the daemon took it back to 100%')
    assert '100%' in volume, volume
    assert louder > voice + 6 and abs(voice + 18) < 3, (louder, voice)
    s.run(*default, json.dumps({'name': MONO_MIC}), 'Spa:String:JSON')


def check_low_microphone_leveled(s):
    """With no filter on the microphone, the level daemon still hears the
    voice of one left at 40%, and brings its volume back."""
    default = ('pw-metadata', '-n', 'default', '0', 'default.configured.audio.source')
    s.set_entry(MICROPHONE_SWITCH, 0)
    wait_for(lambda: not s.controls(PIPE_MIC), 'the pipe microphone unfiltered')
    s.run('pactl', 'set-source-volume', PIPE_MIC, '40%')
    wait_for(lambda: source_percent(s, PIPE_MIC) == 40, 'the microphone at 40%')
    s.run(*default, json.dumps({'name': PIPE_MIC}), 'Spa:String:JSON')
    recorder = s.start(['pw-record', '--target', PIPE_MIC, os.devnull], 'low-microphone')
    daemon = s.start([str(s.target / 'biglinux-microphone-cli'), 'agc'], 'agc-low')
    wait_for(lambda: source_percent(s, PIPE_MIC) >= 90, 'the low microphone brought back', 30)
    for process in (daemon, recorder):
        process.terminate()
        process.wait(timeout=5)
    print(f'Low microphone: from 40% to {source_percent(s, PIPE_MIC)}% with no filter on it')
    s.run('pactl', 'set-source-volume', PIPE_MIC, '100%')
    s.run(*default, json.dumps({'name': MONO_MIC}), 'Spa:String:JSON')
    s.set_entry(MICROPHONE_SWITCH, 1)


def end_recorders(s, *microphones):
    """End what records `microphones`. A recorder follows the default away once
    its own target was the default (linking.follow-default-target)."""
    for recorder in s.children:
        if recorder.args[:2] == ['pw-record', '--target'] and recorder.args[2] in microphones \
                and recorder.poll() is None:
            recorder.terminate()
            recorder.wait(timeout=5)


def check_only_recorders_wake_the_level(s):
    """With nobody recording the default microphone, the level daemon opens
    and adjusts nothing: not for a program that records another microphone,
    not for a volume meter, whether it keeps the microphone running or not."""
    default = ('pw-metadata', '-n', 'default', '0', 'default.configured.audio.source')
    # WirePlumber moves these with the default: one's microphone went, the
    # other's was the default itself (linking.follow-default-target).
    end_recorders(s, TONE_SOURCE, MONO_MIC)
    s.run('pactl', 'set-source-volume', PIPE_MIC, '40%')
    s.run(*default, json.dumps({'name': PIPE_MIC}), 'Spa:String:JSON')
    wait_for(lambda: s.node_state(PIPE_MIC) != 'running', 'the default microphone at rest')
    daemon = s.start([str(s.target / 'biglinux-microphone-cli'), 'agc'], 'agc-idle')
    for what, target, props in (('a recorder of another microphone', STEREO_MIC, {}),
                                ('a passive volume meter', PIPE_MIC,
                                 {'stream.monitor': 'true', 'node.passive': 'true'}),
                                ('a running volume meter', PIPE_MIC, {'stream.monitor': 'true'})):
        name = 'qa-not-a-recorder'
        listener = s.start(['pw-record', '--target', target, '--properties', json.dumps({**props, 'node.name': name}),
                            os.devnull], name)
        wait_for(lambda name=name, target=target: links_into(s, name) == {target}, f'{what} linked')
        assert not holds_for(lambda: s.props_of(METER), 0, 5), f'{what} opens the microphone'
        assert source_percent(s, PIPE_MIC) == 40, f'{what} moves the volume to {source_percent(s, PIPE_MIC)}%'
        listener.terminate()
        listener.wait(timeout=5)
    passive = s.start(['pw-record', '--target', PIPE_MIC, '--properties',
                       json.dumps({'node.passive': 'true', 'node.name': 'qa-passive'}), os.devnull], 'passive-meter')
    wait_for(lambda: links_into(s, 'qa-passive') == {PIPE_MIC}, 'a passive meter linked')
    recorder = s.start(['pw-record', '--target', PIPE_MIC, os.devnull], 'recorder-of-the-default')
    wait_for(lambda: s.node_state('qa-passive') == 'running', 'the passive meter runs with the recorder')
    wait_for(lambda: source_percent(s, PIPE_MIC) != 40, 'the volume follows a recorder', 30)
    recorder.terminate()
    recorder.wait(timeout=5)
    wait_for(lambda: s.node_state(PIPE_MIC) != 'running', 'the microphone at rest beside a passive meter', 15)
    passive.terminate()
    passive.wait(timeout=5)
    recorder = s.start(['pw-record', '--target', PIPE_MIC, os.devnull], 'recorder-of-the-default')
    wait_for(lambda: s.node_state(METER) == 'running', 'the level measured again', 15)
    # Limits drawn while a program records are the running meter's to follow;
    # a meter that takes the noise out itself is another one, which stays.
    def meter():
        return s.props_of(METER) and s.props_of(METER)['object.serial']
    before = meter()
    assert microphone_cli(s, 'level-range', '20', '80', PIPE_MIC).returncode == 0
    wait_for(lambda: source_percent(s, PIPE_MIC) == 80, 'the volume inside the limits')
    assert microphone_cli(s, 'level-range', 'off', PIPE_MIC).returncode == 0
    wait_for(lambda: source_percent(s, PIPE_MIC) > 80, 'the volume raised past them')
    assert meter() == before, 'limits replaced the meter'
    assert microphone_cli(s, 'set', 'denoiser', 'off').returncode == 0
    after = wait_for(lambda: s.node_state(METER) == 'running' and meter() != before and meter(), 'a meter of its own')
    assert not holds_for(lambda: meter() != after, 0, 4), 'the new meter was replaced'
    assert microphone_cli(s, 'set', 'denoiser', 'on').returncode == 0
    recorder.terminate()
    recorder.wait(timeout=5)
    wait_for(lambda: s.node_state(PIPE_MIC) != 'running', 'the microphone at rest again', 15)
    daemon.terminate()
    daemon.wait(timeout=5)
    s.run('pactl', 'set-source-volume', PIPE_MIC, '100%')
    s.run(*default, json.dumps({'name': MONO_MIC}), 'Spa:String:JSON')
    s.start(['pw-record', '--target', MONO_MIC, os.devnull], 'recorder-mono-again')
    print('Level: a recorder of another microphone and a volume meter leave the default one closed; limits keep the meter')


def channel_percents(s, name):
    """Each channel's volume of source `name`, in percent."""
    source = next(row for row in json.loads(s.run('pactl', '-f', 'json', 'list', 'sources'))
                  if row['name'] == name)
    return [int(channel['value_percent'].rstrip('%')) for channel in source['volume'].values()]


def check_balance_kept(s):
    """The level daemon moves the volume of a microphone whose channels differ
    and keeps each channel's part of the loudest one, one a person moved while
    nothing recorded included."""
    default = ('pw-metadata', '-n', 'default', '0', 'default.configured.audio.source')
    end_recorders(s, STEREO_MIC)
    s.run('pactl', 'set-source-volume', STEREO_MIC, '60%', '90%')
    s.run(*default, json.dumps({'name': STEREO_MIC}), 'Spa:String:JSON')
    s.start(['pw-record', '--target', STEREO_MIC, os.devnull], 'recorder-of-the-stereo')
    daemon = s.start([str(s.target / 'biglinux-microphone-cli'), 'agc'], 'agc-balance')
    wait_for(lambda: s.node_state(METER) == 'running', 'the stereo microphone measured', 15)
    assert microphone_cli(s, 'level-range', '20', '45', STEREO_MIC).returncode == 0
    wait_for(lambda: channel_percents(s, STEREO_MIC) == [30, 45], 'the limits followed with the balance kept')
    assert microphone_cli(s, 'level-range', 'off', STEREO_MIC).returncode == 0
    # WirePlumber moved the mono microphone's recorder here with the default.
    end_recorders(s, MONO_MIC, STEREO_MIC)
    wait_for(lambda: s.node_state(METER) != 'running', 'the meter at rest', 15)
    s.run('pactl', 'set-source-volume', STEREO_MIC, '15%', '45%')
    assert microphone_cli(s, 'level-range', '10', '30', STEREO_MIC).returncode == 0
    wait_for(lambda: channel_percents(s, STEREO_MIC) == [10, 30], 'the limits followed at rest')
    assert microphone_cli(s, 'level-range', 'off', STEREO_MIC).returncode == 0
    daemon.terminate()
    daemon.wait(timeout=5)
    s.run('pactl', 'set-source-volume', STEREO_MIC, '100%')
    s.run(*default, json.dumps({'name': MONO_MIC}), 'Spa:String:JSON')
    # The converters the later checks read run only while something records.
    for name in (MONO_MIC, STEREO_MIC):
        s.start(['pw-record', '--target', name, os.devnull], f'recorder-{name}')
        wait_for(lambda name=name: s.node_state(name) == 'running', f'{name} recorded again')
    print('Balance: 60% and 90% became 30% and 45% inside the limits, 15% and 45% at rest 10% and 30%')


def check_balance_guarded(s):
    """A calibration ends, and leaves the volume alone, when only the quieter
    channel of its microphone moves."""
    s.run('pactl', 'set-source-volume', STEREO_MIC, '60%', '90%')
    name = 'calibrate-balance'
    listening = s.start([str(s.target / 'biglinux-microphone-cli'), 'calibrate', 'quick', STEREO_MIC], name)
    log = s.tmp / f'{name}.log'
    wait_for(lambda: '"measuring"' in log.read_text(encoding='utf-8'), 'the stereo microphone calibrated')
    s.run('pactl', 'set-source-volume', STEREO_MIC, '40%', '90%')
    assert listening.wait(timeout=10) == 1
    said = log.read_text(encoding='utf-8')
    assert 'volume or mute changed outside calibration' in said, said
    assert channel_percents(s, STEREO_MIC) == [40, 90], 'the pass moved a volume set by hand'
    s.run('pactl', 'set-source-volume', STEREO_MIC, '100%')
    print('Balance: a calibration ends when one channel moves')


def bigsound_sync(s):
    """`bigsound sync` as bigsound-sync.service runs it, with this build's microphone command first on PATH."""
    env = dict(s.env, PATH=f'{s.target}:{s.env["PATH"]}')
    return subprocess.run([str(s.target / 'bigsound'), 'sync'], env=env, capture_output=True, text=True,
                          timeout=60, check=False)


def configured_source(s):
    """The name default.configured.audio.source holds; None for none."""
    value = s.metadata('default').get('default.configured.audio.source')
    return value.get('name') if isinstance(value, dict) else None


def even_out_lift(s, node_name):
    """The decibels BigLoud tells it adds to microphone `node_name`, under
    the FNV-1a hash of the name."""
    token = 0x811c9dc5
    for byte in node_name.encode():
        token = (token ^ byte) * 0x01000193 & 0xffffffff
    token = token % 0xffffff + 1
    said = (s.runtime / 'bigsound' / 'even-out').read_bytes()
    bits, name = struct.unpack_from('=II', said, token % 64 * 8)
    assert name == token, (node_name, token, name)
    return struct.unpack('=f', struct.pack('=I', bits))[0]


def check_default_user(s):
    """Somebody with no microphone settings at all: at WirePlumber's start
    every microphone plays the DFN3 graph with the whole chain (oracle: its
    Props), the noise floor of a recording drops and the voice comes out
    raised by the compressor's makeup, no mic-biglinux node
    exists, a default microphone still naming it is forgotten, and echo
    cancellation is automatic: no canceler on headphones."""
    assert not (s.config / 'biglinux-microphone/settings.json').exists()
    # Headphones: a canceler run here leaves the microphones' unloaded
    # graphs reporting their controls (PipeWire), which check_settings_publish
    # reads. check_canceler_auto loads it on speakers.
    s.run('pactl', 'set-default-sink', CARD_SINK)
    s.run('pactl', 'set-sink-port', CARD_SINK, 'analog-output-headphones')
    s.run('pw-metadata', '-n', 'default', '0', 'default.configured.audio.source',
          json.dumps({'name': RETIRED_SOURCE}), 'Spa:String:JSON')
    result = bigsound_sync(s)
    assert result.returncode == 0, result.stderr
    entry = every_entry(s)
    assert entry['graph'] == 'voice' and entry['model'] == 'dfn3', entry
    chain = ('hpf:Freq', 'gate:Open Threshold', 'voiceeq:10 gain', 'bigloud:limiter')
    wait_for(lambda: abs(s.controls(MONO_MIC).get(ATTENUATION, 0) - DEFAULT_ATTENUATION) < 1e-3
             and all(c in s.controls(MONO_MIC) for c in chain),
             'the DFN3 graph with the whole chain in the mono microphone')
    assert not any(o['info']['props'].get('node.name') == RETIRED_SOURCE for o in s.node_objects())
    wait_for(lambda: configured_source(s) is None, f'the default naming {RETIRED_SOURCE} forgotten')
    s.run('pw-metadata', '-n', 'default', '0', 'default.configured.audio.source',
          json.dumps({'name': MONO_MIC}), 'Spa:String:JSON')
    assert bigsound_sync(s).returncode == 0
    assert configured_source(s) == MONO_MIC, 'a default naming a microphone stays'
    floor, voice = recorded_levels(s, 'default-user')
    print(f'Default user: DFN3 in every microphone; noise floor {NOISE_DB} -> {floor:.1f} dBFS, voice {voice:.1f} dBFS; '
          f'{RETIRED_SOURCE} forgotten as the default')
    # Even out, on by default, brings the soft voice to about -20 LUFS, its
    # loudest tenth a few decibels over that.
    assert entry['params']['bigloud:even'] > 0, entry
    assert floor < NOISE_DB - 20 and abs(voice + 18) < 3, (floor, voice)
    lift = even_out_lift(s, PIPE_MIC)
    assert 5 < lift < 24, (lift, voice)
    assert as_json(s.metadata(DEVICES).get(ECHO_CANCEL))['mode'] == 'auto'
    told_canceler(s, False, 'headphones', 'no canceler for a default user on headphones')
    # The checks up to check_canceler run each graph in its microphone.
    assert microphone_cli(s, 'set', 'echo', 'off').returncode == 0
    told_canceler(s, False, 'off', 'the canceler off')
    s.run('pactl', 'set-sink-port', CARD_SINK, 'analog-output-speaker')


def short_sources(s):
    """The source names `pactl list short sources` prints, monitors left out."""
    lines = s.run('pactl', 'list', 'short', 'sources').splitlines()
    return [line.split('\t')[1] for line in lines if not line.split('\t')[1].endswith('.monitor')]


def canceler(s):
    """What processing.lua tells of the echo canceler."""
    return s.metadata().get('canceller')


def canceler_serial(s):
    """The object.serial of the canceler's source; None while it is not loaded."""
    props = s.props_of(CANCELER)
    return props and props['object.serial']


def told_canceler(s, loaded, reason, what):
    """Wait until processing.lua tells `loaded` for `reason`, and the graph agrees."""
    wait_for(lambda: (canceler(s) or {}).get('loaded') == loaded and canceler(s).get('reason') == reason
             and bool(s.props_of(CANCELER)) == loaded, what)


def smart_target(s):
    """The microphone the canceler is the filter of; None while it is loaded again."""
    props = s.props_of(CANCELER)
    return props and json.loads(props['filter.smart.target'])


def links_into(s, name):
    """The node.name of each node linked into node `name`."""
    dump = json.loads(s.run('pw-dump', timeout=3))
    names = {o['id']: o['info']['props'].get('node.name') for o in dump
             if o.get('type') == 'PipeWire:Interface:Node' and o.get('info')}
    target = next((id_ for id_, node in names.items() if node == name), None)
    return {names.get(o['info']['output-node-id']) for o in dump
            if o.get('type') == 'PipeWire:Interface:Link' and o.get('info')
            and o['info']['input-node-id'] == target}


def check_canceler(s):
    """Echo cancellation on: WirePlumber loads the canceler in its own
    process as the smart filter of the default microphone. pactl lists
    exactly one source more, the microphone's graph runs in the canceler's
    converter and not in the microphone's (oracle: their Props), with the
    gate the entry asks for after a canceler; the canceler records the
    microphone and the output in use's monitor. Off, it goes and the graph
    goes back."""
    s.run('pactl', 'set-default-source', MONO_MIC)
    s.run('pactl', 'set-default-sink', CARD_SINK)
    before = short_sources(s)
    assert microphone_cli(s, 'set', 'echo', 'on').returncode == 0
    assert as_json(s.metadata(DEVICES).get(ECHO_CANCEL))['mode'] == 'on'
    assert shown_every(s)['echo'] == 'on'
    told_canceler(s, True, 'on', 'the canceler loaded')
    s.assert_no_alsa_path()
    props = s.props_of(CANCELER)
    assert json.loads(props['filter.smart.target']) == {'node.name': MONO_MIC}, props
    host = next(o['info']['props'] for o in json.loads(s.run('pw-dump', timeout=3))
                if o.get('type') == 'PipeWire:Interface:Client' and o['id'] == int(props['client.id']))
    assert host.get('application.process.binary') == 'wireplumber', host
    for name in (CANCELER, CANCELER_CAPTURE):
        assert int(s.props_of(name)['node.force-quantum']) == 768, s.props_of(name)
    after = short_sources(s)
    print(f'Canceler: pactl lists {len(before)} sources without it, {len(after)} with it')
    assert sorted(after) == sorted(before + [CANCELER]), (before, after)
    wait_for(lambda: s.controls(CANCELER).get(ATTENUATION) == 30, 'the graph in the canceler')
    assert s.controls(CANCELER)[SNR_GATE] == -20, s.controls(CANCELER)
    wait_for(lambda: s.node_state(MONO_MIC) == 'running' and not any(
        c.startswith('voice:') for c in s.controls(MONO_MIC)), 'no graph in the captured microphone')
    assert s.capturing()[MONO_MIC] == {'graph': 'voice', 'model': 'dfn3', 'canceller': True}, s.capturing()
    assert s.controls(STEREO_MIC).get(SNR_GATE) == -10, 'another microphone keeps its own graph and gate'
    wait_for(lambda: links_into(s, CANCELER_CAPTURE) == {MONO_MIC}, 'the canceler recording the microphone')
    wait_for(lambda: links_into(s, CANCELER_REFERENCE) == {CARD_SINK}, "the reference on the output's monitor")
    status = json.loads(microphone_cli(s, 'status').stdout)
    assert status['aec_running'] is True, status
    assert status['canceller'] == {'loaded': True, 'reason': 'on', 'fault': None}, status
    assert '[ok ] echo-cancel-source node visible' in microphone_cli(s, 'doctor').stdout
    assert microphone_cli(s, 'set', 'echo', 'off').returncode == 0
    told_canceler(s, False, 'off', 'the canceler gone')
    assert '[skip] echo-cancel: not loaded (off)' in microphone_cli(s, 'doctor').stdout
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the graph back in the microphone')
    assert s.controls(MONO_MIC)[SNR_GATE] == -10, s.controls(MONO_MIC)
    assert short_sources(s) == before
    print('Canceler: hosted by WirePlumber, the graph moves into echo-cancel-source while it runs and back after')


def check_level_through_canceler(s):
    """A soft voice brought to its loudness is still judged as soft as the
    microphone takes it, in the microphone's graph and in the canceler's
    (oracle: the voice fed to it). Guards: regression: behind the canceler
    the level daemon heard the voice already evened out."""
    s.run('pactl', 'set-default-source', PIPE_MIC)
    s.run('pactl', 'set-default-sink', CARD_SINK)
    kept = s.microphone_sound
    samples = array.array('f', kept)
    soft = array.array('f', (sample / 16 for sample in samples))
    s.microphone_sound = soft.tobytes()
    fed = 20 * math.log10(max(map(abs, soft)))
    heard = {}
    for mode in ('off', 'on'):
        assert microphone_cli(s, 'set', 'echo', mode).returncode == 0
        told_canceler(s, mode == 'on', mode, f'the canceler {mode}')
        recorder = s.start(['pw-record', '--target', PIPE_MIC, os.devnull], f'soft-{mode}')
        daemon = s.start([str(s.target / 'biglinux-microphone-cli'), 'agc'], f'agc-soft-{mode}',
                         env=s.env | {'BIGLINUX_MICROPHONE_LOG': 'debug'})
        log = s.tmp / f'agc-soft-{mode}.log'

        def peaks(log=log):
            return [float(peak) for peak in re.findall(r'peak=(-?[0-9.]+)', log.read_text(errors='replace'))]
        # It logs one 50 ms frame a second, most of them between the bursts.
        wait_for(lambda: len(peaks()) >= 20, 'the daemon hearing the voice', 40)
        for process in (daemon, recorder):
            process.terminate()
            process.wait(timeout=5)
        heard[mode] = max(peaks())
    print(f'Level: a voice fed at {fed:.1f} dBFS is heard at {heard["off"]:.1f} dBFS, '
          f'{heard["on"]:.1f} dBFS through the canceler')
    assert all(abs(peak - fed) < 8 for peak in heard.values()), (fed, heard)
    s.microphone_sound = kept
    assert microphone_cli(s, 'set', 'echo', 'off').returncode == 0
    told_canceler(s, False, 'off', 'the canceler gone')
    s.run('pactl', 'set-default-source', MONO_MIC)


def check_canceler_after_setting(s):
    """A node.features.audio.* setting changed while the canceler records, as the window's switch for mono
    outputs does: WirePlumber configures every stream again in its own layout, MONO for the canceler's
    capture and reference. Both still take both channels of the stereo microphone and output (oracle:
    their input ports and links in pw-dump), after the switch and after it goes back.

    Guards: regression: the capture left with one MONO port linked to the microphone's left channel."""
    s.run('pactl', 'set-default-source', STEREO_MIC)
    s.run('pactl', 'set-default-sink', CARD_SINK)
    assert microphone_cli(s, 'set', 'echo', 'on').returncode == 0
    told_canceler(s, True, 'on', 'the canceler on the stereo microphone')
    both = {CANCELER_CAPTURE: (['FL', 'FR'], 2), CANCELER_REFERENCE: (['FL', 'FR'], 2)}

    def layouts():
        return {name: s.inputs_of(name) for name in both}

    wait_for(lambda: layouts() == both, 'both channels into the canceler')
    for value in ('true', 'false'):
        s.run('wpctl', 'settings', 'node.features.audio.mono', value)
        # WirePlumber's pass over every stream starts at once; then the layouts must settle.
        time.sleep(1)
        assert holds_for(lambda: layouts() == both, 2, 15), (value, layouts())
    print('Setting changed: the canceler takes both channels of the microphone and output after it, both ways')
    assert microphone_cli(s, 'set', 'echo', 'off').returncode == 0
    told_canceler(s, False, 'off', 'the canceler gone')
    s.run('pactl', 'set-default-source', MONO_MIC)


def check_reference_physical(s):
    """A virtual sink made the default output, as the Voice filter's
    output-biglinux could be, or an effects sink that is no ALSA or
    Bluetooth output and does not say it is virtual: the canceler's
    reference stays on a physical output's monitor, the one the automatic
    mode judges."""
    assert microphone_cli(s, 'set', 'echo', 'on').returncode == 0
    for name, virtual in ((VOICE_SINK, {'node.virtual': True}), ('qa-effects', {})):
        s.create(**{'factory.name': 'support.null-audio-sink', 'node.name': name, 'media.class': 'Audio/Sink',
                    'audio.position': '[ FL FR ]', 'priority.session': 3000} | virtual)
        s.run('pactl', 'set-default-sink', CARD_SINK)
        told_canceler(s, True, 'on', 'the canceler loaded')
        wait_for(lambda: links_into(s, CANCELER_REFERENCE) == {CARD_SINK}, 'the reference on the card')
        s.run('pactl', 'set-default-sink', name)
        time.sleep(2)
        told_canceler(s, True, 'on', f'the canceler loaded with {name} the default')
        reference = wait_for(lambda: (now := links_into(s, CANCELER_REFERENCE)) and now, 'the reference linked')
        print(f'Reference: {sorted(reference)} with {name} as the default output')
        assert reference in ({CARD_SINK}, {OUTPUT}), reference
        s.run('pw-cli', 'destroy', str(s.props_of(name)['object.id']))
    s.run('pactl', 'set-default-sink', CARD_SINK)


def check_canceler_follows_default(s):
    """A configured microphone with nothing plugged in, a laptop's headset
    socket on a UCM card: WirePlumber records from another one (oracle:
    default.audio.source), and so does the canceler, which the recorders
    of that microphone then go through."""
    card = s.start([str(s.tmp / 'fake-card'), 'ucm', 'recording'], 'ucm-card')
    wait_for(lambda: s.props_of(UCM_SPEAKER) and s.props_of(UCM_MIC) and s.props_of(UCM_HEADSET_MIC), 'the UCM card')
    s.assert_no_alsa_path()
    s.run('pactl', 'set-default-sink', UCM_SPEAKER)
    s.run('pw-metadata', '-n', 'default', '0', 'default.configured.audio.source',
          json.dumps({'name': UCM_HEADSET_MIC}), 'Spa:String:JSON')

    def chosen():
        return (s.metadata('default').get('default.audio.source') or {}).get('name')

    wait_for(lambda: configured_source(s) == UCM_HEADSET_MIC and chosen() not in (None, UCM_HEADSET_MIC),
             'WirePlumber on a plugged microphone')
    microphone = chosen()
    assert microphone_cli(s, 'set', 'echo', 'on').returncode == 0
    told_canceler(s, True, 'on', 'the canceler loaded')
    wait_for(lambda: smart_target(s) == {'node.name': microphone},
             f'the canceler made the filter of {microphone}')
    wait_for(lambda: links_into(s, CANCELER_CAPTURE) == {microphone}, f'the canceler recording {microphone}')
    print(f'Canceler: records {microphone}, as WirePlumber does, not the configured one with nothing plugged in')
    card.terminate()
    card.wait(timeout=5)
    wait_for(lambda: not s.props_of(UCM_MIC), 'the UCM card gone')
    # The pipe microphone says it is virtual: the canceler made its filter
    # still records it, never another microphone in its place.
    s.run('pactl', 'set-default-source', PIPE_MIC)
    wait_for(lambda: smart_target(s) == {'node.name': PIPE_MIC},
             'the canceler made the filter of the pipe microphone')
    wait_for(lambda: links_into(s, CANCELER_CAPTURE) == {PIPE_MIC}, 'the canceler recording the pipe microphone')
    s.run('pactl', 'set-default-source', MONO_MIC)


def check_canceler_auto(s):
    """Automatic: the canceler loads while the default output plays
    through its speakers and unloads on its headphones; the reference
    follows a virtual default sink to the physical output of the highest
    priority."""
    s.run('pactl', 'set-default-sink', CARD_SINK)
    assert microphone_cli(s, 'set', 'echo', 'auto').returncode == 0
    told_canceler(s, True, 'speakers', 'automatic on the speakers')
    s.run('pactl', 'set-sink-port', CARD_SINK, 'analog-output-headphones')
    told_canceler(s, False, 'headphones', 'automatic off on the headphones')
    s.run('pactl', 'set-sink-port', CARD_SINK, 'analog-output-speaker')
    told_canceler(s, True, 'speakers', 'automatic on the speakers again')
    print('Automatic: loaded on the speakers, unloaded on the headphones')


def reloads_while(s, action, before):
    """How many canceler sources other than serial `before` PipeWire adds
    while `action` runs and the canceler settles."""
    dump = s.tmp / 'reloads.json'
    with open(dump, 'w') as out:
        # A file, not a pipe: the first dump alone can fill a pipe nobody
        # reads until the end.
        monitor = subprocess.Popen(['pw-dump', '--monitor', '--no-colors'], env=s.env, stdout=out,
                                   stderr=subprocess.DEVNULL, text=True)
        try:
            time.sleep(1)
            action()
            time.sleep(3)
        finally:
            monitor.terminate()
            monitor.wait(timeout=10)
    text = dump.read_text()
    decoder, index, serials = json.JSONDecoder(), 0, set()
    while (index := text.find('[', index)) >= 0:
        try:
            batch, index = decoder.raw_decode(text, index)
        except json.JSONDecodeError:
            # The last batch, cut off by the stop.
            break
        for o in batch:
            props = (o.get('info') or {}).get('props') or {}
            if o.get('type') == 'PipeWire:Interface:Node' and props.get('node.name') == CANCELER:
                serials.add(props['object.serial'])
    return len(serials - {before})


def check_canceler_reprime(s):
    """A burst of changes of the output in use, ending on another output
    the microphone hears, reloads the canceler once, for the new path."""
    s.run('pactl', 'set-default-sink', CARD_SINK)
    told_canceler(s, True, 'speakers', 'the canceler on the speakers')
    first = canceler_serial(s)

    def burst():
        for sink in (OUTPUT, CARD_SINK, OUTPUT):
            s.run('pactl', 'set-default-sink', sink)
    reloads = reloads_while(s, burst, first)
    print(f'Re-prime: {reloads} reload for 3 changes of the default output')
    assert reloads == 1 and canceler_serial(s) != first, (reloads, first, canceler_serial(s))
    wait_for(lambda: links_into(s, CANCELER_REFERENCE) == {OUTPUT}, 'the reference on the new output')
    moved = canceler_serial(s)
    s.run('pactl', 'set-default-sink', CARD_SINK)
    # The reload back to the card, not the status it already tells.
    wait_for(lambda: canceler_serial(s) not in (None, moved), 'the canceler loaded back on the card')
    told_canceler(s, True, 'speakers', 'the canceler back on the card')


def check_canceler_restart(s):
    """A new canceller-restart, which bigsound notify-faults writes on the
    plugin's notice of a late reference, loads the canceler again, once."""
    first = canceler_serial(s)
    reloads = reloads_while(s, lambda: s.run('pw-metadata', '-n', DEVICES, '0', 'canceller-restart', '1700000000000'),
                            first)
    print(f'Restart: {reloads} reload for a new canceller-restart')
    assert reloads == 1 and canceler_serial(s) != first, (reloads, first, canceler_serial(s))
    told_canceler(s, True, 'speakers', 'the canceler loaded again')


def check_canceler_refuses_text(s):
    """The mirror is text from a file: a mode that is no word of the three
    loads nothing, and an entry that is no object neither."""
    request = as_json(s.metadata(DEVICES).get(ECHO_CANCEL))
    for hostile in ({'mode': 'on" } library.name = "aec/libspa-aec-null'}, 'on', [1]):
        s.set_entry(ECHO_CANCEL, hostile)
        told_canceler(s, False, 'off', f'no canceler for {hostile!r}')
    s.set_entry(ECHO_CANCEL, request)
    told_canceler(s, True, 'speakers', 'the canceler for the saved request')
    print('Refused text: no canceler for a mode or entry it does not know')


def check_canceler_fault(s):
    """A mark of GTCRN: the canceler unloads and stays out, the microphone
    keeps its graph, the canceler says why; reset-faults brings it back."""
    told_canceler(s, True, 'speakers', 'the canceler loaded')
    s.set_entry(GTCRN_MARK, 1)
    wait_for(lambda: canceler(s) == {'loaded': False, 'reason': 'fault', 'fault': GTCRN_LABEL}
             and not s.props_of(CANCELER), 'the canceler refused')
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the graph back in the microphone')
    assert s.cli('reset-faults') == GTCRN_LABEL
    told_canceler(s, True, 'speakers', 'the canceler back after reset-faults')
    print('Faults: a mark of spa_aec_gtcrn keeps the canceler out, canceler says why, reset-faults ends it')


def check_filtered_from_capturing(s):
    """What the AGC and the calibration take for the voice metered through
    the filters is what capturing tells of the default microphone: the
    doctor's check and the status the window reads say filtered while the
    voice graph plays, and not once the filters are off."""
    s.run('pactl', 'set-default-source', MONO_MIC)
    line = '[ok ] microphone in use plays the filters'
    assert line in microphone_cli(s, 'doctor').stdout
    assert json.loads(microphone_cli(s, 'status').stdout)['mic_running'] is True
    microphone_cli(s, 'set', 'mic', 'off')
    wait_for(lambda: (s.capturing() or {}).get(MONO_MIC) == {'graph': 'original'}, 'the microphone unfiltered')
    assert json.loads(microphone_cli(s, 'status').stdout)['mic_running'] is False
    assert shown_every(s)['mic'] is False
    microphone_cli(s, 'set', 'mic', 'on')
    wait_for(lambda: (s.capturing() or {}).get(MONO_MIC, {}).get('graph') == 'voice', 'the microphone filtered')
    print('Filtered: doctor and status read the default microphone as filtered from capturing')


def try_lock(path):
    """Whether `path` can be locked now, as the settings' writers lock it."""
    with open(path, 'a+') as held:
        try:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        return True


def check_lock_order(s):
    """A settings write while another program holds BigSound's lock saves
    the settings and lets go of their lock before waiting for BigSound's,
    then is refused by name after the 5 s it waits; nothing is published
    until the next write."""
    before = every_entry(s)
    settings = s.config / 'biglinux-microphone/settings.json'
    lock = s.config / 'bigsound/.lock'
    lock.parent.mkdir(exist_ok=True)
    with open(lock, 'a+') as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        start = time.monotonic()
        # The compressor is on by default: switching it off is a change to publish.
        writer = subprocess.Popen([str(s.target / 'biglinux-microphone-cli'), 'set', 'compressor', 'off'],
                                  env=s.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        wait_for(lambda: json.loads(settings.read_text()).get('compressor', {}).get('enabled') is False,
                 'the compressor saved', transient=(FileNotFoundError, ValueError))
        wait_for(lambda: try_lock(settings.with_suffix('.lock')), 'the settings lock released while waiting')
        assert writer.poll() is None, 'the writer no longer waits for BigSound\'s lock'
        _, err = writer.communicate(timeout=30)
        elapsed = time.monotonic() - start
    print(f'Lock order: refused after {elapsed:.1f} s: {err.strip().splitlines()[-1]}')
    assert writer.returncode != 0 and 'is locked' in err and 'settings are saved' in err, err
    assert elapsed < 15, elapsed
    assert every_entry(s) == before, every_entry(s)
    microphone_cli(s, 'set', 'compressor', 'off')
    wait_for(lambda: every_entry(s)['params']['bigloud:even'] == 0, 'the compressor off published by the next write')
    microphone_cli(s, 'set', 'compressor', 'on')
    microphone_cli(s, 'set', 'mic-intensity', '100')


def chain_cli(s, *args):
    """`biglinux-microphone-cli microphone args`, which must succeed; its stdout."""
    result = microphone_cli(s, 'microphone', *args)
    assert result.returncode == 0, (args, result.stderr)
    return result.stdout


def written(s, name):
    """The mirror's entry `name`, as written: pw-dump prints numbers with 6 digits; None for none."""
    said = s.run('pw-metadata', '-n', DEVICES, '0', name)
    start = said.find("value:'")
    if start < 0:
        return None
    return json.loads(said[start + len("value:'"):said.rindex("' type:")])


def own_entry(s, key):
    """Microphone `key`'s own entry in the mirror, as written; None for none."""
    return written(s, f'capture.{key}')


def shown_every(s):
    """What `biglinux-microphone-cli show` prints: the settings every microphone without its own follows."""
    result = microphone_cli(s, 'show')
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def check_dragged_every(s):
    """A slider of every microphone's filters dragged as the window drags
    it: each step's entry, which render prints, written into the shared
    entry moves the controls of each microphone without its own, loading no
    graph again; set with two settings then keeps the last step, and show
    reads it."""
    loads = graph_loads(s)
    rendered = None
    for percent in (90, 70, 50):
        result = microphone_cli(s, 'render', 'mic-intensity', str(percent))
        assert result.returncode == 0, result.stderr
        rendered = json.loads(result.stdout)
        # Untyped, as the window writes it: pw-dump would round a typed entry's numbers to 6 digits.
        s.run('pw-metadata', '-n', DEVICES, '0', EVERY_MICROPHONE, result.stdout.strip())
        wanted = rendered['params'][ATTENUATION]
        for name in (MONO_MIC, STEREO_MIC):
            wait_for(lambda name=name, wanted=wanted: abs(s.controls(name).get(ATTENUATION, 0) - wanted) < 1e-3,
                     f'{name} at {percent}%')
    assert graph_loads(s) == loads, f'{graph_loads(s) - loads} graphs loaded while dragging'
    result = microphone_cli(s, 'set', 'model', 'dfn3', 'mic-intensity', '50')
    assert result.returncode == 0, result.stderr
    # WirePlumber owns the metadata: it may apply the write after `set` returns.
    wait_for(lambda: written(s, EVERY_MICROPHONE) == rendered, 'the entry the last step wrote')
    shown = shown_every(s)
    assert (shown['chain']['mic-intensity'], shown['chain']['own']) == (50, False), shown
    refused = microphone_cli(s, 'set', 'mic-intensity', '30', 'model', 'nonsense')
    assert refused.returncode != 0 and shown_every(s) == shown, 'a refused pair changed the settings'
    microphone_cli(s, 'set', 'mic-intensity', '100')
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'every microphone at full strength again')
    print(f'Drag of every microphone: 3 steps moved the controls with {graph_loads(s) - loads} graph loads; '
          'set kept the last, all or none')


def check_every_preset(s):
    """Podcast, as the window applies it, shapes every microphone's
    equalizer with the engine's podcast curve (oracle: its points in
    config/equalizer.rs); Natural takes the equalizer out again."""
    podcast = [0, 0, 3, 1, -1, 0, 2, 3, 2, 0, 0, -2]
    result = microphone_cli(s, 'set', 'mic-eq-preset', 'podcast', 'mic-equalizer', 'on')
    assert result.returncode == 0, result.stderr
    wait_for(lambda: [s.controls(MONO_MIC).get(f'voiceeq:{n} gain') for n in range(1, 13)] == podcast,
             'the podcast curve in the mono microphone')
    shown = shown_every(s)['chain']
    assert (shown['mic-equalizer'], shown['mic-eq-preset']) == (True, 'podcast'), shown
    result = microphone_cli(s, 'set', 'mic-eq-preset', 'flat', 'mic-equalizer', 'off')
    assert result.returncode == 0, result.stderr
    wait_for(lambda: all(s.controls(MONO_MIC).get(f'voiceeq:{n} gain') == 0 for n in range(1, 13)),
             'a flat equalizer in the mono microphone')
    print('Preset: Podcast shapes every microphone with its curve, Natural takes it out')


CURVES = 'state/biglinux-microphone/voice-curves.json'


def equalizer_gains(s, name):
    return [s.controls(name).get(f'voiceeq:{n} gain') for n in range(1, 13)]


def check_learned_curve(s):
    """The curve kept for a microphone plays on it alone, and is told apart
    from a chain of its own; the person's equalizer and the switch each take
    it out, and with no filter on it loads none."""
    path = s.tmp / CURVES
    path.parent.mkdir(parents=True, exist_ok=True)
    gains = [-3, -4, 1, 0, 0, 0.5, 2, 0, -1]
    path.write_text(json.dumps({MONO_MIC: {'direct': {'seconds': 60, 'bands': [1] * 18, 'gains': gains}}}))
    learned, flat = [0, 0, *gains, 0], [0] * 12
    podcast = [0, 0, 3, 1, -1, 0, 2, 3, 2, 0, 0, -2]
    loads = graph_loads(s)
    for sets, played in ((('mic-eq-automatic', 'on'), learned),
                         (('mic-eq-preset', 'podcast', 'mic-equalizer', 'on'), podcast),
                         (('mic-eq-preset', 'flat', 'mic-equalizer', 'off'), learned),
                         (('mic-eq-automatic', 'off'), flat),
                         (('mic-eq-automatic', 'on'), learned)):
        result = microphone_cli(s, 'set', *sets)
        assert result.returncode == 0, result.stderr
        wait_for(lambda played=played: equalizer_gains(s, MONO_MIC) == played, f'the mono microphone after {sets}')
        if played is not podcast:
            assert equalizer_gains(s, STEREO_MIC) == flat, equalizer_gains(s, STEREO_MIC)
    assert graph_loads(s) == loads, f'{graph_loads(s) - loads} graphs loaded by the curve'
    shown = json.loads(chain_cli(s, 'show', MONO_MIC, STEREO_MIC))
    assert not shown[MONO_MIC]['own'] and not shown[MONO_MIC]['mic-equalizer'], shown
    assert [point['gain'] for point in shown[MONO_MIC]['mic-eq-learned']] == learned, shown
    assert shown[STEREO_MIC]['mic-eq-learned'] == [], shown
    path.unlink()
    microphone_cli(s, 'set', 'mic-eq-automatic', 'on')
    wait_for(lambda: own_entries(s) == set(), 'no entry without a curve')
    print('Learned curve: plays on its microphone alone with no graph load; the equalizer and the switch take it out')


def own_entries(s):
    """The keys of the microphones with an entry of their own in the mirror."""
    return {key.removeprefix('capture.') for key in s.metadata(DEVICES) if key.startswith('capture.')}


def kept_chains(s):
    """The keys of the microphones whose own chain BigSound's file keeps."""
    path = s.config / 'bigsound/microphone-chains.json'
    return set(json.loads(path.read_text())['microphones']) if path.exists() else set()


def graph_loads(s):
    """How many graphs processing.lua has loaded into a converter, by its log."""
    return (s.tmp / 'wireplumber.log').read_text(errors='replace').count('loading the BigSound graph')


def source_percent(s, name):
    """The volume pactl reads on the first channel of source `name`, in percent."""
    return channel_percents(s, name)[0]


def check_listen_back(s):
    """`listen-back <node.name>` delays that microphone into the output in
    use, beside a reader that keeps it pulled (oracle: the links pw-dump
    shows). Its input closing, as the window's exit closes it, a crash
    included, stops all three nodes and leaves no file behind; so does
    SIGTERM; a name no microphone has is refused."""
    every = {'biglinux-mic-monitor-capture', 'biglinux-mic-monitor'}

    def present():
        return {o['info']['props'].get('node.name') for o in s.node_objects()} & every

    refused = microphone_cli(s, 'listen-back', 'qa-no-such-microphone')
    assert refused.returncode == 1 and 'qa-no-such-microphone is no real microphone' in refused.stderr, \
        refused.stderr
    sink = s.run('pactl', 'get-default-sink').strip()
    command = [str(s.target / 'biglinux-microphone-cli'), 'listen-back', MONO_MIC]
    listening = subprocess.Popen(command, env=s.env, stdin=subprocess.PIPE, stderr=subprocess.PIPE)
    wait_for(lambda: present() == every, 'the listen-back nodes')
    wait_for(lambda: MONO_MIC in links_into(s, 'biglinux-mic-monitor-capture')
             and 'biglinux-mic-monitor' in links_into(s, sink), 'the microphone delayed into the output')
    listening.stdin.close()
    assert listening.wait(timeout=10) == 0, listening.stderr.read()
    wait_for(lambda: not present(), 'the listen-back gone with its input')
    listening = subprocess.Popen(command, env=s.env, stdin=subprocess.PIPE)
    wait_for(lambda: present() == every, 'the listen-back again')
    listening.terminate()
    listening.wait(timeout=10)
    listening.stdin.close()
    wait_for(lambda: not present(), 'the listen-back gone on SIGTERM')
    leftovers = list(s.runtime.glob('biglinux-microphone-listen-back-*'))
    assert not leftovers, leftovers
    print(f'Listen back: {MONO_MIC} delayed into {sink}, gone when its input closes and on SIGTERM')


def record_voice(s, meanwhile=None):
    """`voice-print record` of the pipe microphone, its input held open as a
    window holds it: the exit status, the steps it printed, and what
    capturing told of the microphone while it listened. Once it listens,
    `meanwhile` is called with its process."""
    command = [str(s.target / 'biglinux-microphone-cli'), 'voice-print', 'record', PIPE_MIC]
    steps, told = [], None
    deadline = time.monotonic() + 30
    with open(s.tmp / 'voice-print.log', 'ab') as log, \
            subprocess.Popen(command, env=s.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
                             encoding='utf-8') as recording:
        # Read on a thread of its own, so a recorder that stops talking but
        # keeps its output open fails the check instead of holding it.
        lines = queue.Queue()

        def read():
            for line in recording.stdout:
                lines.put(line)
            lines.put(None)
        threading.Thread(target=read, daemon=True).start()
        try:
            while True:
                try:
                    line = lines.get(timeout=max(0.0, deadline - time.monotonic()))
                except queue.Empty:
                    raise AssertionError(f'voice-print record said nothing for 30 s after {steps[-1:]}') from None
                if line is None:
                    break
                steps.append(json.loads(line))
                if steps[-1]['step'] == 'listening' and told is None:
                    told = (s.capturing() or {}).get(PIPE_MIC)
                    if meanwhile:
                        meanwhile(recording)
            status = recording.wait(timeout=max(1, deadline - time.monotonic()))
        finally:
            if recording.poll() is None:
                recording.kill()
                recording.wait()
    return status, steps, told


def voxlock_voice_recorded(s, voice):
    """Record the voice into `voice` and return its seconds: the pipe
    microphone unfiltered while it listens, the file whole and the owner's
    alone; a cancelled recording then leaves it as it is, and so does one
    whose microphone took its filters back for a setting changed meanwhile."""
    status, steps, told = record_voice(s)
    assert status == 0 and steps[0] == {'step': 'preparing'} and steps[-1]['step'] == 'saved', (status, steps[-3:])
    listened = [step for step in steps if step['step'] == 'listening']
    assert listened and told == {'graph': 'original'}, (told, steps[:3])
    seconds = steps[-1]['voice_seconds']
    assert 3 <= seconds <= 6 and listened[-1]['elapsed_seconds'] <= 20, steps[-2:]
    assert voice.stat().st_size == round(seconds * 16000) * 4, (voice.stat().st_size, seconds)
    assert (voice.stat().st_mode & 0o777, voice.parent.stat().st_mode & 0o777) == (0o600, 0o700)
    assert [entry.name for entry in voice.parent.iterdir()] == ['voice.f32']
    kept = voice.read_bytes()
    status, steps, _ = record_voice(s, lambda recording: recording.terminate())
    assert status == 14 and steps[-1] == {'step': 'failed', 'cause': 'cancelled'}, (status, steps[-2:])
    intensity = json.loads(chain_cli(s, 'show', PIPE_MIC))[PIPE_MIC]['compressor-intensity']
    status, steps, _ = record_voice(s, lambda _: microphone_cli(s, 'set', 'compressor-intensity', '40'))
    assert microphone_cli(s, 'set', 'compressor-intensity', str(intensity)).returncode == 0
    assert status == 1 and 'settings changed' in steps[-1]['message'], (status, steps[-2:])
    assert voice.read_bytes() == kept and [entry.name for entry in voice.parent.iterdir()] == ['voice.f32']
    return seconds


def voxlock_refused_then_back(s, voice):
    """With the pipe microphone on Only my voice: a mark of VoxLock's plugin
    leaves the microphones unfiltered until reset-faults, and with the voice
    file out of its place DFN3 plays alone and capturing says why."""
    s.set_entry(VOXLOCK_MARK, 1)
    refused = {'graph': 'original', 'fault': VOXLOCK_LABEL}
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC) == refused, 'capturing tells the VoxLock fault')
    wait_for(lambda: not s.controls(PIPE_MIC) and not s.controls(MONO_MIC), 'no microphone on the marked plugin')
    assert s.cli('reset-faults') == VOXLOCK_LABEL
    wait_for(lambda: RAW_LEAD in s.controls(PIPE_MIC), "VoxLock's graph back after the reset")

    aside = s.tmp / 'voice.aside'
    voice.rename(aside)
    assert microphone_cli(s, 'apply').returncode == 0
    assert (every_entry(s)['model'], every_entry(s)['fallback']) == ('dfn3', VOICE_MISSING), every_entry(s)
    missing = {'graph': 'voice', 'model': 'dfn3', 'fallback': VOICE_MISSING}
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC) == missing, 'capturing tells the missing voice')
    wait_for(lambda: s.controls(PIPE_MIC).get(ATTENUATION) is not None and RAW_LEAD not in s.controls(PIPE_MIC),
             'DFN3 without VoxLock')
    aside.rename(voice)
    assert microphone_cli(s, 'apply').returncode == 0


def voxlock_voice_deleted(s, voice):
    """With every microphone on Only my voice and the mono one on its own
    chain with it: `voice-print delete` turns it off in both, the own
    chain's other choices kept, and removes the file."""
    chain_cli(s, 'set', MONO_MIC, 'only-my-voice', 'on', 'compressor', 'on')
    deleted = microphone_cli(s, 'voice-print', 'delete')
    assert deleted.returncode == 0 and not voice.exists(), deleted.stderr
    shown = json.loads(chain_cli(s, 'show', MONO_MIC))[MONO_MIC]
    assert (shown_every(s)['chain']['only-my-voice'], shown['only-my-voice'], shown['model'], shown['own'],
            shown['compressor']) == (False, False, 'dfn3', True, True), (shown_every(s), shown)
    for name in (PIPE_MIC, MONO_MIC):
        wait_for(lambda name=name: (s.capturing() or {}).get(name) == {'graph': 'voice', 'model': 'dfn3'},
                 f'{name} back on DFN3')
    chain_cli(s, 'reset', MONO_MIC)


def check_voxlock(s):
    """Only my voice, VoxLock, from the voice to a fault. Without a voice
    turning it on is refused; `voice-print record` hears the pipe
    microphone's speech with its filters out and saves it for the owner alone
    (oracle: the file's mode and size, 16 kHz f32), and a cancelled one
    leaves it. On, it loads VoxLock after DFN3 in mono and stereo
    microphones, and alone with the noise filter off (oracle: a control
    only each plugin has, in each converter's Props). A mark of its plugin
    keeps the graph out until reset-faults; without the voice file DFN3
    plays alone and capturing says why; `voice-print delete` turns it off
    in every chain and removes the file."""
    if not VOXLOCK_PLUGIN.exists():
        print(f'VoxLock: skipped, {VOXLOCK_PLUGIN} is not installed (the optional package voxlock-native)')
        return None
    echo = shown_every(s)['echo']
    assert microphone_cli(s, 'set', 'echo', 'off', 'mic', 'on', 'denoiser', 'on', 'model', 'dfn3').returncode == 0
    dfn3 = {'graph': 'voice', 'model': 'dfn3'}
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC) == dfn3, 'the pipe microphone on DFN3')
    standing = json.loads(microphone_cli(s, 'voice-print', 'show').stdout)
    assert standing['installed'] is True and standing['voice'] is False, standing
    if not standing['realtime']:
        microphone_cli(s, 'set', 'echo', echo)
        print(f'VoxLock: skipped, this computer does not run it in real time: {standing}')
        return None
    refused = microphone_cli(s, 'set', 'only-my-voice', 'on')
    assert refused.returncode == 12 and 'voxlock-no-voice' in refused.stderr, (refused.returncode, refused.stderr)
    assert shown_every(s)['chain']['only-my-voice'] is False

    voice = s.tmp / 'data/voxlock-native/voice.f32'
    seconds = voxlock_voice_recorded(s, voice)
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC) == dfn3, 'the filters back after the recording')

    # A converter reports its graph's controls only once it ran, and the
    # recorders of earlier checks may be gone.
    recorders = [s.start(['pw-record', '--target', name, os.devnull], f'recorder-voxlock-{name}')
                 for name in (PIPE_MIC, MONO_MIC, STEREO_MIC)]
    for name in (PIPE_MIC, MONO_MIC, STEREO_MIC):
        wait_for(lambda name=name: s.node_state(name) == 'running', f'{name} running')
    chosen = microphone_cli(s, 'set', 'only-my-voice', 'on', 'mic-intensity', '50')
    assert chosen.returncode == 0, chosen.stderr
    voxlock = {'graph': 'voice', 'model': 'dfn3-voxlock'}
    for name in (PIPE_MIC, MONO_MIC, STEREO_MIC):
        wait_for(lambda name=name: (s.capturing() or {}).get(name) == voxlock, f'{name} on DFN3 then VoxLock')
        wait_for(lambda name=name: s.controls(name).get(RAW_LEAD) == 1919, f"VoxLock after DFN3 in {name}")
        assert ATTENUATION in s.controls(name), s.controls(name)
    assert 'mixdown:Gain 1' in s.controls(STEREO_MIC) and 'mixdown:Gain 1' not in s.controls(MONO_MIC)
    assert microphone_cli(s, 'set', 'denoiser', 'off').returncode == 0
    for name in (PIPE_MIC, MONO_MIC, STEREO_MIC):
        wait_for(lambda name=name: (s.capturing() or {}).get(name) == {'graph': 'voice', 'model': 'voxlock'},
                 f'{name} on VoxLock alone')
        wait_for(lambda name=name: s.controls(name).get(RAW_LEAD) == 0 and ATTENUATION not in s.controls(name),
                 f"VoxLock alone in {name}")
    assert microphone_cli(s, 'set', 'denoiser', 'on').returncode == 0

    voxlock_refused_then_back(s, voice)
    wait_for(lambda: (s.capturing() or {}).get(PIPE_MIC) == voxlock, 'VoxLock again with the voice back')

    kept = s.tmp / 'voice.kept'
    shutil.copy2(voice, kept)
    voxlock_voice_deleted(s, voice)
    for recorder in recorders:
        recorder.terminate()
        recorder.wait(timeout=5)
    assert microphone_cli(s, 'set', 'echo', echo, 'mic-intensity', '100').returncode == 0
    wait_for(lambda: not s.canary_counts(), 'every start counted clean')
    print(f'VoxLock: {seconds:.1f} s of voice recorded unfiltered and kept private, a cancelled recording left it; '
          'it loaded VoxLock after DFN3 and alone in mono and stereo, a mark refused it, a missing voice played '
          'DFN3 alone with its reason, delete turned it off in every chain')
    return kept


def calibrations(s):
    """What the microphone app's settings keep of each microphone's calibration, by node.name."""
    settings = s.config / 'biglinux-microphone/settings.json'
    saved = json.loads(settings.read_text()) if settings.exists() else {}
    return saved.get('mic_calibration', {}).get('devices', {})


def check_calibration_named(s):
    """`calibrate quick <node.name>` levels that microphone while another is
    the default one, through its noise filter. A tone is no voice: the pass
    saves nothing and leaves the volume where it found it (oracle: the
    settings file and pactl).
    SIGTERM ends a pass as a failure that puts the volume back, and a name
    no microphone has is refused."""
    default = s.run('pactl', 'get-default-source').strip()
    s.run('pactl', 'set-default-source', STEREO_MIC)
    refused = microphone_cli(s, 'calibrate', 'quick', 'qa-no-such-microphone')
    assert refused.returncode == 1 and 'qa-no-such-microphone is no real microphone' in refused.stderr, \
        refused.stderr
    s.run('pactl', 'set-source-volume', MONO_MIC, '40%')
    before = calibrations(s)
    silent = microphone_cli(s, 'calibrate', 'quick', MONO_MIC)
    # After the canceler checks WirePlumber can take longer than the pass
    # to link the meter's stream; a pass that got no audio fails as such.
    assert silent.returncode == 1, (silent.stdout, silent.stderr)
    if 'the microphone sent no audio' not in silent.stderr:
        assert 'no speech was heard' in silent.stderr, (silent.stdout, silent.stderr)
        *told, report = [json.loads(line) for line in silent.stdout.splitlines()]
        assert told[0] == {'step': 'measuring', 'filtered': True}, told
        assert report['device'] == MONO_MIC and report['heard_speech'] is False, report
    assert calibrations(s) == before and source_percent(s, MONO_MIC) == 40, (calibrations(s), source_percent(s, MONO_MIC))
    cancelled = s.start([str(s.target / 'biglinux-microphone-cli'), 'calibrate', 'quick', MONO_MIC], 'calibrate')
    time.sleep(3)
    cancelled.terminate()
    assert cancelled.wait(timeout=10) == 1
    said = (s.tmp / 'calibrate.log').read_text(errors='replace')
    assert 'error: calibration cancelled' in said, said
    assert calibrations(s) == before and source_percent(s, MONO_MIC) == 40
    s.run('pactl', 'set-default-source', default)
    print(f'Calibration: {MONO_MIC} measured beside the default one, nothing saved for a tone, SIGTERM cancels')


def listen_and_cancel(s, microphone, holder, name):
    """Start `calibrate quick microphone` and, once it says it measures and
    its meter is linked, that line, what links into the meter, what the
    script tells of the microphone and the attenuation and voice gate depth
    of the noise filter node `holder` plays; then SIGTERM, which ends the pass
    as a failure."""
    command = [str(s.target / 'biglinux-microphone-cli'), 'calibrate', 'quick', microphone]
    listening = s.start(command, name)
    log = s.tmp / (name + '.log')

    def measuring():
        for line in log.read_text(encoding='utf-8').splitlines():
            said = json.loads(line) if line.startswith('{') else {}
            if said.get('step') == 'measuring':
                return said
        return None

    said = wait_for(measuring, 'the pass measuring')
    metered = wait_for(lambda: links_into(s, METER), 'the meter linked')
    told = s.capturing()[microphone]
    controls = s.controls(holder)
    strength = (controls.get(ATTENUATION), controls.get(GATE))
    listening.terminate()
    assert listening.wait(timeout=10) == 1
    return said, metered, told, strength


def check_calibration_filtered(s):
    """A pass levels the voice through the noise filter alone, DPDFNet at
    full strength (48 dB) with its voice gate muting whole (60 dB), wherever the
    microphone's graph runs: in the echo canceler's converter while the
    canceler holds the microphone, which the canceler's smart-filter routing
    makes the meter record, and in the microphone's own converter with the
    microphones' switch off. Oracle: the meter's link and the holder's controls
    in pw-dump while it listens, the script's echo of the entry marked
    calibrating in `capturing`; the volume and the chain come back after
    SIGTERM."""
    echo = shown_every(s)['echo']
    sink, source = (s.run('pactl', f'get-default-{kind}').strip() for kind in ('sink', 'source'))
    s.run('pactl', 'set-default-sink', CARD_SINK)
    s.run('pactl', 'set-default-source', MONO_MIC)
    s.run('pactl', 'set-source-volume', MONO_MIC, '40%')
    assert microphone_cli(s, 'set', 'echo', 'on').returncode == 0
    told_canceler(s, True, 'on', 'the canceler loaded')
    wait_for(lambda: links_into(s, CANCELER_CAPTURE) == {MONO_MIC}, 'the canceler recording the microphone')
    said, metered, told, strength = listen_and_cancel(s, MONO_MIC, CANCELER, 'calibrate-canceler')
    assert said['filtered'] and metered == {CANCELER} and told['calibrating'] and told['model'] == 'dpdfnet' \
        and strength == (48, 60), \
        (said, metered, told, strength)
    assert microphone_cli(s, 'set', 'echo', 'off').returncode == 0
    told_canceler(s, False, 'off', 'the canceler off')
    assert microphone_cli(s, 'set', 'mic', 'off').returncode == 0
    wait_for(lambda: s.capturing()[MONO_MIC] == {'graph': 'original'}, 'the microphone unfiltered')
    said, metered, told, strength = listen_and_cancel(s, MONO_MIC, MONO_MIC, 'calibrate-switch-off')
    assert said['filtered'] and metered == {MONO_MIC} and told['calibrating'] and told['model'] == 'dpdfnet' \
        and strength == (48, 60), \
        (said, metered, told, strength)
    wait_for(lambda: s.capturing()[MONO_MIC] == {'graph': 'original'}, 'the microphone unfiltered again')
    assert microphone_cli(s, 'set', 'mic', 'on', 'echo', echo).returncode == 0
    assert source_percent(s, MONO_MIC) == 40
    s.run('pactl', 'set-default-sink', sink)
    s.run('pactl', 'set-default-source', source)
    print('Calibration: the pass meters through DPDFNet at 48 dB alone, its gate muting whole, in the canceler and '
          'with the switch off')


def check_calibration_chain_edited(s):
    """A setting saved while a pass listens publishes the microphone's own
    chain in place of the pass's entry: the pass fails as a changed meter,
    saves nothing and leaves the volume where it found it (oracle: the
    script's echo in `capturing`, the settings file and pactl)."""
    s.run('pactl', 'set-source-volume', MONO_MIC, '40%')
    before = calibrations(s)
    name = 'calibrate-edited'
    listening = s.start([str(s.target / 'biglinux-microphone-cli'), 'calibrate', 'quick', MONO_MIC], name)
    log = s.tmp / (name + '.log')
    wait_for(lambda: '"step":"measuring"' in log.read_text(encoding='utf-8').replace(' ', ''), 'the pass measuring')
    wait_for(lambda: s.capturing()[MONO_MIC].get('calibrating'), 'the pass playing its entry')
    edited = microphone_cli(s, 'set', 'compressor', 'off')
    assert edited.returncode == 0, edited.stderr
    # Within a tick, not at the end of the 8-second pass, which a tone runs to.
    assert listening.wait(timeout=6) == 1
    said = log.read_text(errors='replace')
    assert 'microphone or meter changed during calibration' in said, said
    assert calibrations(s) == before and source_percent(s, MONO_MIC) == 40, (calibrations(s), source_percent(s, MONO_MIC))
    assert microphone_cli(s, 'set', 'compressor', 'on').returncode == 0
    print('Calibration: a setting saved while a pass listens fails it, nothing saved, the volume as it was')


def check_learned_voice_forgotten(s):
    """The level daemon keeps the tone of a voice it heard in a file only its
    user reads. Deleting the file while the daemon listens takes its curve out
    of the microphone and writes nothing back, and a pass that measures the
    voice under a running daemon saves the volume it set (oracle: the settings,
    the state file and the mirror)."""
    curves = Path(s.env['XDG_STATE_HOME']) / 'biglinux-microphone/voice-curves.json'
    curves.unlink(missing_ok=True)
    default = s.run('pactl', 'get-default-source').strip()
    # Recorders of a microphone that was the default follow it to this one.
    others = [child for child in s.children if child.args[0] == 'pw-record' and child.poll() is None]
    for other in others:
        other.terminate()
        other.wait(timeout=5)
    s.run('pactl', 'set-source-volume', PIPE_MIC, '40%')
    s.run('pactl', 'set-default-source', PIPE_MIC)
    recorder = s.start(['pw-record', '--target', PIPE_MIC, os.devnull], 'voice-recorder')
    daemon = s.start([str(s.target / 'biglinux-microphone-cli'), 'agc'], 'agc-learning')
    # The last step may end within one write of the whole volume.
    wait_for(lambda: source_percent(s, PIPE_MIC) >= 95, 'the whole volume, which PipeWire applies, for the ride', 30)
    # It keeps a voice once it heard 3 s of speech.
    time.sleep(12)
    recorder.terminate()
    recorder.wait(timeout=5)
    # The daemon keeps what it learned 2 s after the last recorder left.
    wait_for(curves.exists, 'the voice the daemon learned')
    assert curves.stat().st_mode & 0o777 == 0o600, oct(curves.stat().st_mode)
    voices = json.loads(curves.read_text(encoding='utf-8'))
    for way in ('direct', 'canceled'):
        voices[PIPE_MIC][way]['gains'] = [-3, -4, 1, 0, 0, 0.5, 2, 0, -1]
    curves.write_text(json.dumps(voices), encoding='utf-8')
    assert microphone_cli(s, 'set', 'mic-eq-automatic', 'on').returncode == 0
    wait_for(lambda: PIPE_MIC in own_entries(s), 'the curve of the pipe microphone')
    recorder = s.start(['pw-record', '--target', PIPE_MIC, os.devnull], 'voice-recorder-forgetting')
    time.sleep(5)
    curves.unlink()
    recorder.terminate()
    recorder.wait(timeout=5)
    wait_for(lambda: PIPE_MIC not in own_entries(s), 'the curve gone with its file')
    assert not curves.exists(), curves.read_text()
    measured = microphone_cli(s, 'calibrate', 'quick', PIPE_MIC)
    assert measured.returncode == 0, measured.stderr
    report = json.loads([line for line in measured.stdout.splitlines() if line.startswith('{')][-1])
    kept = calibrations(s)[PIPE_MIC]['volume']
    assert report['heard_speech'] and abs(kept - report['volume']) < 1e-6 and kept <= 1, (report, kept)
    # The daemon takes the pass's end within a quarter of a second.
    time.sleep(1)
    assert daemon.poll() is None, (s.tmp / 'agc-learning.log').read_text(errors='replace')
    daemon.terminate()
    daemon.wait(timeout=5)
    s.run('pactl', 'set-default-source', default)
    for index, other in enumerate(others):
        s.start(other.args, f'recorder-learned-{index}')
    print('Learned voice: kept in a private file, forgotten with it; a pass under the level daemon saves its volume')


def check_level_range_named(s):
    """`level-range <low> <high> <node.name>` keeps the range the level
    daemon follows the voice inside for that microphone, not the default
    one, and `level-range off <node.name>` drops it without turning the
    automatic volume off, which `automatic-volume` does (oracle: the settings
    file); a name no microphone has is refused."""
    default = s.run('pactl', 'get-default-source').strip()
    s.run('pactl', 'set-default-source', STEREO_MIC)
    kept = calibrations(s).get(STEREO_MIC)
    drawn = microphone_cli(s, 'level-range', '90', '210', MONO_MIC)
    assert drawn.returncode == 0, drawn.stderr
    mono = calibrations(s)[MONO_MIC]
    assert abs(mono['min_volume'] - .9) < 1e-6 and abs(mono['max_volume'] - 2.1) < 1e-6, mono
    assert calibrations(s).get(STEREO_MIC) == kept, calibrations(s)
    dropped = microphone_cli(s, 'level-range', 'off', MONO_MIC)
    assert dropped.returncode == 0, dropped.stderr
    mono = calibrations(s)[MONO_MIC]
    assert mono.get('min_volume') is None and mono.get('max_volume') is None, mono
    assert 'automatic' not in mono or mono['automatic'] is None, mono
    for word, chosen in (('off', False), ('on', True)):
        turned = microphone_cli(s, 'automatic-volume', word, MONO_MIC)
        assert turned.returncode == 0, turned.stderr
        assert calibrations(s)[MONO_MIC]['automatic'] is chosen, calibrations(s)
    refused = microphone_cli(s, 'level-range', 'off', 'qa-no-such-microphone')
    assert refused.returncode == 1 and 'qa-no-such-microphone is no real microphone' in refused.stderr, \
        refused.stderr
    s.run('pactl', 'set-default-source', default)
    print(f'Level range: drawn and dropped for {MONO_MIC} beside the default one, an unknown name refused')


def check_own_chains(s):
    """A microphone with its own chain plays it while another follows the
    app (oracle: each converter's Props); the entries in the mirror are the
    file's, the app's changes leave them alone, and reset brings the app's
    back."""
    microphone_cli(s, 'set', 'mic-intensity', '100')
    wait_for(lambda: all(s.controls(mic).get(ATTENUATION) == 30 for mic in (MONO_MIC, STEREO_MIC)),
             'the app at full strength')
    chain_cli(s, 'set', MONO_MIC, 'model', 'dpdfnet')
    # DPDFNet at full strength attenuates 48 dB, DFN3 30 dB.
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 48, 'the mono microphone on its own model')
    wait_for(lambda: (s.capturing() or {}).get(MONO_MIC) == {'graph': 'voice', 'model': 'dpdfnet'},
             'capturing its model')
    assert s.controls(STEREO_MIC)[ATTENUATION] == 30 and s.capturing()[STEREO_MIC]['model'] == 'dfn3'
    assert own_entries(s) == kept_chains(s) == {MONO_MIC}, (own_entries(s), kept_chains(s))
    shown = json.loads(chain_cli(s, 'show', MONO_MIC, STEREO_MIC))
    assert (shown[MONO_MIC]['own'], shown[MONO_MIC]['model']) == (True, 'dpdfnet'), shown
    assert (shown[STEREO_MIC]['own'], shown[STEREO_MIC]['model']) == (False, 'dfn3'), shown
    microphone_cli(s, 'set', 'mic-intensity', '50')
    wait_for(lambda: abs(s.controls(STEREO_MIC).get(ATTENUATION, 0) - 8.3) < 1e-3, 'the app at half strength')
    assert s.controls(MONO_MIC)[ATTENUATION] == 48 and own_entries(s) == {MONO_MIC}
    print('Own chain: the mono microphone plays DPDFNet while the stereo one follows the app, and the app\'s '
          'change leaves it alone')
    check_dragged_chain(s)
    check_socket_chain(s)
    chain_cli(s, 'reset', MONO_MIC)
    chain_cli(s, 'reset', INTERNAL)
    wait_for(lambda: abs(s.controls(MONO_MIC).get(ATTENUATION, 0) - 8.3) < 1e-3, 'the app back on the mono')
    assert own_entries(s) == kept_chains(s) == set(), (own_entries(s), kept_chains(s))
    assert not json.loads(chain_cli(s, 'show', MONO_MIC))[MONO_MIC]['own']
    microphone_cli(s, 'set', 'mic-intensity', '100')
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the app at full strength again')
    print('Back to default: reset drops the own chain and the app\'s settings play again')


def check_dragged_chain(s):
    """A slider dragged as the window drags it: each step's entry, which
    render prints, written into the mirror moves the controls without
    loading a graph again; set then keeps the last step in the file."""
    loads = graph_loads(s)
    rendered = None
    for percent in (90, 70, 50, 40):
        rendered = json.loads(chain_cli(s, 'render', MONO_MIC, 'mic-intensity', str(percent)))
        s.set_entry(f'capture.{MONO_MIC}', rendered)
        wanted = rendered['params'][ATTENUATION]
        wait_for(lambda wanted=wanted: abs(s.controls(MONO_MIC).get(ATTENUATION, 0) - wanted) < 1e-3,
                 f'the mono microphone at {percent}%')
    assert graph_loads(s) == loads, f'{graph_loads(s) - loads} graphs loaded while dragging'
    chain_cli(s, 'set', MONO_MIC, 'mic-intensity', '40')
    assert own_entry(s, MONO_MIC) == rendered, (own_entry(s, MONO_MIC), rendered)
    assert json.loads(chain_cli(s, 'show', MONO_MIC))[MONO_MIC]['mic-intensity'] == 40
    print(f'Drag: 4 steps moved the controls with {graph_loads(s) - loads} graph loads; set kept the last')


def check_socket_chain(s):
    """A chain of the card's internal microphone: switching to the jack
    plays the app's settings, and back the internal one's."""
    amount = 'bigloud:even'
    # The app's own compressor, on by default, would sound on the jack too.
    microphone_cli(s, 'set', 'compressor', 'off')
    chain_cli(s, 'set', INTERNAL, 'compressor', 'on', 'compressor-intensity', '100')
    wait_for(lambda: s.controls(CARD_MIC).get(amount, 0) > 0, 'the compressor of the internal microphone')
    s.run('pactl', 'set-source-port', CARD_MIC, 'analog-input-mic')
    wait_for(lambda: s.controls(CARD_MIC).get(amount) == 0, "the app's settings on the jack")
    shown = json.loads(chain_cli(s, 'show', INTERNAL, JACK))
    assert shown[INTERNAL]['own'] and not shown[JACK]['own'], shown
    s.run('pactl', 'set-source-port', CARD_MIC, 'analog-input-internal-mic')
    wait_for(lambda: s.controls(CARD_MIC).get(amount, 0) > 0, 'the internal microphone\'s compressor again')
    microphone_cli(s, 'set', 'compressor', 'on')
    print('Socket: the internal microphone keeps its own compressor across a switch to the jack and back')


def check_sync_renders_chains(s):
    """WirePlumber's state lost: bigsound sync renders every kept chain
    again, the same entries as before."""
    chain_cli(s, 'set', MONO_MIC, 'model', 'dpdfnet')
    chain_cli(s, 'set', INTERNAL, 'compressor', 'on')
    before = {key: own_entry(s, key) for key in own_entries(s)}
    assert set(before) == {MONO_MIC, INTERNAL}, before
    wireplumber = next(p for p in s.children if p.args == ['wireplumber'] and p.poll() is None)
    wireplumber.kill()
    wireplumber.wait(timeout=5)
    (s.tmp / f'state/wireplumber/{DEVICES}').unlink(missing_ok=True)
    s.start_wireplumber()
    wait_for(lambda: not own_entries(s), 'a mirror without the chains')
    result = bigsound_sync(s)
    assert result.returncode == 0, result.stderr
    after = {key: own_entry(s, key) for key in own_entries(s)}
    assert after == before, (after, before)
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == own_entry(s, MONO_MIC)['params'][ATTENUATION],
             'the mono microphone on its chain again')
    print(f'Sync: {len(after)} chains rendered again after WirePlumber lost its state')
    for key in (MONO_MIC, INTERNAL):
        chain_cli(s, 'reset', key)
    assert own_entries(s) == kept_chains(s) == set(), (own_entries(s), kept_chains(s))
    # The graphs started again in this run of WirePlumber.
    wait_for(lambda: not s.canary_counts(), 'every start counted clean')


def check_fault_blocks_microphones(s):
    """A fault file of the noise filter: notify-faults marks its plugin in
    the mirror, every microphone drops the graph and stays without it once
    the file is gone, and `bigsound reset-faults` brings it back."""
    s.set_entry(f'capture.{MONO_MIC}', {'graph': 'voice', 'params': {ATTENUATION: 30}})
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the mono microphone filtered')
    faults = s.runtime / 'bigsound/faults'
    faults.mkdir(mode=0o700, parents=True, exist_ok=True)
    # Named after a process that runs: this one.
    fault = faults / f'{os.getpid()}-7f00aa'
    fault.write_bytes(DFN3_LABEL.encode())
    notifier = s.start([str(s.target / 'bigsound'), 'notify-faults'], 'notify-faults')
    wait_for(lambda: str(s.metadata(DEVICES).get(MARK)) == '1', 'the plugin marked failed')
    refused = {'graph': 'original', 'fault': DFN3_LABEL}
    wait_for(lambda: (s.capturing() or {}).get(MONO_MIC) == refused, 'capturing tells the fault')
    wait_for(lambda: not s.controls(MONO_MIC) and not s.controls(TONE_SOURCE), 'no microphone filtered')
    fault.unlink()
    notifier.wait(timeout=10)
    time.sleep(1)
    assert str(s.metadata(DEVICES).get(MARK)) == '1' and not s.controls(MONO_MIC), 'the mark went with the file'
    assert s.cli('reset-faults') == DFN3_LABEL
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the filter back after the reset')
    assert MARK not in s.metadata(DEVICES)
    print('Faults: a fault file marks the noise filter, which no microphone loads until reset-faults clears it')


def check_entry_words(s):
    """A microphone's entry is text a file holds: a model no graph has loads
    the default one, only a short word is taken as its fallback, and only
    finite numbers as its controls."""
    key = f'capture.{MONO_MIC}'
    s.set_entry(key, {'graph': 'voice', 'model': 'rnnoise', 'params': {ATTENUATION: 20}})
    wait_for(lambda: (s.capturing() or {}).get(MONO_MIC) == {'graph': 'voice', 'model': 'dfn3'},
             'an unknown model told as the default')
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 20, 'the default graph in the microphone')
    # Each word tells otherwise than the one before it, so each wait sees its own.
    for word, taken in ((VOICE_MISSING, True), ('x' * 65, False), (VOICE_MISSING, True), (7, False)):
        s.set_entry(key, {'graph': 'voice', 'model': 'dfn3', 'params': {ATTENUATION: 30}, 'fallback': word})
        told = {'graph': 'voice', 'model': 'dfn3'} | ({'fallback': word} if taken else {})
        wait_for(lambda told=told: (s.capturing() or {}).get(MONO_MIC) == told, f'the fallback {word!r} told')
    gate = s.controls(MONO_MIC)[GATE]
    # JSON has no infinity; SPA JSON reads a number past a float's range as one.
    text = json.dumps({'graph': 'voice', 'params': {ATTENUATION: 20, GATE: 'infinite'}}).replace('"infinite"', '1e39')
    s.run('pw-metadata', '-n', DEVICES, '0', key, text, 'Spa:String:JSON')
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 20, 'the finite control beside an infinite one')
    assert s.controls(MONO_MIC)[GATE] == gate, (gate, s.controls(MONO_MIC))
    s.set_entry(key, {'graph': 'voice', 'params': {ATTENUATION: 30}})
    print('Entries: an unknown model loads the default graph; a fallback past 64 bytes or not a word is dropped; '
          'an infinite control is left out')


def check_fault_blocks_output(s):
    """A mark of BigLoud: the output in use plays Original sound and says
    why; reset-faults brings the chain back."""
    s.cli('enable')
    # The output declares no type: told it is a speaker, it plays BigSound.
    s.cli('device', 'speaker', OUTPUT)
    s.run('pactl', 'set-default-sink', OUTPUT)
    wait_for(lambda: 'bigloud:amount' in s.controls(OUTPUT), 'the chain in the output')
    s.set_entry('fault.big_loud', 1)
    wait_for(lambda: not any(name.startswith('big') for name in s.controls(OUTPUT)), 'the chain out of the output')
    listening = s.metadata().get('listening', {})
    assert listening.get('graph') == 'original' and listening.get('fault') == 'big_loud', listening
    assert s.cli('reset-faults') == 'big_loud'
    wait_for(lambda: 'bigloud:amount' in s.controls(OUTPUT), 'the chain back')
    assert 'fault' not in s.metadata().get('listening', {})
    s.cli('disable')
    s.cli('device', 'unset', OUTPUT)
    print('Faults: a mark of big_loud keeps the chain out of the output, listening names it, reset-faults ends it')


def canary_count(s, label=DFN3_LABEL):
    """The starts of plugin `label` the canary holds; 0 for none."""
    return s.canary_counts().get(label, 0)


def crash_and_restart(s, stereo=False, record=True):
    """PipeWire killed as a crashing plugin kills it, then the session
    started again with the mono microphone, recorded when `record`, and
    before it the stereo one when `stereo`."""
    s.pipewire.kill()
    s.pipewire.wait(timeout=5)
    # A killed PipeWire leaves its sockets, which start_audio waits for.
    for socket in ('pipewire-0', 'pipewire-0-manager'):
        (s.runtime / socket).unlink(missing_ok=True)
    for proc in s.children:
        if proc.args[0] in ('wireplumber', 'pipewire-pulse') and proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=5)
    s.pipewire = s.start_audio()
    common = {'factory.name': 'audiotestsrc', 'media.class': 'Audio/Source', 'device.api': 'alsa',
              'node.driver': True}
    if stereo:
        s.create(**common, **{'node.name': STEREO_MIC, 'audio.position': '[ FL FR ]', 'audio.channels': 2})
    s.create(**common, **{'node.name': MONO_MIC, 'audio.position': '[ MONO ]', 'audio.channels': 1})
    if record:
        s.start(['pw-record', '--target', MONO_MIC, os.devnull], 'recorder-after-crash')


def mirror_saved(s):
    """Whether WirePlumber's file holds every entry the mirror holds, the switch on: it saves a second after
    the last change, and a WirePlumber killed before restarts with older values. The keys alone match while
    the file still holds an older value."""
    lines = (s.tmp / f'state/wireplumber/{DEVICES}').read_text(encoding='utf-8').splitlines()[1:]
    entries = dict(line.split('=', 1) for line in lines)
    return ({key: as_json(value) for key, value in entries.items()}
            == {key: as_json(value) for key, value in s.metadata(DEVICES).items()}
            and entries.get(MICROPHONE_SWITCH) == '1')


def check_canceler_canary(s):
    """Two loads of the canceler ended by WirePlumber dying before they
    ran 5 s mark GTCRN failed at the third; the microphone keeps its graph
    and the canceler tells why."""
    told_canceler(s, True, 'speakers', 'the canceler loaded')
    wait_for(lambda: GTCRN_LABEL not in s.canary_counts(), 'a load that ran cleanly uncounted')
    wait_for(lambda: mirror_saved(s), 'the mirror saved')
    for count in (1, 2):
        s.kill_wireplumber()
        wait_for(lambda count=count: s.canary_counts().get(GTCRN_LABEL) == count, f'load {count} counted')
    s.kill_wireplumber()
    refused = {'loaded': False, 'reason': 'fault', 'fault': GTCRN_LABEL}
    wait_for(lambda: canceler(s) == refused, 'the canary marks GTCRN')
    assert str(s.metadata(DEVICES).get(GTCRN_MARK)) == '1' and not s.props_of(CANCELER)
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the graph in the microphone')
    assert GTCRN_LABEL not in s.canary_counts(), s.canary_counts()
    marks = [key for key in s.metadata(DEVICES) if key.startswith('fault.')]
    assert marks == [GTCRN_MARK], marks
    assert s.cli('reset-faults') == GTCRN_LABEL
    told_canceler(s, True, 'speakers', 'the canceler back after reset-faults')
    assert microphone_cli(s, 'set', 'echo', 'off').returncode == 0
    told_canceler(s, False, 'off', 'the canceler off')
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the graph back in the microphone')
    # The microphone's graph started again in this run of WirePlumber.
    wait_for(lambda: not s.canary_counts(), 'every start counted clean')
    print('Canary: two WirePlumber crashes within 5 s of the canceler loading mark GTCRN at the next load; '
          'reset-faults brings it back')


def check_canary(s):
    """Two starts of the filter ended by a crash before it ran 5 s mark it
    failed at the third; a start that runs 5 s counts no more."""
    s.set_entry(MICROPHONE_SWITCH, 1)
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the filter in the mono microphone')
    assert canary_count(s) == 0, 'a start that ran cleanly still counts'
    wait_for(lambda: mirror_saved(s), 'the mirror saved')
    for count in (1, 2):
        crash_and_restart(s)
        wait_for(lambda count=count: canary_count(s) == count and s.canary_counts().get(LOUD_LABEL) == count,
                 f'start {count} counted for every plugin')
    crash_and_restart(s)
    wait_for(lambda: str(s.metadata(DEVICES).get(MARK)) == '1', 'the canary marks the filter')
    wait_for(lambda: s.node_state(MONO_MIC) == 'running', 'the microphone recorded')
    time.sleep(1)
    assert not s.controls(MONO_MIC), s.controls(MONO_MIC)
    assert (s.capturing() or {}).get(MONO_MIC) == {'graph': 'original', 'fault': DFN3_LABEL}, s.capturing()
    # The starts counted the graph's other plugins too: none of them is
    # left to be marked when the filter comes back.
    assert not s.canary_counts(), s.canary_counts()
    assert s.cli('reset-faults') == DFN3_LABEL
    wait_for(lambda: s.controls(MONO_MIC).get(ATTENUATION) == 30, 'the filter back after reset-faults')
    time.sleep(1)
    marks = [key for key in s.metadata(DEVICES) if key.startswith('fault.')]
    assert not marks, marks
    print('Canary: two crashes within 5 s of the filter starting mark it failed at the next start; '
          'reset-faults brings the whole graph back')


def check_start_canary(s):
    """A plugin that ends PipeWire while it starts, before the microphone is
    said to run, is counted too, though a volume meter links before each and
    starts nothing: two such starts mark it at the third, and the microphone
    records without it."""
    recorder = next(p for p in reversed(s.children) if p.args[0] == 'pw-record' and p.poll() is None)
    recorder.terminate()
    recorder.wait(timeout=5)
    wait_for(lambda: s.node_state(MONO_MIC) == 'suspended', 'the microphone suspended')
    s.set_entry(f'capture.{MONO_MIC}', {'graph': 'voice', 'model': EXIT_MODEL, 'params': {}})
    wait_for(lambda: (s.capturing() or {}).get(MONO_MIC) == {'graph': 'voice', 'model': EXIT_MODEL},
             'the graph waiting in the microphone')
    wait_for(lambda: mirror_saved(s) and not s.canary_counts(), 'the mirror saved and nothing counted')
    for count in (1, 2):
        s.start(['pw-record', '--target', MONO_MIC, '--properties',
                 json.dumps({'stream.monitor': 'true', 'node.passive': 'true'}), os.devnull], f'meter-exit-{count}')
        wait_for(lambda count=count: canary_count(s, EXIT_LABEL) == count, f'link {count} of the meter counted')
        wait_for(lambda count=count: canary_count(s, EXIT_LABEL) == count - 1,
                 f'the count of link {count} taken back', 10)
        assert s.node_state(MONO_MIC) == 'suspended' and s.pipewire.poll() is None, 'the meter started the microphone'
        s.start(['pw-record', '--target', MONO_MIC, os.devnull], f'recorder-exit-{count}')
        wait_for(lambda: s.pipewire.poll() is not None, f'start {count} ends PipeWire')
        wait_for(lambda count=count: canary_count(s, EXIT_LABEL) == count, f'start {count} counted')
        crash_and_restart(s, record=count == 2)
    wait_for(lambda: s.node_state(MONO_MIC) == 'running', 'the microphone recorded without the plugin')
    assert str(s.metadata(DEVICES).get(f'fault.{EXIT_LABEL}')) == '1', s.metadata(DEVICES)
    s.set_entry(f'capture.{MONO_MIC}', None)
    assert s.cli('reset-faults') == EXIT_LABEL
    print('Canary: a plugin that ends PipeWire as it starts is marked at its third start')


def check_voxlock_canary(s, kept):
    """Two crashes of a graph that holds VoxLock after DFN3 mark VoxLock,
    the optional plugin, and not the noise filter every microphone plays,
    even when a microphone whose own graph holds DFN3 alone comes first;
    the voice `kept` from check_voxlock goes back in its place for it."""
    if kept is None:
        print('Canary: VoxLock skipped with check_voxlock')
        return
    kept.rename(s.tmp / 'data/voxlock-native/voice.f32')
    s.set_entry(f'capture.{MONO_MIC}', {'graph': 'voice', 'model': 'dfn3-voxlock',
                                         'params': {ATTENUATION: 30, RAW_LEAD: 1919}})
    s.set_entry(f'capture.{STEREO_MIC}', {'graph': 'voice', 'model': 'dfn3', 'params': {ATTENUATION: 30}})
    wait_for(lambda: s.controls(MONO_MIC).get(RAW_LEAD) == 1919, 'VoxLock after DFN3 in the mono microphone')
    wait_for(lambda: VOXLOCK_LABEL not in s.canary_counts(), 'a start that ran cleanly uncounted')
    wait_for(lambda: mirror_saved(s), 'the mirror saved')
    for count in (1, 2):
        crash_and_restart(s, stereo=True)
        wait_for(lambda count=count: s.canary_counts().get(VOXLOCK_LABEL) == count, f'start {count} counted')
    crash_and_restart(s, stereo=True)
    wait_for(lambda: str(s.metadata(DEVICES).get(VOXLOCK_MARK)) == '1', 'the canary marks VoxLock')
    assert MARK not in s.metadata(DEVICES), s.metadata(DEVICES)
    refused = {'graph': 'original', 'fault': VOXLOCK_LABEL}
    wait_for(lambda: (s.capturing() or {}).get(MONO_MIC) == refused, 'capturing tells the VoxLock fault')
    assert s.capturing().get(STEREO_MIC) == {'graph': 'voice', 'model': 'dfn3'}, s.capturing()
    assert s.cli('reset-faults') == VOXLOCK_LABEL
    wait_for(lambda: s.controls(MONO_MIC).get(RAW_LEAD) == 1919, 'VoxLock back after reset-faults')
    s.set_entry(f'capture.{MONO_MIC}', None)
    s.set_entry(f'capture.{STEREO_MIC}', None)
    print('Canary: two crashes of a graph holding VoxLock after DFN3 mark VoxLock, not the noise filter, '
          'with another microphone on DFN3 alone seen first')


def check_canceler_optional_canary(s, name, label, entry, control):
    """While the canceler's converter holds a graph of the optional plugin
    `label`, two WirePlumber crashes within 5 s of its load mark that
    plugin, not GTCRN: the canceler loads again and the microphone plays
    without the graph. `control` is one that only its graph, `entry`, sets
    to the value it asks."""
    mark = f'fault.{label}'
    value = entry['params'][control]
    s.run('pactl', 'set-default-source', MONO_MIC)
    s.set_entry(f'capture.{MONO_MIC}', entry)
    s.set_entry(ECHO_CANCEL, {'mode': 'on'})
    told_canceler(s, True, 'on', 'the canceler loaded')
    wait_for(lambda: s.controls(CANCELER).get(control) == value, f'{name} in the canceler')
    wait_for(lambda: not s.canary_counts(), 'every start counted clean')
    wait_for(lambda: mirror_saved(s), 'the mirror saved')
    for count in (1, 2):
        s.kill_wireplumber()
        wait_for(lambda count=count: s.canary_counts().get(GTCRN_LABEL) == count
                 and s.controls(CANCELER).get(control) == value, f'load {count} counted with {name} in it')
    s.kill_wireplumber()
    wait_for(lambda: str(s.metadata(DEVICES).get(mark)) == '1', f'the canary marks {name}')
    assert GTCRN_MARK not in s.metadata(DEVICES), s.metadata(DEVICES)
    told_canceler(s, True, 'on', 'the canceler loaded again')
    refused = {'graph': 'original', 'fault': label}
    wait_for(lambda: (s.capturing() or {}).get(MONO_MIC) == refused, f'capturing tells the fault of {name}')
    assert s.cli('reset-faults') == label
    s.set_entry(ECHO_CANCEL, None)
    told_canceler(s, False, 'off', 'the canceler off')
    s.set_entry(f'capture.{MONO_MIC}', None)
    print(f'Canary: two WirePlumber crashes while the canceler holds a graph of {name} mark {name}, not GTCRN')


def check_canceler_on_demand(s):
    """The canceler loaded and no program recording a microphone: the
    default microphone stays suspended while a tone plays, while a volume
    meter reads it, while a program records what the output plays and while
    one records another microphone. A recorder of the microphone runs it, and
    so do one moved to it, one linked by hand and one of a loopback that
    records it, until it leaves."""
    for recorder in s.children:
        if recorder.args[0] == 'pw-record' and recorder.poll() is None:
            recorder.terminate()
            recorder.wait(timeout=5)
    if not s.props_of(STEREO_MIC):
        s.create(**{'factory.name': 'audiotestsrc', 'node.name': STEREO_MIC, 'media.class': 'Audio/Source',
                    'device.api': 'alsa', 'node.driver': True, 'audio.position': '[ FL FR ]', 'audio.channels': 2})
    s.create(**{'factory.name': 'support.null-audio-sink', 'node.name': OUTPUT, 'media.class': 'Audio/Sink',
                'device.api': 'alsa', 'audio.position': '[ FL FR ]', 'priority.driver': 1009})
    s.run('pactl', 'set-default-source', MONO_MIC)
    s.run('pactl', 'set-default-sink', OUTPUT)
    s.set_entry(ECHO_CANCEL, {'mode': 'on'})
    told_canceler(s, True, 'on', 'the canceler loaded')
    s.start(['pw-cat', '--playback', '--target', OUTPUT, str(s.tmp / 'silence.wav')], 'player-on-demand')
    wait_for(lambda: s.node_state(OUTPUT) == 'running', 'the output playing')
    wait_for(lambda: s.node_state(MONO_MIC) == 'suspended', 'the microphone suspended while the output plays')
    for what, target, props in (('a volume meter', MONO_MIC, {'stream.monitor': 'true'}),
                                ('a recorder of the output', OUTPUT, {'stream.capture.sink': 'true'}),
                                ('a recorder of another microphone', STEREO_MIC, {})):
        name = 'qa-listener'
        listener = s.start(['pw-record', '--target', target, '--properties', json.dumps({**props, 'node.name': name}),
                            os.devnull], 'listener')
        heard = CANCELER if target == MONO_MIC else target
        wait_for(lambda name=name, heard=heard: links_into(s, name) == {heard}, f'{what} linked')
        assert not holds_for(lambda: s.node_state(MONO_MIC) != 'suspended', 0, 3), f'{what} runs the microphone'
        listener.terminate()
        listener.wait(timeout=5)
    # No recorder arrives in either: one is patched by hand, one is moved.
    patched = s.start(['pw-record', '--target', '0', '--properties', '{ node.name = qa-patched }', os.devnull],
                      'recorder-patched')
    wait_for(lambda: s.props_of('qa-patched'), 'the recorder nothing links')
    assert links_into(s, 'qa-patched') == set()
    s.run('pw-link', CANCELER, 'qa-patched')
    wait_for(lambda: s.node_state(MONO_MIC) == 'running' and links_into(s, CANCELER_CAPTURE) == {MONO_MIC},
             'a recorder linked by hand runs the microphone and the canceler')
    s.run('pw-link', '-d', CANCELER, 'qa-patched')
    wait_for(lambda: s.node_state(MONO_MIC) == 'suspended' and links_into(s, CANCELER_CAPTURE) == set(),
             'the microphone suspended once it is unlinked by hand')
    patched.terminate()
    patched.wait(timeout=5)
    other = s.start(['pw-record', '--target', STEREO_MIC, '--properties', '{ node.name = qa-moved }', os.devnull],
                    'recorder-other')
    wait_for(lambda: links_into(s, 'qa-moved') == {STEREO_MIC}, 'the recorder of another microphone')
    for target, runs in ((MONO_MIC, True), (STEREO_MIC, False)):
        s.run('pactl', 'move-source-output', str(s.props_of('qa-moved')['object.serial']), target)
        wait_for(lambda runs=runs: links_into(s, CANCELER_CAPTURE) == ({MONO_MIC} if runs else set())
                 and s.node_state(MONO_MIC) == ('running' if runs else 'suspended'), f'a recorder moved to {target}')
    loopback = s.start(['pw-loopback', '--capture', MONO_MIC, '--capture-props', '{ node.passive = true }',
                        '--playback-props', f'{{ node.name = {LOOPBACK_MIC} media.class = Audio/Source }}'], 'loopback')
    wait_for(lambda: s.props_of(LOOPBACK_MIC), 'the loopback microphone')
    for target in (MONO_MIC, LOOPBACK_MIC):
        recorder = s.start(['pw-record', '--target', target, os.devnull], 'recorder-on-demand')
        wait_for(lambda: s.node_state(MONO_MIC) == 'running' and links_into(s, CANCELER_CAPTURE) == {MONO_MIC},
                 f'a recorder of {target} runs the microphone and the canceler')
        recorder.terminate()
        recorder.wait(timeout=5)
        wait_for(lambda: s.node_state(MONO_MIC) == 'suspended' and links_into(s, CANCELER_CAPTURE) == set(),
                 f'the microphone suspended once nothing records {target}')
    for program in (loopback, other):
        program.terminate()
        program.wait(timeout=5)
    s.set_entry(ECHO_CANCEL, None)
    told_canceler(s, False, 'off', 'the canceler off')
    print('Canceler: the microphone stays suspended while sound plays, is metered or is recorded and while another '
          'microphone is, and runs only while a recorder of its own, moved, linked by hand or of a loopback, does')


def check_told_kept(s):
    """What another client clears or writes over comes back at the next change."""
    wait_for(lambda: s.metadata().get('listening') and s.capturing(), 'both told')
    told = {key: s.metadata()[key] for key in ('listening', 'capturing')}
    s.run('pw-metadata', '-n', 'bigsound', '-d', '0', 'listening')
    s.run('pw-metadata', '-n', 'bigsound', '0', 'capturing', '{}', 'Spa:String:JSON')
    s.set_entry('capture.qa-absent', {'graph': 'original'})
    wait_for(lambda: {key: s.metadata().get(key) for key in told} == told, 'both told again')
    s.set_entry('capture.qa-absent', None)
    print('Told: listening and capturing come back after another client cleared them')


def silence_wav(seconds):
    """A stereo 16-bit WAV of `seconds` of silence."""
    data = bytes(4 * RATE * seconds)
    return struct.pack('<4sI4s4sIHHIIHH4sI', b'RIFF', 36 + len(data), b'WAVE', b'fmt ', 16, 1, 2, RATE,
                       4 * RATE, 4, 16, b'data', len(data)) + data


def scenario(s):
    s.pipewire = s.start_audio()
    s.assert_no_alsa_path()
    check_capture_loop(s)
    check_stall_isolated(s)
    s.run('pw-metadata', '-n', 'settings', '0', 'clock.force-quantum', '0')
    microphones(s)
    check_switch_absent(s)
    check_graph_per_microphone(s)
    check_route_rekeys(s)
    check_noise_floor(s)
    check_recording_starts(s)
    check_quiet_voice_kept(s)
    check_gate_switched_live(s)
    check_fault_blocks_microphones(s)
    check_entry_words(s)
    check_fault_blocks_output(s)
    check_switch_off(s)
    check_default_user(s)
    check_volume_after_even_out(s)
    check_low_microphone_leveled(s)
    check_only_recorders_wake_the_level(s)
    check_balance_kept(s)
    check_balance_guarded(s)
    check_settings_publish(s)
    check_lock_order(s)
    check_own_chains(s)
    check_dragged_every(s)
    check_every_preset(s)
    check_learned_curve(s)
    check_canceler(s)
    check_level_through_canceler(s)
    check_canceler_after_setting(s)
    check_reference_physical(s)
    check_canceler_follows_default(s)
    check_canceler_auto(s)
    check_canceler_reprime(s)
    check_canceler_restart(s)
    check_canceler_refuses_text(s)
    check_canceler_fault(s)
    check_canceler_canary(s)
    check_filtered_from_capturing(s)
    check_calibration_named(s)
    check_calibration_filtered(s)
    check_calibration_chain_edited(s)
    check_learned_voice_forgotten(s)
    check_level_range_named(s)
    check_listen_back(s)
    kept = check_voxlock(s)
    # Last: they restart the session.
    check_sync_renders_chains(s)
    check_canary(s)
    check_start_canary(s)
    check_voxlock_canary(s, kept)
    if kept:
        # check_voxlock_canary put the voice back.
        check_canceler_optional_canary(s, 'VoxLock', VOXLOCK_LABEL, {
            'graph': 'voice', 'model': 'dfn3-voxlock', 'params': {ATTENUATION: 30, RAW_LEAD: 1919}}, RAW_LEAD)
    else:
        print('Canary: VoxLock in the canceler skipped with check_voxlock')
    if ISOLATOR_PLUGIN.exists():
        check_canceler_optional_canary(s, 'Voice Isolator', ISOLATOR_LABEL, {
            'graph': 'voice', 'model': 'voice-isolator', 'params': {'bigloud:ceiling_db': -3}}, 'bigloud:ceiling_db')
    else:
        print(f'Canary: Voice Isolator in the canceler skipped, {ISOLATOR_PLUGIN} is not installed')
    check_canceler_on_demand(s)
    check_told_kept(s)
    s.assert_no_alsa_path()


def main(target):
    root = Path(__file__).resolve().parents[1]
    with tempfile.TemporaryDirectory(prefix='bigsound-capture-') as temporary:
        session = Session(target, root, Path(temporary))
        try:
            scenario(session)
        except Exception:
            for name in ('pipewire', 'wireplumber'):
                log = Path(temporary) / f'{name}.log'
                if log.exists():
                    print(f'--- {name}.log', log.read_text(errors='replace')[-4000:], sep='\n', file=sys.stderr)
            raise
        finally:
            session.close()


if __name__ == '__main__':
    if '--private-bus' not in sys.argv:
        raise SystemExit(private_bus(__file__))
    main(Path(sys.argv[1]))

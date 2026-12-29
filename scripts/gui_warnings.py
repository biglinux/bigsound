"""Journeys on the window's warnings: failed plugins, virtual outputs and other programs' effects."""
import json
import os
import subprocess
import time
from pathlib import Path

from gui_atspi import accessible, accessibles, press, wait_for
from gui_help import answer_alert
from gui_session import SINK, SOURCE, loaded_graph

# The executable of the `jamesdsp` package, which the window offers to remove.
JAMESDSP = '/usr/bin/jamesdsp'


def virtual_default_output(gui):
    """A virtual default output, one of no program Listen knows and the one
    EasyEffects makes: Listen names its volume and level meter after it, and
    its note says why the sound is not processed."""
    for name, description, note in (
            ('bigsound_test_effects', 'Saída de efeitos', 'A saída em uso não é uma placa de som'),
            ('easyeffects_sink', 'EasyEffects Sink', 'A saída em uso é a do EasyEffects')):
        virtual_output_noted(gui, name, description, note)


def virtual_output_noted(gui, name, description, note):
    run = gui.run
    props = {'factory.name': 'support.null-audio-sink', 'node.name': name, 'node.description': description,
             'media.class': 'Audio/Sink', 'node.virtual': True, 'audio.position': '[ FL FR ]'}
    text = ' '.join(f'{key} = {json.dumps(value)}' for key, value in props.items())
    run(['pw-cli', 'create-node', 'adapter', '{ ' + text + ' object.linger = true }'])
    wait_for(lambda: name in run(['pactl', 'list', 'short', 'sinks']), 'the virtual output')
    run(['pactl', 'set-default-sink', name])
    gui.view('listen-view')
    wait_for(lambda: accessible(f'Volume de {description}', 'slider'), 'Listen\'s volume named after it')
    assert accessible(f'Nível do som de {description}', 'level bar'), 'the meter named after it'
    wait_for(lambda: any((node.get_name() or '').startswith(note) for node in accessibles(None, 'label')), note)
    run(['pactl', 'set-default-sink', SINK])
    node = next(o['id'] for o in json.loads(run(['pw-dump'])) if o.get('type') == 'PipeWire:Interface:Node'
                and (o.get('info') or {}).get('props', {}).get('node.name') == name)
    run(['pw-cli', 'destroy', str(node)])
    wait_for(lambda: name not in run(['pactl', 'list', 'short', 'sinks']), 'the virtual output gone')
    print(f'ok - Listen names the volume of the virtual default output {name} and says who made it', flush=True)


def other_effects(gui, work, launch):
    """JamesDSP's and EasyEffects' outputs there as the window opens: a
    warning about each in turn, with no removal offered while no packaged
    JamesDSP runs; EasyEffects' asked not to come again, and on the next
    opening only JamesDSP's. Returns the captures and the window."""
    run = gui.run
    names = ('jamesdsp_sink', 'easyeffects_sink')
    for name in names:
        props = {'factory.name': 'support.null-audio-sink', 'node.name': name, 'media.class': 'Audio/Sink',
                 'node.virtual': True, 'audio.position': '[ FL FR ]'}
        text = ' '.join(f'{key} = {json.dumps(value)}' for key, value in props.items())
        run(['pw-cli', 'create-node', 'adapter', '{ ' + text + ' object.linger = true }'])
    wait_for(lambda: all(name in run(['pactl', 'list', 'short', 'sinks']) for name in names), 'the two outputs')
    jamesdsp, easyeffects = 'JamesDSP está em execução', 'EasyEffects está em execução'
    # The session shares this computer's processes: a JamesDSP of its own
    # desktop is offered for removal too, and would be stopped by one.
    host_jamesdsp = subprocess.run(['pgrep', '-x', 'jamesdsp'], capture_output=True, check=False).returncode == 0
    app = launch()
    wait_for(lambda: accessible(jamesdsp, 'label'), jamesdsp)
    if not host_jamesdsp:
        assert accessible('Remover JamesDSP', 'button') is None, 'removal offered with no packaged JamesDSP running'
    captures = [gui.shot('other-effects')]
    answer_alert(jamesdsp, 'Fechar')
    answer_alert(easyeffects, 'Não avisar mais')
    assert (work / 'config/bigsound/quiet-easyeffects').is_file(), 'EasyEffects\' warning not kept quiet'
    app.terminate()
    app.wait(timeout=10)
    app = launch()
    answer_alert(jamesdsp, 'Fechar')
    time.sleep(2)
    assert accessible(easyeffects, 'label') is None, 'EasyEffects warned about again'
    for node in json.loads(run(['pw-dump'])):
        if (node.get('info') or {}).get('props', {}).get('node.name') in names:
            run(['pw-cli', 'destroy', str(node['id'])])
    wait_for(lambda: not any(name in run(['pactl', 'list', 'short', 'sinks']) for name in names), 'the outputs gone')
    print('ok - JamesDSP and EasyEffects running are warned about as the window opens, '
          'until the person asks not to be', flush=True)
    if host_jamesdsp:
        print('JamesDSP removal: not run, this computer runs JamesDSP', flush=True)
    elif Path(JAMESDSP).exists():
        app.terminate()
        app.wait(timeout=10)
        captures += remove_jamesdsp(gui, work, launch)
        app = launch()
    else:
        print(f'JamesDSP removal: not run, {JAMESDSP} is not installed', flush=True)
    return captures, app


def remove_jamesdsp(gui, work, launch):
    """The packaged JamesDSP running: Remove JamesDSP asks pamac, through a
    stand-in. While pacman, also a stand-in, still lists the package (a
    cancelled review), JamesDSP and its start at login stay; once it lists
    it no more, both go. Returns the captures; the window it opened is
    closed."""
    session = gui.session
    tools = work / 'pamac-stand-in'
    tools.mkdir()
    asked, removed = work / 'pamac-asked', work / 'jamesdsp-removed'
    (tools / 'pamac-installer').write_text(f'#!/bin/sh\necho "$@" > {asked}.new && mv {asked}.new {asked}\n')
    (tools / 'pacman').write_text(f'#!/bin/sh\ntest -e {removed} || exit 0\n'
                                  'echo "error: package \'$2\' was not found" >&2\nexit 1\n')
    for stand_in in tools.iterdir():
        stand_in.chmod(0o755)
    path = session.env['PATH']
    session.env['PATH'] = str(tools) + os.pathsep + path
    autostart = work / 'config/autostart/jdsp-gui.desktop'
    autostart.parent.mkdir(parents=True, exist_ok=True)
    autostart.write_text(f'[Desktop Entry]\nType=Application\nName=JamesDSP\nExec={JAMESDSP} --tray\n')
    # JamesDSP keeps its settings under HOME, whatever XDG_CONFIG_HOME says.
    home = work / 'jamesdsp-home'
    home.mkdir()
    jamesdsp = session.start([JAMESDSP, '--tray'], 'jamesdsp', env=dict(session.env, HOME=str(home)))
    wait_for(lambda: 'jamesdsp_sink' in gui.run(['pactl', 'list', 'short', 'sinks']), 'JamesDSP\'s output', seconds=30)
    heading = 'JamesDSP está em execução'
    captures = []
    for cancelled in (True, False):
        if not cancelled:
            removed.touch()
        app = launch()
        wait_for(lambda: accessible(heading, 'label'), heading)
        if cancelled:
            captures.append(gui.shot('other-effects-removable'))
        # The window stops every JamesDSP of this user: only the test's may run.
        running = subprocess.run(['pgrep', '-x', 'jamesdsp'], capture_output=True, text=True, check=False).stdout
        assert running.split() == [str(jamesdsp.pid)], f'another JamesDSP runs: {running}'
        asked.unlink(missing_ok=True)
        answer_alert(heading, 'Remover JamesDSP')
        wait_for(lambda: asked.is_file() and asked.read_text().split() == ['--remove', 'jamesdsp'], 'pamac asked to remove it')
        if cancelled:
            time.sleep(2)
            assert jamesdsp.poll() is None and autostart.exists(), 'JamesDSP stopped though pacman still lists it'
        else:
            jamesdsp.wait(timeout=10)
            wait_for(lambda: not autostart.exists(), 'JamesDSP\'s start at login removed')
        app.terminate()
        app.wait(timeout=10)
    session.env['PATH'] = path
    print('ok - Remove JamesDSP asks pamac, and stops JamesDSP and its start at login only once pacman '
          'no longer lists it', flush=True)
    return captures


def plugin_faults(gui):
    """A plugin marked failed, as notify-faults marks it: the banner names
    the module, for the speakers and for the microphone, and its Try again
    removes the mark, after which the chain loads again. pw-dump's
    bigsound-devices and BigSound's runtime metadata are the oracle.
    Returns the captures."""
    session, view, shot = gui.session, gui.view, gui.shot
    view('listen-view')
    chain = wait_for(lambda: loaded_graph(gui), 'the speakers\' chain')
    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'fault.big_loud', '1')
    wait_for(lambda: session.metadata().get('listening', {}).get('fault') == 'big_loud', 'the chain kept out')
    said = ('Proteção contra estouro parou de funcionar, então o aparelho em uso toca sem as melhorias do BigSound '
            'até você tentar de novo.')
    wait_for(lambda: accessible(said, 'label'), 'the banner names the module')
    # The banner slides in after its text is set.
    time.sleep(1)
    captures = [shot('fault-output')]
    press('Tentar de novo', 'button')
    wait_for(lambda: 'fault.big_loud' not in session.metadata('bigsound-devices'), 'Try again removed the mark')
    wait_for(lambda: loaded_graph(gui) == chain and 'fault' not in session.metadata()['listening'],
             'the chain back in the speakers')
    wait_for(lambda: accessible(said, 'label') is None, 'the banner gone')

    def microphone():
        capturing = session.metadata().get('capturing') or {}
        told = next((value for key, value in capturing.items() if key.startswith(SOURCE)), {})
        return {field: value for field, value in told.items() if field != 'hardware_volume'}

    noise_filter = 'deep_filter_net3_rs_mono'
    session.run('pw-metadata', '-n', 'bigsound-devices', '0', f'fault.{noise_filter}', '1')
    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'microphone', '1')
    wait_for(lambda: microphone() == {'graph': 'original', 'fault': noise_filter}, 'the microphone kept unfiltered')
    said = 'Filtro de ruído parou de funcionar, então o microfone grava sem os filtros até você tentar de novo.'
    # Speak tells of the microphone's filters; Listen of the outputs alone.
    view('input-view')
    wait_for(lambda: accessible(said, 'label'), 'the banner names the microphone\'s module')
    time.sleep(1)
    captures.append(shot('fault-microphone'))
    press('Tentar de novo', 'button')
    wait_for(lambda: f'fault.{noise_filter}' not in session.metadata('bigsound-devices'),
             'Try again removed the microphone\'s mark')
    wait_for(lambda: microphone() == {'graph': 'voice', 'model': 'dfn3'}, 'the noise filter back in the microphone')
    wait_for(lambda: accessible(said, 'label') is None, 'the microphone\'s banner gone')
    session.run('pw-metadata', '-n', 'bigsound-devices', '-d', '0', 'microphone')
    wait_for(lambda: 'capturing' not in session.metadata(), 'the microphone switch off')
    view('listen-view')
    return captures


def fault_after_try_again(gui):
    """A plugin that fails again after Try again, as the faults unit
    tells it: `bigsound notify-faults` marks it from its fault file, the
    banner names the module, Try again in the window removes the mark
    and the chain loads again, and a second failure of the same plugin,
    the first file still standing, is marked and named again. pw-dump's
    bigsound-devices and BigSound's runtime metadata are the oracle."""
    session = gui.session
    gui.view('listen-view')
    chain = wait_for(lambda: loaded_graph(gui), 'the speakers\' chain')
    folder = session.runtime / 'bigsound/faults'
    folder.mkdir(parents=True, exist_ok=True)
    notifier = session.start([str(session.target / 'bigsound'), 'notify-faults'], 'notify-faults')
    said = ('Proteção contra estouro parou de funcionar, então o aparelho em uso toca sem as melhorias do BigSound '
            'até você tentar de novo.')
    try:
        for failure in (1, 2):
            # A file of a process that runs, as the plugin's wrapper writes it.
            (folder / f'{os.getpid()}-{failure}').write_text('big_loud', encoding='utf-8')
            wait_for(lambda: session.metadata().get('listening', {}).get('fault') == 'big_loud',
                     f'failure {failure} keeps the chain out')
            wait_for(lambda: accessible(said, 'label'), f'the banner names the module after failure {failure}')
            press('Tentar de novo', 'button')
            wait_for(lambda: 'fault.big_loud' not in session.metadata('bigsound-devices')
                     and loaded_graph(gui) == chain, f'the chain back after failure {failure}')
            wait_for(lambda: accessible(said, 'label') is None, f'the banner gone after failure {failure}')
    finally:
        for file in folder.iterdir():
            file.unlink()
        notifier.terminate()
        notifier.wait(timeout=5)
    print('ok - the same plugin failing again after Try again is named again', flush=True)

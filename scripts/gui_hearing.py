"""Journeys on Adjust to my hearing: the hearing test and the headphones' correction."""
import fcntl
import json
import signal
import time

import gi

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
from gui_atspi import accessible, accessibles, click, drag, keeps_on_escape, press, scroll_to, sensitive, wait_for
from gui_input import Input
from gui_session import SINK, launch_window, mirror, told


def headphone_correction(gui, work):
    """Correct my headphones on Listen's Equalizer, for the speakers, the
    output in use: a correction imported for them shows what it applies, its
    switch keeps it without playing it, and its button removes it, each in
    the files."""
    def kept():
        files = json.loads((work / 'config/bigsound/device-controls.json').read_text())
        entry = next((d for d in files['devices'] if d['device'].startswith(SINK)), {})
        return entry.get('corrections', {}).get('headphone')

    gui.view('equalizer-view')
    invitation = 'Importe o arquivo ParametricEQ.txt que o autoeq.app gera para o modelo do seu fone'
    row = wait_for(lambda: accessible('Corrigir meu fone', 'label'), 'Correct my headphones on the Equalizer')
    scroll_to(row)
    assert accessible(invitation, 'label')
    assert accessible('Importar uma correção de fone para Alto-falantes', 'button')
    apo = work / 'Test Phones ParametricEQ.txt'
    apo.write_text('Preamp: -6 dB\nFilter 1: ON LSC Fc 105 Hz Gain 6 dB Q 0.7\n'
                   'Filter 2: ON PK Fc 1000 Hz Gain -3 dB Q 1.41\n')
    gui.cli('headphone-correction', 'import', str(apo))
    wait_for(lambda: accessible('Correção para Test Phones aplicada · 2 filtros', 'label'), 'the correction shown')
    captures = [gui.shot('equalizer-headphone-correction')]
    # Under Original sound the correction rests, Remove with Import and the switch.
    gui.cli('profile', 'apply', 'original')
    wait_for(lambda: not sensitive('Remover a correção de fone de Alto-falantes', 'button')
             and not sensitive('Tocar a correção de fone em Alto-falantes', 'switch'), 'the correction resting')
    gui.cli('profile', 'apply', 'BigSound')
    wait_for(lambda: sensitive('Remover a correção de fone de Alto-falantes', 'button'), 'Remove back with BigSound')
    press('Tocar a correção de fone em Alto-falantes', 'switch')
    wait_for(lambda: (kept() or {}).get('off') is True
             and accessible('Correção para Test Phones guardada, desligada', 'label'), 'the correction turned off')
    press('Remover a correção de fone de Alto-falantes', 'button')
    wait_for(lambda: kept() is None and accessible(invitation, 'label'), 'the correction removed')
    return captures


def hearing_test(gui, work):
    """Adjust to my hearing on the speakers, the output in use: pulsed beeps
    rise on one channel through a neutral chain until heard, each answer
    confirmed by a second rise; the answers become the output's hearing
    adjustment in its files. The volume page follows the volume keys, and the
    output has its own volume back at the end. A volume change mid-test is put
    back and pauses it; a boost by hand reaches the graph with the limiter held on; a
    one-tone retest refused by a held lock, off and remove follow."""
    session = gui.session

    def entry():
        devices = session.metadata('bigsound-devices')
        key = next(k for k in devices if k.startswith('device.' + SINK))
        return told(session, 'bigsound-devices', key)

    def kept():
        files = json.loads((work / 'config/bigsound/device-controls.json').read_text())
        found = next((d for d in files['devices'] if d['device'].startswith(SINK)), {})
        return found.get('corrections', {}).get('hearing')

    def tone_on(channel):
        found = json.loads(gui.run(['pw-dump']))
        names = {o['id']: o['info']['props'].get('node.name') for o in found if o['type'].endswith('Node')}
        channels = {o['id']: o['info']['props'].get('audio.channel') for o in found if o['type'].endswith('Port')}
        return any(o['type'].endswith('Link') and names.get(o['info']['output-node-id']) == 'bigsound.test-tone'
                   and names.get(o['info']['input-node-id']) == SINK
                   and channels.get(o['info']['input-port-id']) == channel for o in found)

    def volume():
        return json.loads(gui.run(['pactl', '-f', 'json', 'list', 'sinks']))

    def percent():
        sink = next(s for s in volume() if s['name'] == SINK)
        return int(sink['volume']['front-left']['value_percent'].rstrip('%'))

    def answer(until):
        """A listener who hears each rise a few beeps in, until `until` shows."""
        deadline = time.monotonic() + 600
        while not accessible(until, 'button'):
            assert time.monotonic() < deadline, (until, [node.get_name() for node in accessibles(None, 'label')])
            if accessible('Continuar assim mesmo', 'button'):
                raise AssertionError('a beep went unanswered')
            if accessible('O teste de audição parou', 'label'):
                raise AssertionError('the test stopped by itself')
            if accessible('Pronto, começar', 'button'):
                raise AssertionError('three answers at the floor: the test asks for a lower volume')
            if accessible('Ouvido esquerdo anotado. Agora o ouvido direito.', 'label'):
                press('Continuar', 'button')
                wait_for(lambda: tone_on('FR'), 'the right ear on the right channel alone')
            elif accessible('Ouvi', 'button'):
                # Late enough that no rise is answered at its quietest beep.
                time.sleep(8)
                if accessible('Ouvi', 'button'):
                    press('Ouvi', 'button')
            time.sleep(.4)

    def shown_volume():
        slider = accessible('Volume dos fones', 'slider')
        return slider and round(slider.get_value_iface().get_current_value())

    played = entry()['params']['hrtf_l:Gain 1']
    usual = percent()
    gui.run(['pactl', 'set-sink-volume', SINK, '130%'])
    gui.view('listen-view')
    wait_for(lambda: accessible('Ajustar à minha audição', 'label'), 'Adjust to my hearing on Listen')
    gui.view('hearing-view')
    press('Começar o teste', 'button')
    press('Continuar', 'button')
    wait_for(lambda: accessible('Pronto, começar', 'button'), 'the volume step')
    wait_for(lambda: entry()['params']['hrtf_l:Gain 1'] == 1.0 and entry()['params']['bigloud:amount'] == 0,
             'the neutral chain during the test')
    wait_for(lambda: percent() == 100 and shown_volume() == 100 and accessible('100%', 'label'),
             'the test no louder than 100%, and said so')
    gui.run(['pactl', 'set-sink-volume', SINK, '40%'])
    wait_for(lambda: shown_volume() == 40 and accessible('40%', 'label'), 'the volume keys followed')
    gui.run(['pactl', 'set-sink-mute', SINK, '1'])
    wait_for(lambda: accessible('Sem som: Alto-falantes no mudo', 'label'), 'the mute told on the volume page')
    gui.run(['pactl', 'set-sink-mute', SINK, '0'])
    wait_for(lambda: accessible('Sem som: Alto-falantes no mudo', 'label') is None, 'the mute lifted')
    assert percent() == 40, percent()
    press('Pronto, começar', 'button')
    wait_for(lambda: tone_on('FL'), 'the first beeps on the left channel alone')
    captures = [gui.shot('hearing-test-tone')]
    locked = percent()
    gui.run(['pactl', 'set-sink-volume', SINK, '-5%'])
    said = f'O volume mudou. Voltamos ao volume do teste ({locked}%).'
    wait_for(lambda: accessible(said, 'label'), 'the test paused by the volume')
    wait_for(lambda: percent() == locked, 'the test volume put back')
    press('Continuar', 'button')
    # A mute is the person's: the test pauses and leaves it on.
    gui.run(['pactl', 'set-sink-mute', SINK, '1'])
    wait_for(lambda: accessible('Sem som: Alto-falantes no mudo', 'label'), 'the test paused by the mute')
    time.sleep(1)
    assert next(s for s in volume() if s['name'] == SINK)['mute'], 'the mute lifted by the test'
    press('Parar o teste', 'button')
    keeps_on_escape('Parar o teste?', 'Parar o teste', 'Continuar')
    gui.run(['pactl', 'set-sink-mute', SINK, '0'])
    press('Continuar', 'button')
    # Long enough for a whole beep to go unseen, and too short for three.
    gui.session.pipewire.send_signal(signal.SIGSTOP)
    time.sleep(5.8)
    gui.session.pipewire.send_signal(signal.SIGCONT)
    wait_for(lambda: tone_on('FL'), 'the beeps back after the sound server stalled')
    answer('Usar este ajuste')
    captures.append(gui.shot('hearing-test-end'))
    press('Usar este ajuste', 'button')
    wait_for(lambda: kept() is not None, 'the answers kept')
    assert all(result != 'unconfirmed' for ear in kept()['results'] for result in ear), kept()
    wait_for(lambda: entry()['params']['hrtf_l:Gain 1'] == played, 'the chain as before the test')
    wait_for(lambda: percent() == 130, 'the volume as before the test')
    gui.run(['pactl', 'set-sink-volume', SINK, f'{usual}%'])
    point = wait_for(lambda: accessible('Ouvido esquerdo, Agudos (4 kHz)', 'slider'), 'the 4 kHz point')
    captures.append(gui.shot('hearing-result'))
    # Raised by hand until it boosts, unless the answers already do: the
    # boost reaches the graph, and the limiter holds while it does.
    click(point)
    for _ in range(6):
        if accessible('Mais forte: Agudos (4 kHz)', 'button'):
            break
        with Input() as keys:
            keys.press('Right')
        time.sleep(.3)
    def boosts():
        # A point above 0 dB, as the limiter's rule reads the correction: the
        # filters solved through points at or under 0 dB can still hold a
        # section a little above it.
        return any(node.get_value_iface().get_current_value() > 0
                   for node in accessibles(None, 'slider', showing=False)
                   if node.get_name().startswith(('Ouvido esquerdo, ', 'Ouvido direito, ')))

    def in_graph():
        return any(entry()['params'].get(f'correction_{side}:{band} gain', 0) > 0
                   for side in 'lr' for band in range(1, 17))

    for step in range(1, 21):
        if boosts():
            break
        press('Mais forte: Agudos (4 kHz)', 'button')
        wait_for(lambda step=step: abs(kept()['offset_db'][0][4] - step) < 1e-9, f'{step} dB by hand kept')
    wait_for(lambda: in_graph() and entry()['params']['bigloud:limiter'] == 1, 'the boost in the graph with the limiter')
    raised = kept()['offset_db'][0][4]
    # Another program holds the files' lock as a retaken tone is kept: the
    # write is refused and the output plays as its files hold it again.
    before = entry()['params']
    press('Testar este som de novo', 'button')
    answer('Usar o de agora')
    with (work / 'config/bigsound/.lock').open('a', encoding='utf-8') as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        press('Usar o de agora', 'button')
        said = 'Outro programa passou 5 segundos alterando as configurações do BigSound, então nada mudou. Tente de novo.'
        wait_for(lambda: accessible(said, 'label'), 'the refused write said')
    wait_for(lambda: entry()['params'] == before, 'the output as its files hold it after a refusal')
    assert kept()['offset_db'][0][4] == raised, kept()
    press('Fechar', 'button')
    press('Usar o ajuste à minha audição', 'switch')
    wait_for(lambda: kept().get('off') is True
             and all(entry()['params'].get(f'correction_l:{band} gain', 0) == 0 for band in range(1, 17)),
             'turned off, kept, and out of the graph')
    # Original sound plays no adjustment, so it would refuse to turn it on.
    switch = accessible('Usar o ajuste à minha audição', 'switch')
    gui.cli('profile', 'apply', 'original')
    wait_for(lambda: not switch.get_state_set().contains(Atspi.StateType.SENSITIVE), 'the switch at rest')
    gui.cli('profile', 'auto')
    wait_for(lambda: switch.get_state_set().contains(Atspi.StateType.SENSITIVE), 'the switch in use again')
    # The graph of an adjustment turned off is dimmed: a drag moves nothing.
    offsets = kept()['offset_db']
    point = accessible('Ouvido esquerdo, Graves (250 Hz)', 'slider')
    scroll_to(point)
    drag(point, 0, -40)
    time.sleep(1)
    assert kept()['offset_db'] == offsets, f'a drag on the dimmed graph kept {kept()["offset_db"]}'
    # A button row offers a screen reader no action: the pointer presses it.
    remove = accessible('Remover o ajuste', 'button')
    scroll_to(remove)
    click(remove)
    keeps_on_escape('Remover o ajuste?', 'Remover o ajuste')
    assert kept() is not None, 'Escape keeps the adjustment'
    click(remove)
    press('Remover', 'button')
    wait_for(lambda: kept() is None, 'the hearing adjustment removed')
    wait_for(lambda: accessible('Começar o teste', 'button'), 'the page back at its start')
    return captures


def killed_in_hearing_test(gui, app, work):
    """The window killed during a hearing test leaves the test's neutral chain
    on the output: the next window puts back what the files hold. Returns
    that window."""
    def bass():
        return mirror(gui)[1].get('params', {}).get('bigbass:mix')

    gui.cli('set', 'bigbass:mix', '0.12')
    wait_for(lambda: bass() == .12, 'the bass changed')
    gui.view('listen-view')
    gui.view('hearing-view')
    press('Começar o teste', 'button')
    press('Continuar', 'button')
    wait_for(lambda: bass() == 0, 'the neutral chain')
    app.kill()
    app.wait(timeout=5)
    assert bass() == 0, 'the killed window put its test back'
    app = launch_window(gui, work)
    wait_for(lambda: bass() == .12, "the files' entry back with the next window")
    print('ok - a window killed during a hearing test is put right by the next', flush=True)
    return app

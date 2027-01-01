"""Journeys on Listen: the output in use, its sound, its test and outputs played together."""
import hashlib
import json
import os
import shutil
import struct
import subprocess
import time
from pathlib import Path

import gi
import private_session

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
from gui_atspi import (
    accessible,
    accessibles,
    choose_in_dialog,
    click,
    focused_controls,
    menu_offers,
    open_row,
    press,
    scroll_to,
    sensitive,
    wait_for,
)
from gui_atspi import center as on_screen
from gui_input import Input
from gui_session import SINK, SOURCE, files, linked_to, loaded_graph, mirror, write_tone


def wheel_over_slider(view):
    """The mouse wheel over a volume in Sound outputs, tall with the TV's
    channels open: it scrolls the page and leaves the volume, until a click
    gives the slider the focus; then it moves the volume and not the
    page."""
    view('output-view')
    press('Mais configurações de TV ou monitor', 'toggle button')
    page = wait_for(lambda: next((node for node in accessibles('', 'scroll bar')
                                  if node.get_value_iface().get_maximum_value() > 0), None),
                    'the page taller than the window').get_value_iface()
    frame = next(accessibles(None, 'frame')).get_extents(Atspi.CoordType.WINDOW)

    def volume_in_view():
        for node in accessibles(None, 'slider'):
            box = node.get_extents(Atspi.CoordType.WINDOW)
            if node.get_name().startswith('Volume de') and box.y > 80 and box.y + box.height < frame.height - 20:
                return node
        return None

    def value(name):
        return accessible(name, 'slider').get_value_iface().get_current_value()

    with Input() as keys:
        # The compositor centers the window; the click below lands on the
        # slider only if it does, which the focus it takes proves.
        width, height = keys.screen()
        left, top = (width - frame.width) // 2, (height - frame.height) // 2

        def center(node):
            box = node.get_extents(Atspi.CoordType.WINDOW)
            return left + box.x + box.width // 2, top + box.y + box.height // 2

        # A device's volume near the top: the TV's channels can fill the view.
        scroll_to(next(node for node in accessibles(None, 'slider') if node.get_name().startswith('Volume de')))
        name = wait_for(volume_in_view, 'a volume in view').get_name()
        volume, scrolled = value(name), page.get_current_value()
        keys.move(*center(accessible(name, 'slider')))
        keys.scroll(1 if scrolled < page.get_maximum_value() else -1)
        wait_for(lambda: page.get_current_value() != scrolled, 'the page scrolled by the wheel')
        assert value(name) == volume, (name, volume, value(name))

        def settled():
            """The page has stopped: the wheel scrolls it smoothly, and a
            slider read while it moves has moved on by the time it is clicked."""
            before = page.get_current_value()
            time.sleep(.3)
            return page.get_current_value() == before
        wait_for(settled, 'the page at rest')

        # Back where the first volume was in view. GTK 4.24 reports a
        # channel's slider in More settings about 100 px left of where it is
        # drawn, so the pointer goes to a device's volume.
        page.set_current_value(scrolled)
        wait_for(settled, 'the page at rest')
        name = wait_for(volume_in_view, 'a volume in view').get_name()
        volume = value(name)
        keys.click(*center(accessible(name, 'slider')))
        wait_for(lambda: accessible(name, 'slider').get_state_set().contains(Atspi.StateType.FOCUSED),
                 'the slider focused by the click')
        clicked, scrolled = value(name), page.get_current_value()
        keys.scroll(-1 if clicked < 100 else 1)
        wait_for(lambda: value(name) != clicked, 'the focused volume moved by the wheel')
        assert page.get_current_value() == scrolled, ('the page scrolled', scrolled, page.get_current_value())
        accessible(name, 'slider').get_value_iface().set_current_value(volume)


def no_sound_fix(run, view, shot):
    """The internal card turned off from outside: Sound outputs says why and
    offers the card's best profile, and Turn on brings its output back.
    Microphones offers the microphone of the Bluetooth headphones, off while they play
    music."""
    def sinks():
        return run(['pactl', 'list', 'short', 'sinks'])

    internal = next(o['id'] for o in json.loads(run(['pw-dump'])) if o['type'].endswith('Device')
                    and o['info']['props'].get('device.description') == 'Áudio interno')
    run(['pw-cli', 'set-param', str(internal), 'Profile', '{ index: 0 }'])
    view('output-view')
    cause = 'Esta saída de som está desligada.'
    wait_for(lambda: SINK not in sinks() and accessible(cause, 'label'), 'why the speakers are gone')
    # A page shown with the focus in the one it replaces gives the focus to
    # its first focusable widget, and a focused selectable label shows its
    # whole text selected: the cause stays out of the focus chain.
    focusable = accessible(cause, 'label').get_state_set().contains(Atspi.StateType.FOCUSABLE)
    assert not focusable, 'the cause can take the focus'
    captures = [shot('output-no-sound')]
    # The duplex profile ranks above the output-only one.
    press('Ligar Áudio interno', 'button')
    wait_for(lambda: SINK in sinks(), 'the speakers back')
    wait_for(lambda: accessible(cause, 'label') is None, 'the cause gone')
    run(['pactl', 'set-default-sink', SINK])
    run(['pactl', 'set-default-source', SOURCE])
    view('microphones-view')
    # The Bluetooth headphones play music with their microphone off:
    # Microphones offers it among the inputs, not as a card to check.
    headphones = next(o['id'] for o in json.loads(run(['pw-dump'])) if o['type'].endswith('Device')
                      and o['info']['props'].get('device.description') == 'WH-1000XM4')

    def profile():
        found = next(o for o in json.loads(run(['pw-dump'])) if o['id'] == headphones)
        return found['info']['params']['Profile'][0]['index']

    offered = 'Usar o microfone do WH-1000XM4'
    wait_for(lambda: accessible('Microfone do WH-1000XM4', 'list item') and accessible(offered, 'button'),
             'the headphone microphone offered')
    assert accessible('Desligado para a música tocar melhor', 'label'), 'why it is off'
    assert accessible('Placas a conferir', 'label') is None, 'the headphones as a card to check'
    captures.append(shot('input-microphone-off'))
    press(offered, 'button')
    wait_for(lambda: profile() == 2 and accessible(offered, 'button') is None, 'the microphone on')
    run(['pw-cli', 'set-param', str(headphones), 'Profile', '{ index: 1 }'])
    wait_for(lambda: profile() == 1 and accessible(offered, 'button'), 'the headphones back on music')
    return captures


def volume_unmutes_and_clicks(gui):
    """The speakers muted, a change of their volume on Listen takes the mute
    off and plays the click through them (oracle: the peak of what their
    monitor records, silent before)."""
    run, session = gui.run, gui.session
    gui.view('listen-view')
    before = run(['pactl', 'get-sink-volume', SINK]).split('/')[1].strip()
    run(['pactl', 'set-sink-mute', SINK, '1'])
    wait_for(lambda: accessible('Sem som: Alto-falantes no mudo', 'label'), 'the speakers muted, said')
    heard = session.tmp / 'volume-click.raw'
    recorder = subprocess.Popen(['pw-cat', '--record', '--raw', '--rate=48000', '--channels=1', '--format=f32',
                                 '-P', '{ stream.capture.sink=true }', '--target', SINK, str(heard)],
                                env=session.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1)
    accessible('Volume de Alto-falantes', 'slider').get_value_iface().set_current_value(60)
    wait_for(lambda: run(['pactl', 'get-sink-mute', SINK]).endswith('no'), 'the volume change unmuted the speakers')
    time.sleep(1)
    recorder.terminate()
    recorder.wait(timeout=5)
    samples = heard.read_bytes()
    peak = max((abs(value) for (value,) in struct.iter_unpack('<f', samples[:len(samples) // 4 * 4])), default=0.0)
    assert peak > 0.01, f'the click reached the speakers: peak {peak}'
    # The journeys after this one start from the volume it found.
    run(['pactl', 'set-sink-volume', SINK, before])


def play_together(gui, work):
    """Play on several places, at the end of Change on Listen: check boxes
    with the speakers, the output in use, checked and the focus on the
    first output not in use; Space checks it and the radio plays on both at
    once (oracle: pw-dump's links). The card then says how many places,
    with a volume for each, and Adjust the sync shows the sync, whose value
    the files keep; unchecking the other plays on the speakers alone."""
    def kept():
        files = json.loads((work / 'config/bigsound/device-controls.json').read_text())
        return files.get('multi_output', {})

    def checked(name):
        found = accessible(name, 'check box')
        return found is not None and found.get_state_set().contains(Atspi.StateType.CHECKED)

    gui.view('listen-view')
    press('Escolher outra saída de som', 'toggle button')
    press('Tocar em vários lugares…', 'button')
    wait_for(lambda: checked('Alto-falantes') and not checked('TV ou monitor') and not checked('Fone Bluetooth')
             and accessible('Tocar em vários lugares', 'label'), 'check boxes, the speakers checked')
    assert not kept().get('outputs'), 'opening the check boxes changes nothing yet'
    captures = [gui.shot('listen-several-choose')]
    name = wait_for(lambda: next((node.get_name() for node in accessibles(None, 'check box')
                                  if node.get_state_set().contains(Atspi.StateType.FOCUSED)), None),
                    'the focus on a check box')
    assert name != 'Alto-falantes', 'the focus on an output not in use'
    with Input() as keys:
        keys.press('Space')
        outputs = wait_for(lambda: len(kept().get('outputs') or []) == 2 and kept()['outputs'],
                           'two outputs in the files as soon as it is checked')
        # The TV's name follows its card's profile: the other output is the
        # one pactl lists beside the speakers.
        other = next(output for output in outputs if output != SINK)
        assert SINK in outputs and other in gui.run(['pactl', 'list', 'short', 'sinks']), outputs
        wait_for(lambda: linked_to(gui.run, 'radio', SINK, other), 'the radio plays on both')
        keys.press('Escape')
    wait_for(lambda: accessible('2 lugares', 'label') and accessible(f'Volume de {name}', 'slider'),
             'a volume for each place')
    wait_for(lambda: accessible('Ouvir', 'list item').get_description() == '2 lugares', 'the sidebar says 2 places')
    captures.append(gui.shot('listen-several'))
    press('Ajustar a sincronia', 'toggle button')
    wait_for(lambda: accessible('Acertar a sincronia', 'slider'), 'the sync shown')
    accessible('Acertar a sincronia', 'slider').get_value_iface().set_current_value(40)
    sync = accessible('Acertar a sincronia, em milissegundos', 'text')
    wait_for(lambda: kept().get('sync_ms') == 40 and Atspi.Text.get_text(sync, 0, -1) == '+40 ms', 'the sync kept')
    press('Escolher outra saída de som', 'toggle button')
    wait_for(lambda: checked(name), 'the list opens on the places checked')
    # A check box offers a screen reader no action: the pointer unchecks it.
    click(accessible(name, 'check box'))
    wait_for(lambda: not kept().get('outputs'), 'one place again as soon as it is unchecked')
    with Input() as keys:
        keys.press('Escape')
    wait_for(lambda: accessible('2 lugares', 'label') is None, 'one place again')
    wait_for(lambda: linked_to(gui.run, 'radio', SINK) and not linked_to(gui.run, 'radio', other),
             'the radio on the speakers alone')
    assert kept().get('sync_ms') == 40, 'the sync kept for the next time'
    # The boxes say where the sound plays: the output in use changing
    # outside the window, as a headset that connects does, moves the check
    # and plays nowhere new; playing together from the command line checks
    # both; unchecking the output in use plays on the other alone.
    press('Escolher outra saída de som', 'toggle button')
    press('Tocar em vários lugares…', 'button')
    wait_for(lambda: checked('Alto-falantes'), 'the speakers checked')
    gui.run(['pactl', 'set-default-sink', other])
    wait_for(lambda: checked(name) and not checked('Alto-falantes'), 'the check moved to the new output in use')
    assert not kept().get('outputs'), 'a reading plays nowhere new'
    gui.run(['pactl', 'set-default-sink', SINK])
    wait_for(lambda: checked('Alto-falantes') and not checked(name), 'the check back on the speakers')
    gui.cli('outputs', SINK, other)
    wait_for(lambda: checked('Alto-falantes') and checked(name), 'both checked as both play')
    click(accessible('Alto-falantes', 'check box'))
    wait_for(lambda: gui.run(['pactl', 'get-default-sink']) == other and not kept().get('outputs')
             and checked(name) and not checked('Alto-falantes'), 'the other output alone, checked')
    gui.run(['pactl', 'set-default-sink', SINK])
    wait_for(lambda: checked('Alto-falantes') and not checked(name), 'the speakers alone again')
    with Input() as keys:
        keys.press('Escape')
    wait_for(lambda: accessible('Tocar em vários lugares', 'label') is None, 'the list closed')
    return captures


def output_level(gui, work):
    """The meters of the output in use, on Listen and its equalizer, read what
    plays out, after the output's volume: a tone at full scale clips at
    100 %, which is too loud, a good level at 30 % (PipeWire's cubic volume,
    about −32 dBFS), and the meters rest muted. Oracle: what plays is too
    loud once it clips, and low under −42 dBFS. Returns the captures of
    Listen playing loud, its equalizer drawing what plays, and quieter."""
    run = gui.run
    before = run(['pactl', 'get-sink-volume', SINK]).split('/')[1].strip()
    tone = work / 'tone.wav'
    write_tone(tone, amplitude=1.0)
    player = gui.session.start(['pw-cat', '--playback', '--target', SINK, str(tone)], 'tone-player')

    def said(words):
        seen = []
        for view in ('listen-view',):
            gui.view(view)
            seen.append(accessible('Nível do som de Alto-falantes', 'level bar').get_description())
        return all(word in words for word in seen)

    try:
        run(['pactl', 'set-sink-volume', SINK, '100%'])
        wait_for(lambda: said({'Alto demais'}), 'the tone clipping at 100 %')
        captures = [gui.shot('listen-loud')]
        gui.view('equalizer-view')
        wait_for(lambda: accessible('Ponto 1', 'slider'), 'Equalizer opens the equalizer')
        # The spectrum fills in from the next readings of the ring.
        time.sleep(1)
        captures.append(gui.shot('equalizer-playing'))
        gui.view('listen-view')
        run(['pactl', 'set-sink-volume', SINK, '30%'])
        wait_for(lambda: said({'Bom nível'}), 'a good level at 30 %')
        captures.append(gui.shot('listen-playing'))
        run(['pactl', 'set-sink-mute', SINK, '1'])
        wait_for(lambda: said({'Mudo'}), 'the meters at rest while muted')
    finally:
        run(['pactl', 'set-sink-mute', SINK, '0'])
        run(['pactl', 'set-sink-volume', SINK, before])
        player.terminate()
        player.wait(timeout=5)
    print('ok - the output meters read the sound after its volume', flush=True)
    return captures


def opens_on_listen(gui, work):
    """The window opens on Listen, no banner while all is good, the sidebar
    naming the devices in use with their volume (oracle: pactl's defaults);
    a failed plugin is said in Listen's banner and Try again removes its mark
    and loads the chain again (oracle: bigsound-devices and BigSound's
    runtime metadata), as plugin_faults needs it later; a muted output is
    said on Listen's first card with its fix, the number saying Muted.
    Returns the captures."""
    run, session, shot = gui.run, gui.session, gui.shot
    listen = wait_for(lambda: accessible('Ouvir', 'list item'), 'the sidebar')
    assert listen.get_state_set().contains(Atspi.StateType.SELECTED), 'the window opens on Listen'
    assert accessible('Início', 'list item') is None, 'no Home'
    wait_for(lambda: accessible('Saída de áudio', 'label'), 'Listen in view')
    assert accessible('Reiniciar o serviço de som', 'button') is None, 'no banner while all is good'
    assert run(['pactl', 'get-default-sink']) == SINK and run(['pactl', 'get-default-source']) == SOURCE
    wait_for(lambda: listen.get_description().startswith('Alto-falantes, ')
             and accessible('Falar', 'list item').get_description().startswith('Microfone interno, '),
             'the rows name the devices in use and their volume')
    captures = [shot('listen-start')]

    chain = wait_for(lambda: loaded_graph(gui), 'the speakers\' chain')
    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'fault.big_loud', '1')
    wait_for(lambda: accessible('Tentar de novo', 'button'), 'the failure said in Listen\'s banner')
    captures.append(shot('listen-fault'))
    press('Tentar de novo', 'button')
    wait_for(lambda: 'fault.big_loud' not in session.metadata('bigsound-devices'), 'the mark removed')
    wait_for(lambda: loaded_graph(gui) == chain and 'fault' not in session.metadata()['listening'],
             'the chain back in the speakers')

    run(['pactl', 'set-sink-mute', SINK, '1'])
    wait_for(lambda: accessible('Sem som: Alto-falantes no mudo', 'label'), 'the muted output said')
    number = accessible('Volume de Alto-falantes, em porcentagem', 'text')
    wait_for(lambda: Atspi.Text.get_text(number, 0, -1) == 'Mudo', 'the number says Muted')
    assert listen.get_description() == 'Alto-falantes, Mudo', listen.get_description()
    press('Ativar o som de Alto-falantes', 'button')
    wait_for(lambda: run(['pactl', 'get-sink-mute', SINK]).endswith('no'), 'Unmute unmuted them')
    wait_for(lambda: accessible('Sem som: Alto-falantes no mudo', 'label') is None, 'the sentence gone')
    return captures


def listen_card(gui):
    """Listen's first card: the output in use (oracle: pactl's default)
    with its model, the pill saying it is ready with nothing playing and the
    meter at rest, its tiles, then the type of device and Night mode, with no
    switch that turns the enhancements off."""
    assert gui.run(['pactl', 'get-default-sink']) == SINK
    for name in ('Alto-falantes', 'Realtek ALC257'):
        assert accessible(name, 'label'), name
    assert accessible('Pronto, Nada tocando', 'status bar'), 'the pill says ready, nothing playing'
    meter = accessible('Nível do som de Alto-falantes', 'level bar')
    assert meter.get_description() == 'Nada tocando', meter.get_description()
    assert accessible('Configurar', 'button') is None, 'the settings of the output in use show on Listen'
    assert accessible('Ajustar à minha audição', 'button') and accessible('Equalizador', 'button'), 'the tiles'
    assert accessible('Testar o som', 'button') is None, 'the sound test is in Sound outputs'
    assert accessible('Otimizado para', 'label') and accessible('Caixas de som', 'label')
    assert accessible('Trocar', 'toggle button') and accessible('Modo noite', 'switch')
    assert accessible('Melhorar o som', 'switch') is None, 'Original sound is the way to turn them off'


def listen_tab_order():
    """From Choose another, Tab reaches every control of Listen in the order
    they show: the volume and the tiles of the first card, Change on the
    type of device, Night mode, then Adjust to my taste and each output's settings."""
    with Input() as keys:
        press('Escolher outra saída de som', 'toggle button')
        wait_for(lambda: accessible('Tocar em', 'label'), 'the list of outputs')
        keys.press('Escape')
        wait_for(lambda: accessible('Tocar em', 'label') is None, 'the list closed')
        reached = [name for _, name in focused_controls(keys, 24)]
    print(f'ok - Tab reached on Listen: {reached}', flush=True)
    order = ['Mudo de Alto-falantes', 'Volume de Alto-falantes', 'Volume de Alto-falantes, em porcentagem',
             'Ajustar à minha audição', 'Equalizador', 'Trocar', 'Modo noite', 'Ajustar ao meu gosto',
             'Ajustes de cada saída']
    # Tab goes round the page and on: the first round is the order.
    assert [name for name in reached if name in order][:len(order)] == order, reached


def listen_pages(gui):
    """Listen: the sidebar's rows, the first card, the page of the output in
    use with its type, Adjust to my taste with its head models, Equalizer
    and a chosen profile; returns the captures."""
    cli, view, shot = gui.cli, gui.view, gui.shot
    view('listen-view')
    # Each sidebar row is named after its page, with the page's state as
    # its description, for Tab into the sidebar.
    for page in ('Ouvir', 'Falar', 'Programas', 'Dispositivos'):
        assert accessible(page, 'list item'), page
    for page in ('Início', 'Qualidade do som', 'Saída', 'Entrada', 'Placas de som'):
        assert accessible(page, 'list item') is None, page
    wait_for(lambda: accessible('Dispositivos', 'list item').get_description() == '3 conectados', 'the cards counted')
    wait_for(lambda: accessible('Ouvir', 'list item').get_description().startswith('Alto-falantes, '),
             'the Listen row names the output in use and its volume')
    listen_card(gui)
    listen_tab_order()
    captures = [shot('listen')]
    assert accessible('Usar esta saída', 'button') is None, 'the output in use plays already'
    open_row('Ajustar ao meu gosto')
    # One name for the device: Listen's, not the card's profile.
    wait_for(lambda: accessible('Alto-falantes · Realtek ALC257', 'label'), 'the device named as Listen names it')
    # Voices and volume lead, saying their value in words: the BigSound
    # profile's clarity 0.2 and level 0.4.
    assert accessible('Deixar as vozes mais claras', 'slider') and accessible('Volume estável', 'slider')
    assert accessible('Pouco', 'label') and accessible('Médio', 'label')
    wait_for(lambda: accessible('Tudo no normal', 'label'), 'nothing changed')
    # Enveloping sound is read with the line that describes the value chosen.
    described = 'Som mais cheio vindo da frente, cada lado no seu lugar'
    wait_for(lambda: any(node.get_description() == described for node in accessibles('Som envolvente', 'grouping')),
             'Enveloping sound described')
    assert accessible('Equalizador', 'list item'), 'the way to the equalizer'
    captures.append(shot('listen-taste'))
    # Depth simulation shows the model the device plays.
    open_row('Ajustes finos do som envolvente')
    wait_for(lambda: accessible('Simulação de profundidade (HRTF)', 'combo box'), 'the fine settings open')
    cli('head-model', 'Neumann KU100')
    wait_for(lambda: accessible('Neumann KU100', 'label'), 'KU100 shown')
    cli('head-model', 'KEMAR')
    wait_for(lambda: accessible('KEMAR (padrão)', 'label'), 'KEMAR shown')
    view('equalizer-view')
    assert accessible('Padrão', 'radio button'), 'Standard on the equalizer'
    named = [node.get_name() for node in accessibles(None, 'slider') if node.get_name().startswith('Ponto ')]
    assert sorted(named) == sorted(f'Ponto {n}' for n in range(1, 13)), named
    captures.append(shot('equalizer'))
    # A point dragged follows the pointer: it ends under it, its gain saved.
    point = accessible('Ponto 7', 'slider')
    frame = next(accessibles(None, 'frame')).get_extents(Atspi.CoordType.WINDOW)
    box = point.get_extents(Atspi.CoordType.WINDOW)
    with Input() as keys:
        width, height = keys.screen()
        left, top = (width - frame.width) // 2, (height - frame.height) // 2
        x, y = left + box.x + box.width // 2, top + box.y + box.height // 2
        keys.drag(x, y, x + 30, y - 50)
    wait_for(lambda: float(cli('get', 'bigeq:7_gain')) > 1, 'the dragged gain saved')
    # The first curve shaped turns on Custom and is the one chosen.
    wait_for(lambda: accessible('Personalizado', 'radio button').get_state_set().contains(Atspi.StateType.CHECKED),
             'the shaped curve chosen as Custom')
    moved = accessible('Ponto 7', 'slider').get_extents(Atspi.CoordType.WINDOW)
    center = (left + moved.x + moved.width // 2, top + moved.y + moved.height // 2)
    assert abs(center[0] - (x + 30)) <= 6 and abs(center[1] - (y - 50)) <= 6, (center, x + 30, y - 50)
    # A screen reader reads and sets the point's gain as a slider's value.
    value = accessible('Ponto 7', 'slider').get_value_iface()
    saved = float(cli('get', 'bigeq:7_gain'))
    wait_for(lambda: abs(value.get_current_value() - saved) < 0.05, 'the gain read as the value')
    value.set_current_value(3.0)
    wait_for(lambda: float(cli('get', 'bigeq:7_gain')) == 3.0, 'the value set saved as the gain')
    # A double click puts the gain back to 0 dB.
    with Input() as keys:
        keys.click(*on_screen(accessible('Ponto 7', 'slider'), keys), times=2)
    wait_for(lambda: float(cli('get', 'bigeq:7_gain')) == 0.0, 'a double click back to 0 dB')
    # Points closer than their handles: a press beside point 11 takes it,
    # though point 12 is drawn over it. AT-SPI places the points up and to
    # the left of where they are drawn, by the card's padding, which only
    # moves this press further from point 12.
    cli('set', 'bigeq:11_freq', '14500')
    with Input() as keys:
        def across():
            return on_screen(accessible('Ponto 12', 'slider'), keys)[0] - on_screen(accessible('Ponto 11', 'slider'), keys)[0]

        wait_for(lambda: 0 < across() < 18, 'points 11 and 12 overlap')
        x, y = on_screen(accessible('Ponto 11', 'slider'), keys)
        keys.click(x + across() // 3, y)
        wait_for(lambda: accessible('Ponto 11', 'slider').get_state_set().contains(Atspi.StateType.FOCUSED),
                 'a press nearer point 11 takes it')
    captures.append(shot('equalizer-close-points'))
    cli('set', 'bigeq:11_freq', '12000')
    cli('set', 'bigeq:7_freq', '1000')
    view('listen-view')
    cli('profile', 'apply', 'Laptop Speaker')
    time.sleep(3)
    captures.append(shot('profile'))
    # Names are text, not Pango markup: Saved profiles names the profile.
    cli('profile', 'save', 'Rock & Roll')
    cli('profile', 'apply', 'Rock & Roll')
    view('taste-view')
    open_row('Perfis salvos')
    wait_for(lambda: any(accessibles('Rock & Roll', 'label')), 'a preset name with an ampersand')
    view('listen-view')
    cli('profile', 'apply', 'BigSound')
    cli('profile', 'delete', 'Rock & Roll')
    time.sleep(1)
    return captures


def open_sofa_dialog():
    """Choose Load your head measurements (SOFA)… in Depth simulation, which opens the
    file dialog instead of being chosen."""
    combo = wait_for(lambda: accessible('Simulação de profundidade (HRTF)', 'combo box'), 'Depth simulation')
    scroll_to(combo)
    click(combo)
    click(wait_for(lambda: next(accessibles('Carregar medições da sua cabeça (SOFA)…', 'list item')), 'Load your head measurements (SOFA)…'))


def sofa_in_window(gui, work):
    """A SOFA file chosen in Depth simulation, in Enveloping sound's fine
    settings: a damaged one is refused in an alert that offers another, whose
    choice the row says it is building while the window keeps answering;
    then the model is in use, listed and stored whole, by the confined
    builder beside the app. SADIE II D2 when BIGSOUND_SADIE_DIR holds it
    (36 MB, not in the repository), else the MIT KEMAR file libmysofa
    ships. Returns the captures."""
    d2 = Path(os.environ.get('BIGSOUND_SADIE_DIR', '/nonexistent')) / 'D2_48K_24bit_256tap_FIR_SOFA.sofa'
    source = d2 if d2.is_file() else Path('/usr/share/libmysofa/MIT_KEMAR_normal_pinna.sofa')
    if not source.is_file():
        print(f'SOFA in the window skipped: neither {d2} nor {source} is here', flush=True)
        return []
    cli, view = gui.cli, gui.view
    mine = work / 'Downloads/minha-cabeca.sofa'
    shutil.copyfile(source, mine)
    sha = hashlib.sha256(mine.read_bytes()).hexdigest()
    (work / 'Downloads/danificado.sofa').write_bytes(bytes(range(256)) * 64)
    store = work / 'data/bigsound/hrtf'
    view('taste-view')
    open_fine('Ajustes finos do som envolvente', 'Simulação de profundidade (HRTF)', 'combo box')
    open_sofa_dialog()
    choose_in_dialog('Carregar medições da sua cabeça (SOFA)', 'danificado.sofa')
    wait_for(lambda: accessible('“danificado.sofa” não é um arquivo de medições da cabeça (SOFA) que o BigSound '
                                'consiga usar.', 'label'), 'the damaged file refused')
    assert accessible('Não foi possível carregar as medições da cabeça', 'label'), 'the alert\'s title'
    captures = [gui.shot('sofa-refused')]
    assert not store.exists() or not any(store.iterdir()), sorted(store.iterdir())
    press('Escolher outro', 'button')
    choose_in_dialog('Carregar medições da sua cabeça (SOFA)', 'minha-cabeca.sofa')
    building = 'Preparando a simulação de profundidade a partir de “minha-cabeca.sofa”…'
    wait_for(lambda: accessible(building, 'label'), 'the row says it is building')
    # The window answers while the builder works: the row is read again.
    started = time.monotonic()
    assert accessible(building, 'label') and time.monotonic() - started < 1, 'the window answers while building'
    captures.append(gui.shot('sofa-building'))
    wait_for(lambda: accessible('Arquivo próprio: minha-cabeca.sofa', 'label'), 'the SOFA model in use', seconds=60)
    assert cli('head-model') == 'sofa:' + sha
    assert '(adjusted)' in cli('status')
    assert {p.name for p in store.iterdir()} == {'.lock', sha}
    assert len(list((store / sha).iterdir())) == 2 + 17 * 4 * 2, 'the file, its name and every set of the grid'
    cli('head-model', 'KEMAR')
    wait_for(lambda: accessible('KEMAR (padrão)', 'label'), 'KEMAR shown again')
    print(f'SOFA in the window: {source.name} built and in use; a damaged file refused', flush=True)
    return captures


def original_sound(gui):
    """Original sound chosen for the speakers: the type of the output in use
    says what it turns off and the Sound outputs tag says it, and Night mode,
    the card's tiles and Adjust to my taste wait; then back to BigSound."""
    cli, view, shot = gui.cli, gui.view, gui.shot
    view('listen-view')
    cli('profile', 'apply', 'original')
    original = 'Sem melhorias: modo noite, equalizador e ajustes ficam desligados'
    wait_for(lambda: accessible(original, 'label'), 'the type of device says what Original sound turns off')
    for name, role in (('Modo noite', 'switch'), ('Ajustar à minha audição', 'button'), ('Equalizador', 'button')):
        assert not sensitive(name, role), name
    wait_for(lambda: accessible('Som original (sem melhorias)', 'label'), 'the type says Original sound')
    captures = [shot('listen-original')]
    open_row('Ajustar ao meu gosto')
    waits = 'Este aparelho toca o som original.'
    wait_for(lambda: accessible(waits, 'label'), 'why the settings wait')
    waiting = (('Grave', 'slider'), ('Deixar as vozes mais claras', 'slider'), ('Som envolvente', 'grouping'),
               ('Suave', 'radio button'), ('Largura do estéreo', 'slider'), ('Proteção contra estouro', 'switch'))
    for name, role in waiting:
        assert not sensitive(name, role), f'{name} waits'
    # A preset keeps the adjustments, and Original sound has none.
    assert not menu_offers('Salvar como perfil…'), 'Save as profile… under Original sound'
    view('output-view')
    wait_for(lambda: accessible('Em uso · Som original', 'label'), 'the Sound outputs tag')
    view('listen-view')
    cli('profile', 'apply', 'BigSound')
    wait_for(lambda: sensitive('Modo noite', 'switch') and accessible(original, 'label') is None,
             'Night mode back with BigSound')
    open_row('Ajustar ao meu gosto')
    wait_for(lambda: sensitive('Grave', 'slider') and accessible(waits, 'label') is None,
             'the sliders back with BigSound')
    assert menu_offers('Salvar como perfil…'), 'Save as profile… back with BigSound'
    return captures


def no_sound_causes(gui):
    """The speakers muted and at 0 % from outside: Listen's first card says
    why there is no sound with its action, Unmute unmutes them, and
    Show the volume gives the focus to their volume."""
    run, view, shot = gui.run, gui.view, gui.shot

    def muted():
        return run(['pactl', 'get-sink-mute', SINK]).endswith('yes')

    view('listen-view')
    run(['pactl', 'set-sink-mute', SINK, '1'])
    wait_for(lambda: accessible('Sem som: Alto-falantes no mudo', 'label'), 'the speakers muted, said')
    assert accessible('Ouvir', 'list item').get_description() == 'Alto-falantes, Mudo'
    assert accessible('Nível do som de Alto-falantes', 'level bar').get_description() == 'Mudo'
    assert accessible('Mudo, Nada tocando', 'status bar'), 'the pill says muted'
    captures = [shot('listen-muted')]
    press('Ativar o som de Alto-falantes', 'button')
    wait_for(lambda: not muted() and accessible('Sem som: Alto-falantes no mudo', 'label') is None,
             'Unmute unmuted the speakers')
    before = run(['pactl', 'get-sink-volume', SINK]).split('/')[1].strip()
    run(['pactl', 'set-sink-volume', SINK, '0%'])
    # The number and its unit stay on one line.
    zero = 'Sem som: o volume está em 0\N{NO-BREAK SPACE}%'
    wait_for(lambda: accessible(zero, 'label'), 'the volume at 0 %, said')
    press('Mostrar o volume', 'button')
    wait_for(lambda: accessible('Volume de Alto-falantes', 'slider').get_state_set()
             .contains(Atspi.StateType.FOCUSED), 'Show the volume focused the volume')
    run(['pactl', 'set-sink-volume', SINK, before])
    wait_for(lambda: accessible(zero, 'label') is None, 'the volume back')
    return captures


def sound_test(gui):
    """Test the sound on the speakers in Sound outputs: a tone stream plays on them,
    then "Did you hear the sound?". Yes puts the test back at rest; No, with
    nothing in the graph to explain it, says what the computer does, and
    Try another device opens Change on Listen."""
    run, view, shot = gui.run, gui.view, gui.shot

    def tone():
        found = json.loads(run(['pw-dump']))
        names = {o['id']: o['info']['props'].get('node.name') for o in found if o['type'].endswith('Node')}
        return any(o['type'].endswith('Link') and names.get(o['info']['output-node-id']) == 'bigsound.test-tone'
                   and names.get(o['info']['input-node-id']) == SINK for o in found)

    view('output-view')
    test = 'Testar o som em Alto-falantes'
    button = accessible(test, 'button')
    assert 'Toca um som curto, em volume moderado' in (button.get_description(), button.get_help_text()), test
    press(test, 'button')
    wait_for(tone, 'the tone plays on the speakers')
    wait_for(lambda: accessible('Você ouviu o som?', 'label'), 'the question after the tone')
    press('Sim, ouvi o som', 'button')
    wait_for(lambda: accessible('Você ouviu o som?', 'label') is None, 'Yes puts the test at rest')
    press(test, 'button')
    wait_for(lambda: accessible('Não, não ouvi o som', 'button'), 'the question again')
    press('Não, não ouvi o som', 'button')
    honest = 'Veja se a TV, a caixa ou o fone está ligado e com o volume aberto.'
    reply = wait_for(lambda: next((node for node in accessibles(None, 'label')
                                   if node.get_name().startswith('O computador está tocando em Alto-falantes a ')
                                   and node.get_name().endswith(honest)), None), 'the honest reply')
    assert reply
    captures = [shot('output-test-sound')]
    press('Tentar outro aparelho', 'button')
    wait_for(lambda: accessible('TV ou monitor', 'radio menu item'), 'Change open on Listen, to try another output')
    press('Escolher outra saída de som', 'toggle button')
    wait_for(lambda: accessible('TV ou monitor', 'radio menu item') is None, 'Change closed')
    return captures


def kind_question(gui):
    """A USB output that declares nothing, in use: it plays Original sound,
    Listen asks whether it is a speaker or headphones, and Speaker plays
    BigSound on it."""
    run, view, shot, cli = gui.run, gui.view, gui.shot, gui.cli
    usb = private_session.USB_MICROPHONE
    props = 'device.api = alsa device.bus = usb priority.session = 1109 priority.driver = 1109'
    spec = (f'{{ factory.name = support.null-audio-sink node.name = {usb} node.description = "Microfone USB" '
            f'media.class = Audio/Sink audio.position = [ FL FR ] object.linger = true {props} }}')
    run(['pw-cli', 'create-node', 'adapter', spec])
    wait_for(lambda: usb in run(['pactl', 'list', 'short', 'sinks']), 'the USB output')
    run(['pactl', 'set-default-sink', usb])
    view('listen-view')
    question = 'Caixa de som ou fone?'
    wait_for(lambda: accessible(question, 'label') and 'profile: original' in cli('status'),
             'the question, with Original sound playing')
    captures = [shot('listen-kind')]
    # The hearing test, which takes the output for a headphone, is offered;
    # the equalizer waits for the answer.
    assert sensitive('Ajustar à minha audição', 'button') and not sensitive('Equalizador', 'button')
    press('Microfone USB é uma caixa de som', 'button')
    wait_for(lambda: 'profile: BigSound' in cli('status') and accessible(question, 'label') is None,
             'the answer plays BigSound')
    wait_for(lambda: accessible('Caixas de som', 'label') and accessible('Trocar', 'toggle button'),
             'the card names the type the answer chose')
    cli('device', 'unset', usb)
    run(['pactl', 'set-default-sink', SINK])
    node = next(o['id'] for o in json.loads(run(['pw-dump'])) if o['type'].endswith('Node')
                and o['info']['props'].get('node.name') == usb)
    run(['pw-cli', 'destroy', str(node)])
    wait_for(lambda: usb not in run(['pactl', 'list', 'short', 'sinks']), 'the USB output gone')
    return captures


def connect_output(run, name, description, position, props=''):
    """Connect an output of channels `position` and put it in use."""
    spec = (f'{{ factory.name = support.null-audio-sink node.name = {name} node.description = "{description}" '
            f'media.class = Audio/Sink audio.position = [ {position} ] object.linger = true '
            f'device.api = alsa priority.session = 700 priority.driver = 700 {props} }}')
    run(['pw-cli', 'create-node', 'adapter', spec])
    wait_for(lambda: name in run(['pactl', 'list', 'short', 'sinks']), name)
    run(['pactl', 'set-default-sink', name])


def disconnect_output(run, name):
    """Put the speakers in use again and take output `name` out."""
    run(['pactl', 'set-default-sink', SINK])
    node = next(o['id'] for o in json.loads(run(['pw-dump'])) if o['type'].endswith('Node')
                and o['info']['props'].get('node.name') == name)
    run(['pw-cli', 'destroy', str(node)])


def multichannel_output(gui):
    """An output of six channels, in use: Listen says that each channel plays
    as it comes and offers no other type, and the hearing test waits."""
    run, view, shot, cli = gui.run, gui.view, gui.shot, gui.cli
    receiver = private_session.RECEIVER
    view('listen-view')
    # The control that goes gives the focus to one that stays.
    with Input() as keys:
        for _ in range(60):
            if ('toggle button', 'Trocar') in focused_controls(keys, 1):
                break
        else:
            raise AssertionError('Tab never reaches Change')
    connect_output(run, receiver, 'Receiver', 'FL FR FC LFE RL RR')
    says = 'Mais de dois canais: o BigSound toca cada um como ele vem'
    wait_for(lambda: accessible(says, 'label') and 'profile: original' in cli('status'), 'why the original sound plays')
    captures = [shot('listen-multichannel')]
    assert accessible('Trocar', 'toggle button') is None, 'a type offered for the receiver'
    for name, role in (('Modo noite', 'switch'), ('Ajustar à minha audição', 'button'), ('Equalizador', 'button')):
        assert not sensitive(name, role), name
    wait_for(lambda: any(node.get_state_set().contains(Atspi.StateType.FOCUSED)
                         for node in accessibles('Ajustar ao meu gosto', 'list item')), 'the focus on the row after the card')
    for page in ('taste-view', 'equalizer-view'):
        view(page)
        wait_for(lambda: accessible(says, 'label'), f'why {page} waits')
    disconnect_output(run, receiver)
    view('listen-view')
    wait_for(lambda: accessible(says, 'label') is None, 'the speakers in use again')
    return captures


AZIMUTHS = [15, 20, 25, 30, 35, 40, 45, 47, 50, 55, 60, 65, 70, 75, 80, 85, 90]


def open_fine(name, shown, role):
    """Open the fine settings `name` unless the control `shown` with `role`
    shows already: a click on an open expander closes it."""
    if accessible(shown, role) is None:
        open_row(name)
    return wait_for(lambda: accessible(shown, role), shown)


def depth_controls(gui):
    """Enveloping sound in Adjust to my taste, with Amount and Speaker
    angle in its fine settings: each writes its control, the angle reloads
    the device's graph at that angle, both wait for a voicing, and Back to
    normal brings them back with an elevation set by the command; returns
    the captures."""
    cli, view, shot = gui.cli, gui.view, gui.shot

    def control(name):
        return float(cli('get', name))

    def slider(name):
        return wait_for(lambda: accessible(name, 'slider'), name)

    def stop(name, grid, angle):
        """Move the slider `name` to `angle` as a screen reader does; its
        value is the stop's index, its text the angle."""
        slider(name).get_value_iface().set_current_value(grid.index(angle))
        shown = f'{angle}°'.replace('-', '\N{MINUS SIGN}')
        wait_for(lambda: Atspi.Value.get_text(slider(name).get_value_iface()) == shown, f'{name} at {shown}')

    def sensitive(name):
        return slider(name).get_state_set().contains(Atspi.StateType.SENSITIVE)

    def described(words):
        return any(node.get_description() == words for node in accessibles('Som envolvente', 'grouping'))

    view('taste-view')
    # The BigSound profile plays Natural at half the amount; the four
    # buttons are read with the line about the one chosen.
    wait_for(lambda: described('Som mais cheio vindo da frente, cada lado no seu lugar'), 'the depth described')
    open_fine('Ajustes finos do som envolvente', 'Quantidade de profundidade', 'slider')
    slider('Quantidade de profundidade').get_value_iface().set_current_value(75)
    wait_for(lambda: control('bighrtf:amount') == .75, 'Amount written')
    # Amount is part of the enveloping sound.
    wait_for(lambda: accessible('Você mudou: som envolvente', 'label'), 'what changed')
    scroll_to(accessible('Simulação de profundidade (HRTF)', 'combo box'))
    captures = [shot('depth-amount')]
    # Off plays no HRTF: Amount and the angles wait for a voicing.
    cli('set', 'depth', '0')
    wait_for(lambda: described('Som como foi gravado'), 'the depth described as Off')
    # Its graph loads no impulse responses: no voicing in its name.
    wait_for(lambda: loaded_graph(gui) == 'KEMAR@47,0', 'the graph without a set')
    why = 'Quantidade e abertura valem com a profundidade Suave, Natural ou Intensa'
    wait_for(lambda: accessible(why, 'label'), 'why the angle waits')
    for name in ('Quantidade de profundidade', 'Abertura'):
        assert not sensitive(name), name
    cli('set', 'depth', '2')
    wait_for(lambda: sensitive('Abertura') and sensitive('Quantidade de profundidade'), 'the depth with Natural')
    assert accessible(why, 'label') is None
    stop('Abertura', AZIMUTHS, 60)
    wait_for(lambda: control('bighrtf:azimuth') == 60 and loaded_graph(gui) == 'KEMAR@60,0/separated',
             'the graph at 60°')
    cli('set', 'bighrtf:elevation', '-15')
    wait_for(lambda: control('bighrtf:elevation') == -15 and loaded_graph(gui) == 'KEMAR@60,-15/separated',
             'the graph at 60° and −15°')
    scroll_to(accessible('Simulação de profundidade (HRTF)', 'combo box'))
    captures.append(shot('taste-angles'))
    press('Voltar ao normal', 'button')
    wait_for(lambda: [control(name) for name in ('bighrtf:amount', 'bighrtf:azimuth', 'bighrtf:elevation')]
             == [.5, 47, 0] and loaded_graph(gui) == 'KEMAR@47,0/separated', 'Back to normal')
    wait_for(lambda: not any(node.get_name().startswith('Você mudou: ') for node in accessibles(None, 'label')),
             'the profile as it is')
    # A headphone plays 5.1 and 7.1 around the listener with a voicing, alone.
    films = 'Funciona com som 5.1 e 7.1'
    assert accessible(films, 'label') is None
    jack = 'alsa_output.fake_jack.analog-stereo'
    connect_output(gui.run, jack, 'Fone', 'FL FR', 'api.alsa.open.ucm = true')
    cli('device', 'headphone', jack)
    wait_for(lambda: accessible(films, 'label'), 'the line about 5.1 and 7.1 on headphones')
    scroll_to(accessible(films, 'label'))
    captures.append(shot('depth-films'))
    cli('outputs', jack, SINK)
    wait_for(lambda: accessible(films, 'label') is None, 'no such line with several outputs')
    cli('outputs', 'single')
    wait_for(lambda: accessible(films, 'label'), 'the line again')
    cli('set', 'depth', '0')
    wait_for(lambda: accessible(films, 'label') is None, 'no such line with the depth Off')
    disconnect_output(gui.run, jack)
    wait_for(lambda: described('Som mais cheio vindo da frente, cada lado no seu lugar'), 'the speakers as before')
    return captures


def drag_bass(gui, work):
    """Drag the bass slider, in Adjust to my taste, to 37, while the
    speakers play: the mirror and the speakers' Props follow at once, the
    files once it rests, with one revision for the whole drag. Prints how
    long the last step took."""
    wait_for(lambda: sensitive('Grave', 'slider'), 'the bass slider')
    # A suspended output runs no graph, so it has no controls to follow.
    tone = work / 'bass-tone.wav'
    write_tone(tone)
    player = gui.session.start(['pw-cat', '--playback', '-P', '{ application.name = "Grave" }', str(tone)],
                               'bass-tone')

    def speakers_bass():
        speakers = next(o for o in gui.session.node_objects() if o['info']['props'].get('node.name') == SINK)
        return private_session.controls_of(speakers).get('bigbass:mix')
    wait_for(lambda: speakers_bass() is not None, 'the speakers playing through their graph')
    start_revision = int(mirror(gui)[0].get('revision', 0))
    bass = accessible('Grave', 'slider').get_value_iface()
    for value in range(20, 37):
        bass.set_current_value(value)
        time.sleep(.03)
    started = time.monotonic()
    bass.set_current_value(37)
    wait_for(lambda: mirror(gui)[1]['params']['bigbass:mix'] == .37, 'the drag in the mirror', seconds=5)
    in_mirror = time.monotonic() - started
    wait_for(lambda: abs((speakers_bass() or 0) - .37) < 1e-6, 'the drag in the speakers\' Props', seconds=5)
    in_props = time.monotonic() - started
    player.terminate()
    player.wait(timeout=5)
    wait_for(lambda: files(work)['speakers'].get('changes', {}).get('bigbass:mix') == .37, 'the drag in the files')
    assert int(mirror(gui)[0]['revision']) == start_revision + 1, ('one write for the drag', mirror(gui)[0])
    assert float(gui.cli('get', 'bigbass:mix')) == .37
    print(json.dumps({'drag_last_step': {'mirror_s': round(in_mirror, 3), 'props_s': round(in_props, 3)}}),
          flush=True)

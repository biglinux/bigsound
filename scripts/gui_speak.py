"""Journeys on Speak: the microphone, its volume, its filters and Only my voice."""
import fcntl
import json
import subprocess
import time
from pathlib import Path

import gi

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
from gui_atspi import (
    accessible,
    accessibles,
    choose,
    click,
    focused_controls,
    menu_named,
    open_row,
    press,
    pressed,
    scroll_to,
    sensitive,
    switched_on,
    topmost,
    wait_for,
)
from gui_help import answer_alert
from gui_input import Input
from gui_session import SINK, SOURCE, VOICE_PRINT, noise_filter

TONE = 'alsa_input.fake_tone'


def microphone_chain(gui, work):
    """Microphones' ⌄ of the internal microphone: its filters follow the
    microphone app until one changes, which gives it its own (oracle:
    BigSound's microphone-chains.json and the microphone's capture entry in
    bigsound-devices); a slider moves the entry while dragged and the file
    once it rests; Back to default drops them; Tab reaches each control.
    Returns the captures."""
    session, view, shot = gui.session, gui.view, gui.shot
    chains = work / 'config/bigsound/microphone-chains.json'

    def kept():
        return set(json.loads(chains.read_text())['microphones']) if chains.exists() else set()

    def entry():
        value = session.metadata('bigsound-devices').get(f'capture.{key}')
        return json.loads(value) if isinstance(value, str) else value

    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'microphone', '1')
    key = wait_for(lambda: next(k for k in session.metadata().get('capturing') or {} if k.startswith(SOURCE)),
                   'the microphone told')
    # The stand-in says VoxLock is not installed: Only my voice rests and says why.
    standing_file = work / 'voice-print.json'
    standing_file.write_text(json.dumps({**VOICE_PRINT, 'installed': False}), encoding='utf-8')
    view('microphones-view')
    press('Mais configurações de Microfone interno', 'toggle button')
    wait_for(lambda: accessible('Segue os filtros de todos os microfones', 'label'), 'following the app')
    assert accessible('Voltar ao padrão de Microfone interno', 'button') is None
    wait_for(lambda: accessible('Precisa do pacote voxlock-native, que não está instalado.', 'label')
             and not sensitive('Só a minha voz', 'switch'), 'Only my voice resting with its reason')
    standing_file.unlink()
    # An expander offers a screen reader no action; Enter opens it from the keyboard.
    scroll_to(wait_for(lambda: topmost('Mais filtros', 'label'), 'the further filters'))
    click(topmost('Mais filtros', 'label'))
    wait_for(lambda: accessible('Igualar voz alta e baixa', 'switch'), 'the compressor in the further filters')
    captures = [shot('microphone-chain-follows')]

    # The compressor is on by default: switched off, the microphone keeps its own chain.
    press('Igualar voz alta e baixa', 'switch')
    wait_for(lambda: accessible('Configurações próprias deste microfone', 'label'), 'its own settings')
    assert kept() == {key}, kept()
    wait_for(lambda: entry()['params']['bigloud:even'] == 0, 'the compressor off in its entry')
    scroll_to(wait_for(lambda: topmost('Intensidade', 'slider', showing=False), 'the noise filter intensity'))
    slider = wait_for(lambda: topmost('Intensidade', 'slider'), 'the noise filter intensity')
    for percent in (80, 60, 40):
        slider.get_value_iface().set_current_value(percent)
    # 40 % of DFN3's 30 dB is 10 log2(1 / (1 - 0.4 (1 - 2^-3))) = 6.2 dB.
    wait_for(lambda: abs(entry()['params']['voice:Attenuation Limit (dB)'] - 6.2) < .1, 'the drag in its entry')
    wait_for(lambda: abs(json.loads(chains.read_text())['microphones'][key]['noise_reduction']['strength'] - .4) < 1e-6,
             'the drag in the file once it rests')
    captures.append(shot('microphone-chain-own'))

    with Input() as keys:
        press('Voltar ao padrão de Microfone interno', 'button')
        wait_for(lambda: accessible('Segue os filtros de todos os microfones', 'label'), 'following the app again')
        assert kept() == set() and entry() is None, (kept(), entry())
        # The default chain has the compressor on: its amount is offered.
        wait_for(lambda: sensitive('Quanto igualar (compressor)', 'slider'), 'the amount offered with its filter')
        reached = focused_controls(keys, 44)
    print(f'ok - Tab reached {len(reached)} controls in the microphone\'s filters: {reached}', flush=True)
    for control in [('switch', 'Filtro de ruído'), ('slider', 'Intensidade'), ('switch', 'Igualar voz alta e baixa'),
                    ('switch', 'Equalizador')]:
        assert control in reached, (control, reached)
    assert any(name in ('Leve', 'Alta qualidade') for _, name in reached), reached
    # The noise filter off rests its quality and intensity.
    press('Filtro de ruído', 'switch')
    wait_for(lambda: not sensitive('Intensidade', 'slider'), 'the intensity resting with the noise filter off')
    press('Filtro de ruído', 'switch')
    wait_for(lambda: sensitive('Intensidade', 'slider'), 'the intensity back with the noise filter')
    press('Voltar ao padrão de Microfone interno', 'button')
    wait_for(lambda: kept() == set(), 'following the app once more')
    session.run('pw-metadata', '-n', 'bigsound-devices', '-d', '0', 'microphone')
    wait_for(lambda: 'capturing' not in session.metadata(), 'the microphone switch off')
    return captures


# What Adjust volume says while a pass meters through the noise filter.
FILTERED_PASS = ('A barra enche enquanto você fala. Só sua voz conta: o filtro de ruído e o detector de voz '
                 'ficam ligados enquanto o volume é ajustado.')
# The file that keeps the timbre of the voice.
VOICE_FILE = 'biglinux-microphone/voice-curves.json'
AUTOMATIC = 'Ajustar o volume automaticamente'
LIMITS = 'Manter o volume entre dois limites'


def followed(words):
    """Whether the automatic volume in the ⌄ says `words`, then where it keeps
    the timbre of the voice."""
    return any(label.get_name().startswith(f'{words}\nAprende o timbre da sua voz e salva em ')
               and VOICE_FILE in label.get_name() for label in accessibles(None, 'label'))


def microphone_calibration(gui, work):
    """Adjust volume in the internal microphone's ⌄ on Microphones, the
    same dialog Speak's Adjust volume for my voice opens. The dialog prepares;
    the fake card's microphone never delivers sound, so the real pass ends
    in I could not adjust the microphone with the command line's own cause
    (oracle: the same command run alone) and Try again. With the stand-in's
    pass that hears speech, the dialog listens, its bar filling with it,
    saying the filters do not reach a microphone the pass meters unfiltered,
    with Cancel, which ends the pass and closes it; run again through the
    filter, it says only the voice counts and ends adjusted, as does the ⌄.
    Returns the captures."""
    shot = gui.shot
    alone = gui.session.call(str(gui.session.target / 'biglinux-microphone-cli'), 'calibrate', 'quick', SOURCE,
                             timeout=40)
    assert alone.returncode == 1, (alone.stdout, alone.stderr)
    # How the fake card's pass fails depends on how busy the session is: it
    # fails with one of these causes and saves nothing.
    causes = ('no speech was heard; nothing was saved', 'the microphone sent no audio',
              'microphone or meter changed during calibration', 'microphone audio stalled for 3 seconds')
    assert alone.stderr.strip().removeprefix('error: ') in causes, alone.stderr
    # The dialog's words come from the stand-in's one known cause.
    (work / 'silent').touch()
    gui.view('microphones-view')
    if not pressed('Mais configurações de Microfone interno', 'toggle button'):
        press('Mais configurações de Microfone interno', 'toggle button')
    wait_for(lambda: accessible('Opcional: meça sua voz para começar no volume certo', 'label'),
             'the microphone not adjusted yet')
    scroll_to(wait_for(lambda: accessible('Ajustar o volume de Microfone interno', 'button'), 'Adjust volume'))
    assert followed('Mantém sua voz em um volume uniforme'), \
        'the automatic volume without a pass'
    assert switched_on(AUTOMATIC), 'the automatic volume on from the start'
    press('Ajustar o volume de Microfone interno', 'button')
    wait_for(lambda: accessible('Ajuste o volume para sua voz', 'label'), 'the dialog prepared')
    captures = [shot('calibration-prepare')]
    press('Começar', 'button')
    wait_for(lambda: accessible('Não foi possível ajustar o microfone', 'label'), 'the pass failed', seconds=40)
    assert accessible('O microfone não enviou som', 'label'), 'the cause in the person\'s words'
    print('ok - Adjust volume tells why it could not adjust the microphone', flush=True)
    captures.append(shot('calibration-failed'))
    (work / 'silent').unlink()
    (work / 'heard').touch()
    (work / 'unfiltered').touch()
    # The ⌄ says the same of a microphone BigSound's script does not filter.
    unreached = 'Os filtros do BigSound não chegam a este microfone'
    beside = len(list(accessibles(unreached, 'label')))
    press('Tentar de novo', 'button')
    wait_for(lambda: abs(accessible('Ajustar volume', 'progress bar').get_value_iface().get_current_value() - 0.4) < 0.01,
             'the bar showed how far the pass went')
    assert len(list(accessibles(unreached, 'label'))) == beside + 1, 'the unfiltered pass told'
    assert accessible(FILTERED_PASS, 'label') is None, 'the filter claimed on an unfiltered pass'
    captures.append(shot('calibration-listening'))
    first = next(work.glob('calibration-*'))
    press('Cancelar', 'button')
    wait_for(lambda: accessible('Continue falando', 'label') is None, 'the cancelled pass closed')
    # Cancel ends the pass's command before it saves.
    pid = int(first.name.removeprefix('calibration-'))
    wait_for(lambda: not Path(f'/proc/{pid}').exists(), 'the cancelled pass\'s command ended')
    assert first.read_text() == 'listening', 'the cancelled pass saved'
    first.unlink()
    (work / 'unfiltered').unlink()
    press('Ajustar o volume de Microfone interno', 'button')
    press('Começar', 'button')
    wait_for(lambda: accessible(FILTERED_PASS, 'label'), 'the filtered pass told')
    assert len(list(accessibles(unreached, 'label'))) == beside, 'the filtered pass told unfiltered'
    wait_for(lambda: accessible('Seu microfone está ajustado', 'label'), 'the microphone adjusted', seconds=40)
    press('Ajustar de novo', 'button')
    wait_for(lambda: accessible('Seu microfone está ajustado', 'label') is None, 'the pass run again')
    wait_for(lambda: accessible('Seu microfone está ajustado', 'label'), 'the microphone adjusted again', seconds=40)
    captures.append(shot('calibration-adjusted'))
    press('Pronto', 'button')
    wait_for(lambda: accessible('Ajustado para sua voz', 'label'), 'the ⌄ reading the pass')
    return captures


def automatic_volume(gui, work):
    """The automatic volume in the internal microphone's ⌄: its limits, once
    enabled, are 20 % around the volume in use (oracle: the microphone app's
    settings file), and the strip reads Automatic with them; Apply volume
    limits keeps the ones typed. Turned off, the choice is kept, the limits
    leave the screen and the strip shows its volume. Returns the captures."""
    settings = work / 'config/biglinux-microphone/settings.json'

    def entry():
        return json.loads(settings.read_text())['mic_calibration']['devices'].get(SOURCE, {})

    def limited(low, high):
        found = entry().get('min_volume'), entry().get('max_volume')
        return None not in found and abs(found[0] - low) < 1e-6 and abs(found[1] - high) < 1e-6

    def unlimited():
        return entry().get('min_volume') is None and entry().get('max_volume') is None

    wait_for(lambda: accessible('Seu microfone está ajustado', 'label') is None, 'the dialog closed')
    captures = [gui.shot('automatic-volume')]
    press(LIMITS, 'switch')
    wait_for(lambda: limited(.8, 1.2), 'the range around 100 % kept')
    scroll_to(wait_for(lambda: accessible('Automático, 80–120%', 'label', showing=False),
                       'the strip following the voice'))
    assert followed('Segue sua voz entre 80% e 120%'), 'the ⌄ saying the range'
    highest = wait_for(lambda: accessible('Volume máximo (%)', 'spin button'), 'the highest volume')
    highest.get_value_iface().set_current_value(150)
    captures.append(gui.shot('automatic-volume-limits'))
    press('Aplicar limites de volume', 'button')
    wait_for(lambda: limited(.8, 1.5), 'the limits applied')
    wait_for(lambda: accessible('Automático, 80–150%', 'label'), 'the strip with the new limits')
    press(AUTOMATIC, 'switch')
    wait_for(lambda: entry().get('automatic') is False, 'the choice kept')
    wait_for(lambda: accessible('O volume fica onde você deixar', 'label'), 'the ⌄ saying the volume stays')
    wait_for(lambda: accessible('Automático, 80–150%', 'label') is None, 'the strip with its volume again')
    assert accessible(LIMITS, 'switch') is None, 'limits offered for a volume nobody moves'
    captures.append(gui.shot('automatic-volume-off'))
    press(AUTOMATIC, 'switch')
    wait_for(lambda: entry().get('automatic') is True, 'the choice kept again')
    wait_for(lambda: switched_on(LIMITS), 'the limits back as they were')
    press(LIMITS, 'switch')
    wait_for(unlimited, 'the limits dropped')
    press('Mais configurações de Microfone interno', 'toggle button')
    return captures


def listen_back(gui):
    """Listen to the microphone in the internal microphone's ⌄ on Microphones: on, the microphone
    app's listen-back delays the microphone into the speakers (oracle: the
    links pw-dump shows); off, its nodes go. On again, the microphone going
    away takes them with it. Returns the captures."""
    session = gui.session
    every = {'biglinux-mic-monitor-capture', 'biglinux-mic-monitor'}

    def graph():
        dump = json.loads(gui.run(['pw-dump']))
        names = {o['id']: o['info']['props'].get('node.name') for o in dump
                 if o.get('type') == 'PipeWire:Interface:Node' and o.get('info')}
        links = {(names.get(o['info']['output-node-id']), names.get(o['info']['input-node-id'])) for o in dump
                 if o.get('type') == 'PipeWire:Interface:Link' and o.get('info')}
        return set(names.values()) & every, links

    gui.view('microphones-view')
    if not pressed('Mais configurações de Microfone interno', 'toggle button'):
        press('Mais configurações de Microfone interno', 'toggle button')
    scroll_to(wait_for(lambda: accessible('Ouvir Microfone interno', 'switch', showing=False), 'Listen to the microphone'))
    press('Ouvir Microfone interno', 'switch')
    wait_for(lambda: graph()[0] == every, 'the listen-back nodes')
    # While the echo canceler holds the microphone, its recorders record
    # the canceler's source.
    heard = (SOURCE, 'echo-cancel-source')

    def delayed():
        links = graph()[1]
        return (any((source, 'biglinux-mic-monitor-capture') in links for source in heard)
                and ('biglinux-mic-monitor', SINK) in links)
    try:
        wait_for(delayed, 'the microphone delayed into the speakers')
    except AssertionError:
        print('listen-back links:', sorted(link for link in graph()[1] if 'monitor' in str(link)), flush=True)
        raise
    captures = [gui.shot('listen-back')]
    press('Ouvir Microfone interno', 'switch')
    wait_for(lambda: not graph()[0], 'the listen-back gone when turned off')
    press('Ouvir Microfone interno', 'switch')
    wait_for(lambda: graph()[0] == every, 'the listen-back again')
    card = next(child for child in session.children if child.args[1:] == ['internal'] and child.poll() is None)
    card.terminate()
    card.wait(timeout=5)
    wait_for(lambda: not graph()[0], 'the listen-back gone with the microphone')
    session.start([card.args[0], 'internal'], 'card-internal')
    wait_for(lambda: gui.run(['pactl', 'set-default-source', SOURCE]) == '', 'the microphone back')
    wait_for(lambda: accessible('Volume de Microfone interno', 'slider'), 'its strip back')
    assert not graph()[0], 'the listen-back stays off'
    return captures


def hear_my_voice_stays(gui):
    """Hear my voice on Speak stays on until the person turns it off: the
    microphone going away pauses it and its coming back starts it again
    (oracle: the listen-back nodes pw-dump shows), with no line under the
    tile while it plays. The microphone's switch on Microphones shows it on
    and turns it off."""
    session = gui.session
    every = {'biglinux-mic-monitor-capture', 'biglinux-mic-monitor'}

    def playing():
        dump = json.loads(gui.run(['pw-dump']))
        names = {o['info']['props'].get('node.name') for o in dump
                 if o.get('type') == 'PipeWire:Interface:Node' and o.get('info')}
        return names & every == every

    gui.view('input-view')
    press('Ouvir Microfone interno', 'toggle button')
    wait_for(playing, 'Hear my voice playing')
    assert accessible('Toca 2 s depois na saída em uso. Use fones de ouvido: nas caixas, o som volta para o microfone.',
                      'label') is None, 'no line under the tile while it plays'
    card = next(child for child in session.children if child.args[1:] == ['internal'] and child.poll() is None)
    card.terminate()
    card.wait(timeout=5)
    wait_for(lambda: not playing(), 'Hear my voice paused with the microphone gone')
    session.start([card.args[0], 'internal'], 'card-internal')
    wait_for(lambda: gui.run(['pactl', 'set-default-source', SOURCE]) == '', 'the microphone back')
    wait_for(playing, 'Hear my voice playing again with the microphone back', seconds=30)
    assert pressed('Ouvir Microfone interno', 'toggle button'), 'the tile still on'
    gui.view('microphones-view')
    if not pressed('Mais configurações de Microfone interno', 'toggle button'):
        press('Mais configurações de Microfone interno', 'toggle button')
    listen = wait_for(lambda: accessible('Ouvir Microfone interno', 'switch', showing=False), 'its switch')
    assert listen.get_state_set().contains(Atspi.StateType.CHECKED), 'the switch shows the tile on'
    scroll_to(listen)
    press('Ouvir Microfone interno', 'switch')
    wait_for(lambda: not playing(), 'Hear my voice off when its switch is turned off')
    gui.view('input-view')
    wait_for(lambda: not pressed('Ouvir Microfone interno', 'toggle button'), 'the tile off with the switch')


def open_on_input(gui):
    """`bigsound-app --input`, which the microphone applet's "Open
    settings…" runs, turns the window already open to Speak; `--page`
    turns it to the page it names, and a page it does not know is refused
    with exit status 2, the window left as it was."""
    gui.view('listen-view')
    def speak():
        node = menu_named('Reduzir eco do ambiente')
        return node is not None and node.get_state_set().contains(Atspi.StateType.SHOWING)
    wait_for(lambda: not speak(), 'Speak out of sight')
    app = str(gui.session.target / 'bigsound-app')
    gui.run([app, '--input'])
    wait_for(speak, 'Speak from --input')
    gui.run([app, '--page', 'devices'])
    wait_for(lambda: not speak() and accessible('Dispositivos', 'list item').get_state_set()
             .contains(Atspi.StateType.SELECTED), 'Devices from --page')
    refused = subprocess.run([app, '--page', 'home'], check=False, capture_output=True, text=True, timeout=30)
    assert refused.returncode == 2 and "not 'home'" in refused.stderr.replace('"', "'"), refused
    gui.run([app, '--page', 'speak'])
    wait_for(speak, 'Speak from --page')
    print('ok - --input and --page turn the open window to their page', flush=True)


def listening_back(run):
    """Whether the microphone app's listen-back plays a microphone (oracle:
    pw-dump's nodes)."""
    dump = json.loads(run(['pw-dump']))
    return any(o.get('type') == 'PipeWire:Interface:Node' and o.get('info')
               and o['info']['props'].get('node.name') == 'biglinux-mic-monitor' for o in dump)


def start_test_microphone(gui):
    """A source playing a tone, as a microphone a program records: returns
    the recorder."""
    run = gui.run
    # A device id is what makes a source a microphone a recorder records
    # from; no card has this one, so BigSound's script leaves the source be.
    props = {'factory.name': 'audiotestsrc', 'node.name': TONE, 'node.description': 'Microfone de teste',
             'media.class': 'Audio/Source', 'node.driver': True, 'audio.position': '[ MONO ]', 'device.id': 9999}
    text = ' '.join(f'{key} = {json.dumps(value)}' for key, value in props.items())
    run(['pw-cli', 'create-node', 'adapter', '{ ' + text + ' object.linger = true }'])
    wait_for(lambda: TONE in run(['pactl', 'list', 'short', 'sources']), 'the tone source')
    # WirePlumber restores the volume an earlier source of this name had.
    run(['pactl', 'set-source-volume', TONE, '100%'])
    return gui.session.start(['pw-cat', '--record', '--raw', '--target', TONE,
                              '-P', '{ application.name = "Gravador de teste" }', '/dev/null'], 'tone-recorder')


def stop_test_microphone(gui, recorder):
    """The recorder of the test microphone stopped, and the source gone."""
    run = gui.run
    recorder.terminate()
    recorder.wait(timeout=5)
    node = next(o['id'] for o in json.loads(run(['pw-dump'])) if o.get('type') == 'PipeWire:Interface:Node'
                and (o.get('info') or {}).get('props', {}).get('node.name') == TONE)
    run(['pw-cli', 'destroy', str(node)])
    wait_for(lambda: TONE not in run(['pactl', 'list', 'short', 'sources']), 'the tone source gone')


def speak_view(gui, row=None):
    """Speak, or its subpage behind the row `row`."""
    gui.view('input-view')
    if row:
        open_row(row)


def speak_tab_order():
    """From Change, Tab reaches every control of Speak in the order they
    show, the silence's switch last."""
    with Input() as keys:
        press('Escolher outro microfone', 'toggle button')
        wait_for(lambda: accessible('Falar por', 'label'), 'the list of microphones')
        keys.press('Escape')
        wait_for(lambda: accessible('Falar por', 'label') is None, 'the list closed')
        reached = [name for _, name in focused_controls(keys, 20)]
    print(f'ok - Tab reached on Speak: {reached}', flush=True)
    # A filter's row takes the focus before its control, under one name.
    reached = [name for index, name in enumerate(reached) if index == 0 or reached[index - 1] != name]
    order = ['Volume de Microfone interno', 'Volume de Microfone interno, em porcentagem',
             AUTOMATIC, 'O que o Nivelar faz', 'Nivelar', 'Ouvir Microfone interno', 'Ajustar volume', 'Equalizador',
             'Reduzir ruído de fundo', 'Intensidade', 'Detecção de voz', 'Reduzir eco do ambiente',
             'Só a minha voz']
    assert [name for name in reached if name in order] == order, reached


def speak_page(gui, work):
    """Speak. Its first card names the microphone in use (oracle: pactl's
    default source) and says it is ready; Change changes it and leads to
    Microphones; the meter reads a recorded tone at 50 % (PipeWire's cubic
    volume, -18 dBFS: Good level), which the pill says. Even out starts at
    50 % and turns the compressor off at 0; the noise filter's Off, Light and
    High quality, the automatic volume staying on offer without it, each
    quality with its voice detection (3 and 1, set by the
    microphone app), its intensity and when to reduce the echo reach the
    microphone app (oracle: its settings.json, its `show` and the shared
    capture entry of bigsound-devices, read as in microphone_chain). Adjust
    volume opens the calibration, Hear my voice plays the microphone back,
    and Equalizer opens the voice's equalizer with its sounds. Every control
    is named and Tab reaches each. Returns the captures."""
    session, run, view, shot = gui.session, gui.run, gui.view, gui.shot
    settings = work / 'config/biglinux-microphone/settings.json'
    microphone_app = str(session.target / 'biglinux-microphone-cli')
    # The owner's words for what processing.lua tells of the canceler.
    outcomes = {(True, 'on'): 'Quem está na chamada não ouve a própria voz de volta',
                (True, 'speakers'): 'Quem está na chamada não ouve a própria voz de volta',
                (False, 'off'): 'Parado', (False, 'headphones'): 'Desligado com fones',
                (False, 'no-microphone'): 'Parado: nenhum microfone em uso',
                (False, 'fault'): 'Parou de funcionar: use Tentar de novo acima',
                (False, 'failed'): 'Não conseguiu iniciar'}

    def saved(*path):
        value = json.loads(settings.read_text()) if settings.exists() else {}
        for key in path:
            value = value.get(key, {})
        return value

    def every():
        value = session.metadata('bigsound-devices').get('capture')
        return json.loads(value) if isinstance(value, str) else value

    def model():
        return json.loads(run([microphone_app, 'show']))['chain']['model']

    def detection():
        """The voice detection the chain keeps and the slider shows."""
        kept = json.loads(run([microphone_app, 'show']))['chain']['voice-sensitivity']
        shown = accessible('Detecção de voz', 'slider', showing=False).get_value_iface().get_current_value()
        return kept, shown

    def echo_said():
        return menu_named('Reduzir eco do ambiente').get_description()

    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'microphone', '1')
    wait_for(lambda: any(key.startswith(SOURCE) for key in session.metadata().get('capturing') or {}),
             'the microphone told')
    view('input-view')
    assert run(['pactl', 'get-default-source']) == SOURCE
    wait_for(lambda: accessible('Falar', 'list item').get_description().startswith('Microfone interno, '),
             'the Speak row names the microphone in use and its volume')
    for name in ('Microfone interno', 'Realtek ALC257'):
        assert accessible(name, 'label'), name
    # Nothing records the microphone, and Speak reads its level all the same.
    meter = accessible('Nível do som de Microfone interno', 'level bar')
    wait_for(lambda: meter.get_description() not in ('', 'Não está em uso'), 'the idle microphone metered')
    wait_for(lambda: accessible(f'Pronto, {meter.get_description()}', 'status bar'), 'the pill says the level')
    captures = [shot('speak')]
    speak_tab_order()

    # Change: the microphones, the way to Microphones, and a change pactl sees.
    recorder = start_test_microphone(gui)
    run(['pactl', 'set-source-volume', TONE, '50%'])
    press('Escolher outro microfone', 'toggle button')
    wait_for(lambda: accessible('Microfone de teste', 'radio menu item'), 'the test microphone offered')
    assert accessible('Ajustar cada microfone…', 'button'), 'the way to each microphone'
    captures.append(shot('speak-change'))
    press('Microfone de teste', 'radio menu item')
    wait_for(lambda: run(['pactl', 'get-default-source']) == TONE, 'Change made the test microphone the one in use')
    wait_for(lambda: accessible('Nível do som de Microfone de teste', 'level bar').get_description() == 'Bom nível',
             'the recorded tone metered')
    wait_for(lambda: accessible('Pronto, Bom nível', 'status bar'), 'the pill says the level')
    # With nothing recording it, Speak keeps reading the microphone.
    recorder.terminate()
    recorder.wait(timeout=5)
    run(['pactl', 'set-source-volume', TONE, '5%'])
    meter = accessible('Nível do som de Microfone de teste', 'level bar')
    wait_for(lambda: meter.get_description() == 'Baixo', 'the unrecorded microphone metered lower')
    run(['pactl', 'set-source-volume', TONE, '50%'])
    press('Escolher outro microfone', 'toggle button')
    press('Ajustar cada microfone…', 'button')
    wait_for(lambda: accessible('Usar Microfone de teste', 'radio button')
             and accessible('Usar Microfone interno', 'radio button'), 'Microphones with every microphone')
    view('input-view')
    press('Escolher outro microfone', 'toggle button')
    press('Microfone interno', 'radio menu item')
    wait_for(lambda: run(['pactl', 'get-default-source']) == SOURCE, 'the internal microphone again')
    stop_test_microphone(gui, recorder)

    # Even out: the compressor from its default 50 %, off at 0.
    even = wait_for(lambda: accessible('Nivelar', 'slider'), 'Even out')
    assert even.get_value_iface().get_current_value() == 50, 'Even out at its default'
    even.get_value_iface().set_current_value(40)
    wait_for(lambda: saved('compressor', 'enabled') is True, 'the compressor on in the settings')
    wait_for(lambda: abs(saved('compressor', 'intensity') - .4) < 1e-6, 'its intensity in the settings')
    wait_for(lambda: every()['params']['bigloud:even'] > 0, 'the compressor in the shared entry')
    even.get_value_iface().set_current_value(0)
    wait_for(lambda: saved('compressor', 'enabled') is False, 'the compressor off at 0')
    # Dragged off 0, the steps after the first come while it is being written.
    for percent in (1, *range(5, 65, 5)):
        even.get_value_iface().set_current_value(percent)
        time.sleep(.08)
    wait_for(lambda: abs(saved('compressor', 'intensity') - .6) < 1e-6 and saved('compressor', 'enabled') is True,
             'the last step of the drag off 0 in the settings')
    wait_for(lambda: abs(every()['params']['bigloud:even'] - .9 * .6 ** .5) < 1e-6, 'and in the shared entry')
    assert accessible('Não foi possível aplicar a alteração', 'label') is None, 'the drag off 0 written without an error'
    even.get_value_iface().set_current_value(0)
    wait_for(lambda: saved('compressor', 'enabled') is False, 'the compressor off again')

    # The noise filter's card, its intensity at the default 100 %.
    intensity = wait_for(lambda: accessible('Intensidade', 'slider', showing=False), 'the intensity')
    assert intensity.get_value_iface().get_current_value() == 100, 'the intensity at its default'
    noise_filter('Desligado')
    wait_for(lambda: saved('noise_reduction', 'enabled') is False, 'the noise filter off in the settings')
    wait_for(lambda: accessible('Intensidade', 'slider', showing=False) is None, 'the intensity waits for the filter')
    assert switched_on(AUTOMATIC), 'the automatic volume on without the noise filter'
    for automatic in (False, True):
        press(AUTOMATIC, 'switch')
        wait_for(lambda automatic=automatic: saved('mic_calibration', 'devices', SOURCE, 'automatic') is automatic,
                 'the automatic volume chosen without the noise filter')
    noise_filter('Alta qualidade')
    wait_for(lambda: saved('noise_reduction', 'enabled') is True and model() == 'dpdfnet', 'High quality is DPDFNet')
    wait_for(lambda: detection() == (1, 1), 'High quality brings its voice detection')
    noise_filter('Leve')
    wait_for(lambda: model() == 'dfn3', 'Light is DFN3')
    wait_for(lambda: detection() == (3, 3), 'Light brings its voice detection')
    slider = wait_for(lambda: accessible('Intensidade', 'slider'), 'the intensity')
    for percent in (80, 60):
        slider.get_value_iface().set_current_value(percent)
    # 60 % of DFN3's 30 dB is 10 log2(1 / (1 - 0.6 (1 - 2^-3))) = 10.7 dB.
    wait_for(lambda: abs(every()['params']['voice:Attenuation Limit (dB)'] - 10.7) < .1, 'the drag in the shared entry')
    wait_for(lambda: abs(saved('noise_reduction', 'strength') - .6) < 1e-6, 'the drag in the settings once it rests')
    slider.get_value_iface().set_current_value(100)
    wait_for(lambda: saved('noise_reduction', 'strength') == 1, 'full strength again')

    # When to reduce the echo.
    choose('Reduzir eco do ambiente', 'Desligado')
    wait_for(lambda: saved('echo_cancel', 'mode') == 'off', 'echo removal off in the settings')
    wait_for(lambda: echo_said() == 'Desligado', 'the echo card says it is off')
    choose('Reduzir eco do ambiente', 'Automático')
    wait_for(lambda: saved('echo_cancel', 'mode') == 'auto', 'echo removal automatic in the settings')
    # Automatic never tells `off` while the filters are on: it judges the output.
    wait_for(lambda: (session.metadata().get('canceller') or {}).get('reason') not in (None, 'off'),
             'the canceler judged for automatic')

    def canceler_said():
        told = session.metadata().get('canceller') or {}
        return echo_said() == outcomes[(told.get('loaded'), told.get('reason'))]
    wait_for(canceler_said, 'the echo card reading what the canceler does')
    assert accessible(echo_said(), 'label', showing=False), 'what the canceler does, beside the title'

    # The first card's tiles.
    view('input-view')
    press('Ajustar volume', 'button')
    wait_for(lambda: accessible('Ajuste o volume para sua voz', 'label'), 'Adjust volume from Speak')
    with Input() as keys:
        keys.press('Escape')
    wait_for(lambda: accessible('Ajuste o volume para sua voz', 'label') is None, 'the dialog closed')
    press('Ouvir Microfone interno', 'toggle button')
    wait_for(lambda: listening_back(run), 'the listen-back running from Speak')
    press('Ouvir Microfone interno', 'toggle button')
    wait_for(lambda: not listening_back(run), 'the listen-back stopped')

    # Equalizer: the voice's points, then its sounds. A press on a point
    # that moves nothing changes nothing; one moved from the keyboard is the
    # person's curve.
    press('Equalizador', 'button')
    click(wait_for(lambda: accessible('Ponto 1', 'slider'), 'the voice equalizer\'s points'))
    time.sleep(1)
    assert saved('equalizer', 'preset') == 'flat', 'a press shaped the curve'
    with Input() as keys:
        keys.press('Up')
    wait_for(lambda: saved('equalizer', 'preset') == 'custom', 'the shaped curve in the settings')
    wait_for(lambda: saved('equalizer', 'points')[0]['gain'] == 0.5, 'point 1 raised half a dB')
    assert saved('equalizer', 'custom')[0]['gain'] == 0.5, 'the shaped curve kept as Custom'
    # A point raised past what its lowered neighbors let the curve reach
    # stops at the farthest it reaches, and the line under the graph says why.
    for name in ('Ponto 7', 'Ponto 9'):
        accessible(name, 'slider').get_value_iface().set_current_value(-12)
    wait_for(lambda: [point['gain'] for point in saved('equalizer', 'points')[6:9:2]] == [-12, -12],
             'points 7 and 9 lowered')
    accessible('Ponto 8', 'slider').get_value_iface().set_current_value(20)
    wait_for(lambda: any(node.get_name().startswith('O ponto 8 está limitado pelos pontos vizinhos')
                         for node in accessibles(None, 'label')), 'the line on the held point')
    wait_for(lambda: 13 <= saved('equalizer', 'points')[7]['gain'] < 20, 'point 8 raised short of 20 dB')
    captures.append(shot('voice-equalizer-limited'))
    press('Podcast', 'radio button')
    wait_for(lambda: (saved('equalizer', 'preset'), saved('equalizer', 'enabled')) == ('podcast', True),
             'Podcast in the settings')
    # The engine's podcast curve gives the 3 kHz point 3 dB.
    wait_for(lambda: every()['params']['voiceeq:8 gain'] == 3, 'the podcast curve in the shared entry')
    press('Natural', 'radio button')
    wait_for(lambda: (saved('equalizer', 'preset'), saved('equalizer', 'enabled')) == ('flat', False),
             'Natural in the settings')
    # Automatic tone belongs to Natural and starts on.
    press('Tom automático', 'switch')
    wait_for(lambda: saved('equalizer', 'automatic') is False, 'the automatic tone off in the settings')
    press('Tom automático', 'switch')
    wait_for(lambda: saved('equalizer', 'automatic') is True, 'the automatic tone on again')
    captures.append(shot('voice-equalizer'))
    press('Podcast', 'radio button')
    wait_for(lambda: accessible('Tom automático', 'switch') is None, 'no automatic tone beside Podcast')
    press('Natural', 'radio button')
    wait_for(lambda: saved('equalizer', 'enabled') is False, 'Natural in the settings again')
    view('input-view')
    session.run('pw-metadata', '-n', 'bigsound-devices', '-d', '0', 'microphone')
    wait_for(lambda: 'capturing' not in session.metadata(), 'the microphone switch off')
    return captures


def recording_runs():
    """Whether a `voice-print record` runs, by the command lines in /proc."""
    for entry in Path('/proc').iterdir():
        try:
            argv = (entry / 'cmdline').read_bytes().split(b'\0')
        except OSError:
            continue
        if b'voice-print' in argv and b'record' in argv:
            return True
    return False


def speak_again(gui):
    """Speak shown anew, which asks again whether VoxLock can be chosen."""
    gui.view('listen-view')
    speak_view(gui)


def only_my_voice(gui, work):
    """Only my voice, the switch on Speak under Remove background noise,
    with VoxLock's words from the stand-in (see VOXLOCK_STAND_IN). Not
    installed and not real time leave it insensitive with the reason. Turned
    on without a voice, it opens Record your voice: Speak a little louder
    while too quiet, Listening to your voice… after, and Cancel ends the
    command (oracle: its own record of the end, and /proc) and closes the
    dialog. Again, it records the voice; saving it asks the command line for
    Only my voice, as the saved page says (oracle: the stand-in's record of
    it), Use closes, and Speak shows Only my voice on beside Remove
    background noise, still on with its Intensity. A voice too short fails
    with Try again. A `fallback` in the microphone's capture entry, which
    processing.lua passes on, says other voices get through and offers
    Record your voice. Each switch turns its own filter on or off. Delete
    my voice asks first: Cancel keeps the voice, Delete forgets it and the
    noise filter plays on Light alone (oracle: the microphone app's
    `show`). Returns the captures."""
    session, run, shot = gui.session, gui.run, gui.shot
    standing_file, chosen = work / 'voice-print.json', work / 'voxlock-chosen'
    microphone_app = str(session.target / 'biglinux-microphone-cli')

    def standing(**changes):
        standing_file.write_text(json.dumps({**VOICE_PRINT, **changes}), encoding='utf-8')

    def flag(name, on):
        path = work / name
        if on:
            path.touch()
        else:
            path.unlink(missing_ok=True)

    def ended():
        path = work / 'record-ended'
        return path.read_text(encoding='utf-8') if path.exists() else None

    def offered():
        return sensitive('Só a minha voz', 'switch')

    def on(name):
        return accessible(name, 'switch').get_state_set().contains(Atspi.StateType.CHECKED)

    def noise_on():
        return json.loads(run([microphone_app, 'show']))['chain']['denoiser']

    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'microphone', '1')
    key = wait_for(lambda: next(k for k in session.metadata().get('capturing') or {} if k.startswith(SOURCE)),
                   'the microphone told')
    speak_view(gui)
    wait_for(offered, 'Only my voice offered')
    assert accessible('Só a minha voz', 'switch').get_description() != '', 'what it does read as its description'

    unavailable = [({'installed': False, 'realtime': None},
                    'Precisa do pacote voxlock-native, que não está instalado.', 'speak-voice-missing'),
                   ({'realtime': False}, 'Este computador é lento demais para usar sem atrasar a voz.',
                    'speak-voice-slow')]
    gui.view('microphones-view')
    if not pressed('Mais configurações de Microfone interno', 'toggle button'):
        press('Mais configurações de Microfone interno', 'toggle button')
    scroll_to(wait_for(lambda: accessible('Qualidade', 'label', showing=False), 'the quality of the ⌄'))
    assert {node.get_name() for node in accessibles(None, 'radio button')} >= {'Leve', 'Alta qualidade'}
    assert accessible('Só a minha voz', 'switch'), 'Only my voice, a switch of its own'
    captures = [shot('microphone-quality')]
    press('Mais configurações de Microfone interno', 'toggle button')
    speak_view(gui)
    for changes, reason, name in unavailable:
        standing(**changes)
        speak_again(gui)
        wait_for(lambda reason=reason: accessible(reason, 'label'), f'the reason: {reason}')
        assert not offered(), f'Only my voice insensitive: {reason}'
        assert accessible('Só a minha voz', 'switch').get_description() == reason, 'the reason read with the switch'
        captures.append(shot(name))
    standing()
    speak_again(gui)
    wait_for(offered, 'Only my voice offered again')

    # Recording, too quiet, then hearing a voice, cancelled.
    flag('quiet', True)
    flag('hold', True)
    press('Só a minha voz', 'switch')
    wait_for(lambda: accessible('Fale um pouco mais alto', 'status bar'), 'too quiet said')
    assert accessible('Voz gravada', 'progress bar'), 'the voice held as a progress bar'
    captures.append(shot('voice-record-quiet'))
    flag('quiet', False)
    wait_for(lambda: accessible('Ouvindo sua voz…', 'status bar'), 'the voice heard')
    wait_for(lambda: accessible('Voz gravada', 'progress bar').get_value_iface().get_current_value() > .5,
             'the voice held filling the bar')
    captures.append(shot('voice-record-listening'))
    press('Cancelar', 'button')
    wait_for(lambda: accessible('Gravar sua voz', 'label') is None, 'the cancelled recording closed')
    wait_for(lambda: ended() == 'cancelled' and not recording_runs(), 'the command cancelled and gone')
    assert not chosen.exists() and not json.loads(standing_file.read_text())['voice']
    assert json.loads(run([microphone_app, 'show']))['chain']['model'] == 'dfn3', 'Light kept'
    switches = (on('Só a minha voz'), noise_on())
    assert switches == (False, True), ('the switches as they were', switches)

    # Recorded, then used.
    flag('hold', False)
    press('Só a minha voz', 'switch')
    wait_for(lambda: accessible('Sua voz foi gravada', 'label'), 'the voice recorded')
    wait_for(lambda: chosen.exists(), 'the voice saved asked for VoxLock')
    # A dialog animates to the height of its new page.
    time.sleep(1)
    captures.append(shot('voice-recorded'))
    press('Pronto', 'button')
    again = 'Gravar sua voz de novo'
    wait_for(lambda: on('Só a minha voz') and accessible(again, 'button'), 'Only my voice on')
    assert noise_on(), 'the noise filter stays on before it'
    assert accessible('Intensidade', 'slider', showing=False), 'the noise filter keeps its intensity'
    captures.append(shot('speak-voice-on'))

    # Too short, then again.
    flag('short', True)
    press(again, 'button')
    wait_for(lambda: accessible('Sua voz não foi gravada', 'label'), 'the voice too short')
    assert ended() == 'voice-too-short'
    time.sleep(1)
    captures.append(shot('voice-record-short'))
    flag('short', False)
    press('Tentar de novo', 'button')
    wait_for(lambda: accessible('Sua voz foi gravada', 'label'), 'recorded on trying again')
    with Input() as keys:
        keys.press('Escape')
    wait_for(lambda: accessible('Sua voz foi gravada', 'label') is None, 'the dialog closed')
    assert on('Só a minha voz') and chosen.exists(), 'Escape leaves Only my voice on'

    # Without VoxLock, as the engine says it.
    def entry():
        value = session.metadata('bigsound-devices').get('capture')
        return json.loads(value) if isinstance(value, str) else value

    def told():
        return (session.metadata().get('capturing') or {}).get(key, {}).get('fallback')

    rendered = wait_for(entry, 'the shared capture entry')
    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'capture',
                json.dumps({**rendered, 'fallback': 'voxlock-voice-missing'}))
    wait_for(lambda: told() == 'voxlock-voice-missing', 'processing.lua passing the fallback on')
    said = 'Outras vozes passam: não há voz gravada para Só a minha voz.'
    wait_for(lambda: accessible(said, 'label'), 'the fallback said')
    assert accessible('Gravar sua voz', 'button'), 'the action that fixes it'
    assert accessible(again, 'button') is None, 'no claim that VoxLock runs'
    captures.append(shot('speak-voice-fallback'))
    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'capture', json.dumps(rendered))
    wait_for(lambda: told() is None and accessible(again, 'button'), 'the fallback gone')

    # Each switch turns its own filter on or off: Only my voice off leaves
    # Light on, and on again, with its voice recorded, it plays at once,
    # alone while the noise filter is off.
    def shown():
        chain = json.loads(run([microphone_app, 'show']))['chain']
        return chain['denoiser'], chain['model']

    press('Só a minha voz', 'switch')
    wait_for(lambda: not chosen.exists() and not on('Só a minha voz'), 'Only my voice off')
    assert shown() == (True, 'dfn3'), 'Light stays on'
    noise_filter('Desligado')
    wait_for(lambda: shown() == (False, 'dfn3'), 'Light off')
    press('Só a minha voz', 'switch')
    wait_for(lambda: chosen.exists() and on('Só a minha voz'), 'Only my voice alone')
    assert shown() == (False, 'dfn3'), 'the noise filter stays off'
    noise_filter('Leve')
    wait_for(lambda: shown() == (True, 'dfn3') and on('Só a minha voz'), 'both on')

    # Delete my voice, cancelled, then confirmed.
    press('Excluir a gravação da sua voz', 'button')
    wait_for(lambda: accessible('Excluir sua voz?', 'label'), 'the confirmation')
    captures.append(shot('voice-delete'))
    answer_alert('Excluir sua voz?', 'Cancelar')
    wait_for(lambda: accessible('Excluir sua voz?', 'label') is None, 'the confirmation closed')
    assert chosen.exists() and json.loads(standing_file.read_text())['voice'], 'Cancel keeps the voice'
    press('Excluir a gravação da sua voz', 'button')
    answer_alert('Excluir sua voz?', 'Excluir')
    wait_for(lambda: not chosen.exists() and not json.loads(standing_file.read_text())['voice'], 'the voice forgotten')
    wait_for(lambda: noise_on() and not on('Só a minha voz'), 'Light plays alone')
    assert json.loads(run([microphone_app, 'show']))['chain']['model'] == 'dfn3'
    wait_for(lambda: accessible('Intensidade', 'slider', showing=False), 'the intensity back')
    session.run('pw-metadata', '-n', 'bigsound-devices', '-d', '0', 'microphone')
    print('ok - Only my voice: unavailable, recorded, cancelled, used, too short, fallback and deleted', flush=True)
    return captures


def voice_gate(gui, work):
    """The noise filter's voice gate, which mutes the pauses while a filter
    runs and has no switch: Voice detection, a row of the noise filter's
    card said as its number, reaches the shared capture entry by drag first
    and the settings once it rests (oracle: the file and the entry); with
    the noise filter off it goes, and the entry plays the denoiser at 0 dB
    without the gate. Returns the captures."""
    session = gui.session
    settings = work / 'config/biglinux-microphone/settings.json'
    sensitivity = 'voice:Voice sensitivity (1 sensitive, 3 normal, 5 strict)'
    depth = 'voice:Voice gate depth (dB)'

    def saved(key):
        nr = json.loads(settings.read_text()).get('noise_reduction', {}) if settings.exists() else {}
        return nr.get(key)

    def every():
        value = session.metadata('bigsound-devices').get('capture')
        return json.loads(value) if isinstance(value, str) else value

    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'microphone', '1')
    speak_view(gui)
    assert accessible('Silenciar quando não falo', 'switch', showing=False) is None, 'no switch for the gate'
    wait_for(lambda: every()['params'][depth] == 40, 'the gate with the noise filter')
    slider = wait_for(lambda: accessible('Detecção de voz', 'slider'), 'voice detection offered')
    scroll_to(slider)
    for level in (4, 5):
        slider.get_value_iface().set_current_value(level)
    wait_for(lambda: every()['params'][sensitivity] == 5, 'the drag in the shared entry')
    wait_for(lambda: saved('voice_sensitivity') == 5, 'the sensitivity in the settings once it rests')
    wait_for(lambda: accessible('5', 'label'), 'the strictest said as its number')
    captures = [gui.shot('voice-gate')]
    slider.get_value_iface().set_current_value(3)
    wait_for(lambda: saved('voice_sensitivity') == 3, 'normal again')
    noise_filter('Desligado')
    wait_for(lambda: saved('enabled') is False, 'the noise filter off in the settings')
    wait_for(lambda: accessible('Detecção de voz', 'slider', showing=False) is None,
             'voice detection goes with the noise filter')
    wait_for(lambda: every().get('graph') == 'original' or every()['params'][depth] == 0,
             'no gate without the noise filter')
    noise_filter('Leve')
    wait_for(lambda: saved('enabled') is True and every()['params'][depth] == 40, 'the gate back with the filter')
    session.run('pw-metadata', '-n', 'bigsound-devices', '-d', '0', 'microphone')
    print('ok - the voice gate runs with the noise filter and Voice detection reaches the settings and the '
          'shared entry', flush=True)
    return captures


def dfn3_tunings(gui, work):
    """A DFN3 tuning set on the command line shows its note in Speak's
    noise filter card; Back to default there puts every tuning back to the settings'
    defaults (oracle: the file) and the note goes."""
    settings = work / 'config/biglinux-microphone/settings.json'
    note = 'Valores definidos pela linha de comando substituem os recomendados do modelo DFN3.'

    def tunings():
        nr = json.loads(settings.read_text()).get('noise_reduction', {})
        return nr.get('min_snr_override_db'), nr.get('post_filter_beta'), nr.get('startup_mute_ms')

    gui.run([str(gui.session.target / 'biglinux-microphone-cli'), 'set', 'dfn-post-filter', '0.02',
             'dfn-startup-mute', '0'])
    speak_view(gui)
    scroll_to(wait_for(lambda: accessible(note, 'label', showing=False), 'the note of the tunings'))
    captures = [gui.shot('dfn3-tunings')]
    press('Voltar ao padrão', 'button')
    wait_for(lambda: tunings() == (None, 0, 1000), 'the recommended tunings in the settings')
    wait_for(lambda: accessible(note, 'label', showing=False) is None, 'the note gone')
    print('ok - Back to default puts the DFN3 tunings back', flush=True)
    return captures


def level_words(gui):
    """A microphone's strip says what its level means while a program
    records it, in Speak's words: a full-scale tone at 80 % (PipeWire's cubic
    volume, 0.512, −5.8 dBFS) is almost too loud, at 50 % (0.125, −18 dBFS) a
    good level, at 15 % (0.003375, −49.4 dBFS) low; muted, or once nothing
    records it, it says nothing. Oracle: Speak's zones (low under −42 dBFS,
    good to −6, almost too loud to −3), which the strip takes above −60.
    Returns the captures."""
    run = gui.run
    words = ('Sem som', 'Baixo', 'Bom nível', 'Quase alto demais')

    def said():
        return next((word for word in words if accessible(word, 'label')), None)

    recorder = start_test_microphone(gui)
    gui.view('microphones-view')
    scroll_to(wait_for(lambda: accessible('Volume de Microfone de teste', 'slider', showing=False), 'its strip'))
    run(['pactl', 'set-source-volume', TONE, '80%'])
    wait_for(lambda: said() == words[3], 'almost too loud at 80 %')
    run(['pactl', 'set-source-volume', TONE, '50%'])
    wait_for(lambda: said() == words[2], 'a good level at 50 %')
    captures = [gui.shot('level-words')]
    run(['pactl', 'set-source-volume', TONE, '15%'])
    wait_for(lambda: said() == words[1], 'low at 15 %')
    run(['pactl', 'set-source-mute', TONE, '1'])
    wait_for(lambda: said() is None, 'no words while muted')
    run(['pactl', 'set-source-mute', TONE, '0'])
    wait_for(lambda: said() == words[1], 'the words back unmuted')
    recorder.terminate()
    recorder.wait(timeout=5)
    wait_for(lambda: said() is None, 'no words once nothing records')
    stop_test_microphone(gui, recorder)
    print('ok - a microphone strip words its level as Speak does', flush=True)
    return captures


def chain_refusal(gui, work):
    """Another program holds BigSound's lock: switching off Noise filter
    in the internal microphone's ⌄ on Microphones says so in BigSound's
    words, and once the alert closes the switch is on again, as the chain
    still is (oracle: microphone-chains.json). Returns the capture of the
    alert."""
    lock = work / 'config/bigsound/.lock'
    chains = work / 'config/bigsound/microphone-chains.json'

    def kept():
        return chains.read_text(encoding='utf-8') if chains.exists() else None

    gui.session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'microphone', '1')
    gui.view('microphones-view')
    if not pressed('Mais configurações de Microfone interno', 'toggle button'):
        press('Mais configurações de Microfone interno', 'toggle button')
    switch = wait_for(lambda: topmost('Filtro de ruído', 'switch', showing=False), 'the noise filter')
    scroll_to(switch)
    before = kept()
    with lock.open('a', encoding='utf-8') as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        press('Filtro de ruído', 'switch')
        said = 'Outro programa passou 5 segundos alterando as configurações do BigSound, então nada mudou. Tente de novo.'
        wait_for(lambda: accessible(said, 'label'), 'the refusal in BigSound\'s words')
        captures = [gui.shot('microphone-chain-locked')]
    press('Fechar', 'button')
    wait_for(lambda: switch.get_state_set().contains(Atspi.StateType.CHECKED), 'the noise filter switch back on')
    assert kept() == before, 'nothing changed under another program\'s lock'
    press('Mais configurações de Microfone interno', 'toggle button')
    gui.session.run('pw-metadata', '-n', 'bigsound-devices', '-d', '0', 'microphone')
    print('ok - a refused change of a microphone\'s chain is said and undone on screen', flush=True)
    return captures


def unpublished_retry(gui, work):
    """High quality chosen while another program holds BigSound's lock: the
    microphone app saves it but cannot publish it, the alert says so and
    offers Try again, which publishes it once the lock is free (oracle: the
    settings file and the shared capture entry). Returns the capture of the
    alert."""
    session = gui.session
    lock = work / 'config/bigsound/.lock'
    settings = work / 'config/biglinux-microphone/settings.json'

    def model():
        return json.loads(settings.read_text(encoding='utf-8')).get('noise_reduction', {}).get('model')

    def every():
        value = session.metadata('bigsound-devices').get('capture')
        return json.loads(value) if isinstance(value, str) else value

    session.run('pw-metadata', '-n', 'bigsound-devices', '0', 'microphone', '1')
    speak_view(gui)
    published = wait_for(every, 'the shared capture entry')
    with lock.open('a', encoding='utf-8') as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        noise_filter('Alta qualidade')
        said = 'A alteração foi salva, mas os microfones ainda não a seguem.'
        wait_for(lambda: accessible(said, 'label'), 'saved but not followed yet')
        assert model() == 13 and every() == published, (model(), every())
        captures = [gui.shot('microphone-unpublished')]
    press('Tentar de novo', 'button')
    wait_for(lambda: every()['model'] == 'dpdfnet', 'Try again published High quality')
    noise_filter('Leve')
    wait_for(lambda: model() == 11 and every() == published, 'Light again')
    session.run('pw-metadata', '-n', 'bigsound-devices', '-d', '0', 'microphone')
    print('ok - a microphone change saved but not published is said and published again', flush=True)
    return captures

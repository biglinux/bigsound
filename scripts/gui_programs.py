"""Journeys on Programs: each program's volume and output, and Voice."""
import json
import struct
import sys
import time
import zlib
from pathlib import Path

import gi

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
from gui_atspi import (
    accessible,
    accessibles,
    focused_controls,
    menu_named,
    press,
    pressed,
    scroll_to,
    sensitive,
    switched_on,
    wait_for,
)
from gui_input import Input
from gui_session import APP_ID, SINK, SOURCE, linked_to, told, write_tone


def write_cover(path):
    """A 64x64 PNG, an orange-to-violet diagonal, as an album cover."""
    side = 64
    rows = b''.join(b'\x00' + b''.join(bytes((240 - (x + y), 120, 60 + (x + y))) for x in range(side))
                    for y in range(side))

    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))

    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', side, side, 8, 2, 0, 0, 0))
                     + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))


def programs_page(gui, work):
    """Programs: "Nothing playing" with nothing playing or recording, then a
    card per program, each action the person takes on them, and what it did
    to the private graph. Returns the captures."""
    run, view, shot, start = gui.run, gui.view, gui.shot, gui.session.start

    def objects():
        return json.loads(run(['pw-dump']))

    def node(name, key='node.name'):
        return next(o for o in objects() if o['type'].endswith('Node')
                    and o['info']['props'].get(key) == name)

    def levels(stream):
        return node(stream, 'application.name')['info']['params']['Props'][0]['channelVolumes']

    def target(stream):
        """Where the default metadata tells `stream` to play or record."""
        found = objects()
        stream_id = node(stream, 'application.name')['id']
        for o in found:
            if o['type'].endswith('Metadata') and o['props'].get('metadata.name') == 'default':
                for entry in o.get('metadata') or []:
                    if entry['subject'] == stream_id and entry['key'] == 'target.object':
                        return str(entry['value'])
        return None

    def serial_of(name):
        return str(node(name)['info']['props']['object.serial'])

    def tv():
        """The graphics card's output, in whichever profile it is."""
        return next(o['info']['props']['node.name'] for o in objects() if o['type'].endswith('Node')
                    and o['info']['props'].get('node.name', '').startswith('alsa_output.fake_hdmi'))

    def linked_to(stream, sink):
        found = objects()
        names = {o['id']: o['info']['props'] for o in found if o['type'].endswith('Node')}
        return any(o['type'].endswith('Link')
                   and names.get(o['info']['output-node-id'], {}).get('application.name') == stream
                   and names.get(o['info']['input-node-id'], {}).get('node.name') == sink for o in found)

    def records_from(stream, device):
        found = objects()
        names = {o['id']: o['info']['props'] for o in found if o['type'].endswith('Node')}
        return any(o['type'].endswith('Link')
                   and names.get(o['info']['output-node-id'], {}).get('node.name') == device
                   and names.get(o['info']['input-node-id'], {}).get('application.name') == stream for o in found)

    def system_sounds():
        for o in objects():
            if o['type'].endswith('Metadata') and o['props'].get('metadata.name') == 'route-settings':
                for entry in o.get('metadata') or []:
                    if entry['key'] == 'restore.stream.Output/Audio.media.role:Notification':
                        return entry['value']
        return None

    def choose(button, item):
        press(button, 'toggle button')
        press(item, 'radio menu item')

    def subtitle():
        return accessible('Programas', 'list item').get_description()

    def level(name):
        return accessible(f'Nível do som de {name}', 'level bar').get_description()

    # Nothing plays or records: the empty card, and the alerts' volume kept.
    view('programs-view')
    nothing = 'Os programas aparecem aqui quando tocam ou gravam som, cada um com seu volume e onde ele toca.'
    wait_for(lambda: accessible(nothing, 'label'), 'the empty card')
    wait_for(lambda: subtitle() == 'Nada tocando', 'the programs row with nothing playing')
    assert accessible('Tocando', 'label') is None and accessible('Usando o microfone', 'label') is None, 'a section with no program'
    assert accessible('Volume de Notificações do computador', 'slider'), 'the alerts with nothing playing'
    captures = [shot('programs-empty')]

    # A player whose stream plays from its child, a game with no player and
    # a program recording the microphone. The stream names itself after its
    # binary, so the card takes the player's own name, Rádio.
    player = Path(__file__).with_name('fake-media-player.py')
    cover, calls = work / 'capa.png', work / 'player-calls.log'
    write_cover(cover)
    zero = ['--raw', '--rate', '48000', '--channels', '2', '/dev/zero']
    start([sys.executable, '-I', str(player), str(cover), str(calls), 'pw-cat', '--playback', '-P',
           '{ application.name = "radio" application.process.binary = "radio" media.name = "Rádio ao vivo" }'] + zero,
          'player')
    start(['pw-cat', '--playback', '-P',
           '{ application.name = "Jogo" application.process.binary = "jogo" media.name = "Fase 1" }'] + zero, 'game')
    start(['pw-cat', '--record', '--raw', '-P', '{ application.name = "Gravador" }', '/dev/null'], 'recorder')
    wait_for(lambda: accessible('Volume de Jogo', 'slider') and accessible('Volume de Rádio', 'slider')
             and accessible('Volume de gravação do Gravador', 'slider'), 'program cards')
    assert accessible(nothing, 'label') is None, 'the empty card with programs playing'
    # Recording names its section and marks the recording's card.
    assert accessible('Tocando', 'label') and len(list(accessibles('Usando o microfone', 'label'))) == 2
    # What plays beside the name, and the local cover in place of the icon.
    wait_for(lambda: accessible('Rádio · Faixa de teste — Banda · Álbum de teste', 'label'), 'what the player plays')
    wait_for(lambda: accessible('Capa de Álbum de teste', 'image'), 'the local cover')
    assert accessible('Jogo · Fase 1', 'label'), 'what the game plays'
    # The page widens with the window past the 600 px of a settings page.
    card = accessible('Rádio', 'grouping').get_extents(Atspi.CoordType.WINDOW)
    assert card.width > 640, ('card width', card.width)
    # A recording says what it listens to, never the file it writes.
    wait_for(lambda: accessible('Ouvindo o Microfone interno', 'label'), 'what the recorder listens to')
    assert not any('/dev/null' in (label.get_name() or '') for label in accessibles(None, 'label'))
    assert accessible('Volume desta gravação · Quanto o Gravador ouve de você', 'label'), 'what the recording volume is for'
    wait_for(lambda: subtitle() == '2 tocando · 1 no microfone', 'the programs row counts who plays and who records')
    captures.append(shot('programs'))

    # A card's meter: silence at rest, a tone near full scale, which plays
    # without clipping, and muted.
    wait_for(lambda: level('Jogo') == 'Em silêncio' and level('Notificações do computador') == 'Em silêncio',
             'the meters of what plays nothing')
    tone = work / 'program-tone.wav'
    write_tone(tone)
    # What the person does on a card goes on while another program comes and goes.
    game = accessible('Volume de Jogo', 'slider')
    kept = lambda: game.get_state_set().contains(Atspi.StateType.FOCUSED)
    with Input() as keys:
        for _ in range(60):
            if kept():
                break
            keys.press('Tab')
    assert kept(), 'Tab reaches the game\'s volume'
    bell = start(['pw-cat', '--playback', '-P', '{ application.name = "Sino" }', str(tone)], 'bell')
    wait_for(lambda: level('Sino') == 'Bom nível', 'the tone on its card\'s meter')
    wait_for(lambda: subtitle() == '3 tocando · 1 no microfone', 'the programs row counts the third')
    assert kept(), 'the focus stays on the game as the bell comes'
    press('Mudo de Sino', 'toggle button')
    wait_for(lambda: level('Sino') == 'Mudo', 'a muted program\'s meter')
    bell.terminate()
    bell.wait(timeout=5)
    wait_for(lambda: accessible('Volume de Sino', 'slider') is None and subtitle() == '2 tocando · 1 no microfone',
             'the card gone with its program')

    # A program's volume and mute land on its stream.
    accessible('Volume de Jogo', 'slider').get_value_iface().set_current_value(50)
    wait_for(lambda: all(abs(each - 0.125) < 0.01 for each in levels('Jogo')), 'game at 50%')
    press('Mudo de Jogo', 'toggle button')
    wait_for(lambda: node('Jogo', 'application.name')['info']['params']['Props'][0]['mute'], 'game muted')
    press('Mudo de Jogo', 'toggle button')
    # Computer alerts: the level WirePlumber gives every notification.
    accessible('Volume de Notificações do computador', 'slider').get_value_iface().set_current_value(40)
    wait_for(lambda: (system_sounds() or {}).get('volumes') and all(
        abs(each - 0.064) < 0.01 for each in system_sounds()['volumes']), 'the alerts at 40%')

    # Where a program plays: the device under its row opens where else it
    # can, and its tooltip, the button's description, says it plays there.
    def plays_on(program):
        return accessible(f'Trocar onde {program} toca', 'toggle button').get_description()

    wait_for(lambda: plays_on('Jogo') == 'Tocando em: Alto-falantes', 'the card says where it plays')
    choose('Trocar onde Jogo toca', 'TV ou monitor')
    wait_for(lambda: target('Jogo') == serial_of(tv()) and linked_to('Jogo', tv()), 'game on the TV')
    wait_for(lambda: plays_on('Jogo') == 'Tocando em: TV ou monitor', 'the card names the TV')
    captures.append(shot('programs-route'))
    choose('Trocar onde Jogo toca', 'Sempre o aparelho em uso (agora Alto-falantes)')
    wait_for(lambda: target('Jogo') == '-1' and linked_to('Jogo', SINK), 'game following the device in use')
    wait_for(lambda: plays_on('Jogo') == 'Tocando em: Alto-falantes', 'the device in use named again')

    # Voice on the same line; Turn on every time shows once it is on.
    clearer = 'Voz em Jogo'
    assert accessible(clearer, 'toggle button') and not pressed(clearer, 'toggle button')
    assert accessible('Ligar sempre a Voz no Jogo', 'switch') is None, 'remembering waits for the voice'
    # Volume of each side: one volume per side, on the stream.
    press('Volume de cada lado de Jogo', 'toggle button')
    wait_for(lambda: accessible('Esquerdo: Jogo', 'slider') and accessible('Direito: Jogo', 'slider'), 'a volume per side')
    accessible('Esquerdo: Jogo', 'slider').get_value_iface().set_current_value(20)
    wait_for(lambda: abs(levels('Jogo')[0] - 0.008) < 0.002 and abs(levels('Jogo')[1] - 0.125) < 0.01,
             'the left side at 20%')
    accessible('Esquerdo: Jogo', 'slider').get_value_iface().set_current_value(50)
    wait_for(lambda: all(abs(each - 0.125) < 0.01 for each in levels('Jogo')), 'both sides at 50% again')
    press('Volume de cada lado de Jogo', 'toggle button')
    wait_for(lambda: accessible('Esquerdo: Jogo', 'slider') is None, 'the sides closed')
    programs_tab_order(lambda: levels('radio'))

    # Where a recording records from, and how much it hears.
    choose('Gravar de: Microfone interno', 'O que toca em Alto-falantes (sem as melhorias do BigSound)')
    wait_for(lambda: target('Gravador') == serial_of(SINK) and records_from('Gravador', SINK),
             'recording what the speakers play')
    wait_for(lambda: accessible('Gravando o que toca em Alto-falantes', 'label')
             and accessible('Gravar de: O que toca em Alto-falantes', 'toggle button')
             and accessible('Volume desta gravação · Quanto o Gravador ouve do que toca', 'label'),
             'the recording\'s card follows')
    accessible('Volume de gravação do Gravador', 'slider').get_value_iface().set_current_value(50)
    wait_for(lambda: all(abs(each - 0.125) < 0.01 for each in levels('Gravador')), 'the recording at 50%')
    # Recording what plays is told apart from using the microphone.
    assert subtitle() == '2 tocando · 1 gravando o som', subtitle()
    assert len(list(accessibles('Gravando o som', 'label'))) == 2, 'the card and the section say it'
    captures.append(one_card_per_recorder(gui, objects, choose, subtitle, zero))

    media_player_controls(calls)
    return captures


def one_card_per_recorder(gui, objects, choose, subtitle, zero):
    """A call in a browser plays and records twice from one process, as
    Chrome names it ("Google Chrome input"): one card, named as the call
    plays, that says both inputs and moves both recordings. Returns the
    capture."""
    start = gui.session.start
    call = 'application.name = "Chamada" application.process.id = 424242'
    heard = '{ application.name = "Chamada input" application.process.id = 424242 %s}'
    started = [start(['pw-cat', '--playback', '-P', '{ ' + call + ' }', *zero], 'call'),
               start(['pw-cat', '--record', '--raw', '--target', SOURCE, '-P', heard % '', '/dev/null'],
                     'call-microphone'),
               start(['pw-cat', '--record', '--raw', '--target', SINK, '-P', heard % 'stream.capture.sink = true ',
                      '/dev/null'], 'call-speakers')]

    def recordings():
        """The call's recordings, by node id, with their levels and where
        they record from (oracle: pw-dump)."""
        found = objects()
        names = {o['id']: o['info']['props'] for o in found if o['type'].endswith('Node')}
        sources = {o['info']['input-node-id']: names.get(o['info']['output-node-id'], {}).get('node.name')
                   for o in found if o['type'].endswith('Link')}
        return {o['id']: (o['info']['params']['Props'][0]['channelVolumes'], sources.get(o['id']))
                for o in found if o['type'].endswith('Node')
                and o['info']['props'].get('application.name') == 'Chamada input'}

    def both_recorded(check):
        """Whether the call holds both recordings, each passing `check`, in one reading."""
        found = recordings()
        return len(found) == 2 and all(check(levels, source) for levels, source in found.values())

    wait_for(lambda: both_recorded(lambda _, source: source), 'the call recording the microphone and the speakers')
    # The inputs in the order their recordings started, which the session decides.
    both = [f'Gravando de mais de uma entrada: {first}, {second}' for first, second in
            (('Microfone interno', 'O que toca em Alto-falantes'), ('O que toca em Alto-falantes', 'Microfone interno'))]
    wait_for(lambda: any(accessible(text, 'label') for text in both), 'the call\'s card says both inputs')
    assert len(list(accessibles('Volume de gravação do Chamada', 'slider'))) == 1, 'one card for the call'
    assert accessible('Volume de gravação do Chamada input', 'slider') is None, 'the card named as the call plays'
    # The call uses the microphone; the recorder still records what plays.
    wait_for(lambda: subtitle() == '3 tocando · 1 no microfone · 1 gravando o som',
             'the programs row counts the call once')
    scroll_to(accessible('gravação do Chamada', 'grouping'))
    capture = gui.shot('programs-one-call')
    accessible('Volume de gravação do Chamada', 'slider').get_value_iface().set_current_value(50)
    wait_for(lambda: both_recorded(lambda levels, _: all(abs(each - 0.125) < 0.01 for each in levels)),
             'both recordings at 50%')
    choose('Gravar de: Mais de uma entrada', 'Microfone interno')
    # While the echo canceler holds the microphone, its recorders record
    # the canceler's source.
    heard = (SOURCE, 'echo-cancel-source')
    wait_for(lambda: both_recorded(lambda _, source: source in heard), 'both on the microphone')
    wait_for(lambda: accessible('Ouvindo o Microfone interno', 'label')
             and accessible('Gravar de: Microfone interno', 'toggle button'), 'the card names the one input')
    for process in started:
        process.terminate()
        process.wait(timeout=5)
    wait_for(lambda: subtitle() == '2 tocando · 1 gravando o som', 'the call\'s card gone with it')
    return capture


def programs_tab_order(radio_levels):
    """From where Jogo plays, Tab reaches every control under it in the
    order they show, and the arrows move the volume it stops on: Rádio's,
    read with `radio_levels`."""
    order = ['Voz em Jogo', 'Volume de cada lado de Jogo', 'Mudo de Rádio', 'Volume de Rádio',
             'Volume de Rádio, em porcentagem', 'Trocar onde Rádio toca', 'Pausar Rádio', 'Próxima faixa em Rádio',
             'Voz em Rádio', 'Volume de cada lado de Rádio',
             'Mudo de Notificações do computador', 'Volume de Notificações do computador',
             'Volume de Notificações do computador, em porcentagem', 'Abrir: Notificações do computador',
             'Gravar de: Microfone interno', 'Mudo de gravação do Gravador', 'Volume de gravação do Gravador',
             'Volume de gravação do Gravador, em porcentagem', 'Volume de cada lado de gravação do Gravador']
    reached = []
    with Input() as keys:
        press('Trocar onde Jogo toca', 'toggle button')
        wait_for(lambda: accessible('TV ou monitor', 'radio menu item'), 'the list of outputs')
        keys.press('Escape')
        wait_for(lambda: accessible('TV ou monitor', 'radio menu item') is None, 'the list closed')
        for _ in range(len(order) + 2):
            reached += [name for _, name in focused_controls(keys, 1)]
            if reached[-1:] == ['Volume de Rádio']:
                keys.press('Right')
                wait_for(lambda: all(abs(each - 1.01 ** 3) < 0.005 for each in radio_levels()), 'Right raises the volume')
                keys.press('Left')
                wait_for(lambda: all(abs(each - 1) < 0.005 for each in radio_levels()), 'Left lowers it back')
    print(f'ok - Tab reached on Programs: {reached}', flush=True)
    assert [name for name in reached if name in order] == order, reached


def media_player_controls(calls):
    """MPRIS on Rádio's card: the next track, whose cover is on the web
    and is not fetched, and back; then pausing the player. `calls` is the
    fake player's log of the methods called."""
    wait_for(lambda: accessible('Pausar Rádio', 'button'), 'the player matched to its stream')
    assert not accessible('Faixa anterior em Rádio', 'button').get_state_set().contains(Atspi.StateType.SENSITIVE)
    press('Próxima faixa em Rádio', 'button')
    wait_for(lambda: accessible('Rádio · Segunda faixa — Banda · Ao vivo', 'label'), 'the next track')
    assert calls.read_text(encoding='utf-8').split() == ['Next']
    wait_for(lambda: accessible('Capa de Álbum de teste', 'image') is None, 'the icon for a web cover')
    assert accessible('Capa de Ao vivo', 'image') is None
    press('Faixa anterior em Rádio', 'button')
    wait_for(lambda: accessible('Capa de Álbum de teste', 'image'), 'the local cover again')
    press('Pausar Rádio', 'button')
    wait_for(lambda: accessible('Reproduzir Rádio', 'button'), 'the player paused')
    wait_for(lambda: accessible('Rádio · Faixa de teste — Banda · Álbum de teste · Pausado', 'label'),
             'paused beside the name')
    assert calls.read_text(encoding='utf-8').split() == ['Next', 'Previous', 'PlayPause']


def filter_loaded(session):
    """Whether processing.lua tells the Voice filter loaded, and its sink is in the graph."""
    return ((told(session, 'bigsound', 'cleaning') or {}).get('loaded') is True
            and 'output-biglinux' in {o['info']['props'].get('node.name') for o in session.node_objects()})


def game_serial(run):
    return next(str(o['info']['props']['object.serial']) for o in json.loads(run(['pw-dump']))
                if o['type'].endswith('Node') and o.get('info')
                and o['info']['props'].get('application.name') == 'Jogo')


def voice_on_program(gui, work):
    """Voice on the card of the game: the game through the
    voice filter, the filter's settings in their card, the program
    remembered and forgotten, and the voice turned off, on and off again.
    The oracles are what processing.lua tells, pw-dump's metadata and links,
    and the files."""
    run, shot, session = gui.run, gui.shot, gui.session
    programs = work / 'config/bigsound/voice-programs.json'
    # The microphone app's request for the filter, as each start of
    # WirePlumber publishes it.
    gui.cli('sync')
    highlight, always = 'Voz em Jogo', 'Ligar sempre a Voz no Jogo'
    settings = 'Configurações da Voz nos programas'
    # The filter's settings show only while a program has its voice clearer.
    assert accessible(settings, 'grouping') is None, 'the filter settings with no voice clearer'
    wait_for(lambda: sensitive(highlight, 'toggle button'), 'Voice offered')
    press(highlight, 'toggle button')
    wait_for(lambda: linked_to(run, 'Jogo', 'output-biglinux'), 'the game in the voice filter')
    stream = f'voice.stream.{game_serial(run)}'
    wait_for(lambda: gui.session.voice_entries('bigsound') == {stream: '1'}, 'the window\'s choice for the game')
    wait_for(lambda: filter_loaded(session), 'the filter loaded for the game')
    wait_for(lambda: pressed(highlight, 'toggle button') and sensitive(always, 'switch'),
             'Turn on every time in this program offered')
    # Where it plays waits while the filter plays the game, and the card says why.
    wait_for(lambda: accessible('Com a Voz ligada, toca na saída em uso', 'label'), 'why the place waits')
    assert not sensitive('Trocar onde Jogo toca', 'toggle button'), 'the place with the voice clearer'
    wait_for(lambda: accessible(settings, 'grouping'), 'the filter settings')
    assert accessible('Juntar os dois lados no filtro', 'switch'), 'the filter in mono, in plain words'
    assert accessible('Reduz ruído e sons de fundo em Jogo', 'label'), 'the programs the filter cleans'
    assert accessible('Intensidade da Voz nos programas', 'slider'), 'the intensity of the filter'
    press('Alta qualidade', 'radio button')
    wait_for(lambda: (told(session, 'bigsound-devices', 'voice-filter') or {}).get('model') == 'dpdfnet',
             'the filter at High quality')
    # What the microphone app publishes comes back to the page.
    wait_for(lambda: accessible('Alta qualidade', 'radio button').get_state_set().contains(Atspi.StateType.CHECKED),
             'High quality shown')
    scroll_to(accessible(settings, 'grouping'))
    captures = [shot('programs-voice')]

    # Remembered: saved, in the mirror for voice-cleanup.lua; forgotten: gone
    # from both, the filter kept for the game's own choice.
    press(always, 'switch')
    wait_for(lambda: json.loads(programs.read_text())['programs'] == ['jogo']
             and gui.session.voice_entries('bigsound-devices') == {'voice.program.jogo': '1'}, 'the game remembered')
    wait_for(lambda: switched_on(always), 'Turn on every time in this program on')
    press(always, 'switch')
    wait_for(lambda: json.loads(programs.read_text())['programs'] == []
             and gui.session.voice_entries('bigsound-devices') == {}, 'the game forgotten')
    assert filter_loaded(session) and linked_to(run, 'Jogo', 'output-biglinux')

    # Voice off: nothing wants the filter, and WirePlumber unloads it.
    press(highlight, 'toggle button')
    wait_for(lambda: not pressed(highlight, 'toggle button'), 'Voice off')
    wait_for(lambda: not filter_loaded(session)
             and gui.session.voice_entries('bigsound') == {stream: '0'}, 'the filter unloaded with Voice off')
    wait_for(lambda: accessible(settings, 'grouping') is None and accessible(always, 'switch') is None,
             'the settings and Turn on every time in this program gone')
    press(highlight, 'toggle button')
    wait_for(lambda: pressed(highlight, 'toggle button'), 'Voice back on')
    wait_for(lambda: filter_loaded(session) and linked_to(run, 'Jogo', 'output-biglinux'), 'Voice back on')
    press(highlight, 'toggle button')
    wait_for(lambda: not linked_to(run, 'Jogo', 'output-biglinux'), 'the game out of the filter')
    press(highlight, 'toggle button')
    wait_for(lambda: linked_to(run, 'Jogo', 'output-biglinux'), 'the game in the filter, to close the window with')
    return captures


def voice_on_leaving(gui, work, app):
    """The window closed normally removes its choices and its equalizer's
    tap, and WirePlumber
    unloads the filter; a window killed leaves its choice until the game's stream ends,
    when voice-cleanup.lua drops it. The new window starts with --input, as
    the microphone applet starts it, and opens on Speak."""
    run = gui.run
    # The equalizer asks the output for what it plays; closed on that page,
    # the window takes the request back.
    gui.view('equalizer-view')
    wait_for(lambda: 'tap' in gui.session.metadata('bigsound'), 'the equalizer asks for what plays')
    press('Fechar', 'button')
    app.wait(timeout=30)
    wait_for(lambda: gui.session.voice_entries('bigsound') == {} and not filter_loaded(gui.session)
             and not linked_to(run, 'Jogo', 'output-biglinux'), 'the window closed: its choice and the filter gone')
    assert 'tap' not in gui.session.metadata('bigsound'), 'the window closed on the equalizer left its tap'
    print('ok - the window closed removes its choice per stream, its tap, and the filter unloads', flush=True)

    killed = gui.session.start([str(gui.session.target / 'bigsound-app'), '--input'], 'app-killed')
    wait_for(lambda: menu_named('Reduzir eco do ambiente'), 'the new window on Speak')
    print('ok - bigsound-app --input opens the window on Speak', flush=True)
    # The views act once the window has read the state: ask until Programs shows.
    wait_for(lambda: run(['gapplication', 'action', APP_ID, 'programs-view']) == ''
             and accessible('Voz em Jogo', 'toggle button'), 'Programs in the window again')
    wait_for(lambda: sensitive('Voz em Jogo', 'toggle button'), 'Voice offered again')
    press('Voz em Jogo', 'toggle button')
    stream = f'voice.stream.{game_serial(run)}'
    wait_for(lambda: gui.session.voice_entries('bigsound') == {stream: '1'}, 'the new window\'s choice')
    killed.kill()
    killed.wait(timeout=5)
    time.sleep(1)
    assert gui.session.voice_entries('bigsound') == {stream: '1'}, 'a killed window leaves its choice'
    game = next(p for p in gui.session.children if 'application.name = "Jogo"' in ' '.join(p.args))
    game.terminate()
    game.wait(timeout=5)
    wait_for(lambda: gui.session.voice_entries('bigsound') == {}, 'the game ended: its choice dropped')
    print('ok - a killed window leaves its choice until the stream ends, then voice-cleanup.lua drops it',
          flush=True)

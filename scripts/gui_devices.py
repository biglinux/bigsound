"""Journeys on Devices and the pages of the outputs and the microphones."""
import json
import signal
import time
from pathlib import Path

import gi

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
from gui_atspi import accessible, accessibles, click, focused_controls, press, scroll_to, wait_for
from gui_input import Input
from gui_session import APP_ID, BIG_BLUETOOTH_OPENED, BLUETOOTH_OPENED, BLUETOOTH_SETTINGS, HDMI, SINK

HDMI_SURROUND = 'alsa_output.fake_hdmi.hdmi-surround'


def mixer_pages(run, view, shot):
    """Sound outputs, Microphones and Devices: each action the person takes, and
    what it did to the private graph."""
    def objects():
        return json.loads(run(['pw-dump']))

    def card(description):
        return next(o for o in objects() if o['type'].endswith('Device')
                    and o['info']['props'].get('device.description') == description)

    def route(description, socket):
        routes = card(description)['info']['params'].get('Route', [])
        return next(r['props'] for r in routes if r['name'] == socket)

    def tone():
        found = objects()
        names = {o['id']: o['info']['props'].get('node.name') for o in found if o['type'].endswith('Node')}
        channels = {o['id']: o['info']['props'].get('audio.channel') for o in found if o['type'].endswith('Port')}
        return {(channels.get(o['info']['input-port-id']), names.get(o['info']['input-node-id']))
                for o in found if o['type'].endswith('Link') and names.get(o['info']['output-node-id']) == 'bigsound.test-tone'}

    tv = 'TU116 High Definition Audio Controller'
    # WirePlumber restores a socket's level when the socket comes up; a write
    # before that would be undone by it.
    wait_for(lambda: route(tv, 'hdmi-output-0')['channelVolumes'] != [0.4, 0.4], 'sockets restored')
    captures = []
    view('output-view')
    captures.append(shot('output'))
    # The radio follows the device in use. GTK gives a radio no accessible
    # action, so choosing one is checked with the pointer, by hand.
    def checked(name):
        return accessible(name, 'radio button').get_state_set().contains(Atspi.StateType.CHECKED)

    run(['pactl', 'set-default-sink', HDMI])
    wait_for(lambda: checked('Usar TV ou monitor') and not checked('Usar Alto-falantes'), 'TV in use')
    run(['pactl', 'set-default-sink', SINK])
    wait_for(lambda: checked('Usar Alto-falantes'), 'speakers in use')
    # The volume and the mute land on the card's socket.
    accessible('Volume de TV ou monitor', 'slider').get_value_iface().set_current_value(120)
    wait_for(lambda: all(abs(level - 1.2 ** 3) < 0.01 for level in route(tv, 'hdmi-output-0')['channelVolumes']), 'TV at 120%')
    wait_for(lambda: accessible('Acima de 100%, o som pode distorcer.', 'label'), 'the note above 100%')
    # The protection plays in the graph of the output in use alone.
    assert accessible('Proteção contra estouro', 'button') is None, 'the way to a protection the TV does not play'
    speakers = accessible('Volume de Alto-falantes', 'slider').get_value_iface()
    speakers.set_current_value(120)
    wait_for(lambda: accessible('Proteção contra estouro', 'button'), 'the way to the protection of the output in use')
    speakers.set_current_value(40)
    press('Mudo de TV ou monitor', 'toggle button')
    wait_for(lambda: route(tv, 'hdmi-output-0')['mute'], 'TV muted')
    press('Mudo de TV ou monitor', 'toggle button')
    wait_for(lambda: not route(tv, 'hdmi-output-0')['mute'], 'TV unmuted')
    accessible('Volume de TV ou monitor', 'slider').get_value_iface().set_current_value(100)
    # More settings: the volume of each side, first, the formats the receiver
    # decodes and the extra delay. The strip keeps one button.
    each_side = 'Volume de cada lado de TV ou monitor'
    assert accessible(each_side, 'switch') is None, 'each side shows before More settings'
    press('Mais configurações de TV ou monitor', 'toggle button')
    wait_for(lambda: accessible(each_side, 'switch'), 'each side in More settings')
    assert accessible('Volume de cada lado', 'list item'), 'the section named by the channels'
    assert accessible(each_side, 'toggle button', showing=False) is None, 'a channels tool on the strip'
    # A check box has no accessible action either: the receiver's formats are
    # set from outside and read back.
    run(['pw-cli', 'set-param', str(card(tv)['id']), 'Route',
         '{ index: 0, device: 0, props: { iec958Codecs: [ PCM AC3 DTS ] }, save: true }'])
    wait_for(lambda: accessible('DTS', 'check box').get_state_set().contains(Atspi.StateType.CHECKED), 'DTS shown')
    # The delay says what it is for in words, not in a tooltip.
    assert accessible('Atrasa ou adianta o som para acompanhar a imagem', 'label')
    for delay in (10_000_000, 20_000_000):
        press('Aumentar o atraso', 'button')
        wait_for(lambda delay=delay: route(tv, 'hdmi-output-0')['latencyOffsetNsec'] == delay, 'delay of 10 ms more')
    captures.append(shot('output-more'))
    press('Mais configurações de TV ou monitor', 'toggle button')

    # Another program puts the receiver in 5.1; its link in Devices
    # opens More settings and the six channels, and each channel plays a tone.
    tv_card = card(tv)['id']
    run(['pw-cli', 'set-param', str(tv_card), 'Profile', '{ index: 2 }'])
    wait_for(lambda: any(o['type'].endswith('Node') and o['info']['props'].get('node.name') == HDMI_SURROUND
                         for o in objects()), '5.1 output')
    view('cards-view')
    wait_for(lambda: accessible('Modo de TV ou monitor: Surround 5.1', 'combo box'), '5.1 mode shown')
    captures.append(shot('cards'))
    press('Formatos do aparelho e teste das caixas', 'button')
    wait_for(lambda: accessible('Volume de cada caixa de TV ou monitor', 'switch').get_state_set()
             .contains(Atspi.StateType.CHECKED), 'channels split')
    assert accessible('Usar esta saída', 'button'), 'the page of the TV, which is not in use'
    press('Testar Traseiro esquerdo de TV ou monitor', 'button')
    wait_for(lambda: tone() == {('RL', HDMI_SURROUND)}, 'tone on the rear left only')
    captures.append(shot('output-test'))
    wait_for(lambda: not tone(), 'tone over')
    return captures


def settings_and_input(run, view, shot):
    """Devices' settings of WirePlumber, written to WirePlumber's own, and
    Microphones."""
    def setting(key):
        for o in json.loads(run(['pw-dump'])):
            if o['type'].endswith('Metadata') and o['props'].get('metadata.name') == 'sm-settings':
                for entry in o.get('metadata') or []:
                    if entry['key'] == key:
                        return entry['value']
        return None

    view('cards-view')
    assert accessible('Os dois lados tocam o mesmo som; útil para quem ouve de um ouvido só', 'label')
    # Modes named by what they are for; the technical name stays in the list.
    for profile in ('Modo de Áudio interno: Som e microfone',
                    'Modo de Fone Bluetooth: Só para ouvir'):
        wait_for(lambda profile=profile: accessible(profile, 'combo box'), profile)
    for key, name in [('node.features.audio.mono', 'Todas as saídas em mono'),
                      ('bluetooth.autoswitch-to-headset-profile', 'Ligar o microfone do fone automaticamente')]:
        before = setting(key)
        press(name, 'switch')
        wait_for(lambda key=key, before=before: setting(key) is (not before), name)
        press(name, 'switch')
        wait_for(lambda key=key, before=before: setting(key) is before, name + ' back')

    # Microphones. What each output plays sits in a collapsed expander, which
    # offers a screen reader no action; its strips are checked by hand.
    view('microphones-view')
    wait_for(lambda: accessible('Usar Microfone interno', 'radio button'), 'microphone strip')
    # A recorder of the speakers hears them before BigSound processes them.
    # Under the microphones, below the window's first view.
    outputs = wait_for(lambda: accessible('O som que toca, para gravação', 'label'), 'what the outputs play')
    scroll_to(outputs)
    click(outputs)
    wait_for(lambda: accessible('Alto-falantes · sem as melhorias do BigSound', 'label'),
             'the speakers recorded without the adjustments')
    return [shot('input')]


def devices_tab_order():
    """From the mode of the first card, Tab reaches every control of
    Devices: the cards in reading order, though their heights differ, a
    card's mode before what is under it, Connect Bluetooth headphones…
    after the cards and All outputs in mono last."""
    def top_left(node):
        box = node.get_extents(Atspi.CoordType.WINDOW)
        return box.y, box.x

    modes = [node for node in accessibles(None, 'toggle button') if node.get_name().startswith('Modo de ')]
    reading = [node.get_name() for node in sorted(modes, key=top_left)]
    first = reading[0]
    with Input() as keys:
        # A list closed with Escape leaves the focus on its button.
        press(first, 'toggle button')
        wait_for(lambda: accessible('Desligado', 'list item'), 'the list of modes')
        keys.press('Escape')
        wait_for(lambda: accessible('Desligado', 'list item') is None, 'the list closed')
        reached = [first] + [name for _, name in focused_controls(keys, 7)]
    print(f'ok - Tab reached on Devices: {reached}', flush=True)

    def place(control):
        found = [index for index, name in enumerate(reached) if name.startswith(control)]
        assert found, (control, reached)
        return found[0]

    assert [name for name in reached if name.startswith('Modo de ')] == reading, (reading, reached)
    assert (place('Modo de Fone Bluetooth') < place('Qualidade do som sem fio de Fone Bluetooth')
            < place('Ligar o microfone do fone automaticamente')), reached
    assert place('Modo de TV ou monitor') < place('Formatos do aparelho e teste das caixas'), reached
    last = max(place('Modo de Áudio interno'), place('Ligar o microfone do fone automaticamente'),
               place('Formatos do aparelho e teste das caixas'))
    assert last < place('Conectar um fone Bluetooth…') < place('Todas as saídas em mono'), reached


def missing_device(gui):
    """Didn't find your device? in Speak's device menu opens Devices with a
    note in view that names the Bluetooth headphones, whose Listening only
    gives no microphone, and the mode that gives one, the focus on that
    card's mode; the note is gone once the person leaves Devices. Returns
    the capture."""
    gui.view('input-view')
    press('Escolher outro microfone', 'toggle button')
    press('Não achou seu aparelho?', 'button')
    detail = ('Em “Fone Bluetooth”, escolha “Ouvir e falar” em Modo deste aparelho. '
              'A música toca um pouco pior; para voltar, escolha “Só para ouvir”.')
    note = wait_for(lambda: accessible(detail, 'label'), 'the card and the mode to choose, named')
    assert accessible('Dispositivos', 'list item').get_state_set().contains(Atspi.StateType.SELECTED), 'Devices open'
    def focused():
        return next((node for role in ('combo box', 'toggle button', 'button') for node in accessibles(None, role)
                     if node.get_state_set().contains(Atspi.StateType.FOCUSED)), None)

    def on_mode():
        # A dropdown hands the focus to its button: the mode or the button in it.
        node = focused()
        names = [node.get_name(), node.get_parent().get_name()] if node else []
        return any(name.startswith('Modo de Fone Bluetooth') for name in names)

    wait_for(on_mode, 'the focus on the headphones\' mode')
    # The focus scrolls the cards; the note stays above them.
    frame = next(accessibles(None, 'frame')).get_extents(Atspi.CoordType.WINDOW)
    box = note.get_extents(Atspi.CoordType.WINDOW)
    assert box.y >= 0 and box.y + box.height <= frame.height, ('the note out of view', box.y, frame.height)
    captures = [gui.shot('devices-missing-microphone')]
    gui.view('listen-view')
    gui.view('cards-view')
    assert accessible('Procurando um microfone?', 'label', showing=False) is None, 'the note left behind'
    return captures


def devices_page(gui):
    """Devices: a card per sound card, counted in the sidebar, each
    named with its model. The headphones' modes read by what they are for
    and what they cost, and one chosen from the list changes the card's
    profile (oracle: pw-dump). The receiver's 5.1, which fake-card's SIGUSR1
    makes unavailable, warns inside its card while it is the mode in use.
    The last card starts the Bluetooth launcher `prepare` installed.
    Returns the captures."""
    run, session = gui.run, gui.session

    def device(description):
        return next(o for o in json.loads(run(['pw-dump'])) if o['type'].endswith('Device')
                    and o['info']['props'].get('device.description') == description)

    def profile(description):
        return device(description)['info']['params']['Profile'][0]['index']

    def choose(shown, mode):
        """Open the headphones' list of modes, which shows `shown`, and
        pick `mode` with the pointer: the action a list item offers a
        screen reader chooses nothing."""
        press(f'Modo de Fone Bluetooth: {shown}', 'toggle button')
        item = wait_for(lambda: accessible(mode, 'list item'), mode)
        time.sleep(.5)
        click(item)

    gui.view('cards-view')
    assert accessible('Dispositivos', 'list item').get_description() == '3 conectados'
    for name, model in [('Áudio interno', 'Realtek ALC257'), ('Fone Bluetooth', 'WH-1000XM4'),
                        ('TV ou monitor', 'AVR-X1700H · HDMI / DisplayPort')]:
        wait_for(lambda name=name, model=model: accessible(name, 'grouping').get_description() == model, name)
    assert all(accessible(caption, 'label') for caption in ('Modo deste aparelho', 'Qualidade do som sem fio (codec)'))

    headphones = 'WH-1000XM4'
    wait_for(lambda: profile(headphones) == 1 and accessible('Som melhor; o microfone do fone fica desligado', 'label'),
             'what Listening only gives')
    choose('Só para ouvir', 'Ouvir e falar')
    wait_for(lambda: profile(headphones) == 2, 'Listening and speaking chosen from the list')
    wait_for(lambda: accessible('Modo de Fone Bluetooth: Ouvir e falar', 'combo box')
             and accessible('Para chamadas; o som perde qualidade', 'label'),
             'what Listening and speaking costs')
    assert accessible('Som melhor; o microfone do fone fica desligado', 'label') is None, 'the line of the other mode'
    captures = [gui.shot('devices-speaking')]
    choose('Ouvir e falar', 'Só para ouvir')
    wait_for(lambda: profile(headphones) == 1 and accessible('Modo de Fone Bluetooth: Só para ouvir', 'combo box'),
             'Listening only chosen from the list')
    # One Bluetooth card: the switch's line names no other.
    assert accessible('Quando um programa pedir. A música perde qualidade enquanto ele grava.', 'label')
    devices_tab_order()

    tv = 'TU116 High Definition Audio Controller'
    before = profile(tv)
    receiver = next(child for child in session.children if child.args[1:] == ['hdmi'] and child.poll() is None)
    warning = 'Este modo não está disponível agora. Ligue a TV ou o receiver e confira o cabo HDMI.'
    assert accessible(warning, 'label') is None, 'the warning over a mode the card can use'

    def settled():
        """The receiver's profile at rest: WirePlumber may choose another
        when the list of profiles changes."""
        first = profile(tv)
        time.sleep(1)
        return profile(tv) == first

    receiver.send_signal(signal.SIGUSR1)
    wait_for(settled, 'the receiver\'s profile at rest with its 5.1 unavailable')
    run(['pw-cli', 'set-param', str(device(tv)['id']), 'Profile', '{ index: 2 }'])
    wait_for(lambda: accessible('Modo de TV ou monitor: Surround 5.1 (indisponível)', 'combo box')
             and accessible(warning, 'label'), 'the unavailable mode warned')
    captures.append(gui.shot('devices-unavailable'))
    receiver.send_signal(signal.SIGUSR1)
    wait_for(lambda: accessible(warning, 'label') is None, 'the warning gone with the mode available again')
    assert not any('(indisponível)' in node.get_name() for node in accessibles(None, 'combo box'))
    wait_for(settled, 'the receiver\'s profile at rest with its 5.1 back')
    run(['pw-cli', 'set-param', str(device(tv)['id']), 'Profile', f'{{ index: {before} }}'])
    wait_for(lambda: profile(tv) == before and settled(), 'the receiver as it was')

    # No card gives a microphone: the internal card, which only plays, says
    # a call would not hear the person and offers its mode with one.
    missing = 'Este modo não tem microfone: sua voz não chega às chamadas.'
    internal = 'Áudio interno'
    run(['pw-cli', 'set-param', str(device(internal)['id']), 'Profile', '{ index: 2 }'])
    wait_for(lambda: accessible('Modo de Áudio interno: Só som, sem microfone', 'combo box')
             and accessible(missing, 'label'), 'the missing microphone said')
    captures.append(gui.shot('devices-no-microphone'))
    assert accessible('Usar Ouvir e falar', 'button') is None, 'the headset offers its microphone too'
    press('Usar o modo Som e microfone', 'button')
    wait_for(lambda: profile(internal) == 1 and accessible(missing, 'label') is None,
             'the mode with the microphone chosen')

    connect = wait_for(lambda: accessible('Conectar um fone Bluetooth…', 'button'), 'the Bluetooth card')
    assert connect.get_description() == 'Abre o Bluetooth do sistema', connect.get_description()
    press('Conectar um fone Bluetooth…', 'button')
    wait_for(lambda: (session.tmp / BLUETOOTH_OPENED).exists(), 'the Bluetooth settings started')
    print('ok - Devices: the modes of the headphones, the unavailable mode and the Bluetooth settings',
          flush=True)
    return captures


def devices_empty(gui, work):
    """No sound card left: "None connected" in the sidebar and the card
    "No sound device", with its Bluetooth button only where a
    launcher is installed. The second window finds none: the session's own
    is removed, and its system data directory is /usr/share without
    `applications`. The last runs in BigDesktop, whose settings it opens, and
    wears their side."""
    session = gui.session
    for card in [child for child in session.children
                 if child.args[0].endswith('fake-card') and child.poll() is None]:
        card.terminate()
        card.wait(timeout=5)

    def window(env, shot, look=None):
        """A window on Devices, captured as `shot`; returns whether the empty
        card offers Bluetooth, the window closed again after `look`."""
        app = session.start([str(session.target / 'bigsound-app')], 'app-empty', env)
        wait_for(lambda: gui.run(['gapplication', 'action', APP_ID, 'cards-view']) == ''
                 and accessible('Nenhum aparelho de som', 'label'), 'the empty card')
        assert accessible('Dispositivos', 'list item').get_description() == 'Nenhum conectado'
        assert accessible('O computador não encontrou placa de som, caixa nem fone. '
                          'Conecte caixas, fones ou um fone Bluetooth.', 'label')
        gui.shot(shot)
        offered = accessible('Conectar um fone Bluetooth…', 'button') is not None
        if look:
            look()
        press('Fechar', 'button')
        app.wait(timeout=30)
        return offered

    def on_big_desktop():
        assert accessible('Som', 'heading'), "the side of the desktop's settings"
        press('Conectar um fone Bluetooth…', 'button')
        wait_for(lambda: (work / BIG_BLUETOOTH_OPENED).exists(), "BigDesktop's Bluetooth settings started")

    assert window(None, 'devices-empty'), 'the Bluetooth button with a launcher installed'
    (work / 'data/applications' / BLUETOOTH_SETTINGS).unlink()
    shared = work / 'share'
    shared.mkdir()
    for entry in Path('/usr/share').iterdir():
        if entry.name != 'applications':
            (shared / entry.name).symlink_to(entry)
    bare = dict(session.env, XDG_DATA_DIRS=str(shared))
    assert not window(bare, 'devices-empty-no-bluetooth'), 'the Bluetooth button without a launcher'
    assert window(dict(bare, XDG_CURRENT_DESKTOP='big-compositor:big'), 'devices-empty-big-desktop', on_big_desktop)
    text = (work / 'app-empty.log').read_text(errors='replace')
    assert not any(level in text for level in ('CRITICAL', 'ERROR', 'Gtk-WARNING', 'Adwaita-WARNING')), text[-1000:]
    print('ok - no sound card: the empty card, with Bluetooth only where a launcher is installed, '
          "BigDesktop's own there", flush=True)


def device_format(run, view):
    """More settings of the speakers, which the programs play on, reads the
    format the private session runs them at, as pw-dump has it."""
    def shown():
        node = next(o for o in json.loads(run(['pw-dump'])) if o['type'].endswith('Node')
                    and o['info']['props'].get('node.name') == SINK)
        found = (node['info']['params'].get('Format') or [None])[0]
        if not found:
            return 'nenhum, nada tocando'
        channels = found['channels']
        parts = [f"{channels} {'canal' if channels == 1 else 'canais'}"]
        if found.get('rate'):
            parts.append(f"{found['rate'] / 1000:.3f}".rstrip('0').rstrip('.').replace('.', ',') + ' kHz')
        return ', '.join([*parts, found['format']])

    def matched():
        text = shown()
        return text if accessible(f'Formato em uso em Alto-falantes: {text}', 'label') else None

    view('output-view')
    press('Mais configurações de Alto-falantes', 'toggle button')
    expected = wait_for(matched, "the speakers' format")
    assert expected != 'nenhum, nada tocando', 'the speakers play, so they run at a format'
    press('Mais configurações de Alto-falantes', 'toggle button')

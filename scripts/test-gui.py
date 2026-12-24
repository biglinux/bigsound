#!/usr/bin/env python3
"""Capture the real GTK pages with a private PipeWire session.

Runs inside a hidden Wayland session at least 1200x1000 logical pixels, with
a private compositor, session bus and accessibility bus; docs/VALIDATION.md
(Native high-resolution GUI captures) says how to start one. The harness
adds test-routing.py's private audio session and XDG directories, so nothing
reaches the person's display or audio. The window does everything itself,
Voice included: no BigSound program runs beside it.
"""
import argparse
import fcntl
import hashlib
import json
import math
import os
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import time
import wave
import zlib
from pathlib import Path

import gi

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
from gui_atspi import (
    accessible,
    accessibles,
    actionable,
    click,
    drag,
    eis_input,
    press,
    pressed,
    routing,
    sensitive,
    unnamed_controls,
    wait_for,
)
from gui_atspi import center as on_screen
from gui_help import answer_alert, help_dialogs
from gui_service_states import service_states

APP_ID = 'com.bigcommunity.BigSound'
SINK = 'alsa_output.fake_internal.analog-stereo'
SOURCE = 'alsa_input.fake_internal.analog-stereo'
HDMI = 'alsa_output.fake_hdmi.hdmi-stereo'
BLUETOOTH = 'bluez_output.fake_bluetooth.1'
TONE = 'alsa_input.fake_tone'
# The executable of the `jamesdsp` package, which the window offers to remove.
JAMESDSP = '/usr/bin/jamesdsp'


HDMI_SURROUND = 'alsa_output.fake_hdmi.hdmi-surround'
# The desktop entry of Plasma's Bluetooth settings, which the session installs as a
# launcher that leaves this file.
BLUETOOTH_SETTINGS = 'kcm_bluetooth.desktop'
BLUETOOTH_OPENED = 'bluetooth-opened'
# What BigDesktop offers in its session alone.
BIG_BLUETOOTH_SETTINGS = 'br.com.biglinux.BigShell.Bluetooth.desktop'
BIG_BLUETOOTH_OPENED = 'big-bluetooth-opened'


def write_cover(path):
    """A 64x64 PNG, an orange-to-violet diagonal, as an album cover."""
    side = 64
    rows = b''.join(b'\x00' + b''.join(bytes((240 - (x + y), 120, 60 + (x + y))) for x in range(side))
                    for y in range(side))

    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))

    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', side, side, 8, 2, 0, 0, 0))
                     + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))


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

    with eis_input().Keyboard() as keys:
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
    with eis_input().Keyboard() as keys:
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


def switched_on(name):
    node = accessible(name, 'switch')
    return node is not None and node.get_state_set().contains(Atspi.StateType.CHECKED)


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
    with eis_input().Keyboard() as keys:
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

    # Clearer voice on the same line; Turn on every time shows once it is on.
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
    with eis_input().Keyboard() as keys:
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


def filter_loaded(session):
    """Whether processing.lua tells the Voice filter loaded, and its sink is in the graph."""
    return ((told(session, 'bigsound', 'cleaning') or {}).get('loaded') is True
            and 'output-biglinux' in {o['info']['props'].get('node.name') for o in session.node_objects()})


def game_serial(run):
    return next(str(o['info']['props']['object.serial']) for o in json.loads(run(['pw-dump']))
                if o['type'].endswith('Node') and o.get('info')
                and o['info']['props'].get('application.name') == 'Jogo')


def voice_on_program(gui, work):
    """Clearer voice on the card of the game: the game through the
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
    wait_for(lambda: sensitive(highlight, 'toggle button'), 'Clearer voice offered')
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


def focused_controls(keys, steps, hold=None):
    """The role and name of each control Tab, with `hold` held, reaches in `steps` presses."""
    reached = []
    for _ in range(steps):
        keys.press('Tab', hold=hold)
        node = next((node for role in ('switch', 'slider', 'toggle button', 'radio button', 'button', 'text', 'list item',
                                                 'combo box')
                     for node in accessibles(None, role)
                     if node.get_state_set().contains(Atspi.StateType.FOCUSED)), None)
        if node is not None:
            reached.append((node.get_role_name(), node.get_name()))
    return reached


def topmost(name, role, showing=True):
    """The element named `name` with `role` highest on the page, on screen
    unless `showing` is false: a microphone's ⌄ comes above the filters of
    every microphone, whose controls have the same names."""
    return min(accessibles(name, role, showing), key=lambda node: node.get_extents(Atspi.CoordType.WINDOW).y,
               default=None)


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

    with eis_input().Keyboard() as keys:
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
    filter, it says only the voice counts, then that the volume is set while
    it learns the timbre of the voice. Finish now keeps the volume without
    the timbre; a whole pass names the file that keeps it. The ⌄ shows the
    microphone adjusted. Returns the captures."""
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
    assert followed('Segue a voz mais próxima do microfone e ignora as mais baixas'), \
        'the automatic volume without a pass'
    assert switched_on(AUTOMATIC), 'the automatic volume on from the start'
    press('Ajustar o volume de Microfone interno', 'button')
    wait_for(lambda: accessible('Ajuste o volume para sua voz', 'label'), 'the dialog prepared')
    assert any(VOICE_FILE in (label.get_name() or '') and 'não é enviado para nenhum lugar' in label.get_name()
               for label in accessibles(None, 'label')), 'where the timbre is kept, told before the pass'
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
    wait_for(lambda: abs(accessible('Ajustar volume', 'progress bar').get_value_iface().get_current_value() - 0.1) < 0.01,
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
    # The pass waits for Finish now, however long the capture takes.
    (work / 'learning').touch()
    press('Ajustar o volume de Microfone interno', 'button')
    press('Começar', 'button')
    wait_for(lambda: accessible(FILTERED_PASS, 'label'), 'the filtered pass told')
    assert len(list(accessibles(unreached, 'label'))) == beside, 'the filtered pass told unfiltered'
    wait_for(lambda: accessible('Aprendendo o timbre da sua voz', 'label'), 'the volume set, the timbre learned')
    captures.append(shot('calibration-timbre'))
    press('Terminar agora', 'button')
    (work / 'learning').unlink()
    wait_for(lambda: accessible('Seu microfone está ajustado', 'label'), 'the volume kept without the timbre')
    assert accessible('O timbre da sua voz não foi salvo. Para salvar, ajuste de novo e continue falando até a barra '
                      'encher.', 'label'), 'the timbre told not saved'
    captures.append(shot('calibration-finished-early'))
    press('Ajustar de novo', 'button')
    wait_for(lambda: accessible('Seu microfone está ajustado', 'label') is None, 'the pass run again')
    wait_for(lambda: accessible('Seu microfone está ajustado', 'label'), 'the microphone adjusted', seconds=40)
    assert any((label.get_name() or '').startswith('O timbre da sua voz está salvo em ') and VOICE_FILE in label.get_name()
               for label in accessibles(None, 'label')), 'the file that keeps the timbre'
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
    tile while it plays."""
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
    press('Ouvir Microfone interno', 'toggle button')
    wait_for(lambda: not playing(), 'Hear my voice off when turned off')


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


def menu_named(menu):
    """The dropdown read as `menu` and its choice."""
    return next((node for node in accessibles(None, 'combo box', showing=False)
                 if node.get_name().startswith(menu + ': ')), None)


def choose(menu, choice):
    """Choose `choice` in the dropdown `menu`, with the pointer: a dropdown
    offers a screen reader only to open its list."""
    combo = wait_for(lambda: menu_named(menu), menu)
    scroll_to(combo)
    click(combo)
    click(wait_for(lambda: next(iter(accessibles(choice, 'list item')), None), choice))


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


def speak_tab_order():
    """From Change, Tab reaches every control of Speak in the order they
    show, the silence's switch last."""
    with eis_input().Keyboard() as keys:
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

    # The noise filter's card, its intensity at the default 90 %.
    intensity = wait_for(lambda: accessible('Intensidade', 'slider', showing=False), 'the intensity')
    assert intensity.get_value_iface().get_current_value() == 90, 'the intensity at its default'
    noise_filter('Desligado')
    wait_for(lambda: saved('noise_reduction', 'enabled') is False, 'the noise filter off in the settings')
    wait_for(lambda: accessible('Intensidade', 'slider', showing=False) is None, 'the intensity waits for the filter')
    assert switched_on(AUTOMATIC), 'the automatic volume on without the noise filter'
    for automatic in (False, True):
        press(AUTOMATIC, 'switch')
        wait_for(lambda: saved('mic_calibration', 'devices', SOURCE, 'automatic') is automatic,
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
    with eis_input().Keyboard() as keys:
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
    with eis_input().Keyboard() as keys:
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
    assert json.loads(run([microphone_app, 'show']))['chain']['model'] == 'dfn3', 'Economical kept'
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
    with eis_input().Keyboard() as keys:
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
    assert shown() == (True, 'dfn3'), 'Economical stays on'
    noise_filter('Desligado')
    wait_for(lambda: shown() == (False, 'dfn3'), 'Economical off')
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
    wait_for(lambda: noise_on() and not on('Só a minha voz'), 'Economical plays alone')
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
        with eis_input().Keyboard() as keys:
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
    press('Remover', 'button')
    wait_for(lambda: kept() is None, 'the hearing adjustment removed')
    wait_for(lambda: accessible('Começar o teste', 'button'), 'the page back at its start')
    return captures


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
    with eis_input().Keyboard() as keys:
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
    with eis_input().Keyboard() as keys:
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
    with eis_input().Keyboard() as keys:
        keys.press('Escape')
    wait_for(lambda: accessible('Tocar em vários lugares', 'label') is None, 'the list closed')
    return captures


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
    session = routing.AudioSession(target, source, work, XDG_CACHE_HOME=str(work / 'cache'),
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
    speech it wants, listens 20 s, or 5 s through the filter, learns the
    timbre for 5 s, 60 s while `work/learning` exists, which SIGTERM ends early, and saves a pass that heard
    speech, as the real one does, which no fake microphone can give it. VoxLock's words take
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
    signal.pthread_sigmask(signal.SIG_BLOCK, [signal.SIGTERM])
    print(json.dumps({{'step': 'timbre', 'voice_seconds': 5.0, 'wanted_seconds': 20.0}}), flush=True)
    held = os.path.exists({str(work / 'learning')!r})
    finished_early = signal.sigtimedwait([signal.SIGTERM], 60 if held else 5) is not None
    saved = json.load(open({str(settings)!r})) if os.path.exists({str(settings)!r}) else {{}}
    saved.setdefault('mic_calibration', {{}}).setdefault('devices', {{}})[sys.argv[3]] = {{'volume': 1.2}}
    json.dump(saved, open({str(settings)!r}, 'w'))
    open(witness, 'w').write('saved')
    print(json.dumps({HEARD!r} | {{'timbre_saved': not finished_early}}))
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


def open_row(name):
    """Open the subpage of the row `name`: a row offers a screen reader no
    action, so the pointer opens it, once the page scrolls it into view."""
    row = wait_for(lambda: accessible(name, 'list item'), name)
    scroll_to(row)
    click(row)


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
    with eis_input().Keyboard() as keys:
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
    with eis_input().Keyboard() as keys:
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
    with eis_input().Keyboard() as keys:
        keys.click(*on_screen(accessible('Ponto 7', 'slider'), keys), times=2)
    wait_for(lambda: float(cli('get', 'bigeq:7_gain')) == 0.0, 'a double click back to 0 dB')
    # Points closer than their handles: a press beside point 11 takes it,
    # though point 12 is drawn over it. AT-SPI places the points up and to
    # the left of where they are drawn, by the card's padding, which only
    # moves this press further from point 12.
    cli('set', 'bigeq:11_freq', '14500')
    with eis_input().Keyboard() as keys:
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


def choose_in_dialog(title, file):
    """In the open file dialog `title`, which shows `work/Downloads`, click
    `file` with the real pointer and press Open. The compositor centers
    the dialog."""
    dialog = wait_for(lambda: next(accessibles(title, 'dialog')), title)
    cell = wait_for(lambda: next(accessibles(file, 'table cell')), file)
    frame = dialog.get_extents(Atspi.CoordType.WINDOW)
    box = cell.get_extents(Atspi.CoordType.WINDOW)
    with eis_input().Keyboard() as keys:
        width, height = keys.screen()
        keys.click((width - frame.width) // 2 + box.x + box.width // 2,
                   (height - frame.height) // 2 + box.y + box.height // 2)
    wait_for(lambda: cell.get_state_set().contains(Atspi.StateType.SELECTED), f'{file} selected')
    press('Abrir', 'button')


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
    assert [p.name for p in store.iterdir()] == [sha]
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
    assert not sensitive('Grave', 'slider'), 'Bass waits'
    assert not sensitive('Deixar as vozes mais claras', 'slider'), 'Clearer voices waits'
    assert not sensitive('Som envolvente', 'grouping'), 'Enveloping sound waits'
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


def menu_offers(item):
    """Whether the main menu's `item` can be chosen; the menu opens to
    look and closes again."""
    press('Menu principal', 'toggle button')
    wait_for(lambda: accessible(item, 'menu item'), 'the main menu')
    offered = sensitive(item, 'menu item')
    press('Menu principal', 'toggle button')
    wait_for(lambda: accessible(item, 'menu item') is None, 'the main menu closed')
    return offered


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
    usb = routing.USB_MICROPHONE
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
    receiver = routing.RECEIVER
    view('listen-view')
    # The control that goes gives the focus to one that stays.
    with eis_input().Keyboard() as keys:
        for _ in range(60):
            if ('toggle button', 'Trocar') in focused_controls(keys, 1):
                break
        else:
            raise AssertionError('Tab never reaches Change')
    connect_output(run, receiver, 'Receiver', routing.POSITION[receiver])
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


def loaded_graph(gui):
    """The impulse responses the default device's graph holds, as
    processing.lua names them: `<model>@<azimuth>,<elevation>`."""
    listening = gui.session.metadata().get('listening') or {}
    return listening.get('graph') if listening.get('key', '').startswith(SINK) else None


def scroll_to(node):
    """Scroll the page so `node` sits near its top: GTK answers no AT-SPI
    ScrollTo, but a page's scroll bar takes a value. A page that fits has
    nothing to scroll."""
    bar = next((n for n in accessibles('', 'scroll bar') if n.get_value_iface().get_maximum_value() > 0), None)
    if bar is None:
        return
    value = bar.get_value_iface()
    target = value.get_current_value() + node.get_extents(Atspi.CoordType.WINDOW).y - 120
    value.set_current_value(min(max(target, 0), value.get_maximum_value()))
    time.sleep(.5)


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
    films = 'Filmes e jogos em 5.1 ou 7.1 tocam ao seu redor'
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


def set_text(name, text):
    """Type `text` into the field `name` as a screen reader does."""
    field = wait_for(lambda: accessible(name, 'text'), name)
    editable = field.get_editable_text_iface()
    assert editable.set_text_contents(text), name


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
        return routing.controls_of(speakers).get('bigbass:mix')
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


def preset_journey(gui, work):
    """A profile of the settings in use, saved and played, renamed, then
    deleted. Returns the capture of the page with it playing."""
    cli = gui.cli
    open_row('Salvar como perfil…')
    set_text('Nome do perfil', 'Meu teste')
    press('Salvar', 'button')
    wait_for(lambda: 'Meu teste' in files(work)['presets']
             and files(work)['speakers'].get('profile') == 'Meu teste'
             and mirror(gui)[1].get('chosen') is True, 'the preset saved and played')
    assert 'profile: Meu teste' in cli('status')
    gui.view('taste-view')
    open_row('Perfis salvos')
    wait_for(lambda: any(accessible('Meu teste', role) for role in ('list item', 'grid cell', 'table cell')),
             'the preset among the saved profiles')
    capture = gui.shot('listen-preset')
    press('Opções de Meu teste', 'toggle button')
    press('Renomear…', 'menu item')
    set_text('Nome do perfil', 'Meu som')
    press('Renomear', 'button')
    wait_for(lambda: list(files(work)['presets']) == ['Meu som']
             and files(work)['speakers'].get('profile') == 'Meu som', 'the preset renamed')
    press('Opções de Meu som', 'toggle button')
    press('Excluir', 'menu item')
    wait_for(lambda: accessible('Excluir “Meu som”?', 'label'), 'the question before deleting')
    revision = int(mirror(gui)[0]['revision'])
    press('Excluir', 'button')
    wait_for(lambda: not files(work)['presets'] and int(mirror(gui)[0]['revision']) > revision, 'the preset deleted')
    assert 'Meu som' not in cli('profile', 'list').splitlines()
    return capture


def preset_name_refused(gui):
    """A profile name holding a line break, as a paste or a screen reader
    sets it, is refused under the field before Save, and stays to be
    fixed."""
    gui.view('listen-view')
    press('Menu principal', 'toggle button')
    press('Salvar como perfil…', 'menu item')
    set_text('Nome do perfil', 'Primeira\nlinha')
    wait_for(lambda: accessible('O nome não pode ter quebras de linha nem tabulações', 'label'),
             'the line break refused')
    assert not sensitive('Salvar', 'button'), 'Save waits for a name it can keep'
    assert Atspi.Text.get_text(accessible('Nome do perfil', 'text'), 0, -1) == 'Primeira\nlinha'
    press('Cancelar', 'button')
    wait_for(lambda: accessible('Nome do perfil', 'text') is None, 'the question closed')


def preset_round_trip(gui, work):
    """The settings in use, exported with no profile saved, go out under
    the name Save as profile would give them and come back as that
    profile, which Export then offers apart from the settings in use."""
    exported = work / 'Downloads/Meu perfil 1.bigsound.json'
    gui.view('listen-view')
    press('Menu principal', 'toggle button')
    press('Exportar perfil…', 'menu item')
    wait_for(lambda: next(accessibles('Exportar perfil', 'dialog')), 'the file dialog')
    press('Salvar', 'button')
    wait_for(exported.exists, 'the settings in use exported')
    assert json.loads(exported.read_text(encoding='utf-8'))['name'] == 'Meu perfil 1'
    press('Menu principal', 'toggle button')
    press('Importar perfil…', 'menu item')
    choose_in_dialog('Importar perfil', exported.name)
    wait_for(lambda: 'Meu perfil 1' in files(work)['presets'], 'the file imported as a profile')
    wait_for(lambda: accessible('Opções de Meu perfil 1', 'toggle button'), 'Choose showing its tile')
    press('Menu principal', 'toggle button')
    press('Exportar perfil…', 'menu item')
    listed = wait_for(lambda: accessible('O que exportar', 'list'), 'what to export')
    choices = [listed.get_child_at_index(i).get_name() for i in range(listed.get_child_count())]
    assert choices == ['Configurações atuais', 'Meu perfil 1'], choices
    press('Cancelar', 'button')
    gui.cli('profile', 'delete', 'Meu perfil 1')
    wait_for(lambda: not files(work)['presets'], 'the profile deleted')
    exported.unlink()


def restore_defaults(gui):
    """Restore defaults, from the main menu, asks first: Cancel keeps a
    control changed on the output in use, Restore brings it back to its
    profile. Returns the capture of the question."""
    cli = gui.cli
    cli('set', 'bigbass:mix', '0.12')
    wait_for(lambda: '(adjusted)' in cli('status'), 'a control changed')
    gui.view('listen-view')
    heading = 'Restaurar o padrão?'
    press('Menu principal', 'toggle button')
    press('Restaurar o padrão…', 'menu item')
    wait_for(lambda: accessible(heading, 'label'), 'the question')
    captures = [gui.shot('restore-defaults')]
    answer_alert(heading, 'Cancelar')
    assert '(adjusted)' in cli('status'), 'Cancel changes nothing'
    press('Menu principal', 'toggle button')
    press('Restaurar o padrão…', 'menu item')
    wait_for(lambda: accessible(heading, 'label'), 'the question again')
    answer_alert(heading, 'Restaurar')
    wait_for(lambda: '(adjusted)' not in cli('status'), 'the defaults restored')
    assert 'choice: automatic' in cli('status'), "Restore leaves Automatic's pick"

    # The microphones' settings publish after the files: the mirror holds
    # still once they did.
    def settled():
        before = mirror(gui)[0]
        time.sleep(1)
        return mirror(gui)[0] == before
    wait_for(settled, 'the restored settings published')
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


def close_restoring(gui, app, work):
    """The window closed while Restore defaults waits for another program's
    lock: it stays until both parts are restored, then goes."""
    cli = gui.cli
    microphone = work / 'config/biglinux-microphone/settings.json'

    def model():
        return json.loads(microphone.read_text(encoding='utf-8')).get('noise_reduction', {}).get('model', 11)

    gui.view('listen-view')
    cli('set', 'bigbass:mix', '0.12')
    gui.run([str(gui.session.target / 'biglinux-microphone-cli'), 'set', 'model', 'dpdfnet'])
    wait_for(lambda: '(adjusted)' in cli('status') and model() == 13, 'both parts changed')
    heading = 'Restaurar o padrão?'
    press('Menu principal', 'toggle button')
    press('Restaurar o padrão…', 'menu item')
    wait_for(lambda: accessible(heading, 'label'), 'the question')
    with (work / 'config/bigsound/.lock').open('a', encoding='utf-8') as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        answer_alert(heading, 'Restaurar')
        time.sleep(.5)
        press('Fechar', 'button')
        time.sleep(1)
        assert app.poll() is None, 'the window left with the restore waiting'
    app.wait(timeout=30)
    assert '(adjusted)' not in cli('status') and model() == 11, 'the window left before both parts were restored'
    print('ok - closing the window waits for Restore defaults', flush=True)


def preset_damaged(gui, work):
    """A damaged profile file is refused in the person's words. Returns
    the capture of the alert."""
    damaged = work / 'Downloads/estragado.bigsound.json'
    damaged.write_text('{"name": "x", "version": 99', encoding='utf-8')
    gui.view('listen-view')
    press('Menu principal', 'toggle button')
    press('Importar perfil…', 'menu item')
    choose_in_dialog('Importar perfil', damaged.name)
    wait_for(lambda: accessible('O arquivo está danificado ou não é um perfil do BigSound.', 'label'),
             'the damaged file refused')
    assert accessible('“estragado.bigsound.json” não é um perfil que o BigSound consiga usar.', 'label')
    captures = [gui.shot('preset-refused')]
    answer_alert('Não foi possível importar o perfil', 'Fechar')
    damaged.unlink()
    return captures


def window_changes(gui, work):
    """The window changes BigSound as the
    command does: a slider drag reaches the speakers' entry in the mirror
    at once and the files once it rests, one revision for the whole drag;
    a preset is saved and played, renamed and deleted; processing turns off
    and on; a change the command makes shows in the window. The files and
    pw-dump's bigsound-devices are the oracle. Returns the captures."""
    cli = gui.cli
    gui.view('listen-view')
    open_row('Ajustar ao meu gosto')
    drag_bass(gui, work)
    captures = [preset_journey(gui, work)]

    # Another type, chosen in the window: the device plays one the person
    # chose, and Back to automatic gives it Automatic's pick again.
    gui.view('listen-view')
    # A preset saved before stays among the choices while a bundled type plays.
    cli('profile', 'save', 'Meu preset')
    press('Trocar', 'toggle button')
    # GTK names a choice of a menu model a menu item, checked while chosen.
    wait_for(lambda: accessible('Fones de ouvido', 'menu item') and accessible('Meu preset', 'menu item'),
             'the types and the preset saved')
    checked = [node.get_name() for node in accessibles(None, 'menu item')
               if node.get_state_set().contains(Atspi.StateType.CHECKED)]
    assert len(checked) == 1, checked
    press('Fones de ouvido', 'menu item')
    wait_for(lambda: files(work)['speakers'].get('profile') == 'Headphones'
             and mirror(gui)[1].get('chosen') is True and any(node.get_name().startswith('Escolhido por você · ') for node in accessibles(None, 'label')),
             'Headphones chosen in the window')
    captures.append(gui.shot('listen-kind-chosen'))
    press('Voltar ao automático', 'button')
    wait_for(lambda: 'choice: automatic' in cli('status') and mirror(gui)[1].get('chosen') is not True
             and accessible('Voltar ao automático', 'button') is None, 'Automatic back')
    cli('profile', 'delete', 'Meu preset')

    # Processing turned off by the command line: Listen says so, and Turn on
    # enhancements turns it on.
    gui.view('listen-view')
    cli('disable')
    wait_for(lambda: not files(work)['enabled'] and accessible('As melhorias estão desligadas', 'label'),
             'processing off, said')
    press('Ligar melhorias', 'button')
    wait_for(lambda: files(work)['enabled'] and str(mirror(gui)[0]['enabled']).lower() == 'true'
             and accessible('As melhorias estão desligadas', 'label') is None, 'processing on')

    # The command's change, followed through the revision.
    cli('profile', 'apply', 'BigSound')
    cli('set', 'bigbass:mix', '0.62')
    open_row('Ajustar ao meu gosto')
    wait_for(lambda: round(accessible('Grave', 'slider').get_value_iface().get_current_value(), 6) == 62,
             'the command\'s change in the window')
    return captures


def refusal(gui, work):
    """Another program holds the files' lock: a change from the window waits
    for it, then says so in an alert, and nothing changed in the files or the
    mirror. Returns the capture of the alert."""
    lock = work / 'config/bigsound/.lock'
    gui.view('listen-view')
    before = files(work), mirror(gui)[0]
    with lock.open('a', encoding='utf-8') as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        press('Modo noite', 'switch')
        said = 'Outro programa passou 5 segundos alterando as configurações do BigSound, então nada mudou. Tente de novo.'
        wait_for(lambda: accessible(said, 'label'), 'the refusal said')
        captures = [gui.shot('refusal-locked')]
        assert (files(work), mirror(gui)[0]) == before, 'nothing changed under another program\'s lock'
    press('Fechar', 'button')
    switch = accessible('Modo noite', 'switch')
    wait_for(lambda: not switch.get_state_set().contains(Atspi.StateType.CHECKED), 'the switch back off')
    assert (files(work), mirror(gui)[0]) == before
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
    wait_for(lambda: model() == 11 and every() == published, 'Economical again')
    session.run('pw-metadata', '-n', 'bigsound-devices', '-d', '0', 'microphone')
    print('ok - a microphone change saved but not published is said and published again', flush=True)
    return captures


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
    finally:
        for file in folder.iterdir():
            file.unlink()
        notifier.terminate()
        notifier.wait(timeout=5)
    print('ok - the same plugin failing again after Try again is named again', flush=True)


def check_captures(gui, captures, app, work):
    """Every capture a distinct PNG of the size asked for, the app alive,
    and nothing critical in the app's log."""
    print(json.dumps({'captures': str(gui.capture), 'active': gui.cli('profile', 'active')}), flush=True)
    digests = []
    for path in captures:
        data = path.read_bytes()
        assert data[:8] == b'\x89PNG\r\n\x1a\n', path
        width, height = struct.unpack('>II', data[16:24])
        # The smallest screen BigSound supports is 1280x720.
        assert width >= 1280 and height >= 720, (path, width, height)
        digests.append(hashlib.sha256(data).hexdigest())
    assert len(set(digests)) == len(digests), 'Pages and profiles must look different'
    assert app.poll() is None
    text = (work / 'app.log').read_text(errors='replace')
    # GDK's frame clock warns when a compositor's presentation
    # feedback is late, whatever the app does.
    assert not any(level in text for level in ('CRITICAL', 'ERROR', 'Gtk-WARNING', 'Adwaita-WARNING')), text[-1000:]
    print('GTK/Wayland capture and page/profile synchronization completed.', flush=True)


def every_journey(gui, app, work):
    """The journeys on the window just opened, until it closes; returns the
    captures."""
    captures = opens_on_listen(gui, work)
    captures += output_level(gui, work)
    captures += listen_pages(gui)
    captures += original_sound(gui)
    captures += no_sound_causes(gui)
    captures += depth_controls(gui)
    captures += window_changes(gui, work)
    preset_name_refused(gui)
    preset_round_trip(gui, work)
    captures += preset_damaged(gui, work)
    captures += refusal(gui, work)
    virtual_default_output(gui)
    captures += plugin_faults(gui)
    fault_after_try_again(gui)
    captures += sofa_in_window(gui, work)
    captures += mixer_pages(gui.run, gui.view, gui.shot)
    wheel_over_slider(gui.view)
    captures += no_sound_fix(gui.run, gui.view, gui.shot)
    captures += sound_test(gui)
    volume_unmutes_and_clicks(gui)
    captures += kind_question(gui)
    captures += multichannel_output(gui)
    captures += settings_and_input(gui.run, gui.view, gui.shot)
    captures += devices_page(gui)
    captures += missing_device(gui)
    captures += microphone_chain(gui, work)
    captures += chain_refusal(gui, work)
    captures += microphone_calibration(gui, work)
    captures += automatic_volume(gui, work)
    captures += listen_back(gui)
    hear_my_voice_stays(gui)
    captures += speak_page(gui, work)
    captures += only_my_voice(gui, work)
    captures += voice_gate(gui, work)
    captures += unpublished_retry(gui, work)
    captures += dfn3_tunings(gui, work)
    captures += level_words(gui)
    open_on_input(gui)
    captures += programs_page(gui, work)
    captures += voice_on_program(gui, work)
    device_format(gui.run, gui.view)
    captures += headphone_correction(gui, work)
    captures += hearing_test(gui, work)
    captures += play_together(gui, work)
    captures += help_dialogs(gui, app)
    # Last: it puts back every device and microphone the journeys changed.
    captures += restore_defaults(gui)
    return captures


def main(args, journeys=None):
    """Run `journeys(gui, app, work, launch)`, which returns the captures
    and the window, or the whole suite, in the hidden session."""
    if not os.environ.get('WAYLAND_DISPLAY') or not os.environ.get('GUI_SESSION_RUNTIME'):
        raise SystemExit('Run inside a hidden Wayland session; see docs/VALIDATION.md, '
                         'Native high-resolution GUI captures')
    source = Path(args.source).resolve()
    target = Path(args.target).resolve()
    capture = Path(args.capture).resolve()
    capture.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='bigsound-gui-') as temporary:
        work = Path(temporary)
        session = prepare(source, target, work, args.theme)
        gui = Gui(session, capture, args.theme)
        try:
            app = start_app(gui, source, work)
            if journeys is not None:
                captures, app = journeys(gui, app, work, lambda: launch_window(gui, work))
                return check_captures(gui, captures, app, work)
            captures = every_journey(gui, app, work)
            voice_on_leaving(gui, work, app)
            # Restarting the sound service ends the session's streams, which
            # voice_on_leaving needs, so the service states come after it.
            warned, app = other_effects(gui, work, lambda: launch_window(gui, work))
            captures_after, app = service_states(gui, app, work, lambda: launch_window(gui, work))
            check_captures(gui, captures + warned + captures_after, app, work)
            app = killed_in_hearing_test(gui, app, work)
            close_restoring(gui, app, work)
            devices_empty(gui, work)
        except Exception:
            for name in ['pipewire.log', 'wireplumber.log', 'pipewire-pulse.log', 'app.log', 'app-killed.log']:
                file = work / name
                if file.exists():
                    print(name + ': ' + file.read_text(errors='replace')[-2000:], flush=True)
            raise
        finally:
            session.close()


def parse_args():
    parser = argparse.ArgumentParser()
    root = Path(__file__).resolve().parents[1]
    parser.add_argument('--source', default=str(root))
    parser.add_argument('--target', default=str(root / 'target/release'))
    parser.add_argument('--capture', default=str(root / 'validation-output/gui'))
    parser.add_argument('--theme', choices=('light', 'dark'), default='light')
    return parser.parse_args()


if __name__ == '__main__':
    main(parse_args())

"""Journeys on profiles, the settings files and what the window does when one is refused."""
import fcntl
import json
import time

import gi

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
from gui_atspi import (
    accessible,
    accessibles,
    choose_in_dialog,
    keeps_on_escape,
    open_row,
    press,
    sensitive,
    set_text,
    wait_for,
)
from gui_help import answer_alert
from gui_listen import drag_bass
from gui_session import files, mirror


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
    keeps_on_escape(heading, 'Menu principal')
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

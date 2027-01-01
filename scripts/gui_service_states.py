"""The journeys of the sound service's states, said in the banner over
every page: WirePlumber running without BigSound's configuration (Listen's
banner), WirePlumber restarting in a loop, PipeWire stopped while the window
is open and before it opens. "Restart the sound service" reaches a stand-in
for the person's systemd on the hidden session bus, which restarts the
private session's processes. test-gui.py runs them in its hidden session;
`python3 scripts/gui_service_states.py` runs them alone, with test-gui.py's
options."""
import importlib.util
import re
import socket
import sys
import threading
import time
from pathlib import Path

import private_session
from gui_atspi import accessible, accessibles, press, sensitive, wait_for
from gui_help import SERVICE_RESTART_FAILED as RESTART_FAILED
from gui_help import (
    answer_alert,
    app_connections,
    assistant_text,
    button_beside,
    children,
)

LOOPING = re.compile(r'O serviço de som caiu [3-9] vezes no último minuto')
STILL_LOOPING = 'O serviço de som continua caindo depois de reiniciar'
STOPPED = 'O serviço de som parou'
NOT_LOADED_BANNER = 'O serviço de som não carregou a configuração do BigSound, então nenhum aparelho é processado.'
ASK = 'Pedir ajuda a uma IA'
RESTART_WIREPLUMBER = 'systemctl --user restart wireplumber.service'
RESTART = 'Reiniciar o serviço de som'
RESTARTING = 'Reiniciando o serviço de som…'
NO_SERVICE = 'Sem serviço de som'
UNSTABLE = 'Instável'
PAGES = ['Ouvir', 'Falar', 'Programas', 'Dispositivos']
UNITS = ['pipewire.service', 'pipewire-pulse.service', 'wireplumber.service']
# The pause between the window's tries to reach PipeWire doubles up to a
# minute (bigsound-audio's RETRY_AT_MOST).
REDIAL_AT_MOST = 70

# org.freedesktop.systemd1 as the window calls it: Subscribe, then RestartUnit
# for each unit, each job ending in JobRemoved. Each restart is asked of the
# test over a socket, since the test started the processes it restarts.
STAND_IN = '''
import socket, sys
from gi.repository import Gio, GLib

INTERFACE = Gio.DBusNodeInfo.new_for_xml("""<node><interface name="org.freedesktop.systemd1.Manager">
  <method name="Subscribe"/>
  <method name="RestartUnit"><arg type="s" direction="in"/><arg type="s" direction="in"/>
    <arg type="o" direction="out"/></method>
  <signal name="JobRemoved"><arg type="u"/><arg type="o"/><arg type="s"/><arg type="s"/></signal>
</interface></node>""").interfaces[0]
PATH = '/org/freedesktop/systemd1'
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
link = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
link.connect(sys.argv[1])
jobs = {}


def called(bus, sender, path, interface, method, parameters, invocation):
    if method == 'Subscribe':
        invocation.return_value(None)
        return
    unit, _mode = parameters.unpack()
    job = len(jobs) + 1
    jobs[job] = (f'{PATH}/job/{job}', unit)
    invocation.return_value(GLib.Variant('(o)', (jobs[job][0],)))
    link.sendall(f'{job} {unit}\\n'.encode())


def answered(*_):
    answers = link.recv(4096).decode()
    if not answers:
        loop.quit()
        return False
    for answer in answers.splitlines():
        job, result = answer.split()
        path, unit = jobs[int(job)]
        bus.emit_signal(None, PATH, INTERFACE.name, 'JobRemoved',
                        GLib.Variant('(uoss)', (int(job), path, unit, result)))
    return True


bus.register_object(PATH, INTERFACE, called)
GLib.io_add_watch(link.fileno(), GLib.IO_IN | GLib.IO_HUP, answered)
Gio.bus_own_name_on_connection(bus, 'org.freedesktop.systemd1', Gio.BusNameOwnerFlags.NONE)
loop = GLib.MainLoop()
loop.run()
'''


def stop(session, args):
    """Stop the processes of the session started as `args`."""
    for proc in session.children:
        if proc.args == args and proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=5)


def cards(work):
    """The fake cards' command lines, as test-gui.py's start_app runs them."""
    return [[str(work / 'fake-card'), kind] for kind in ('internal', 'hdmi', 'bluetooth')]


def stop_pipewire(session, work):
    """PipeWire stopped, with what lives on it: WirePlumber, pipewire-pulse
    and the fake cards, as systemd's BindsTo and a lost connection do."""
    for args in [['wireplumber'], ['pipewire-pulse'], *cards(work), ['pipewire']]:
        stop(session, args)


def start_pipewire(session, work):
    """PipeWire with its fake cards, and WirePlumber, which it wants."""
    session.start(['pipewire'], 'pipewire')
    private_session.wait_for(lambda: session.call('pw-cli', 'info', '0').returncode == 0, 'PipeWire answering')
    for args in cards(work):
        session.start(args, 'card-' + args[1])
    session.start(['wireplumber'], 'wireplumber')


def start_pulse(session):
    session.start(['pipewire-pulse'], 'pipewire-pulse')
    private_session.wait_for(lambda: session.call('pactl', 'info').returncode == 0, 'pipewire-pulse')


class Systemd:
    """The stand-in on the session bus, and the test's side of its socket,
    which restarts the units asked for. With `fail`, PipeWire's restart
    ends "failed" and the others "dependency", as systemd ends the jobs of
    units bound to it, and nothing is touched. A restart waits while
    `going` is clear."""

    def __init__(self, gui, work):
        self.session, self.work, self.fail, self.ended, self.error = gui.session, work, False, [], None
        self.going = threading.Event()
        self.going.set()
        # Set by `close`: a restart still held then does nothing.
        self.closing = threading.Event()
        path = work / 'systemd.sock'
        self.listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.listener.bind(str(path))
        self.listener.listen(1)
        script = work / 'systemd-stand-in.py'
        script.write_text(STAND_IN, encoding='utf-8')
        self.process = self.session.start([sys.executable, '-I', str(script), str(path)], 'systemd')
        self.listener.settimeout(15)
        self.link, _ = self.listener.accept()
        self.thread = threading.Thread(target=self.serve, daemon=True)
        self.thread.start()
        private_session.wait_for(lambda: '(true,)' in self.session.run(
            'gdbus', 'call', '--session', '--dest', 'org.freedesktop.DBus', '--object-path', '/org/freedesktop/DBus',
            '--method', 'org.freedesktop.DBus.NameHasOwner', 'org.freedesktop.systemd1'), 'the stand-in on the bus')

    def serve(self):
        for line in self.link.makefile('r', encoding='utf-8'):
            job, unit = line.split()
            try:
                result = self.restart(unit)
            except (AssertionError, OSError) as error:
                self.error, result = error, 'failed'
            self.link.sendall(f'{job} {result}\n'.encode())
            self.ended.append(unit)

    def restarted(self, units):
        """Wait for the restarts asked since the last call to end: those of
        `units`, once each. The banner goes before that, with PipeWire back."""
        wait_for(lambda: len(self.ended) >= len(units), 'the restarts ended', seconds=40)
        assert self.ended == units, self.ended
        self.ended.clear()

    def restart(self, unit):
        session, work = self.session, self.work
        self.going.wait(timeout=30)
        if self.closing.is_set():
            return 'canceled'
        if self.fail:
            return 'failed' if unit == 'pipewire.service' else 'dependency'
        if unit == 'pipewire.service':
            stop_pipewire(session, work)
            start_pipewire(session, work)
        elif unit == 'pipewire-pulse.service':
            stop(session, ['pipewire-pulse'])
            start_pulse(session)
        elif unit == 'wireplumber.service':
            stop(session, ['wireplumber'])
            session.start(['wireplumber'], 'wireplumber')
        else:
            return 'failed'
        return 'done'

    def close(self):
        # A restart held by `going` wakes and ends before the session does.
        self.closing.set()
        self.going.set()
        self.process.terminate()
        self.process.wait(timeout=5)
        self.link.close()
        self.listener.close()
        self.thread.join(timeout=5)
        if self.error:
            raise AssertionError(f'a restart in the stand-in failed: {self.error}')


def described(name, role, description):
    node = accessible(name, role)
    return node is not None and node.get_description() == description


def wait_described(name, role, description):
    """Wait for `name` to carry `description`; the timeout says what it carries."""
    try:
        wait_for(lambda: described(name, role, description), f'{name}: {description}')
    except AssertionError:
        node = accessible(name, role)
        raise AssertionError(f'{name} says {node and node.get_description()!r}, not {description!r}') from None


def looping():
    """The banner's sentence of WirePlumber restarting in a loop, if shown."""
    return next((node for node in accessibles(None, 'label') if LOOPING.fullmatch(node.get_name())), None)


def back_to_good(seconds=40):
    """No banner of the sound service, and the sidebar naming the devices."""
    wait_for(lambda: accessible(STOPPED, 'label') is None and accessible(STILL_LOOPING, 'label') is None
             and looping() is None and accessible(NOT_LOADED_BANNER, 'label') is None
             and not described('Falar', 'list item', NO_SERVICE), 'All good', seconds=seconds)


def not_loaded(gui, systemd):
    """WirePlumber started with BigSound's drop-in emptied, which also hides
    an installed copy of the same name: Listen's banner says the
    enhancements were not loaded, and its Restart the sound service, the
    drop-in back, restarts WirePlumber; the state follows."""
    session = gui.session
    dropin = session.config / 'wireplumber/wireplumber.conf.d/80-bigsound.conf'
    text = dropin.read_text(encoding='utf-8')
    stop(session, ['wireplumber'])
    dropin.write_text('# hides the installed 80-bigsound.conf\n', encoding='utf-8')
    try:
        session.start(['wireplumber'], 'wireplumber')
        gui.view('listen-view')
        wait_for(lambda: accessible(NOT_LOADED_BANNER, 'label'), NOT_LOADED_BANNER, seconds=30)
    finally:
        dropin.write_text(text, encoding='utf-8')
    captures = [gui.shot('listen-not-loaded')]
    press(RESTART, 'button')
    systemd.restarted(['wireplumber.service'])
    back_to_good(60)
    return captures


def restart_loop(gui, app, systemd):
    """WirePlumber killed three times in a row: the banner says how many
    times within the minute and the sidebar "Unstable" for Speak; a restart
    that does not hold turns it into "keeps going down after restarting",
    whose Ask an AI for help opens the text that says it; a minute up ends
    it."""
    session = gui.session
    for _ in range(3):
        session.kill_wireplumber()
    wait_for(looping, 'the loop said')
    wait_for(lambda: accessible('Falar', 'list item').get_description().endswith(', ' + UNSTABLE), 'Speak unstable')
    assert accessible(ASK, 'button') is None
    captures = [gui.shot('service-unstable')]
    systemd.going.clear()
    press(RESTART, 'button')
    wait_for(lambda: accessible(RESTARTING, 'label'), 'the banner saying the restart')
    assert accessible(RESTART, 'button') is None, 'no button waits on the banner'
    systemd.going.set()
    systemd.restarted(UNITS)
    wait_for(lambda: looping() and accessible(RESTART, 'button'), 'the restart done', seconds=40)
    session.kill_wireplumber()
    wait_for(lambda: accessible(STILL_LOOPING, 'label'), STILL_LOOPING)
    captures.append(gui.shot('service-still-unstable'))
    press(ASK, 'button')
    captures += assistant_text(gui, app, 'service-assistant')
    text = (gui.capture / f'service-assistant-{gui.theme}.txt').read_text(encoding='utf-8')
    assert re.search(r'O BigSound viu o WirePlumber cair \d+ vez(es)? no último minuto\.', text), text[:400]
    # A minute after WirePlumber last came back.
    back_to_good(80)
    wait_for(lambda: not accessible('Falar', 'list item').get_description().endswith(UNSTABLE), 'Speak stable')
    return captures


def pipewire_stopped(gui, systemd, work):
    """PipeWire stopped with the window open: "The sound service stopped"
    in the banner of every page, which the sidebar rows say as "No sound
    service"; Listen's own banner does not say it again; a failed restart is
    said with systemd's word; Restart brings the window back, and so does
    PipeWire coming back by itself."""
    session = gui.session
    stop_pipewire(session, work)
    gui.view('cards-view')
    wait_for(lambda: accessible(STOPPED, 'label'), 'the banner over Devices')
    for page in PAGES:
        wait_described(page, 'list item', NO_SERVICE)
    captures = [gui.shot('service-stopped')]
    gui.view('listen-view')
    wait_for(lambda: accessible(STOPPED, 'label'), 'the banner over Listen')
    assert len(list(accessibles(STOPPED, 'label'))) == 1, 'said once on Listen'
    assert accessible(NOT_LOADED_BANNER, 'label') is None, 'Listen blaming WirePlumber'
    assert accessible(RESTART_WIREPLUMBER, 'label') is None, 'Listen restarting WirePlumber alone'
    # No output to change the volume of: none kept from the last one.
    volume = wait_for(lambda: accessible('Volume', 'slider'), "Listen's volume named without an output")
    assert volume.get_value_iface().get_current_value() == 0, volume.get_value_iface().get_current_value()
    # A number typed with no output would move the resting slider.
    assert not sensitive('Volume, em porcentagem', 'text'), 'the volume number rests with the slider'
    captures.append(gui.shot('listen-service-stopped'))
    systemd.fail = True
    press(RESTART, 'button')
    button_beside(RESTART_FAILED, 'Fechar')
    said = 'pipewire.service: failed, pipewire-pulse.service: dependency, wireplumber.service: dependency'
    assert accessible(said, 'label'), 'systemd\'s word'
    answer_alert(RESTART_FAILED, 'Fechar')
    systemd.restarted(UNITS)
    systemd.fail = False
    wait_for(lambda: accessible(RESTART, 'button'), 'the button back after the failure')
    press(RESTART, 'button')
    systemd.restarted(UNITS)
    back_to_good()
    stop_pipewire(session, work)
    wait_for(lambda: accessible(STOPPED, 'label'), STOPPED)
    # Long enough for the window's pause between tries to have grown.
    time.sleep(8)
    start_pipewire(session, work)
    start_pulse(session)
    back_to_good(REDIAL_AT_MOST)
    return captures


def page_restart(gui, systemd, work):
    """Restart the sound service from one page's banner, PipeWire stopped:
    every page's banner says it restarts, with no button, and the three
    units restart once; the volume number comes back with the output."""
    session = gui.session
    stop_pipewire(session, work)
    gui.view('listen-view')
    wait_for(lambda: accessible(STOPPED, 'label'), 'Listen saying the service stopped')
    systemd.going.clear()
    try:
        press(RESTART, 'button')
        wait_for(lambda: accessible(RESTARTING, 'label'), 'the banner saying the restart')
        assert not accessible(RESTART, 'button'), 'no button on the banner while it restarts'
        captures = [gui.shot('listen-restarting')]
        gui.view('programs-view')
        wait_for(lambda: accessible(RESTARTING, 'label'), "another page's banner saying the same restart")
    finally:
        systemd.going.set()
    systemd.restarted(UNITS)
    # WirePlumber left three times within the minute since pipewire_stopped:
    # it is unstable until it has run for a minute.
    back_to_good(80)
    gui.view('listen-view')
    wait_for(lambda: sensitive('Volume de Alto-falantes, em porcentagem', 'text'), 'the volume number back')
    return captures


def stopped_at_start(gui, app, systemd, work, launch):
    """The window opened with PipeWire stopped says so in its banner, never
    that the settings could not be read, and comes back with Restart.
    Returns the window `launch` started."""
    session = gui.session
    app.terminate()
    app.wait(timeout=10)
    stop_pipewire(session, work)
    app = launch()
    wait_for(lambda: accessible(STOPPED, 'label'), STOPPED, seconds=30)
    assert accessible('Não foi possível ler as configurações do BigSound', 'label') is None
    press(RESTART, 'button')
    systemd.restarted(UNITS)
    back_to_good()
    return app


def service_states(gui, app, work, launch):
    """Every service state; the window's child processes and
    PipeWire connections end as they began. Returns the captures and the
    window, opened again by `launch` with PipeWire stopped."""
    systemd = Systemd(gui, work)
    try:
        gui.view('listen-view')
        back_to_good()
        captures = []
        gui.idle_children = children(app)
        connections = app_connections(gui, app)
        captures += not_loaded(gui, systemd)
        # The loop kills WirePlumber as a crash would, which a canceler loaded
        # within its grace period answers for (processing.lua's canary).
        gui.run([str(gui.session.target / 'biglinux-microphone-cli'), 'set', 'echo', 'off'])
        wait_for(lambda: (gui.session.metadata().get('canceller') or {}).get('reason') == 'off',
                 'the canceler unloaded')
        captures += restart_loop(gui, app, systemd)
        captures += pipewire_stopped(gui, systemd, work)
        captures += page_restart(gui, systemd, work)
        wait_for(lambda: children(app) == gui.idle_children, 'the child processes as before')
        wait_for(lambda: app_connections(gui, app) == connections, 'the PipeWire connections as before')
        app = stopped_at_start(gui, app, systemd, work, launch)
    finally:
        systemd.close()
    return captures, app


def main():
    """test-gui.py's session and window, then these journeys alone."""
    spec = importlib.util.spec_from_file_location('test_gui', Path(__file__).with_name('test-gui.py'))
    test_gui = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(test_gui)
    test_gui.main(test_gui.parse_args(), service_states)


if __name__ == '__main__':
    main()

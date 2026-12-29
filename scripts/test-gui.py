#!/usr/bin/env python3
"""Capture the real GTK pages with a private PipeWire session.

Runs inside a hidden Wayland session at least 1200x1000 logical pixels, with
a private compositor, session bus and accessibility bus; docs/VALIDATION.md
(The window test) says what one needs. The harness
adds private_session.py's audio session and XDG directories, so nothing
reaches the person's display or audio. The window does everything itself,
Voice included: no BigSound program runs beside it.
"""
import argparse
import hashlib
import json
import os
import struct
import tempfile
from pathlib import Path

from gui_devices import device_format, devices_empty, devices_page, missing_device, mixer_pages, settings_and_input
from gui_hearing import headphone_correction, hearing_test, killed_in_hearing_test
from gui_help import help_dialogs
from gui_listen import (
    depth_controls,
    kind_question,
    listen_pages,
    multichannel_output,
    no_sound_causes,
    no_sound_fix,
    opens_on_listen,
    original_sound,
    output_level,
    play_together,
    sofa_in_window,
    sound_test,
    volume_unmutes_and_clicks,
    wheel_over_slider,
)
from gui_profiles import (
    close_restoring,
    preset_damaged,
    preset_name_refused,
    preset_round_trip,
    refusal,
    restore_defaults,
    window_changes,
)
from gui_programs import programs_page, voice_on_leaving, voice_on_program
from gui_service_states import service_states
from gui_session import Gui, launch_window, prepare, start_app
from gui_speak import (
    automatic_volume,
    chain_refusal,
    dfn3_tunings,
    hear_my_voice_stays,
    level_words,
    listen_back,
    microphone_calibration,
    microphone_chain,
    only_my_voice,
    open_on_input,
    speak_page,
    unpublished_retry,
    voice_gate,
)
from gui_warnings import fault_after_try_again, other_effects, plugin_faults, virtual_default_output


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
                         'The window test')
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

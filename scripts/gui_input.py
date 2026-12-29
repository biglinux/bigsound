"""Real key presses and pointer input into the hidden session, through libei.

Wayland lets no client press a key in another. The compositor does it itself for
who connects to its EIS socket, which KWin and big-compositor hand out on the
session bus under KWin's interface.
"""
import ctypes
import os
import select
import time

from gi.repository import Gio, GLib

COMPOSITORS = ('br.com.biglinux.Compositor', 'org.kde.KWin')
EIS_PATH = '/org/kde/KWin/EIS/RemoteDesktop'
EIS_INTERFACE = 'org.kde.KWin.EIS.RemoteDesktop'
# What connectToEIS asks for, numbered as the RemoteDesktop portal's device
# types and not as libei's capabilities.
KEYBOARD_DEVICES, POINTER_DEVICES = 1 << 0, 1 << 1

# libei.h: enum ei_device_capability and enum ei_event_type.
POINTER, POINTER_ABSOLUTE, KEYBOARD, SCROLL, BUTTON = 1 << 0, 1 << 1, 1 << 2, 1 << 4, 1 << 5
DISCONNECT, SEAT_ADDED, DEVICE_ADDED, DEVICE_RESUMED = 2, 3, 5, 8
# linux/input-event-codes.h, and one wheel click in libei's units.
BUTTON_LEFT = 0x110
KEYS = {'Escape': 1, 'Tab': 15, 'Shift': 42, 'Space': 57, 'Up': 103, 'Left': 105, 'Right': 106}
WHEEL_CLICK = 120

POINTER_TYPE, INT, UINT32, DOUBLE = ctypes.c_void_p, ctypes.c_int, ctypes.c_uint32, ctypes.c_double
FUNCTIONS = {
    'ei_new_sender': (POINTER_TYPE, [POINTER_TYPE]),
    'ei_configure_name': (None, [POINTER_TYPE, ctypes.c_char_p]),
    'ei_setup_backend_fd': (INT, [POINTER_TYPE, INT]),
    'ei_dispatch': (INT, [POINTER_TYPE]),
    'ei_get_event': (POINTER_TYPE, [POINTER_TYPE]),
    'ei_get_fd': (INT, [POINTER_TYPE]),
    'ei_unref': (POINTER_TYPE, [POINTER_TYPE]),
    'ei_event_get_type': (INT, [POINTER_TYPE]),
    'ei_event_get_seat': (POINTER_TYPE, [POINTER_TYPE]),
    'ei_event_get_device': (POINTER_TYPE, [POINTER_TYPE]),
    'ei_event_unref': (POINTER_TYPE, [POINTER_TYPE]),
    'ei_device_has_capability': (ctypes.c_bool, [POINTER_TYPE, INT]),
    'ei_device_ref': (POINTER_TYPE, [POINTER_TYPE]),
    'ei_device_start_emulating': (None, [POINTER_TYPE, UINT32]),
    'ei_device_stop_emulating': (None, [POINTER_TYPE]),
    'ei_device_keyboard_key': (None, [POINTER_TYPE, UINT32, ctypes.c_bool]),
    'ei_device_button_button': (None, [POINTER_TYPE, UINT32, ctypes.c_bool]),
    'ei_device_pointer_motion_absolute': (None, [POINTER_TYPE, DOUBLE, DOUBLE]),
    'ei_device_scroll_discrete': (None, [POINTER_TYPE, ctypes.c_int32, ctypes.c_int32]),
    'ei_device_scroll_stop': (None, [POINTER_TYPE, ctypes.c_bool, ctypes.c_bool]),
    'ei_device_frame': (None, [POINTER_TYPE, ctypes.c_uint64]),
    'ei_device_get_region': (POINTER_TYPE, [POINTER_TYPE, ctypes.c_size_t]),
    'ei_region_get_width': (UINT32, [POINTER_TYPE]),
    'ei_region_get_height': (UINT32, [POINTER_TYPE]),
}


def load_libei():
    libei = ctypes.CDLL('libei.so.1')
    for name, (result, arguments) in FUNCTIONS.items():
        function = getattr(libei, name)
        function.restype, function.argtypes = result, arguments
    return libei


def eis_socket():
    """The compositor's EIS socket, for a pointer and a keyboard."""
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    for compositor in COMPOSITORS:
        try:
            answer, descriptors = bus.call_with_unix_fd_list_sync(
                compositor, EIS_PATH, EIS_INTERFACE, 'connectToEIS',
                GLib.Variant('(i)', (KEYBOARD_DEVICES | POINTER_DEVICES,)),
                GLib.VariantType('(hi)'), Gio.DBusCallFlags.NO_AUTO_START, -1, None, None)
        except GLib.Error:
            continue
        descriptor = descriptors.get(answer[0])
        # libei reads until the socket would block.
        os.set_blocking(descriptor, False)
        return descriptor
    raise SystemExit('The compositor offers no EIS under ' + ' or '.join(COMPOSITORS))


class Input:
    """A keyboard, a pointer and a wheel, while the `with` block runs."""

    def __enter__(self):
        self.ei = load_libei()
        self.context = self.ei.ei_new_sender(None)
        self.ei.ei_configure_name(self.context, b'bigsound-test-gui')
        if self.ei.ei_setup_backend_fd(self.context, eis_socket()) != 0:
            raise RuntimeError('libei refused the EIS socket')
        self.devices = {}
        self._take_devices()
        for device in set(self.devices.values()):
            self.ei.ei_device_start_emulating(device, 0)
        return self

    def __exit__(self, *_):
        for device in set(self.devices.values()):
            self.ei.ei_device_stop_emulating(device)
        self.ei.ei_unref(self.context)

    def _take_devices(self):
        """Bind the seat and wait until each device takes input: libei drops
        what goes to one the compositor has not resumed."""
        wanted, resumed = {KEYBOARD, POINTER_ABSOLUTE, SCROLL}, set()
        deadline = time.monotonic() + 5
        while not (wanted <= self.devices.keys() and set(self.devices.values()) <= resumed):
            if time.monotonic() > deadline:
                raise RuntimeError('EIS gave no keyboard, pointer and wheel ready in 5 s')
            select.select([self.ei.ei_get_fd(self.context)], [], [], .3)
            self.ei.ei_dispatch(self.context)
            while event := self.ei.ei_get_event(self.context):
                kind = self.ei.ei_event_get_type(event)
                if kind == DISCONNECT:
                    raise RuntimeError('The compositor closed the EIS connection')
                if kind == SEAT_ADDED:
                    self._bind(self.ei.ei_event_get_seat(event))
                elif kind == DEVICE_ADDED:
                    device = self.ei.ei_event_get_device(event)
                    for capability in wanted - self.devices.keys():
                        if self.ei.ei_device_has_capability(device, capability):
                            self.devices[capability] = self.ei.ei_device_ref(device)
                elif kind == DEVICE_RESUMED:
                    resumed.add(self.ei.ei_event_get_device(event))
                self.ei.ei_event_unref(event)

    def _bind(self, seat):
        # Variadic up to a null pointer: ctypes converts nothing here, and a
        # bare int would cut the pointers to 32 bits.
        self.ei.ei_seat_bind_capabilities(
            ctypes.c_void_p(seat),
            *map(ctypes.c_int, (POINTER, POINTER_ABSOLUTE, KEYBOARD, SCROLL, BUTTON)),
            ctypes.c_void_p(None))

    def _send(self, device):
        self.ei.ei_device_frame(device, time.monotonic_ns() // 1000)
        self.ei.ei_dispatch(self.context)

    def screen(self):
        """The width and height of what the pointer reaches."""
        region = self.ei.ei_device_get_region(self.devices[POINTER_ABSOLUTE], 0)
        return self.ei.ei_region_get_width(region), self.ei.ei_region_get_height(region)

    def press(self, key, hold=None):
        """Press and release `key`, with `hold` down, and let the focus settle."""
        keyboard = self.devices[KEYBOARD]
        pressed = [KEYS[name] for name in (hold, key) if name]
        for code, down in [(code, True) for code in pressed] + [(code, False) for code in reversed(pressed)]:
            self.ei.ei_device_keyboard_key(keyboard, code, down)
            self._send(keyboard)
        time.sleep(.25)

    def move(self, x, y):
        width, height = self.screen()
        if not (0 <= x < width and 0 <= y < height):
            raise ValueError(f'{x},{y} is outside the {width}x{height} of the screen')
        pointer = self.devices[POINTER_ABSOLUTE]
        self.ei.ei_device_pointer_motion_absolute(pointer, x, y)
        self._send(pointer)
        # A window takes no wheel before it has seen the pointer.
        time.sleep(.1)

    def _button(self, down):
        pointer = self.devices[POINTER_ABSOLUTE]
        self.ei.ei_device_button_button(pointer, BUTTON_LEFT, down)
        self._send(pointer)
        # GTK drops a click whose press and release arrive together.
        time.sleep(.05)

    def click(self, x, y, times=1):
        self.move(x, y)
        for _ in range(times):
            self._button(True)
            self._button(False)
        time.sleep(.35)

    def drag(self, x1, y1, x2, y2):
        """Press at one point and release at another. A drag starts only once
        the pointer moves with the button down."""
        self.move(x1, y1)
        self._button(True)
        for step in range(1, 9):
            self.ei.ei_device_pointer_motion_absolute(
                self.devices[POINTER_ABSOLUTE], x1 + (x2 - x1) * step / 8, y1 + (y2 - y1) * step / 8)
            self._send(self.devices[POINTER_ABSOLUTE])
            time.sleep(.03)
        self._button(False)
        time.sleep(.35)

    def scroll(self, clicks):
        """Turn the wheel where the pointer is, down for a positive number."""
        wheel = self.devices[SCROLL]
        self.ei.ei_device_scroll_discrete(wheel, 0, clicks * WHEEL_CLICK)
        self._send(wheel)
        # Without the stop the view goes on by itself.
        self.ei.ei_device_scroll_stop(wheel, False, True)
        self._send(wheel)
        time.sleep(.35)

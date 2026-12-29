"""Reading and acting on BigSound's window as a screen reader does, through
AT-SPI, and with real input through the compositor's EIS where a control
offers a screen reader no action. test-gui.py drives the window with them."""
import functools
import time

import gi
import private_session

gi.require_version('Atspi', '2.0')
from gi.repository import Atspi, GLib
from gui_input import Input

# An accessible or a graph object the page has not made yet raises one of
# these; the wait goes on.
wait_for = functools.partial(private_session.wait_for, seconds=20, transient=(
    OSError, ValueError, KeyError, AssertionError, RuntimeError, StopIteration, AttributeError))


def accessibles(name, role, showing=True):
    """The app's elements named `name` (any name when it is None) with
    `role`, only those on screen unless `showing` is false."""
    desktop = Atspi.get_desktop(0)
    stack = [desktop.get_child_at_index(i) for i in range(desktop.get_child_count())]
    while stack:
        node = stack.pop()
        if node is None:
            continue
        try:
            if showing and node.get_role() != Atspi.Role.APPLICATION \
                    and not node.get_state_set().contains(Atspi.StateType.SHOWING):
                continue
            if name in (None, node.get_name()) and node.get_role_name() == role:
                yield node
            stack.extend(node.get_child_at_index(i) for i in range(node.get_child_count()))
        except GLib.Error:
            continue


# A list item is read as its name: GTK names no row after its content.
CONTROL_ROLES = {'button', 'toggle button', 'check box', 'radio button', 'switch', 'slider', 'spin button',
                 'combo box', 'text', 'entry', 'link', 'menu item', 'list item'}


def unnamed_controls():
    """The controls and list items on screen that a screen reader would
    announce without a name, each under its nearest named ancestor."""
    found = []
    for role in CONTROL_ROLES:
        for node in accessibles('', role):
            ancestor = node.get_parent()
            while ancestor is not None and not ancestor.get_name():
                ancestor = ancestor.get_parent()
            found.append(f'{role} under {ancestor.get_role_name()} {ancestor.get_name()!r}' if ancestor else role)
    return found


def accessible(name, role, showing=True):
    return next(accessibles(name, role, showing), None)


def actionable(name, role, showing=True):
    """The element named `name` that takes an action, or None. An
    AdwSwitchRow and its switch share a name; the switch is the one with
    the action."""
    return next((node for node in accessibles(name, role, showing)
                 if node.get_action_iface() and node.get_action_iface().get_n_actions()), None)


def press(name, role, showing=True):
    """Act on the element as a screen reader does."""
    node = wait_for(lambda: actionable(name, role, showing), name)
    assert node.get_action_iface().do_action(0), name


def pressed(name, role):
    node = accessible(name, role)
    return node is not None and node.get_state_set().contains(Atspi.StateType.PRESSED)


def window_extents():
    """The window's box; one read can miss it while the window is busy."""
    return wait_for(lambda: next(accessibles(None, 'frame')).get_extents(Atspi.CoordType.WINDOW), 'the window')


def center(node, keys):
    """The middle of `node`, once it holds still, on the screen `keys`
    drives: a page slides in, and the compositor centers the window."""
    frame = window_extents()

    def place():
        box = node.get_extents(Atspi.CoordType.WINDOW)
        return box.x, box.y, box.width, box.height

    def still():
        before = place()
        time.sleep(.2)
        return place() == before
    wait_for(still, 'the control holding still')
    box = node.get_extents(Atspi.CoordType.WINDOW)
    width, height = keys.screen()
    return ((width - frame.width) // 2 + box.x + box.width // 2,
            (height - frame.height) // 2 + box.y + box.height // 2)


def click(node):
    """Click the middle of `node` with the real pointer, for a control
    that offers a screen reader no action."""
    with Input() as keys:
        keys.click(*center(node, keys))


def drag(node, dx, dy):
    """Drag from the middle of `node` by `dx`, `dy` pixels with the real
    pointer."""
    with Input() as keys:
        x, y = center(node, keys)
        keys.drag(x, y, x + dx, y + dy)


def sensitive(name, role):
    node = accessible(name, role)
    return node is not None and node.get_state_set().contains(Atspi.StateType.SENSITIVE)


def switched_on(name):
    node = accessible(name, 'switch')
    return node is not None and node.get_state_set().contains(Atspi.StateType.CHECKED)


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


def keeps_on_escape(question, *openers):
    """Escape on `question` keeps things as they are and gives the focus back
    to one of the buttons `openers`."""
    wait_for(lambda: accessible(question, 'label'), question)
    with Input() as keys:
        keys.press('Escape')
    wait_for(lambda: accessible(question, 'label') is None, f'{question} closed')
    wait_for(lambda: any(node.get_state_set().contains(Atspi.StateType.FOCUSED)
                         for name in openers for role in ('button', 'toggle button', 'list item')
                         for node in accessibles(name, role)), f'the focus back on {openers} after {question}')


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


def open_row(name):
    """Open the subpage of the row `name`: a row offers a screen reader no
    action, so the pointer opens it, once the page scrolls it into view."""
    row = wait_for(lambda: accessible(name, 'list item'), name)
    scroll_to(row)
    click(row)


def choose_in_dialog(title, file):
    """In the open file dialog `title`, which shows `work/Downloads`, click
    `file` with the real pointer and press Open. The compositor centers
    the dialog."""
    dialog = wait_for(lambda: next(accessibles(title, 'dialog')), title)
    cell = wait_for(lambda: next(accessibles(file, 'table cell')), file)
    frame = dialog.get_extents(Atspi.CoordType.WINDOW)
    box = cell.get_extents(Atspi.CoordType.WINDOW)
    with Input() as keys:
        width, height = keys.screen()
        keys.click((width - frame.width) // 2 + box.x + box.width // 2,
                   (height - frame.height) // 2 + box.y + box.height // 2)
    wait_for(lambda: cell.get_state_set().contains(Atspi.StateType.SELECTED), f'{file} selected')
    press('Abrir', 'button')


def menu_offers(item):
    """Whether the main menu's `item` can be chosen; the menu opens to
    look and closes again."""
    press('Menu principal', 'toggle button')
    wait_for(lambda: accessible(item, 'menu item'), 'the main menu')
    offered = sensitive(item, 'menu item')
    press('Menu principal', 'toggle button')
    wait_for(lambda: accessible(item, 'menu item') is None, 'the main menu closed')
    return offered


def box(node):
    return node.get_extents(Atspi.CoordType.WINDOW)


def is_inside(node, ancestor):
    while node is not None:
        if node == ancestor:
            return True
        node = node.get_parent()
    return False


def scroll_to(node):
    """Scroll the page or the dialog's list `node` is in until it sits near
    the top: GTK answers no AT-SPI ScrollTo, but a scroll bar takes a value.
    One that fits has nothing to scroll."""
    bars = [bar for bar in accessibles('', 'scroll bar')
            if box(bar).height > box(bar).width and bar.get_value_iface().get_maximum_value() > 0]
    pane = node.get_parent()
    while pane is not None:
        bar = next((bar for bar in bars if pane.get_role_name() == 'scroll pane' and is_inside(bar, pane)), None)
        if bar is not None:
            value = bar.get_value_iface()
            target = value.get_current_value() + box(node).y - box(pane).y - 12
            value.set_current_value(min(max(target, 0), value.get_maximum_value()))
            time.sleep(.5)
            return
        pane = pane.get_parent()


def set_text(name, text):
    """Type `text` into the field `name` as a screen reader does."""
    field = wait_for(lambda: accessible(name, 'text'), name)
    editable = field.get_editable_text_iface()
    assert editable.set_text_contents(text), name

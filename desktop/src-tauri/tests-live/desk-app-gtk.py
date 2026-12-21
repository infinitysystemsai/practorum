#!/usr/bin/python3
"""The GTK app the live tests of desk/linux look at and act in: desk-app-gtk.py 3|4 [front|menus]. It prints one line for each
thing that happens to it. With "front" it is the app the user works in: one text area, and a colour that is in no other. With
"menus" it has what opens over a window, and a tab that is not open: SIGUSR1 opens the other one."""
import os
import signal
import sys

import gi

V = sys.argv[1]
gi.require_version("Gtk", V + ".0")
from gi.repository import Gio, GLib, Gtk  # noqa: E402

FRONT = "front" in sys.argv[2:]
TITLE = f"Desk {'front' if FRONT else 'test'} gtk{V}"
presses = 0


def say(what: str) -> None:
    print(what, flush=True)


def put(box, child, name: str, fill: bool = False):
    if V == "4":
        child.update_property([Gtk.AccessibleProperty.LABEL], [name])
        keys, focus = Gtk.EventControllerKey(), Gtk.EventControllerFocus()
        keys.connect("key-pressed", lambda _c, key, *_: say(f"key {key} in {name}"))
        focus.connect("enter", lambda _c: say(f"focus {name}"))
        child.add_controller(keys)
        child.add_controller(focus)
        child.set_vexpand(fill)
        box.append(child)
    else:
        child.get_accessible().set_name(name)
        child.connect("key-press-event", lambda _w, e: say(f"key {e.keyval} in {name}"))
        child.connect("focus-in-event", lambda *_: say(f"focus {name}"))
        box.pack_start(child, fill, fill, 0)
    return child


def scrolled(child, name: str):
    s = Gtk.ScrolledWindow()
    s.set_child(child) if V == "4" else s.add(child)
    s.get_vadjustment().connect("value-changed", lambda a: say(f"scrolled {name} to {int(a.get_value())}"))
    return s


def text_of(buffer) -> str:
    return buffer.get_text(*buffer.get_bounds(), False).replace("\n", "|")


def coloured(box, name: str, colour: str, fill: bool = False) -> None:
    # its colour is nowhere else, so a picture can be measured by it
    css, pad = Gtk.CssProvider(), Gtk.Button()
    css.load_from_data(f"button {{ background: {colour}; border: none; border-radius: 0; box-shadow: none; min-height: 60px }}".encode())
    pad.get_style_context().add_provider(css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    put(box, pad, name, fill)


def menus(box) -> None:
    count = put(box, Gtk.Button(label="Count"), "Count")
    count.connect("clicked", lambda _b: say("pressed Count"))
    name = put(box, Gtk.Entry(), "Report name")
    name.connect("changed", lambda e: say(f"text Report name={e.get_text()}"))
    colour = Gtk.ComboBoxText()
    for c in ("Red", "Green", "Blue"):
        colour.append_text(c)
    colour.set_active(0)
    put(box, colour, "Colour")
    model, file = Gio.Menu(), Gio.Menu()
    acts = Gio.SimpleActionGroup()
    for what in ("Open", "Close", "Delete"):
        act = Gio.SimpleAction.new(what.lower(), None)
        act.connect("activate", lambda _a, _v, what=what: say(f"chosen {what}"))
        acts.add_action(act)
        file.append("_" + what, "app." + what.lower())
    box.insert_action_group("app", acts)
    model.append_submenu("File", file)
    if V == "4":
        put(box, Gtk.DropDown.new_from_strings(["One", "Two"]), "Number")
        box.append(Gtk.PopoverMenuBar.new_from_model(model))
    else:
        box.pack_start(Gtk.MenuBar.new_from_model(model), False, False, 0)
        pop = Gtk.MenuButton(label="List", use_popover=False)
        pop.set_menu_model(file)
        put(box, pop, "List")
    more = Gtk.MenuButton(label="More")
    more.set_menu_model(file)
    put(box, more, "More")
    tabs = Gtk.Notebook()
    for tab, b in (("First", "In this tab"), ("Second", "In the other tab")):
        button = Gtk.Button(label=b)
        button.show()
        tabs.append_page(button, Gtk.Label(label=tab))
    box.append(tabs) if V == "4" else box.pack_start(tabs, False, False, 0)

    def other() -> bool:
        tabs.set_current_page(1 - tabs.get_current_page())
        return True

    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1, other)


def build(win) -> None:
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
    win.set_child(box) if V == "4" else win.add(box)
    win.set_title(TITLE)
    win.set_default_size(*map(int, os.environ.get("DESK_SIZE", "560x560").split("x")))
    win.connect("notify::is-active", lambda w, _p: say(f"active {w.is_active()}"))
    if "menus" in sys.argv[2:]:
        menus(box)
        return
    area = Gtk.TextView()
    area.get_buffer().connect("changed", lambda b: say(f"text {'Typing' if FRONT else 'Notes'}={text_of(b)}"))
    if FRONT:
        put(box, area, "Typing")
        coloured(box, "Green", "#0f0", fill=True)
        return

    def count(_b):
        global presses
        presses += 1
        say(f"pressed name=Count {presses}")
        told.set_text("The button was pressed" if presses % 2 else "The button was pressed again")

    button = put(box, Gtk.Button(label="Count"), "Count")
    button.connect("clicked", count)
    ready = put(box, Gtk.CheckButton(label="Ready"), "Ready")
    ready.connect("toggled", lambda b: say(f"checked {b.get_active()}"))
    name = put(box, Gtk.Entry(), "Report name")
    name.connect("changed", lambda e: say(f"text Report name={e.get_text()}"))
    secret = Gtk.Entry()
    secret.set_visibility(False)
    secret.set_input_purpose(Gtk.InputPurpose.PASSWORD)
    secret.set_text("open-sesame-42")
    secret.connect("changed", lambda e: say(f"password has {len(e.get_text())}"))
    put(box, secret, "Password")
    area.set_size_request(-1, 60)
    put(box, area, "Notes")
    colours = Gtk.ListBox()
    for c in ("Red", "Green", "Blue"):
        label = Gtk.Label(label=c)
        colours.append(label) if V == "4" else colours.add(label)
    colours.connect("row-selected", lambda _l, row: say(f"selected {row.get_child().get_text() if row else ''}"))
    put(box, colours, "Colours")
    lines = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
    for i in range(1, 201):
        b = Gtk.Button(label=f"Line {i}")
        lines.append(b) if V == "4" else lines.add(b)
    page = scrolled(lines, "Long page")
    page.set_size_request(-1, 100)
    put(box, page, "Long page")
    coloured(box, "Pad", "#f0f")
    edge = put(box, Gtk.Button(label="Edge", halign=Gtk.Align.END), "Edge")
    edge.connect("clicked", lambda _b: say("pressed Edge"))
    told = Gtk.Label(label="Nothing was pressed")
    box.append(told) if V == "4" else box.pack_start(told, False, False, 0)


if V == "4":
    loop = GLib.MainLoop()
    window = Gtk.Window()
    build(window)
    window.connect("close-request", lambda _w: loop.quit())
    window.present()
    loop.run()
else:
    window = Gtk.Window()
    build(window)
    window.connect("destroy", Gtk.main_quit)
    window.show_all()
    Gtk.main()

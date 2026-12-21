#!/usr/bin/python3
"""The Qt app the live tests of desk/linux look at and act in: desk-app-qt.py 5|6 [menus]. It prints one line for each thing
that happens to it. With "menus" it has what opens over a window, and a tab that is not open."""
import importlib
import sys

V = sys.argv[1]
QtCore, QtGui, QtWidgets = (importlib.import_module(f"PyQt{V}.{m}") for m in ("QtCore", "QtGui", "QtWidgets"))
presses = 0


def say(what: str) -> None:
    print(what, flush=True)


class Watch(QtCore.QObject):
    def eventFilter(self, o, e):
        kind = getattr(QtCore.QEvent, "Type", QtCore.QEvent)
        if e.type() == kind.FocusIn:
            say(f"focus {o.accessibleName()}")
        elif e.type() == kind.KeyPress:
            say(f"key {e.key()} in {o.accessibleName()}")
        elif e.type() in (kind.WindowActivate, kind.WindowDeactivate) and o.isWindow():
            say(f"active {e.type() == kind.WindowActivate}")
        return False


def count():
    global presses
    presses += 1
    say(f"pressed name=Count {presses}")
    told.setText("The button was pressed" if presses % 2 else "The button was pressed again")


app = QtWidgets.QApplication(sys.argv[:1])
watch, window = Watch(), QtWidgets.QWidget()
window.setWindowTitle(f"Desk test qt{V}")
window.installEventFilter(watch)
window.resize(560, 560)
column = QtWidgets.QVBoxLayout(window)


def put(w, name: str):
    w.setAccessibleName(name)
    w.installEventFilter(watch)
    column.addWidget(w)
    return w


def menus():
    put(QtWidgets.QPushButton("Count"), "Count").clicked.connect(count)
    put(QtWidgets.QLineEdit(), "Report name").textChanged.connect(lambda t: say(f"text Report name={t}"))
    put(QtWidgets.QComboBox(), "Colour").addItems(["Red", "Green", "Blue"])
    bar = QtWidgets.QMenuBar()
    file = bar.addMenu("File")
    for what in ("Open", "Close", "Delete"):
        file.addAction("&" + what).triggered.connect(lambda *_, what=what: say(f"chosen {what}"))
    column.addWidget(bar)
    more = put(QtWidgets.QPushButton("More"), "More")
    more.setMenu(file)
    tabs = QtWidgets.QTabWidget()
    for tab, b in (("First", "In this tab"), ("Second", "In the other tab")):
        tabs.addTab(QtWidgets.QPushButton(b), tab)
    column.addWidget(tabs)


def everything():
    global told
    put(QtWidgets.QPushButton("Count"), "Count").clicked.connect(count)
    put(QtWidgets.QCheckBox("Ready"), "Ready").toggled.connect(lambda on: say(f"checked {on}"))
    put(QtWidgets.QLineEdit(), "Report name").textChanged.connect(lambda t: say(f"text Report name={t}"))
    secret = put(QtWidgets.QLineEdit("open-sesame-42"), "Password")
    secret.setEchoMode(getattr(QtWidgets.QLineEdit, "EchoMode", QtWidgets.QLineEdit).Password)
    secret.textChanged.connect(lambda t: say(f"password has {len(t)}"))
    notes = put(QtWidgets.QPlainTextEdit(), "Notes")
    notes.textChanged.connect(lambda: say("text Notes=" + notes.toPlainText().replace("\n", "|")))
    colours = put(QtWidgets.QListWidget(), "Colours")
    colours.addItems(["Red", "Green", "Blue"])
    colours.currentTextChanged.connect(lambda t: say(f"selected {t}"))
    page = put(QtWidgets.QListWidget(), "Long page")
    page.addItems([f"Line {i}" for i in range(1, 201)])
    page.verticalScrollBar().valueChanged.connect(lambda v: say(f"scrolled Long page to {v}"))
    # its colour is nowhere else, so a picture can be measured by it
    pad = put(QtWidgets.QPushButton(), "Pad")
    pad.setMinimumHeight(60)
    pad.setStyleSheet("background: #ff00ff; border: none")
    told = QtWidgets.QLabel("Nothing was pressed")
    column.addWidget(told)


told = QtWidgets.QLabel()
menus() if "menus" in sys.argv[2:] else everything()
window.show()
(app.exec_ if V == "5" else app.exec)()

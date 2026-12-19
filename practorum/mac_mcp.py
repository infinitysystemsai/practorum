"""Computer use: an MCP server that lets a chat's agent see and operate other apps on this Mac.

Off unless the user turned it on for the chat ("Let the agent use this Mac", `computer` in its meta.json); only
`chat_turn` adds it, so runs, automations and session tools never get it, and never a chat in an untrusted folder.
It reads the chat's meta.json before every action, so the switch and the app list apply at once. An action is refused:
  - when the switch is off or the chat's folder is untrusted
  - when the app it would reach is on the deny list (terminals, System Settings, Keychain Access, password managers,
    script runners, Practorum itself) or not on the chat's app list; apps are told apart by bundle identifier, never by
    the name they show (an app list entry is a name, resolved to its bundle identifier, or a bundle identifier)
  - after the user moved the mouse since the last action (taking over stops computer use for the rest of the turn)
  - for a key combination outside a short list: plain keys, Shift+key, a few editing shortcuts (cmd+c/v/x/z/shift+z/
    a/s/f/w/t/n/l/r) and arrows with cmd/alt/shift
A screenshot is of one window only: the frontmost window of an app on the list (`screencapture -l`), so no other app's
window, the menu bar or a notification is ever in it.
Each other action asks the user first (a question in the chat: Allow, Allow for this session, Deny) unless the user chose
"Allow for this session" (the `computer-ok` file in the chat folder, removed when the switch changes or is stopped).
Every action, done or refused, is a notice record in the chat (kind "computer"). The app's stop button kills this
process (its pid is in `computer.pid`).

The driver does the work; tests use a fake one. The real one uses only tools macOS ships: screencapture and sips
(screenshots), osascript with JavaScript for Automation (pointer, front app, the window under a point, clicks and
scrolling: CoreGraphics through the ObjC bridge), osascript with System Events (typing and keys) and `open -a` (apps).
No helper binary is built or signed. macOS asks for Screen Recording and Accessibility (and Automation for System
Events) the first time.

    python3 -I practorum/mac_mcp.py --dir <chat folder> --log <messages.jsonl> [--timeout seconds]
"""
from __future__ import annotations
import argparse
import base64
import hashlib
import json
import re
import math
import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))   # run by path with -I: the ask server beside it
import ask_mcp  # noqa: E402

DESKTOP = {"name": "Finder (the desktop)", "id": "com.apple.finder"}
# apps that are never driven, by bundle identifier (a trailing "." covers a vendor's every app): they run commands,
# change the system or hold secrets
DENY_IDS = ("com.apple.terminal", "com.googlecode.iterm2", "dev.warp.", "com.mitchellh.ghostty", "net.kovidgoyal.kitty",
            "org.alacritty", "io.alacritty", "com.github.wez.wezterm", "com.apple.systempreferences", "com.apple.settings",
            "com.apple.keychainaccess", "com.apple.passwords", "com.1password.", "com.agilebits.", "com.bitwarden.",
            "com.lastpass.", "com.dashlane.", "org.keepassxc.", "com.keepassium.", "in.sinew.enpass", "com.apple.securityagent",
            "com.apple.coreauthui", "com.apple.loginwindow", "com.apple.scripteditor2", "com.apple.automator",
            "com.apple.shortcuts", "dev.practorum.desktop")
# substrings of app names also refused, a second check beside the bundle identifier
DENY = ("terminal", "iterm", "warp", "ghostty", "kitty", "alacritty", "wezterm", "system settings",
        "system preferences", "keychain", "password", "1password", "bitwarden", "lastpass", "dashlane", "keepass",
        "enpass", "securityagent", "coreautha", "loginwindow", "script editor", "automator", "practorum")
_MODS = ("ctrl", "alt", "shift", "cmd")
_ALIAS = {"command": "cmd", "⌘": "cmd", "option": "alt", "opt": "alt", "⌥": "alt", "control": "ctrl", "⌃": "ctrl",
          "⇧": "shift", "return": "enter", "esc": "escape", "backspace": "delete", "pgup": "pageup", "pgdn": "pagedown"}
# the only shortcuts with cmd; arrows may take cmd, alt and shift; everything else with ctrl, alt or cmd is refused
EDIT_KEYS = frozenset("cvxzasfwtnlr")
ARROWS = frozenset(("left", "right", "up", "down"))
KEY_CODES = {"enter": 36, "tab": 48, "space": 49, "delete": 51, "escape": 53, "left": 123, "right": 124, "down": 125,
             "up": 126, "home": 115, "end": 119, "pageup": 116, "pagedown": 121, "forwarddelete": 117,
             **{f"f{i}": c for i, c in enumerate((122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111), 1)}}
ALLOW, SESSION, DENY_ANSWER = "Allow", "Allow for this session", "Deny"
# apps where typed text may leave the Mac (browsers, mail, messengers), by bundle identifier ("." ends a vendor prefix)
SENDS = ("com.apple.safari", "com.google.chrome", "org.mozilla.firefox", "company.thebrowser.", "com.microsoft.edgemac",
         "com.brave.browser", "com.operasoftware.", "com.vivaldi.", "com.apple.mail", "com.microsoft.outlook",
         "com.readdle.smartemail", "com.apple.mobilesms", "com.tinyspeck.slackmacgap", "ru.keepcoder.telegram", "net.whatsapp.")
RISKY_KEYS = {"w": "closes a window or tab", "s": "saves", "q": "quits the app"}
MAX_NOTES = 5   # action notices in the chat per turn; the rest become one "…and N more actions" line
MAX_TEXT = 2000
TAKEOVER = 4.0   # points the pointer may move between actions before it counts as the user taking over

_XY = {"x": {"type": "number", "description": "points from the left of the main screen (as in the screenshot)"},
       "y": {"type": "number", "description": "points from the top of the main screen"}}
TOOLS = [
    {"name": "screenshot", "description": "See the frontmost window of an app on this chat's app list (only that "
     "window). The image is in points; the reply says where its top-left corner is on the screen, so add that to a point "
     "of the image to click it.", "inputSchema": {"type": "object", "properties": {}}},
    {"name": "click", "description": "Click at a point of the screen.", "inputSchema": {"type": "object", "required": ["x", "y"],
     "properties": {**_XY, "button": {"type": "string", "enum": ["left", "right"]}, "count": {"type": "integer", "minimum": 1, "maximum": 3}}}},
    {"name": "type", "description": "Type text into the app in front.", "inputSchema": {"type": "object", "required": ["text"],
     "properties": {"text": {"type": "string", "maxLength": MAX_TEXT}}}},
    {"name": "key", "description": "Press a key in the app in front: a plain key, shift+key, cmd+c/v/x/z/shift+z/a/s/f/"
     "w/t/n/l/r, or an arrow with cmd/alt/shift (e.g. enter, tab, cmd+s, alt+left). Other combinations are refused.",
     "inputSchema": {"type": "object", "required": ["combo"], "properties": {"combo": {"type": "string"}}}},
    {"name": "scroll", "description": "Scroll at a point of the screen.", "inputSchema": {"type": "object", "required": ["x", "y", "direction"],
     "properties": {**_XY, "direction": {"type": "string", "enum": ["up", "down", "left", "right"]},
                    "amount": {"type": "integer", "minimum": 1, "maximum": 20}}}},
    {"name": "open_app", "description": "Open an app, or bring it to the front, by its name.",
     "inputSchema": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}}},
    {"name": "app_state", "description": "The apps on this chat's app list: whether each is installed, denied or running, "
     "how many windows it has on the screen and where its front window is, and which of them is in front. Read only.",
     "inputSchema": {"type": "object", "properties": {}}},
    {"name": "setup", "description": "What computer use needs that is missing: the macOS permissions (Screen Recording, "
     "Accessibility), the apps of the list that cannot be used, and whether actions ask the user. Read only.",
     "inputSchema": {"type": "object", "properties": {}}},
    {"name": "release", "description": "Hand the Mac back to the user when you are done with it: computer use ends for the "
     "rest of this turn.", "inputSchema": {"type": "object", "properties": {}}},
]
READS = ("app_state", "setup", "release")   # never ask the user: they read the chat's own settings, or end use


def norm(app: str) -> str:
    a = " ".join(str(app or "").split()).lower()
    return a[:-4] if a.endswith(".app") else a


def denied(app: dict) -> bool:
    """An app ({"name", "id"}) on the deny list, by its bundle identifier or, as well, by its name."""
    bid, name = str(app.get("id") or "").lower(), norm(app.get("name"))
    return any(bid == d or (d.endswith(".") and bid.startswith(d)) for d in DENY_IDS) or any(d in name for d in DENY)


def key_allowed(parts: list[str]) -> bool:
    """Whether a parsed combination is one the agent may press (see EDIT_KEYS and ARROWS)."""
    *mods, k = parts
    mods = set(mods)
    if k[0] == "f" and k[1:].isdigit():   # function keys reach system features (Mission Control, Show Desktop)
        return False
    if mods <= {"shift"}:
        return True
    if k in ARROWS:
        return "ctrl" not in mods
    return (mods == {"cmd"} and k in EDIT_KEYS) or (mods == {"shift", "cmd"} and k == "z")


def parse_combo(combo: str) -> list[str] | None:
    """`cmd+Shift+T` as ["shift", "cmd", "t"] (modifiers in a fixed order, the key last); None when it is not one."""
    parts = [_ALIAS.get(p, p) for p in str(combo or "").lower().replace(" ", "").split("+") if p]
    mods, keys = [p for p in parts if p in _MODS], [p for p in parts if p not in _MODS]
    if len(keys) != 1 or not (len(keys[0]) == 1 or keys[0] in KEY_CODES):
        return None
    return [m for m in _MODS if m in mods] + keys


# ---------- the real driver: macOS tools only (never run by the tests) ----------
_JXA_INFO = """ObjC.import('AppKit');
function run() { const f = $.NSScreen.mainScreen.frame, m = $.NSEvent.mouseLocation;
  const a = $.NSWorkspace.sharedWorkspace.frontmostApplication;
  return JSON.stringify({front: a.isNil() ? '' : a.localizedName.js, front_id: a.isNil() ? '' : (ObjC.unwrap(a.bundleIdentifier) || ''),
    mouse: [m.x, f.size.height - m.y], size: [f.size.width, f.size.height]}); }"""
_JXA_WINDOWS = """ObjC.import('CoreGraphics'); ObjC.import('AppKit');
function run() { const ids = {};
  const ws = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly | $.kCGWindowListExcludeDesktopElements, 0))) || [];
  return JSON.stringify(ws.filter(w => w.kCGWindowAlpha === undefined || w.kCGWindowAlpha > 0).map(w => { const pid = w.kCGWindowOwnerPID, b = w.kCGWindowBounds || {};
    if (!(pid in ids)) { const a = $.NSRunningApplication.runningApplicationWithProcessIdentifier(pid); ids[pid] = a.isNil() ? '' : (ObjC.unwrap(a.bundleIdentifier) || ''); }
    return {name: w.kCGWindowOwnerName || '', id: ids[pid], wid: w.kCGWindowNumber, layer: w.kCGWindowLayer || 0, bounds: [b.X, b.Y, b.Width, b.Height]}; })); }"""
_JXA_BUNDLE_ID = """ObjC.import('AppKit');
function run(argv) { const p = $.NSWorkspace.sharedWorkspace.fullPathForApplication(argv[0]); if (p.isNil()) return '';
  const b = $.NSBundle.bundleWithPath(p); return b.isNil() ? '' : (ObjC.unwrap(b.bundleIdentifier) || ''); }"""
_JXA_CLICK = """ObjC.import('CoreGraphics');
function run(argv) { const p = $.CGPointMake(Number(argv[0]), Number(argv[1])), n = Number(argv[2]) || 1, r = argv[3] === 'right';
  const down = r ? $.kCGEventRightMouseDown : $.kCGEventLeftMouseDown, up = r ? $.kCGEventRightMouseUp : $.kCGEventLeftMouseUp;
  const btn = r ? $.kCGMouseButtonRight : $.kCGMouseButtonLeft;
  $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent(null, $.kCGEventMouseMoved, p, btn));
  for (let i = 1; i <= n; i++) for (const t of [down, up]) { const e = $.CGEventCreateMouseEvent(null, t, p, btn);
    $.CGEventSetIntegerValueField(e, $.kCGMouseEventClickState, i); $.CGEventPost($.kCGHIDEventTap, e); }
  return 'ok'; }"""
_JXA_SCROLL = """ObjC.import('CoreGraphics');
function run(argv) { const p = $.CGPointMake(Number(argv[0]), Number(argv[1]));
  $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent(null, $.kCGEventMouseMoved, p, $.kCGMouseButtonLeft));
  if (typeof $.CGEventCreateScrollWheelEvent2 !== 'function') return 'keys';
  $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateScrollWheelEvent2(null, $.kCGScrollEventUnitLine, 2, Number(argv[3]), Number(argv[2]), 0));
  return 'ok'; }"""
_AS_TYPE = ["-e", "on run argv", "-e", 'tell application "System Events" to keystroke (item 1 of argv)', "-e", "end run"]
_AS_KEY = ["-e", "on run argv", "-e", "set k to item 1 of argv", "-e", "set ms to {}",
           "-e", "repeat with m in rest of argv",
           "-e", 'if (m as text) is "cmd" then set end of ms to command down',
           "-e", 'if (m as text) is "alt" then set end of ms to option down',
           "-e", 'if (m as text) is "ctrl" then set end of ms to control down',
           "-e", 'if (m as text) is "shift" then set end of ms to shift down',
           "-e", "end repeat",
           "-e", 'tell application "System Events"',
           "-e", 'if k starts with "#" then',
           "-e", "key code ((text 2 thru -1 of k) as integer) using ms",
           "-e", "else", "-e", "keystroke k using ms", "-e", "end if", "-e", "end tell", "-e", "end run"]


_JXA_PERMS = """ObjC.import('CoreGraphics');
const f = (name) => { try { return ObjC.bindFunction(name, ['bool', []])() } catch (e) { return null } };
JSON.stringify({screen: f('CGPreflightScreenCaptureAccess'), accessibility: f('AXIsProcessTrusted')})"""
_BUNDLE_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9.-]{0,200}")


class MacDriver:
    """Acts on the real Mac. Every call is one short program with its values as arguments (never spliced in)."""

    def _run(self, argv: list[str], timeout: float = 15) -> str:
        r = subprocess.run(argv, capture_output=True, text=True, timeout=timeout)
        if r.returncode != 0:
            raise RuntimeError((r.stderr or r.stdout).strip()[-300:] or f"{argv[0]} failed")
        return r.stdout.strip()

    def _jxa(self, script: str, *args) -> str:
        # `--`: a value that starts with "-" must reach the script, never be read as an osascript option
        return self._run(["osascript", "-l", "JavaScript", "-e", script, "--", *map(str, args)])

    def info(self) -> dict:
        return json.loads(self._jxa(_JXA_INFO))

    def windows(self) -> list[dict]:
        """The windows on the screen, front to back: [{"name", "id" (bundle identifier), "wid", "layer", "bounds"}]."""
        return json.loads(self._jxa(_JXA_WINDOWS) or "[]")

    def bundle_id(self, name: str) -> str:
        """The bundle identifier of the app with this name ("" when there is none); the app is not started."""
        return self._jxa(_JXA_BUNDLE_ID, name)

    def screenshot(self, wid: int, width: float) -> bytes:
        fd, path = tempfile.mkstemp(suffix=".jpg", prefix="practorum-screen-")
        os.close(fd)
        try:
            self._run(["screencapture", "-x", "-o", "-l", str(int(wid)), "-t", "jpg", path])   # that window only
            # pixels as points, so a point in the image plus the window's corner is a point to click
            self._run(["sips", "--resampleWidth", str(int(width)), "-s", "format", "jpeg", path, "--out", path])
            return Path(path).read_bytes()
        finally:
            Path(path).unlink(missing_ok=True)

    def window_hash(self, wid: int) -> str:
        """A hash of a tiny screenshot of one window: enough to tell whether an action changed what it shows."""
        return hashlib.sha1(self.screenshot(wid, 64)).hexdigest()

    def click(self, x: float, y: float, button: str, count: int) -> None:
        self._jxa(_JXA_CLICK, x, y, count, button)

    def type_text(self, text: str) -> None:
        self._run(["osascript", *_AS_TYPE, "--", text], timeout=60)

    def key(self, parts: list[str]) -> None:
        k = parts[-1]
        self._run(["osascript", *_AS_KEY, "--", f"#{KEY_CODES[k]}" if k in KEY_CODES else k, *parts[:-1]])

    def scroll(self, x: float, y: float, dx: int, dy: int) -> None:
        if self._jxa(_JXA_SCROLL, x, y, dx, dy) == "keys":   # no wheel events on this macOS: arrow keys instead
            name = "down" if dy < 0 else "up" if dy > 0 else "right" if dx < 0 else "left"
            for _ in range(max(abs(dx), abs(dy))):
                self.key([name])

    def permissions(self) -> dict:
        """Whether Screen Recording and Accessibility are granted (None: not known); reads the grant, never asks."""
        return json.loads(self._jxa(_JXA_PERMS) or "{}")

    def open_app(self, bundle_id: str) -> None:
        if not _BUNDLE_ID.fullmatch(bundle_id):
            raise ValueError(f"not an app identifier: {bundle_id!r}")
        self._run(["open", "-b", bundle_id])


# ---------- the guards ----------
class Computer:
    def __init__(self, asker: ask_mcp.Asker, driver, dir: str | Path, settle: float = 0.4):
        self.asker, self.driver, self.dir = asker, driver, Path(dir)
        self.settle = settle      # seconds an app needs to come forward again after the user answered in practorum
        self.pointer = None       # where the last action left the pointer; moved since: the user took over
        self.halted = ""
        self.ids: dict[str, str] = {}   # app list entry -> bundle identifier
        self.used: set[str] = set()     # bundle identifiers acted on this turn
        self.noted, self.unnoted = 0, 0

    def settings(self) -> tuple[dict, str]:
        """The chat's computer-use settings, and why they allow nothing ("" when they allow something)."""
        try:
            meta = json.loads((self.dir / "meta.json").read_text())
        except (OSError, ValueError):
            return {}, "This chat's settings could not be read."
        c = meta.get("computer") if isinstance(meta.get("computer"), dict) else {}
        if meta.get("untrusted"):
            return c, "This chat's folder is not trusted, so the agent may not use this Mac."
        if not c.get("on"):
            return c, "Computer use is off for this chat. Ask the user to turn on “Let the agent use this Mac”."
        return c, ""

    def _note(self, text: str, always: bool = False) -> None:
        """A notice in the chat. Past MAX_NOTES actions in a turn they are only counted (refusals and failures always show)."""
        if not always and self.noted >= MAX_NOTES:
            self.unnoted += 1
            return
        self.noted += not always
        self.asker.append({"event": "notice", "kind": "computer", "text": text})

    def flush(self) -> None:
        """At the end of the turn: one line for the actions past the cap."""
        if self.unnoted:
            self.asker.append({"event": "notice", "kind": "computer", "text": f"…and {self.unnoted} more actions"})
            self.unnoted = 0

    def _flags(self, tool: str, args: dict, app: dict) -> list[str]:
        """What the user should know before allowing an action."""
        aid, out = (app.get("id") or "").lower(), []
        if tool == "type" and any(aid == s or (s.endswith(".") and aid.startswith(s)) for s in SENDS):
            out.append("may send data")
        if tool == "key" and "cmd" in args["parts"] and args["parts"][-1] in RISKY_KEYS:
            out.append(RISKY_KEYS[args["parts"][-1]])
        if tool == "open_app" and aid not in self.used:
            out.append("first time this turn")
        return out

    def _refuse(self, why: str) -> dict:
        self._note("Refused: " + why, always=True)
        return ask_mcp._text(why, error=True)

    def _allowed(self, apps: list) -> set[str]:
        """The bundle identifiers of the chat's app list (an entry is a bundle identifier or an app's name)."""
        out = set()
        for a in apps:
            a = " ".join(str(a or "").split())
            if a and a not in self.ids:
                looks_id = "." in a and " " not in a and not a.lower().endswith(".app")
                self.ids[a] = a if looks_id else self.driver.bundle_id(a[:-4] if a.lower().endswith(".app") else a)
            if self.ids.get(a):
                out.add(self.ids[a].lower())
        return out

    def _target(self, tool: str, args: dict, info: dict, apps: list) -> dict:
        """The app an action reaches, {"name", "id"}, plus "window" for a screenshot (the window it captures)."""
        front = {"name": info.get("front") or "", "id": info.get("front_id") or ""}
        if tool == "screenshot":   # the frontmost window of an app on the list that is not denied
            ok = self._allowed(apps)
            for w in self.driver.windows():
                b = w.get("bounds") or [0, 0, 0, 0]
                app = {"name": w.get("name") or "", "id": w.get("id") or ""}
                if w.get("layer") == 0 and b[2] > 1 and b[3] > 1 and app["id"].lower() in ok and not denied(app):
                    return {**app, "window": w}
            return {"name": "", "id": ""}
        if tool in ("click", "scroll"):
            x, y = args["x"], args["y"]
            for w in self.driver.windows():
                bx, by, bw, bh = w.get("bounds") or [0, 0, 0, 0]
                if bx <= x < bx + bw and by <= y < by + bh:
                    if not w.get("id") and w.get("name") in ("", "Window Server"):
                        return front   # the menu bar belongs to the app in front
                    return {"name": w.get("name") or "", "id": w.get("id") or ""}
            return DESKTOP   # no listed window there: the desktop (left out of the list), whose icons are Finder's
        if tool == "open_app":
            name = args["name"][:-4] if args["name"].lower().endswith(".app") else args["name"]
            return {"name": args["name"], "id": self.driver.bundle_id(name)}
        return front

    def _check_app(self, tool: str, app: dict, apps: list) -> str:
        if tool == "screenshot" and not app["id"]:
            return ("No window of an app on this chat's app list is on the screen. Open one with open_app, or ask the "
                    "user to add the app.")
        if not app["name"] and not app["id"]:
            return "No app is in front."
        if denied(app):
            return f"{app['name'] or app['id']} is on the deny list: the agent never operates it."
        if not app["id"]:
            return f"{app['name']} could not be identified (no bundle identifier), so the agent does not operate it."
        if app["id"].lower() not in self._allowed(apps):
            return (f"{app['name'] or app['id']} is not on this chat's app list. Ask the user to add it, or work in an "
                    "app on the list.")
        return ""

    def act(self, tool: str, args: dict) -> dict:
        if tool not in {t["name"] for t in TOOLS}:
            return ask_mcp._text(f"unknown tool {tool}", error=True)
        c, off = self.settings()
        if off:
            return self._refuse(off)
        if self.halted:
            return self._refuse(self.halted)
        args, bad = _clean(tool, args)
        if bad:
            return ask_mcp._text(bad, error=True)
        if tool in READS:
            return getattr(self, "_" + tool)(c)
        info = self.driver.info()
        here = tuple(info.get("mouse") or (0, 0))
        if self.pointer is not None and math.dist(here, self.pointer) > TAKEOVER:
            self.halted = ("The user moved the mouse, so computer use stopped for this turn. Do not try again; "
                           "tell the user what is left to do.")
            return self._refuse(self.halted)
        w, h = info.get("size") or (0, 0)
        if "x" in args and not (0 <= args["x"] < w and 0 <= args["y"] < h):
            return ask_mcp._text(f"({args['x']}, {args['y']}) is off the screen ({w:g} x {h:g} points)", error=True)
        if tool == "key" and not key_allowed(args["parts"]):
            return self._refuse(f"{args['combo']} is not a key the agent may press: plain keys, shift+key, "
                                "cmd+c/v/x/z/shift+z/a/s/f/w/t/n/l/r and arrows with cmd/alt/shift. Use open_app to switch apps.")
        app = self._target(tool, args, info, c.get("apps") or [])
        why = self._check_app(tool, app, c.get("apps") or [])
        if why:
            return self._refuse(why)
        what = _describe(tool, args, app["name"] or app["id"])
        if not (self.dir / "computer-ok").exists():
            flags = self._flags(tool, args, app)
            said = (self.asker.ask(f"Let the agent {what}?" + (f" ({'; '.join(flags)})" if flags else ""), kind="computer",
                                   options=[ALLOW, SESSION, DENY_ANSWER]) or "").strip()
            if said.lower() == SESSION.lower():
                (self.dir / "computer-ok").touch()
            elif said.lower() != ALLOW.lower():
                return self._refuse("The user did not allow this." if not said or said.lower() == DENY_ANSWER.lower()
                                    else f"The user did not allow this: {said}")
            c, off = self.settings()   # the switch may have changed while the question waited
            if off:
                return self._refuse(off)
            # answering in Practorum brought Practorum forward: bring the app back, then check it is still the target
            if tool != "open_app":
                self.driver.open_app(app["id"])
                time.sleep(self.settle)
            info = self.driver.info()
            here = tuple(info.get("mouse") or (0, 0))
            now = self._target(tool, args, info, c.get("apps") or [])
            if tool != "open_app" and (now["id"] != app["id"] or self._check_app(tool, now, c.get("apps") or [])):
                return self._refuse(f"The screen changed while the user answered ({now['name'] or 'nothing'} is there "
                                    f"now, not {app['name']}). Take a new screenshot.")
            app = now if tool != "open_app" else app
        try:
            before = self._snap(app["id"]) if tool != "screenshot" else None
            if before is not None and tool != "open_app":   # the snapshot took time: the target must still be the checked app
                info = self.driver.info()
                now = self._target(tool, args, info, c.get("apps") or [])
                if now["id"] != app["id"] or self._check_app(tool, now, c.get("apps") or []):
                    return self._refuse(f"The screen changed ({now['name'] or 'nothing'} is there now, not {app['name']}). "
                                        "Take a new screenshot.")
            out = self._do(tool, args, info, app)
            if before is not None:
                time.sleep(self.settle)   # the app draws what the action did
                after = self._snap(app["id"])
                res = {"outcome": _outcome(before, after, app["id"]), "front": after["front_name"], "window": after["window"]}
                out = ask_mcp._text(f"Done: {OUTCOMES[res['outcome']]} Take a screenshot to see the result.\n"
                                    f"Result: {json.dumps(res)}")
        except Exception as e:   # a macOS tool failed (often a missing permission)
            self._note(f"Failed to {what}: {e}", always=True)
            return ask_mcp._text(f"It failed: {e}. macOS may still need Screen Recording or Accessibility permission "
                                 "for Practorum (System Settings > Privacy & Security).", error=True)
        self.pointer = (args["x"], args["y"]) if tool in ("click", "scroll") else here
        self.used.add(app["id"].lower())
        self._note(what[0].upper() + what[1:])
        return out

    def _entries(self, c: dict) -> list[tuple[str, str, bool]]:
        """The chat's app list as (entry, bundle identifier or "", denied)."""
        self._allowed(c.get("apps") or [])   # resolves each entry once
        out = []
        for a in c.get("apps") or []:
            a = " ".join(str(a or "").split())
            if a:
                bid = self.ids.get(a, "")
                out.append((a, bid, bool(bid) and denied({"name": a, "id": bid})))
        return out

    def _app_state(self, c: dict) -> dict:
        """The list's apps and their windows; nothing about an app that is not on the list or is denied."""
        info, wins, out = self.driver.info(), self.driver.windows(), []
        for a, bid, no in self._entries(c):
            mine = [w for w in wins if bid and not no and (w.get("id") or "").lower() == bid.lower() and w.get("layer") == 0
                    and (w.get("bounds") or [0, 0, 0, 0])[2] > 1 and (w.get("bounds") or [0, 0, 0, 0])[3] > 1]
            out.append({"app": a, "id": bid, "installed": bool(bid), "denied": no, "windows": len(mine),
                        "front_window": mine[0]["bounds"] if mine else None})
        fid = (info.get("front_id") or "").lower()
        front = next((x["app"] for x in out if x["id"] and x["id"].lower() == fid and not x["denied"]), "another app")
        self._note("Looked at the state of the chat's apps")
        return ask_mcp._text("The apps on this chat's list:\n" + json.dumps({"front": front, "apps": out}))

    def _setup(self, c: dict) -> dict:
        try:
            p = self.driver.permissions()
        except Exception:   # osascript could not tell
            p = {}
        lines = []
        for key, name, why in (("screen", "Screen Recording", "to see windows"), ("accessibility", "Accessibility", "to click, type and scroll")):
            lines.append(f"{name} is granted." if p.get(key) else
                         f"{name} is not granted{'' if p.get(key) is False else ' (or could not be checked)'}: ask the user to "
                         f"allow Practorum in System Settings > Privacy & Security > {name} ({why}).")
        for a, bid, no in self._entries(c):
            lines.append(f"{a} is not installed (no app has that name)." if not bid else
                         f"{a} is on the deny list: the agent never operates it." if no else f"{a} can be used.")
        if not c.get("apps"):
            lines.append("The chat's app list is empty: ask the user to add the apps you need.")
        lines.append("Actions are allowed for this session (the user chose so)." if (self.dir / "computer-ok").exists()
                     else "Each action asks the user first.")
        self._note("Checked what computer use needs")
        return ask_mcp._text("\n".join(lines))

    def _release(self, c: dict) -> dict:
        self.halted = "The agent handed the Mac back to the user for this turn. Do not use it again in this turn."
        self._note("The agent handed the Mac back to the user", always=True)
        return ask_mcp._text("Released: the user has the Mac again, and computer use is over for this turn.")

    def _snap(self, app_id: str) -> dict:
        """The app in front, and the target app's front window with a hash of a tiny screenshot of it (only that app's
        window, and the target is always an app on the chat's list)."""
        info = self.driver.info()
        win = next((w for w in self.driver.windows() if w.get("layer") == 0 and (w.get("id") or "").lower() == app_id.lower()
                    and (w.get("bounds") or [0, 0, 0, 0])[2] > 1 and (w.get("bounds") or [0, 0, 0, 0])[3] > 1), None)
        try:
            digest = self.driver.window_hash(win["wid"]) if win else ""
        except Exception:   # no Screen Recording permission: compare by front app and window only
            digest = ""
        return {"front": info.get("front_id") or "", "front_name": info.get("front") or "", "window": win["wid"] if win else None,
                "hash": digest}

    def _do(self, tool: str, args: dict, info: dict, app: dict) -> dict:
        if tool == "screenshot":
            win = app["window"]
            x, y, w, h = win["bounds"]
            data = base64.b64encode(self.driver.screenshot(win["wid"], w)).decode()
            return {"content": [{"type": "image", "data": data, "mimeType": "image/jpeg"},
                                {"type": "text", "text": f"The window of {app['name']} only, {w:g} x {h:g} points. Its top-left "
                                 f"corner is at ({x:g}, {y:g}) on the screen: a point (a, b) of this image is ({x:g} + a, "
                                 f"{y:g} + b) for click and scroll. {info.get('front') or 'No app'} is in front."}]}
        if tool == "click":
            self.driver.click(args["x"], args["y"], args["button"], args["count"])
        elif tool == "type":
            self.driver.type_text(args["text"])
        elif tool == "key":
            self.driver.key(args["parts"])
        elif tool == "scroll":
            n, d = args["amount"], args["direction"]
            self.driver.scroll(args["x"], args["y"], {"left": n, "right": -n}.get(d, 0), {"up": n, "down": -n}.get(d, 0))
        elif tool == "open_app":
            self.driver.open_app(app["id"])
        return ask_mcp._text("Done. Take a screenshot to see the result.")


OUTCOMES = {"changed": "the window changed.", "no_visible_change": "nothing visible changed in the window.",
            "focus_left_target": "another app is in front now.", "app_closed": "the app has no window open now.",
            "unknown": "whether the window changed is not known (without Screen Recording it cannot be compared)."}


def _outcome(before: dict, after: dict, app_id: str) -> str:
    """What an action did to its target app: changed | no_visible_change | focus_left_target | app_closed | unknown."""
    if after["window"] is None and before["window"] is not None:
        return "app_closed"
    if after["front"].lower() != app_id.lower() and before["front"].lower() == app_id.lower():
        return "focus_left_target"
    if after["window"] != before["window"]:
        return "changed"
    if not before["hash"] or not after["hash"]:   # no screenshot to compare (no Screen Recording)
        return "unknown"
    if after["hash"] != before["hash"]:
        return "changed"
    return "no_visible_change"


def _clean(tool: str, args: dict) -> tuple[dict, str]:
    """The arguments in plain types, or why they are wrong."""
    a = dict(args or {})
    try:
        if tool in ("click", "scroll"):
            a["x"], a["y"] = float(a["x"]), float(a["y"])
        if tool == "click":
            a["button"] = "right" if a.get("button") == "right" else "left"
            a["count"] = max(1, min(3, int(a.get("count") or 1)))
        if tool == "scroll":
            if a.get("direction") not in ("up", "down", "left", "right"):
                return a, "direction must be up, down, left or right"
            a["amount"] = max(1, min(20, int(a.get("amount") or 3)))
    except (KeyError, TypeError, ValueError):
        return a, f"{tool} needs numbers for x and y"
    if tool == "type":
        a["text"] = str(a.get("text") or "")
        if not a["text"] or len(a["text"]) > MAX_TEXT:
            return a, f"type needs text of 1 to {MAX_TEXT} characters"
    if tool == "key":
        a["combo"] = str(a.get("combo") or "")
        a["parts"] = parse_combo(a["combo"])
        if not a["parts"]:
            return a, "not a key combination: use modifiers (cmd, alt, ctrl, shift) and one key, e.g. cmd+s or enter"
    if tool == "open_app":
        a["name"] = " ".join(str(a.get("name") or "").split())
        if not a["name"] or len(a["name"]) > 64 or "/" in a["name"]:
            return a, "open_app needs an app's name (not a path)"
    return a, ""


def _describe(tool: str, args: dict, app: str) -> str:
    if tool == "screenshot":
        return f"take a screenshot of the window of {app}"
    if tool == "click":
        n = {1: "click", 2: "double-click", 3: "triple-click"}[args["count"]]
        return f"{'right-' if args['button'] == 'right' else ''}{n} at ({args['x']:g}, {args['y']:g}) in {app}"
    if tool == "type":
        t = args["text"]
        return f"type “{t if len(t) <= 200 else t[:200] + '…'}” in {app}"
    if tool == "key":
        return f"press {'+'.join(args['parts'])} in {app}"
    if tool == "scroll":
        return f"scroll {args['direction']} at ({args['x']:g}, {args['y']:g}) in {app}"
    return f"open {app}"


def handle(computer: Computer, msg: dict) -> dict:
    method, params = msg.get("method"), msg.get("params") or {}
    if method == "initialize":
        result = {"protocolVersion": params.get("protocolVersion") or "2025-06-18",
                  "capabilities": {"tools": {}}, "serverInfo": {"name": "practorum-mac", "version": "1"}}
    elif method == "tools/list":
        result = {"tools": TOOLS}
    elif method == "tools/call":
        result = computer.act(str(params.get("name") or ""),
                              params.get("arguments") if isinstance(params.get("arguments"), dict) else {})
    elif method == "ping":
        result = {}
    else:
        return {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": f"no method {method}"}}
    return {"jsonrpc": "2.0", "id": msg["id"], "result": result}


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="mac_mcp", description="MCP server: the agent operates apps on this Mac")
    p.add_argument("--dir", required=True, help="the chat's folder (meta.json, answers/)")
    p.add_argument("--log", required=True, help="the chat's messages.jsonl")
    p.add_argument("--timeout", type=float, default=600.0, help="seconds to wait for the user's OK")
    a = p.parse_args(argv)
    asker = ask_mcp.Asker(a.dir, a.log, timeout=a.timeout)
    computer = Computer(asker, MacDriver(), a.dir)
    pid_file = Path(a.dir) / "computer.pid"
    pid_file.write_text(str(os.getpid()))

    def stop(*_):   # the user's stop: say so in the chat, close what waits, then go
        computer.flush()
        asker.append({"event": "notice", "kind": "computer", "text": "Computer use stopped by the user"})
        asker.close()
        pid_file.unlink(missing_ok=True)
        os._exit(0)
    signal.signal(signal.SIGTERM, stop)
    try:
        ask_mcp.serve(asker, handler=lambda msg: handle(computer, msg))
    finally:
        computer.flush()
        if pid_file.is_file() and pid_file.read_text().strip() == str(os.getpid()):
            pid_file.unlink(missing_ok=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

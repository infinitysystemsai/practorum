#!/bin/sh
# Makes the programs mac.py starts, in "$1/built", as a build would leave them in a worktree; and the program that looks, in "$1".
set -eu
here=$(cd "$(dirname "$0")" && pwd); b="$1/built"; app="$b/Desk Test.app/Contents"
mkdir -p "$app/MacOS"
swiftc -o "$1/look" "$here/look.swift"
swiftc -o "$b/bare" "$here/../desk-app.swift"
cp "$b/bare" "$app/MacOS/desk-app"
cat > "$app/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>test.desk.built</string>
<key>CFBundleName</key><string>Desk Test</string><key>CFBundleExecutable</key><string>desk-app</string>
<key>CFBundlePackageType</key><string>APPL</string></dict></plist>
P
cat > "$b/window.py" <<P
import tkinter
w, n = tkinter.Tk(), [0]
w.title("Built by Python")
w.geometry("400x300+900+100")
said = tkinter.Label(w, text="Nothing yet")
def count():
    n[0] += 1
    said.config(text=f"Pressed {n[0]}")
said.pack()
tkinter.Button(w, text="Count", command=count).pack()
w.mainloop()
P
# starts a program that answers for itself, as the engine does for an agent (practorum/procs.py)
cat > "$b/disclaim.py" <<P
import ctypes, os, sys
c, attr, pid = ctypes.CDLL(None), ctypes.c_void_p(), ctypes.c_int()
c.posix_spawnattr_init(ctypes.byref(attr))
c.responsibility_spawnattrs_setdisclaim(ctypes.byref(attr), 1)
argv = (ctypes.c_char_p * 2)(os.fsencode(sys.argv[1]), None)
env = (ctypes.c_char_p * (len(os.environb) + 1))(*[k + b"=" + v for k, v in os.environb.items()], None)
print("started:", c.posix_spawn(ctypes.byref(pid), argv[0], None, ctypes.byref(attr), argv, env), flush=True)
P
cat > "$b/package.json" <<P
{"name": "built", "version": "1.0.0", "main": "main.js", "private": true}
P
cat > "$b/main.js" <<P
const { app, BrowserWindow } = require('electron')
app.whenReady().then(() => new BrowserWindow({ width: 500, height: 400, title: 'Built by Electron' }).loadFile('index.html'))
P
cat > "$b/index.html" <<P
<title>Built by Electron</title><p id="said">Nothing yet</p>
<button onclick="said.textContent = 'Pressed ' + (window.n = (window.n || 0) + 1)">Count</button>
P

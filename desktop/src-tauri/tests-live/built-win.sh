#!/bin/sh
# Windows programs for the live tests of desk/win/built.rs, built inside WSL as a run builds them. $1: the worktree to make.
set -e
wt=$1
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
mkdir -p "$wt/bin" "$wt/linked" "$wt/links" "$wt/scripts" "$wt/admin"
x86_64-w64-mingw32-gcc -O1 -mwindows -o "$wt/bin/built.exe" "$here/built-win.c"
# a link of WSL to a folder of the worktree, one to a program, and one inside a folder that would be copied
ln -s bin "$wt/out"
ln -s ../bin/built.exe "$wt/links/again.exe"
cp "$wt/bin/built.exe" "$wt/linked/built.exe"
ln -s /etc "$wt/linked/out"
printf '@echo off\r\n' > "$wt/scripts/run.bat"
# the same program, asking for administrator rights in its manifest
cat > "$tmp/admin.manifest" <<'M'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
</assembly>
M
printf '1 24 "%s"\n' "$tmp/admin.manifest" > "$tmp/admin.rc"
x86_64-w64-mingw32-windres "$tmp/admin.rc" -O coff -o "$tmp/admin.res"
x86_64-w64-mingw32-gcc -O1 -mwindows -o "$wt/admin/built.exe" "$here/built-win.c" "$tmp/admin.res"
ls -lR "$wt"

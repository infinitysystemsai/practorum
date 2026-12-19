#!/bin/sh
# Practorum's own copy of bubblewrap, which its AppArmor profile (/etc/apparmor.d/practorum-bwrap) lets create the
# user namespaces Ubuntu 24.04+ refuses to an unconfined bwrap. The app and the engine use it when it is there.
# shortcut: the copy is refreshed when Practorum is installed or updated, not when bubblewrap is; a dpkg trigger on
# /usr/bin/bwrap would follow bubblewrap's updates too.
set -e
if [ -x /usr/bin/bwrap ]; then
    install -d -m 0755 /usr/lib/practorum
    install -m 0755 /usr/bin/bwrap /usr/lib/practorum/bwrap
fi
# an AppArmor older than 4 (no user namespace rules) has nothing to allow: the profile is skipped there
if command -v apparmor_parser >/dev/null 2>&1 && [ -d /sys/kernel/security/apparmor ]; then
    apparmor_parser -r -W /etc/apparmor.d/practorum-bwrap 2>/dev/null || true
fi
exit 0

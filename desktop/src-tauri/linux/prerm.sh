#!/bin/sh
# Taking Practorum out takes out its copy of bubblewrap and unloads that copy's AppArmor profile (see postinst.sh).
set -e
case "$1" in
    remove|deconfigure)
        if command -v apparmor_parser >/dev/null 2>&1 && [ -d /sys/kernel/security/apparmor ]; then
            apparmor_parser -R /etc/apparmor.d/practorum-bwrap 2>/dev/null || true
        fi
        rm -f /usr/lib/practorum/bwrap
        rmdir /usr/lib/practorum 2>/dev/null || true
        ;;
esac
exit 0

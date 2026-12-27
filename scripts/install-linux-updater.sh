#!/usr/bin/env bash
# Turns on, or removes, the systemd user timer that keeps Radio at its newest release (linux-update.sh).
# It copies the updater, so this checkout can go afterwards; run it again to take a newer updater.
#
# Usage: install-linux-updater.sh [--uninstall]
#   --uninstall  remove the timer and the updater; Radio stays
set -euo pipefail
export LC_ALL=C
# Folders made here hold what this account runs, so no other account may write to them.
umask go-w

usage() {
    echo 'usage: scripts/install-linux-updater.sh [--uninstall]' >&2
    exit 2
}
uninstall=0
case "$#:${1:-}" in
    0:) ;;
    1:--uninstall) uninstall=1 ;;
    *) usage ;;
esac
stop() {
    printf 'install-linux-updater: %s\n' "$1" >&2
    exit "${2:-1}"
}
[ "$(uname -s)" = Linux ] || stop 'this updates Radio on Linux only'
# `radio install` takes the same characters: systemd reads others in a unit's paths in its own way.
[[ "${HOME:-}" =~ ^/[A-Za-z0-9/._+-]*$ ]] || stop 'HOME is not a plain path'

here=$(cd "$(dirname "$0")" && pwd -P)
readonly name=ai.awna.radio.updater
systemctl=${RADIO_SYSTEMCTL:-systemctl}
units="${HOME:?}/.config/systemd/user"
program="${HOME:?}/.local/libexec/radio-updater"
"$systemctl" --user show-environment > /dev/null 2>&1 || stop 'no user service manager for this user' 3

# A masked unit is a link to /dev/null, and writing over it or removing it would undo that.
for unit in service timer; do
    [ ! -L "$units/$name.$unit" ] || stop "$name.$unit is masked or a link; remove that first"
done

if [ "$uninstall" -eq 1 ]; then
    if [ -e "$units/$name.timer" ]; then
        "$systemctl" --user disable --now "$name.timer" > /dev/null 2>&1 || stop 'the timer could not be turned off'
    fi
    # Turning the timer off first means no new update starts after this check.
    case "$("$systemctl" --user is-active "$name.service" 2> /dev/null)" in
        active | activating) stop 'Radio is updating now, and the timer is off; run this again when it is done' ;;
    esac
    rm -f "${units:?}/${name:?}.timer" "${units:?}/${name:?}.service"
    rm -rf "${program:?}" "${HOME:?}/.local/state/radio-updater"
    "$systemctl" --user daemon-reload || stop 'systemd could not read its units again'
    printf '%s\n' 'Radio no longer updates itself. Radio itself is still installed.' \
        'If no other app here uses it, remove it with: radio uninstall --app radio-updater'
    exit 0
fi

for tool in curl tar gzip sha256sum; do
    command -v "$tool" > /dev/null 2>&1 || stop "$tool is missing; the updater needs it"
done
mkdir -p "$program" "$units"
# Each file is written beside its place and moved over it, so a running update keeps the copy it started with.
place() {
    local copy
    copy=$(mktemp "$(dirname "$2")/.$(basename "$2").XXXXXX")
    if ! cp "$1" "$copy" || ! chmod "$3" "$copy" || ! mv -f "$copy" "$2"; then
        rm -f "${copy:?}"
        stop "$2 could not be written"
    fi
}
place "$here/linux-update.sh" "$program/linux-update.sh" 755
for unit in service timer; do
    place "$here/systemd/$name.$unit" "$units/$name.$unit" 644
done
"$systemctl" --user daemon-reload || stop 'systemd could not read its units again'
"$systemctl" --user enable --now "$name.timer" || stop "$name.timer could not be turned on"
printf '%s\n' 'Radio now looks for a newer release every hour.' \
    "To look now: systemctl --user start $name.service" \
    "To see what it did: journalctl --user -u $name.service"
user=$(id -un)
if [ "$(loginctl show-user "$user" -p Linger --value 2> /dev/null)" != yes ]; then
    printf '%s\n' "This runs only while $user is logged in. To keep it running: loginctl enable-linger $user" >&2
fi

#!/usr/bin/env bash
# Keeps Radio at its newest release on a Linux computer. A systemd user timer runs it (install-linux-updater.sh).
#
# It reads the newest release's tag, downloads that release's archive for this kind of computer, checks it against
# the release's SHA256SUMS, and runs `radio install` from it. That command decides what happens next: it never
# replaces a newer Radio, and it puts the older one back when a new one doesn't start.
#
# Usage: linux-update.sh [--force]
#   --force  install the newest release again, even when it is installed or failed today
#
# In ~/.local/state/radio-updater:
#   installed-tag  the newest release this updater installed, or found no newer than the Radio already here
#   failed-tag     a release that did not install, or whose archive is no good; it is tried again after a day
#   last-failure   when, which release and why; gone after the next good run
set -euo pipefail
export LC_ALL=C
# Folders made here hold what this account runs, so no other account may write to them.
umask go-w

usage() {
    echo 'usage: linux-update.sh [--force]' >&2
    exit 2
}
force=0
case "$#:${1:-}" in
    0:) ;;
    1:--force) force=1 ;;
    *) usage ;;
esac

say() {
    printf 'radio-updater: %s\n' "$1"
}
stop() {
    say "$1" >&2
    exit 1
}
[ "$(uname -s)" = Linux ] || stop 'this updates Radio on Linux only'
[ -n "${HOME:-}" ] || stop 'HOME is not set'
readonly releases=https://github.com/awna-ai/radio/releases
readonly app=radio-updater
state="${HOME:?}/.local/state/radio-updater"
mkdir -p "$state"
chmod 700 "$state"
# A run that was killed leaves its work folder; none runs for a day. One that can't be removed stops nothing.
find "${state:?}" -maxdepth 1 -name 'work.*' -mmin +1440 -exec rm -rf {} + || true
work=$(mktemp -d "$state/work.XXXXXX")
# An archive can hold a folder that isn't writable, and nothing in one can be removed.
clear_work() {
    [ -d "$work" ] || return 0
    find "${work:?}" -type d -exec chmod u+rwx {} \; || true
    rm -rf "${work:?}" || true
}
trap clear_work EXIT

tag=''
at_fault=''
fail() {
    # The download goes first: it may be what filled the disk. A reason that can't be written is still said.
    clear_work
    [ -z "$at_fault" ] || printf '%s\n' "$at_fault" > "$state/failed-tag" || true
    printf '%s %s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "${tag:--}" "$1" > "$state/last-failure" || true
    stop "${tag:+$tag: }$1"
}
# For a failure that is the release's own, which the next run would only meet again: it waits a day.
refuse() {
    at_fault=$tag
    fail "$1"
}
# A run that finds nothing wrong and nothing to do.
fine() {
    rm -f "${state:?}/last-failure"
    exit 0
}

for tool in curl tar gzip sha256sum; do
    command -v "$tool" > /dev/null 2>&1 || fail "$tool is missing"
done
# Radio needs a program to run for each app that uses it. This one takes no messages, so it is one that refuses.
handler=$(type -P false) || fail 'false is missing'
machine=$(uname -m)
case "$machine" in
    x86_64) arch=x86_64 ;;
    aarch64 | arm64) arch=arm64 ;;
    *) fail "Radio has no release for $machine" ;;
esac

# Asks for one address and leaves where it redirects to in `sent`: curl without the person's own settings file, over
# https only, with limits on time and size. $1 is what to say when the answer refuses. It goes by the answer's status,
# since curl's exit for a refusal differs between versions. The network, or a busy server, is not a failure; any other
# curl exit is, such as 60, a certificate that does not check out.
sent=''
get() {
    local refused=$1 told status code=0
    shift
    told=$(curl -q --silent --show-error --proto '=https' --tlsv1.2 --connect-timeout 20 \
        -w '%{http_code} %{redirect_url}' "$@") || code=$?
    status=${told%% *}
    sent=${told#* }
    case "$status" in
        429) ;;
        4??) fail "$refused" ;;
        2?? | 3??) [ "$code" -ne 0 ] || return 0 ;;
    esac
    case "$code" in
        0 | 5 | 6 | 7 | 16 | 18 | 28 | 35 | 52 | 55 | 56 | 92) ;;
        *) fail "$refused (curl exit $code)" ;;
    esac
    say "GitHub could not be reached (curl exit $code, status ${status:-none}); the next run tries again"
    exit 0
}

get 'the newest release could not be read' --max-time 60 --max-filesize 1000000 -o /dev/null "$releases/latest"
number='(0|[1-9][0-9]*)'
found=${sent#"$releases/tag/"}
if [ "$found" = "$sent" ] || ! [[ "$found" =~ ^v$number\.$number\.$number$ ]]; then
    fail 'the newest release could not be read'
fi
tag=$found

if [ "$force" -eq 0 ]; then
    [ "$(cat "$state/installed-tag" 2> /dev/null)" != "$tag" ] || fine
    if [ "$(cat "$state/failed-tag" 2> /dev/null)" = "$tag" ] &&
        [ -n "$(find "$state/failed-tag" -mmin -1440)" ]; then
        exit 0
    fi
fi
# `radio install` starts nothing that is turned off either; asking first saves the download.
case "$("${RADIO_SYSTEMCTL:-systemctl}" --user is-enabled ai.awna.radio.service 2> /dev/null)" in
    masked*)
        say "Radio is turned off on this computer, so $tag was not installed"
        fine
        ;;
esac

folder="radio-$tag-linux-$arch"
archive="$folder.tar.gz"
download() {
    get 'the release files could not be downloaded' --location --proto-redir '=https' --max-time "$2" --max-filesize "$3" \
        -o "$work/$1" "$releases/download/$tag/$1"
}
download SHA256SUMS 60 1000000
want=$(awk -v name="$archive" '$2 == name { print $1 }' "$work/SHA256SUMS")
if [ -z "$want" ]; then
    say "$tag has no copy for this computer ($archive)"
    fine
fi
[[ "$want" =~ ^[0-9a-f]{64}$ ]] || fail 'the checksum file is not readable'
download "$archive" 600 200000000
got=$(sha256sum "$work/$archive")
[ "${got%% *}" = "$want" ] || refuse 'the archive does not match its checksum'
if ! tar -xzf "$work/$archive" -C "$work" "$folder/radio"; then
    # Reading radio out writes nothing. When all of it can be read, what stopped the unpacking is here, such as a full
    # disk. Listing it would not do: a hard link is listed, and has nothing to read.
    bytes=$(tar -xzOf "$work/$archive" "$folder/radio" 2> /dev/null | wc -c) || bytes=0
    [ "$bytes" -eq 0 ] || fail 'the archive could not be unpacked'
    refuse 'the archive holds no radio that can be unpacked'
fi
radio="$work/$folder/radio"
[ -f "$radio" ] && [ ! -L "$radio" ] && [ -x "$radio" ] || refuse 'the archive holds no radio that can be run'

code=0
answer=$("$radio" install --app "$app" --app-version "${tag#v}" --handler "$handler" 2>&1) || code=$?
printf '%s\n' "$answer"
if [ "$code" -ne 0 ]; then
    # Exit 3 is no user service manager, which says nothing about the release.
    [ "$code" -ne 3 ] || fail "the release did not install (exit $code)"
    refuse "the release did not install (exit $code)"
fi
clear_work
rm -f "${state:?}/failed-tag" "${state:?}/last-failure"
case "$answer" in
    # Not installed yet: a run after it is turned on does it.
    *'radio is turned off on this computer'*) ;;
    *)
        printf '%s\n' "$tag" > "$state/installed-tag" ||
            fail 'Radio was installed, but that could not be written down, so the next run installs it again'
        ;;
esac

#!/usr/bin/env bash
set -u -o pipefail

# Checks the Linux updater and its installer with a stand-in curl, uname, systemctl and loginctl, and a stand-in
# radio packed as a release packs it. It reaches no network, no service manager and no installed Radio.
root=$(cd "$(dirname "$0")/.." && pwd -P)
tmp=$(mktemp -d)
tmp=$(cd "$tmp" && pwd -P)
trap 'find "$tmp" -type d -exec chmod u+w {} +; rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/calls" "$tmp/site"
export STUB_ROOT="$tmp"
# Where a stand-in finds the tool it stands in for.
export STUB_PATH="$PATH"
export PATH="$tmp/bin:$PATH"
unset RADIO_SYSTEMCTL
failed=0
cases=0
releases=https://github.com/awna-ai/radio/releases

fail() {
    printf 'FAIL: %s: %s\n' "$case_name" "$1" >&2
    failed=1
}
begin() {
    case_name=$1
    cases=$((cases + 1))
}

cat > "$tmp/bin/uname" <<'STUB'
#!/usr/bin/env bash
case "$*" in
    -s) printf '%s\n' "${STUB_OS:-Linux}" ;;
    -m) printf '%s\n' "${STUB_ARCH:-x86_64}" ;;
    *) exit 64 ;;
esac
STUB

# It answers the newest-release address with a redirect, and any other address with a file of the stand-in site. It
# prints the status and redirect address as asked. STUB_LATEST_HTTP and STUB_FILE_HTTP set the status of an answer;
# STUB_LATEST_CODE and STUB_FILE_CODE end the request before one. Without --fail, a refusal's page is saved and the
# exit is 0; with it, the exit differs between curl versions, so 56 here, as seen from a real one.
cat > "$tmp/bin/curl" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$STUB_ROOT/calls/curl"
out=
url=
format=
refusal=0
follow=0
first=$1
while [ "$#" -gt 0 ]; do
    case "$1" in
        -o | --output) out=$2; shift ;;
        -w | --write-out) format=$2; shift ;;
        --fail) refusal=56 ;;
        --location) follow=1 ;;
        https://*) url=$1 ;;
    esac
    shift
done
[ "$first" = -q ] || exit 90
[ -n "$out" ] && [ -n "$url" ] || exit 91
[ "$format" = '%{http_code} %{redirect_url}' ] || exit 92
end() {
    printf '%s %s' "$1" "$2"
    exit "$3"
}
case "$url" in
    */releases/latest)
        [ "${STUB_LATEST_CODE:-0}" -eq 0 ] || end 000 '' "$STUB_LATEST_CODE"
        [ -z "${STUB_LATEST_HTTP:-}" ] || end "$STUB_LATEST_HTTP" '' "$refusal"
        end 302 "${STUB_LATEST-https://github.com/awna-ai/radio/releases/tag/v1.2.0}" 0
        ;;
    *)
        [ "${STUB_FILE_CODE:-0}" -eq 0 ] || end "${STUB_FILE_HTTP:-000}" '' "$STUB_FILE_CODE"
        # GitHub serves release files from another address, so a request that does not follow it gets nothing.
        [ "$follow" = 1 ] || end 302 https://example.invalid/file 0
        file="$STUB_ROOT/site/${url#https://github.com/awna-ai/radio/releases/download/}"
        [ -f "$file" ] || STUB_FILE_HTTP=404
        if [ -n "${STUB_FILE_HTTP:-}" ]; then
            printf 'a page\n' > "$out"
            end "$STUB_FILE_HTTP" '' "$refusal"
        fi
        cp "$file" "$out"
        end 200 '' 0
        ;;
esac
STUB

cat > "$tmp/bin/systemctl" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$STUB_ROOT/calls/systemctl"
case "$*" in
    '--user is-enabled ai.awna.radio.service')
        printf '%s\n' "${STUB_ENABLED:-enabled}"
        [ "${STUB_ENABLED:-enabled}" = enabled ]
        ;;
    '--user show-environment') exit "${STUB_SESSION_CODE:-0}" ;;
    '--user is-active ai.awna.radio.updater.service')
        printf '%s\n' "${STUB_ACTIVE:-inactive}"
        [ "${STUB_ACTIVE:-inactive}" = active ]
        ;;
    '--user daemon-reload') exit "${STUB_RELOAD_CODE:-0}" ;;
    '--user enable --now ai.awna.radio.updater.timer') exit "${STUB_ENABLE_CODE:-0}" ;;
    '--user disable --now ai.awna.radio.updater.timer') exit "${STUB_DISABLE_CODE:-0}" ;;
    *) exit 64 ;;
esac
STUB

cat > "$tmp/bin/loginctl" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "${STUB_LINGER:-yes}"
STUB

# STUB_TAR_FULL makes unpacking fail as it does on a full disk; the archive can still be listed.
cat > "$tmp/bin/tar" <<'STUB'
#!/usr/bin/env bash
if [ -n "${STUB_TAR_FULL:-}" ] && [ "$1" = -xzf ]; then
    echo 'tar: radio: Cannot write: No space left on device' >&2
    exit 2
fi
PATH=$STUB_PATH exec tar "$@"
STUB

# The first time a run removes its work folder, this notes what the run had written down by then.
cat > "$tmp/bin/rm" <<'STUB'
#!/usr/bin/env bash
noted="$STUB_ROOT/calls/before-removal"
case "$*" in
    "-rf $HOME/.local/state/radio-updater/work."*) [ -e "$noted" ] || ls "$HOME/.local/state/radio-updater" > "$noted" ;;
esac
PATH=$STUB_PATH exec rm "$@"
STUB

# macOS before 15 has no sha256sum; Linux always does.
if ! command -v sha256sum > /dev/null 2>&1; then
    printf '#!/bin/sh\nexec shasum -a 256 "$@"\n' > "$tmp/bin/sha256sum"
fi
chmod 755 "$tmp/bin/"*

# Packs a stand-in radio for one tag and kind of computer, and adds it to that tag's checksum file.
publish() {
    local tag=$1 arch=$2
    local folder="radio-$tag-linux-$arch" site="$tmp/site/$tag"
    mkdir -p "$site" "$tmp/stage/$folder"
    cat > "$tmp/stage/$folder/radio" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$STUB_ROOT/calls/radio"
printf '%s\n' "$0" >> "$STUB_ROOT/calls/radio-path"
printf '%s\n' "${STUB_SAYS:-radio 1.2.0 installed for radio-updater}"
exit "${STUB_INSTALL_CODE:-0}"
STUB
    chmod "${3:-755}" "$tmp/stage/$folder/radio"
    printf 'licence\n' > "$tmp/stage/$folder/LICENSE"
    tar -czf "$site/$folder.tar.gz" -C "$tmp/stage" "$folder"
    (cd "$site" && sha256sum "$folder.tar.gz") >> "$site/SHA256SUMS"
}

updater="$root/scripts/linux-update.sh"
state=''
homes=0
new_home() {
    homes=$((homes + 1))
    HOME="$tmp/home-$homes"
    export HOME
    mkdir -p "$HOME"
    state="$HOME/.local/state/radio-updater"
}
clear_calls() {
    rm -f "$tmp/calls/"*
}
run() {
    clear_calls
    status=0
    bash "$updater" "$@" > "$tmp/out" 2> "$tmp/err" || status=$?
    # Whatever happened, nothing half-downloaded is left behind.
    if [ -d "$state" ] && [ -n "$(find "$state" -name 'work.*' -print)" ]; then
        fail 'a work folder was left behind'
    fi
}
exits() {
    [ "$status" -eq "$1" ] || fail "exit $status, want $1: $(cat "$tmp/out" "$tmp/err")"
}
says() {
    grep -F -q -- "$1" "$tmp/out" "$tmp/err" || fail "does not say: $1"
}
silent() {
    [ ! -s "$tmp/out" ] && [ ! -s "$tmp/err" ] || fail "said: $(cat "$tmp/out" "$tmp/err")"
}
installs() {
    [ -f "$tmp/calls/radio" ] || fail 'the release was not installed'
}
installs_nothing() {
    [ ! -e "$tmp/calls/radio" ] || fail 'something was installed'
}
downloads() {
    [ "$(grep -c -F "$releases/download/" "$tmp/calls/curl" 2> /dev/null)" -eq "$1" ] \
        || fail "not $1 downloads: $(cat "$tmp/calls/curl" 2> /dev/null)"
}
holds() {
    [ "$(cat "$state/$1" 2> /dev/null)" = "$2" ] || fail "$1 holds '$(cat "$state/$1" 2> /dev/null)', want '$2'"
}
holds_no() {
    [ ! -e "$state/$1" ] || fail "$1 exists: $(cat "$state/$1")"
}
# The download may be what filled the disk, so it goes before anything is written down.
removes_work_before() {
    [ -f "$tmp/calls/before-removal" ] || fail 'the work folder was not removed'
    ! grep -F -x -q -- "$1" "$tmp/calls/before-removal" || fail "$1 was written before the work folder was removed"
}
reports() {
    grep -E -q "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z $1$" "$state/last-failure" 2> /dev/null \
        || fail "last-failure holds '$(cat "$state/last-failure" 2> /dev/null)', want '$1'"
}

publish v1.2.0 x86_64
publish v1.2.0 arm64
publish v1.3.0 x86_64

begin 'a first run installs the newest release through its own install command'
new_home
run
exits 0
handler=$(type -P false)
[ "$(cat "$tmp/calls/radio")" = "install --app radio-updater --app-version 1.2.0 --handler $handler" ] \
    || fail "install was called as: $(cat "$tmp/calls/radio")"
downloads 2
grep -F -q "$releases/download/v1.2.0/radio-v1.2.0-linux-x86_64.tar.gz" "$tmp/calls/curl" || fail 'the wrong archive'
grep -v -F -- "--proto =https" "$tmp/calls/curl" && fail 'a request could leave https'
grep -F "$releases/download/" "$tmp/calls/curl" | grep -v -F -- '--proto-redir =https' && fail 'a redirect could leave https'
grep -v -E -- '--max-filesize [0-9]+' "$tmp/calls/curl" && fail 'a request has no size limit'
grep -v -E -- '--max-time [0-9]+' "$tmp/calls/curl" && fail 'a request has no time limit'
holds installed-tag v1.2.0
removes_work_before installed-tag
holds_no failed-tag
holds_no last-failure
says 'radio 1.2.0 installed for radio-updater'
mode=$(stat -c '%a' "$state" 2> /dev/null) || mode=$(stat -f '%Lp' "$state")
[ "$mode" = 700 ] || fail "the state folder is $mode"

begin 'the same newest release is asked for once and nothing is downloaded'
run
exits 0
silent
downloads 0
installs_nothing

begin 'any run that finds nothing wrong clears an older failure'
for clean in installed masked nocopy; do
    printf 'old\n' > "$state/last-failure"
    case "$clean" in
        installed) run ;;
        masked) STUB_ENABLED=masked run --force ;;
        nocopy) STUB_ARCH=arm64 STUB_LATEST="$releases/tag/v1.3.0" run --force ;;
    esac
    exits 0
    installs_nothing
    holds_no last-failure
done

begin 'a failure that cannot be written down is still said'
mkdir "$state/last-failure"
STUB_LATEST_HTTP=404 run
exits 1
says 'radio-updater: the newest release could not be read'
rmdir "$state/last-failure"

begin 'a missing tool is a failure that shows'
mkdir "$tmp/nocurl"
for dir in "$tmp/bin" /usr/bin /bin /sbin; do
    for path in "$dir"/*; do
        tool=${path##*/}
        [ "$tool" = curl ] || [ -e "$tmp/nocurl/$tool" ] || [ -L "$tmp/nocurl/$tool" ] || ln -s "$path" "$tmp/nocurl/$tool"
    done
done
PATH="$tmp/nocurl" run
exits 1
reports '- curl is missing'
mv "$tmp/nocurl/gzip" "$tmp/held"
ln -s "$tmp/bin/curl" "$tmp/nocurl/curl"
PATH="$tmp/nocurl" run
exits 1
reports '- gzip is missing'
rm -f "$tmp/nocurl/curl"
mv "$tmp/held" "$tmp/nocurl/gzip"
rm -f "$state/last-failure"

begin 'a newer release is installed'
STUB_LATEST="$releases/tag/v1.3.0" run
exits 0
installs
holds installed-tag v1.3.0

begin '--force installs the same release again'
STUB_LATEST="$releases/tag/v1.3.0" run --force
exits 0
installs

begin 'each kind of computer takes its own archive'
new_home
for arch in aarch64 arm64; do
    STUB_ARCH=$arch run --force
    exits 0
    installs
    grep -F -q "/radio-v1.2.0-linux-arm64.tar.gz" "$tmp/calls/curl" || fail "$arch took the wrong archive"
done

begin 'a kind of computer with no release is named'
new_home
STUB_ARCH=riscv64 run
exits 1
reports '- Radio has no release for riscv64'
installs_nothing

begin 'only Linux is updated this way'
new_home
STUB_OS=Darwin run
exits 1
says 'Linux'
[ ! -e "$tmp/calls/curl" ] || fail 'it asked for a release'
[ ! -e "$state" ] || fail 'it made a state folder'

begin 'an archive that does not match its checksum is never run'
new_home
cp -R "$tmp/site/v1.2.0" "$tmp/good"
printf 'x' >> "$tmp/site/v1.2.0/radio-v1.2.0-linux-x86_64.tar.gz"
run
exits 1
installs_nothing
holds_no installed-tag
reports 'v1.2.0 the archive does not match its checksum'
rm -rf "$tmp/site/v1.2.0"
cp -R "$tmp/good" "$tmp/site/v1.2.0"

begin 'it is not downloaded again for a day'
holds failed-tag v1.2.0
run
exits 0
silent
downloads 0
installs_nothing

begin 'the next good run clears the failure'
touch -t 202001010000 "$state/failed-tag"
run
exits 0
installs
holds_no last-failure
holds installed-tag v1.2.0

begin 'a checksum file that names the archive twice, or without a checksum, is refused'
for sums in twice short; do
    new_home
    if [ "$sums" = twice ]; then
        cat "$tmp/good/SHA256SUMS" "$tmp/good/SHA256SUMS" > "$tmp/site/v1.2.0/SHA256SUMS"
    else
        printf 'abc  radio-v1.2.0-linux-x86_64.tar.gz\n' > "$tmp/site/v1.2.0/SHA256SUMS"
    fi
    run
    exits 1
    downloads 1
    installs_nothing
    reports 'v1.2.0 the checksum file is not readable'
done

begin 'a release with no copy for this computer installs nothing, and is not a failure'
new_home
printf '%064d  radio-v1.2.0-macos-arm64.tar.gz\n%064d  my-radio-v1.2.0-linux-x86_64.tar.gz\n' 0 0 \
    > "$tmp/site/v1.2.0/SHA256SUMS"
run
exits 0
says 'v1.2.0 has no copy for this computer'
downloads 1
installs_nothing
holds_no installed-tag
holds_no last-failure
cp "$tmp/good/SHA256SUMS" "$tmp/site/v1.2.0/SHA256SUMS"

begin 'no network is not a failure, and neither is a server that is busy'
new_home
unreached() {
    exits 0
    says 'could not be reached'
    installs_nothing
    holds_no last-failure
}
for code in 5 6 7 16 18 28 35 52 55 56 92; do
    STUB_LATEST_CODE=$code run
    unreached
done
STUB_FILE_CODE=28 run
unreached
# A download cut short has a good status and a bad exit.
STUB_FILE_CODE=18 STUB_FILE_HTTP=200 run
unreached
for http in 429 500 503; do
    STUB_LATEST_HTTP=$http run
    unreached
    STUB_FILE_HTTP=$http run
    unreached
done
# It says nothing about an older failure either.
printf 'old\n' > "$state/last-failure"
STUB_LATEST_CODE=6 run
exits 0
holds last-failure old

begin 'a connection that cannot be trusted, or a file over the limit, is a failure'
for code in 1 2 23 60 63 77; do
    new_home
    STUB_LATEST_CODE=$code run
    exits 1
    reports "- the newest release could not be read \\(curl exit $code\\)"
    STUB_FILE_CODE=$code STUB_FILE_HTTP=200 run
    exits 1
    reports "v1.2.0 the release files could not be downloaded \\(curl exit $code\\)"
    installs_nothing
done

begin 'an answer that refuses is a failure'
for http in 403 404; do
    new_home
    STUB_LATEST_HTTP=$http run
    exits 1
    reports '- the newest release could not be read'
    STUB_FILE_HTTP=$http run
    exits 1
    downloads 1
    reports 'v1.2.0 the release files could not be downloaded'
    installs_nothing
done

begin 'a release whose archive is missing is a failure'
new_home
mv "$tmp/site/v1.2.0/radio-v1.2.0-linux-x86_64.tar.gz" "$tmp/kept.tar.gz"
run
exits 1
downloads 2
reports 'v1.2.0 the release files could not be downloaded'
mv "$tmp/kept.tar.gz" "$tmp/site/v1.2.0/radio-v1.2.0-linux-x86_64.tar.gz"

begin 'only a release address of this repository names a tag'
for latest in '' "$releases" https://github.com/awna-ai/other/releases/tag/v1.2.0 \
    https://example.invalid/awna-ai/radio/releases/tag/v1.2.0 "$releases/tag/1.2.0" "$releases/tag/v1.2" \
    "$releases/tag/v1.2.0-rc1" "$releases/tag/v01.2.0" "$releases/tag/v1.2.0/../x"; do
    new_home
    rm -rf "$state"
    STUB_LATEST=$latest run
    exits 1
    downloads 0
    installs_nothing
    reports '- the newest release could not be read'
done

begin 'a release that does not install is not tried again for a day'
new_home
STUB_INSTALL_CODE=1 STUB_SAYS='radio: Radio could not be restarted' run
exits 1
installs
says 'radio: Radio could not be restarted'
holds failed-tag v1.2.0
removes_work_before failed-tag
removes_work_before last-failure
holds_no installed-tag
reports 'v1.2.0 the release did not install \(exit 1\)'
run
exits 0
silent
downloads 0
installs_nothing
reports 'v1.2.0 the release did not install \(exit 1\)'
touch -t 202001010000 "$state/failed-tag"
run
exits 0
installs
holds installed-tag v1.2.0
holds_no failed-tag

begin 'a release that does not install is still named when that cannot be written down'
new_home
mkdir -p "$state/failed-tag"
STUB_INSTALL_CODE=1 run
exits 1
installs
says 'radio-updater: v1.2.0: the release did not install (exit 1)'
reports 'v1.2.0 the release did not install \(exit 1\)'

begin 'an install that cannot be written down says so'
new_home
mkdir -p "$state/installed-tag"
run
exits 1
installs
says 'radio-updater: v1.2.0: Radio was installed, but that could not be written down'
reports 'v1.2.0 Radio was installed, but that could not be written down, so the next run installs it again'
holds_no failed-tag

begin '--force and a newer release both try again at once'
new_home
STUB_INSTALL_CODE=1 run
run --force
exits 0
installs
STUB_INSTALL_CODE=1 run --force
STUB_LATEST="$releases/tag/v1.3.0" run
exits 0
installs
holds installed-tag v1.3.0

begin 'with no user service manager the next run tries again'
new_home
STUB_INSTALL_CODE=3 run
exits 1
holds_no failed-tag
reports 'v1.2.0 the release did not install \(exit 3\)'
run
exits 0
installs

begin 'a Radio that is turned off is left alone'
new_home
for enabled in masked masked-runtime; do
    STUB_ENABLED=$enabled run
    exits 0
    says 'turned off'
    downloads 0
    installs_nothing
done
STUB_SAYS='radio is turned off on this computer, so it was not started or upgraded' run
exits 0
installs
holds_no installed-tag

begin 'RADIO_SYSTEMCTL names the service manager'
new_home
printf '#!/bin/sh\necho masked\nexit 1\n' > "$tmp/other-systemctl"
chmod 755 "$tmp/other-systemctl"
RADIO_SYSTEMCTL="$tmp/other-systemctl" run
exits 0
says 'turned off'
installs_nothing

begin 'an archive that cannot be unpacked here is not the fault of the release'
new_home
STUB_TAR_FULL=1 run
exits 1
installs_nothing
says 'No space left on device'
reports 'v1.2.0 the archive could not be unpacked'
holds_no failed-tag
run
exits 0
installs

begin 'an archive without a runnable radio is refused, and not downloaded again for a day'
mkdir -p "$tmp/site/v1.4.0" "$tmp/odd/radio-v1.4.0-linux-x86_64"
for kind in missing link plain damaged hardlink folder; do
    new_home
    folder="$tmp/odd/radio-v1.4.0-linux-x86_64"
    rm -f "$folder/radio"
    printf 'x\n' > "$folder/LICENSE"
    members=(radio-v1.4.0-linux-x86_64)
    case "$kind" in
        link) ln -s /usr/bin/true "$folder/radio" ;;
        plain) printf 'x\n' > "$folder/radio" ;;
        # Listed, but only LICENSE holds its bytes, so it can't be unpacked by itself.
        hardlink)
            ln "$folder/LICENSE" "$folder/radio"
            members=("${members[0]}/LICENSE" "${members[0]}/radio")
            ;;
        # Nothing in it can be removed until it can be written to.
        folder)
            mkdir "$folder/radio"
            printf 'x\n' > "$folder/radio/file"
            chmod 555 "$folder/radio"
            ;;
    esac
    tar -czf "$tmp/site/v1.4.0/radio-v1.4.0-linux-x86_64.tar.gz" -C "$tmp/odd" "${members[@]}"
    [ "$kind" != damaged ] || printf 'x\n' > "$tmp/site/v1.4.0/radio-v1.4.0-linux-x86_64.tar.gz"
    (cd "$tmp/site/v1.4.0" && sha256sum radio-v1.4.0-linux-x86_64.tar.gz > SHA256SUMS)
    STUB_LATEST="$releases/tag/v1.4.0" run
    exits 1
    holds_no installed-tag
    case "$kind" in
        missing | damaged | hardlink) reports 'v1.4.0 the archive holds no radio that can be unpacked' ;;
        *) reports 'v1.4.0 the archive holds no radio that can be run' ;;
    esac
    holds failed-tag v1.4.0
    STUB_LATEST="$releases/tag/v1.4.0" run
    exits 0
    silent
    downloads 0
done
chmod 755 "$tmp/odd/radio-v1.4.0-linux-x86_64/radio"

begin 'an old work folder is swept and a new one is left'
new_home
mkdir -p "$state/work.old"
touch -t 202001010000 "$state/work.old"
clear_calls
bash "$updater" > /dev/null 2>&1
[ ! -e "$state/work.old" ] || fail 'the old work folder is still there'
mkdir -p "$state/work.stuck/full"
printf 'x\n' > "$state/work.stuck/full/file"
chmod 555 "$state/work.stuck/full"
touch -t 202001010000 "$state/work.stuck"
bash "$updater" > /dev/null 2>&1 || fail 'a folder that cannot be removed stopped the run'
chmod 755 "$state/work.stuck/full"
mkdir "$state/work.new"
# Two hours old: longer than any run takes, and still left for the rest of the day.
perl -e 'utime(time - 7200, time - 7200, $ARGV[0]) == 1 or die' "$state/work.new"
bash "$updater" > /dev/null 2>&1
[ -d "$state/work.new" ] || fail 'a work folder that may be in use was removed'

begin 'any other argument is refused before anything is read'
new_home
for args in message --now '--force --force'; do
    # Radio would run a handler as `<handler> message`.
    # shellcheck disable=SC2086
    run $args
    exits 2
    says 'usage:'
    [ ! -e "$tmp/calls/curl" ] || fail "$args asked for a release"
done

installer="$root/scripts/install-linux-updater.sh"
units=''
new_install_home() {
    new_home
    units="$HOME/.config/systemd/user"
    script="$HOME/.local/libexec/radio-updater/linux-update.sh"
}
install_run() {
    clear_calls
    status=0
    bash "$installer" "$@" > "$tmp/out" 2> "$tmp/err" || status=$?
}
called() {
    grep -F -x -q -- "$1" "$tmp/calls/systemctl" 2> /dev/null || fail "systemctl was not called: $1"
}
nothing_written() {
    [ -z "$(find "$HOME" -type f -print)" ] || fail "files were written: $(find "$HOME" -type f -print)"
}

begin 'the installer copies the updater and turns its timer on'
new_install_home
install_run
exits 0
cmp -s "$updater" "$script" || fail 'the updater was not copied'
[ -x "$script" ] || fail 'the updater cannot be run'
for unit in service timer; do
    cmp -s "$root/scripts/systemd/ai.awna.radio.updater.$unit" "$units/ai.awna.radio.updater.$unit" \
        || fail "the $unit unit was not copied"
done
[ "$(sed -n '/daemon-reload/=' "$tmp/calls/systemctl")" -lt "$(sed -n '/enable --now/=' "$tmp/calls/systemctl")" ] \
    || fail 'the timer was turned on before systemd read it'
says 'systemctl --user start ai.awna.radio.updater.service'
[ ! -s "$tmp/err" ] || fail "warned: $(cat "$tmp/err")"
# The unit runs the very file the installer wrote.
grep -F -x -q 'ExecStart=/bin/bash %h/.local/libexec/radio-updater/linux-update.sh' \
    "$units/ai.awna.radio.updater.service" || fail 'the unit runs another file'
grep -F -x -q 'Type=oneshot' "$units/ai.awna.radio.updater.service" || fail 'the unit is not a one-off run'
grep -F -x -q 'WantedBy=timers.target' "$units/ai.awna.radio.updater.timer" || fail 'the timer does not start by itself'

begin 'installing again replaces an older updater'
printf 'old\n' > "$script"
install_run
exits 0
cmp -s "$updater" "$script" || fail 'the older updater is still there'
[ -z "$(find "$HOME" -name '.*.??????' -type f -print)" ] || fail 'a temporary file was left'

begin 'no other account can write where the updater lives, whatever the umask'
new_install_home
(umask 000; bash "$installer" > /dev/null 2>&1; bash "$updater" > /dev/null 2>&1)
[ -f "$script" ] && [ -d "$state" ] || fail 'nothing was installed'
[ -z "$(find "$HOME/.local" "$HOME/.config" \( -perm -020 -o -perm -002 \) -print)" ] \
    || fail "others can write to: $(find "$HOME/.local" "$HOME/.config" \( -perm -020 -o -perm -002 \) -print)"

begin 'a stricter umask is kept'
new_install_home
(umask 077; bash "$installer" > /dev/null 2>&1; bash "$updater" > /dev/null 2>&1)
[ -f "$state/installed-tag" ] && [ -d "$units" ] || fail 'nothing was installed'
[ -z "$(find "$HOME/.local" "$HOME/.config" -type d \( -perm -040 -o -perm -004 \) -print)" ] \
    || fail 'others can read a folder it made'
[ -z "$(find "$state" -type f \( -perm -040 -o -perm -004 \) -print)" ] || fail 'others can read what the updater wrote'

begin 'without linger it warns'
STUB_LINGER=no install_run
exits 0
says 'loginctl enable-linger'

begin 'uninstalling removes the timer and the updater and keeps Radio'
mkdir -p "$state" "$HOME/.local/state/radio"
printf 'v1.2.0\n' > "$state/installed-tag"
printf 'rooms\n' > "$HOME/.local/state/radio/rooms.db"
install_run --uninstall
exits 0
called '--user disable --now ai.awna.radio.updater.timer'
called '--user daemon-reload'
[ -z "$(find "$HOME" -name '*radio?updater*' -print)" ] || fail "left: $(find "$HOME" -name '*radio?updater*' -print)"
[ -f "$HOME/.local/state/radio/rooms.db" ] || fail 'the rooms were removed'
says 'radio uninstall --app radio-updater'

begin 'uninstalling when nothing is installed is fine'
new_install_home
STUB_DISABLE_CODE=1 install_run --uninstall
exits 0

begin 'uninstalling waits for a running update'
new_install_home
install_run
STUB_ACTIVE=activating install_run --uninstall
exits 1
says 'updating now'
[ -f "$script" ] || fail 'the updater was removed while it ran'
[ "$(sed -n '/disable --now/=' "$tmp/calls/systemctl")" -lt "$(sed -n '/is-active/=' "$tmp/calls/systemctl")" ] \
    || fail 'a new update could start after the check'

begin 'a timer that will not turn off is not removed'
STUB_DISABLE_CODE=1 install_run --uninstall
exits 1
[ -f "$script" ] || fail 'the updater was removed under a running timer'

begin 'a masked unit is left masked'
for unit in service timer; do
    new_install_home
    mkdir -p "$units"
    ln -s /dev/null "$units/ai.awna.radio.updater.$unit"
    install_run
    exits 1
    says "ai.awna.radio.updater.$unit"
    install_run --uninstall
    exits 1
    [ -L "$units/ai.awna.radio.updater.$unit" ] || fail "the masked $unit was replaced"
    nothing_written
done

begin 'without a tool the updater needs nothing is installed'
new_install_home
PATH="$tmp/nocurl" install_run
exits 1
says 'curl is missing'
nothing_written
for tool in tar gzip sha256sum; do
    mv "$tmp/nocurl/$tool" "$tmp/held"
    ln -s "$tmp/bin/curl" "$tmp/nocurl/curl"
    PATH="$tmp/nocurl" install_run
    exits 1
    says "$tool is missing"
    nothing_written
    rm -f "$tmp/nocurl/curl"
    mv "$tmp/held" "$tmp/nocurl/$tool"
done

begin 'with no user service manager nothing is written'
new_install_home
STUB_SESSION_CODE=1 install_run
exits 3
says 'no user service manager'
nothing_written

begin 'a failed reload or start is reported'
new_install_home
STUB_RELOAD_CODE=1 install_run
exits 1
STUB_ENABLE_CODE=1 install_run
exits 1
says 'could not be turned on'

begin 'the installer is for Linux and a plain home folder'
new_install_home
STUB_OS=Darwin install_run
exits 1
nothing_written
mkdir -p "$tmp/a home"
HOME="$tmp/a home" install_run
exits 1
[ -z "$(find "$tmp/a home" -type f -print)" ] || fail 'files were written into an odd home'

begin 'the installer refuses any other argument'
new_install_home
for args in --remove '--uninstall --uninstall' x; do
    # shellcheck disable=SC2086
    install_run $args
    exits 2
    nothing_written
done

if [ "$failed" -ne 0 ]; then
    exit 1
fi
printf 'linux_update_test: %s cases passed\n' "$cases"

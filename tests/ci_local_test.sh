#!/usr/bin/env bash
set -u -o pipefail

# Checks ci-local.sh's tier choices and host limits in a throwaway copy of the workspace.
root=$(cd "$(dirname "$0")/.." && pwd -P)
tmp=$(mktemp -d)
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/calls"
export STUB_ROOT="$tmp"
STUB_CARGO=$(command -v cargo)
export STUB_CARGO
export PATH="$tmp/bin:$PATH"
# The gate names the daemon itself; one named here would hide it if it stopped.
unset RADIO_UI_DAEMON
failed=0

# --list runs nothing: every tool but cargo's dependency queries records its call and fails.
cat > "$tmp/bin/cargo" <<'STUB'
#!/usr/bin/env bash
if [ "${STUB_TMP_RECORD:-}" = 1 ]; then
    mode=$(stat -f '%Lp' "$TMPDIR" 2> /dev/null) || mode=$(stat -c '%a' "$TMPDIR")
    printf '%s\t%s\n' "$TMPDIR" "$mode" >> "$STUB_ROOT/calls/tmpdir"
fi
if [ "${STUB_CARGO_FAIL:-}" = 1 ] && [ "$1" = fmt ]; then
    exit 101
fi
if [ "$1" = tree ] && [ "$*" = 'tree --locked -p radio -e features -i iroh-relay' ]; then
    [ "${STUB_SERVER:-}" != 1 ] || printf 'iroh-relay feature "server"\n'
    exit 0
fi
if [ "$1" = tree ]; then
    case "${STUB_TREE:-}" in
        fail) exit 101 ;;
        empty) exit 0 ;;
    esac
fi
case "$1" in
    tree | metadata) exec "$STUB_CARGO" "$@" ;;
esac
if [ "$*" = 'build --locked -p radio --bin radio --message-format=json' ]; then
    printf '{"target":{"kind":["lib"]},"executable":null}\n'
    [ -z "${STUB_DAEMON-/built/here/radio}" ] \
        || printf '{"target":{"kind":["bin"]},"executable":"%s","fresh":true}\n' "${STUB_DAEMON-/built/here/radio}"
    exit 0
fi
[ "${STUB_CHECKS:-}" != pass ] || exit 0
printf 'cargo %s\n' "$*" >> "$STUB_ROOT/calls/ran"
exit 1
STUB
for tool in shellcheck gitleaks; do
    cat > "$tmp/bin/$tool" <<'STUB'
#!/usr/bin/env bash
[ "${1:-}" != stdin ] || cat > /dev/null
[ "${STUB_CHECKS:-}" != pass ] || exit 0
printf '%s %s\n' "$(basename "$0")" "$*" >> "$STUB_ROOT/calls/ran"
exit 1
STUB
done
# pnpm also says its version, and records every other call, passing or not.
cat > "$tmp/bin/pnpm" <<'STUB'
#!/usr/bin/env bash
if [ "${1:-}" = --version ]; then
    printf '%s\n' --version >> "$STUB_ROOT/calls/pnpm-version"
    [ "${STUB_PNPM_VERSION:-}" != fail ] || exit 1
    printf '%s\n' "${STUB_PNPM_VERSION-11.5.3}"
    exit 0
fi
printf 'pnpm %s\n' "$*" >> "$STUB_ROOT/calls/pnpm"
printf '%s\n' "${RADIO_UI_DAEMON:-}" > "$STUB_ROOT/calls/daemon"
[ "${STUB_CHECKS:-}" != pass ] || exit 0
printf 'pnpm %s\n' "$*" >> "$STUB_ROOT/calls/ran"
exit 1
STUB
chmod 755 "$tmp/bin/"*
# A git whose diff fails, for one case only.
mkdir "$tmp/gitbin"
STUB_GIT=$(command -v git)
export STUB_GIT
cat > "$tmp/gitbin/git" <<'STUB'
#!/usr/bin/env bash
[ "$1" = diff ] && exit 128
exec "$STUB_GIT" "$@"
STUB
chmod 755 "$tmp/gitbin/git"

repo="$tmp/repo"
mkdir "$repo"
git -C "$root" archive HEAD Cargo.toml Cargo.lock crates fuzz README.md CONTRACT.md contract scripts tests \
    | tar -xf - -C "$repo"
cp "$root/scripts/ci-local.sh" "$repo/scripts/ci-local.sh"
git -C "$repo" init -q
git -C "$repo" add -A
git -C "$repo" -c user.name=t -c user.email=t@example.invalid commit -q -m fixture

fail() {
    printf 'FAIL: %s\n' "$1" >&2
    failed=1
}
reset() {
    git -C "$repo" reset -q --hard
    git -C "$repo" clean -qfd
}
list() {
    (cd "$repo" && RADIO_CI_BASE=HEAD bash scripts/ci-local.sh "$@" > "$tmp/out" 2> "$tmp/err")
}
has() {
    grep -F -x -q -- "$2" "$tmp/out" || fail "$1: no line: $2"
}
lacks() {
    if grep -F -q -- "$2" "$tmp/out"; then
        fail "$1: unexpected: $2"
    fi
}
# The first line is there once, and before the second.
before() {
    local first second
    first=$(grep -n -F -x -- "$2" "$tmp/out" | cut -d: -f1)
    second=$(grep -n -F -x -- "$3" "$tmp/out" | head -n 1 | cut -d: -f1)
    if ! [[ "$first" =~ ^[0-9]+$ && "$second" =~ ^[0-9]+$ ]] || [ "$first" -ge "$second" ]; then
        fail "$1: not once and before '$3': $2"
    fi
}
always() {
    has "$1" 'shellcheck scripts/*.sh tests/*.sh'
    has "$1" 'bash scripts/term-check.sh'
    has "$1" 'gitleaks git --redact --no-banner .'
    has "$1" 'gitleaks dir --redact --no-banner <tmp>'
    has "$1" 'cargo tree --locked -p radio -e features -i iroh-relay'
    has "$1" 'cargo fmt --all --check'
    has "$1" 'cargo fmt --manifest-path fuzz/Cargo.toml --check'
}
fuzz_test='cargo test --manifest-path fuzz/Cargo.toml --locked'
relay_build='cargo build --locked -p radio-relay'
ui_install='pnpm --dir ui install --frozen-lockfile'
ui_types='pnpm --dir ui exec vue-tsc --noEmit'
ui_test='pnpm --dir ui test'
daemon_build='cargo build --locked -p radio'

# A change in one crate checks it and the crates that depend on it, and nothing else.
reset
printf '// touched\n' >> "$repo/crates/radio-rooms/src/lib.rs"
list --tier touched --list || fail "rooms: exit $?"
always rooms
has rooms 'cargo clippy --all-targets --locked -p radio -p radio-rooms -- -D warnings'
has rooms 'cargo test --locked -p radio -p radio-rooms'
has rooms 'cargo test --locked -p radio-rooms'
lacks rooms radio-client
lacks rooms 'cargo clippy --all-targets --locked -p radio -p radio-link'
# radio-link's one_builder test reads every crate's sources, so any crate change runs it.
has rooms 'cargo test --locked -p radio-link --test one_builder'
lacks rooms "$fuzz_test"
lacks rooms 'bash tests/release_test.sh'
lacks rooms 'bash tests/term_check_test.sh'
# The screen's smoke test runs the daemon, so any change to the daemon runs the screen's tests.
before rooms "$ui_install" "$ui_types"
before rooms "$daemon_build" "$ui_test"

# The radio tests start the relay program, so it is built before them, and not for any other tests.
before rooms "$relay_build" 'cargo test --locked -p radio -p radio-rooms'
reset
printf '// touched\n' >> "$repo/crates/radio/src/main.rs"
list --tier touched --list || fail "radio: exit $?"
before radio "$relay_build" 'cargo test --locked -p radio'
reset
printf '// touched\n' >> "$repo/crates/radio-relay/src/main.rs"
list --tier touched --list || fail "relay alone: exit $?"
has 'relay alone' 'cargo test --locked -p radio-relay'
lacks 'relay alone' "$relay_build"
lacks 'relay alone' "$ui_test"

# The fuzz targets depend on radio-link, so a radio-link change checks them too.
reset
printf '// touched\n' >> "$repo/crates/radio-link/src/lib.rs"
list --tier touched --list || fail "link: exit $?"
has link 'cargo clippy --all-targets --locked -p radio -p radio-link -p radio-relay -- -D warnings'
has link 'cargo test --locked -p radio'
has link 'cargo clippy --locked -p radio --all-targets -- -D warnings'
has link "$fuzz_test"
before link "$relay_build" 'cargo test --locked -p radio -p radio-link -p radio-relay'
lacks link 'cargo test --locked -p radio-link --test one_builder'
has link 'cargo clippy --manifest-path fuzz/Cargo.toml --all-targets --locked -- -D warnings'

# Relay sources, their wire helper and feature manifest select feature-enabled checks.
for path in crates/radio-relay/src/main.rs crates/radio-link/src/relay.rs crates/radio-link/src/relay_tests.rs \
    crates/radio-link/src/wire.rs crates/radio-link/Cargo.toml \
    crates/radio-link/src/endpoint.rs crates/radio-link/src/link.rs crates/radio-link/tests/relay_only.rs \
    crates/radio-link/src/node.rs crates/radio-link/tests/network_node.rs \
    crates/radio-link/tests/hostile_relay.rs crates/radio-link/tests/common/hostile_relay.rs; do
    reset
    mkdir -p "$(dirname "$repo/$path")"
    case "$path" in
        *.toml) printf '# touched\n' >> "$repo/$path" ;;
        *) printf '// touched\n' >> "$repo/$path" ;;
    esac
    list --tier touched --list || fail "$path: exit $?"
    has "$path" 'cargo clippy --locked -p radio-link --features relay --all-targets -- -D warnings'
    has "$path" 'cargo test --locked -p radio-link --features relay'
done

# A new, untracked file counts.
reset
printf '// new\n' > "$repo/crates/radio-client/src/new_file.rs"
list --tier touched --list || fail "untracked: exit $?"
has untracked 'cargo test --locked -p radio -p radio-client'

# Files the crates' tests read count as those crates.
reset
printf 'x\n' >> "$repo/README.md"
list --tier touched --list || fail "readme: exit $?"
has readme 'cargo test --locked -p radio'
lacks readme radio-client
reset
printf 'x\n' >> "$repo/CONTRACT.md"
list --tier touched --list || fail "contract: exit $?"
has contract 'cargo test --locked -p radio -p radio-client'

# A shell script runs its own test and no Rust check.
reset
printf '# x\n' >> "$repo/scripts/release.sh"
list --tier touched --list || fail "release: exit $?"
always release
has release 'bash tests/release_test.sh'
lacks release 'cargo test'
lacks release 'cargo clippy'
lacks release "$relay_build"
reset
printf '# x\n' >> "$repo/tests/ci_local_test.sh"
printf '# x\n' >> "$repo/scripts/ci-local.sh"
list --tier touched --list || fail "self: exit $?"
has self 'bash tests/ci_local_test.sh'
[ "$(grep -c -F -x 'bash tests/ci_local_test.sh' "$tmp/out")" -eq 1 ] || fail 'self: the test is listed twice'
lacks self 'bash tests/release_test.sh'

# Verification scripts select their shell tests without Rust checks.
for path in scripts/verify-main.sh tests/verify_main_test.sh scripts/release-check.sh; do
    reset
    printf '# touched\n' >> "$repo/$path"
    list --tier touched --list || fail "$path: exit $?"
    has "$path" 'bash tests/verify_main_test.sh'
    lacks "$path" 'cargo test'
    lacks "$path" 'cargo clippy'
    if [ "$path" = scripts/release-check.sh ]; then
        has "$path" 'bash tests/release_test.sh'
    else
        lacks "$path" 'bash tests/release_test.sh'
    fi
done

# The Linux updater, its installer and its units select their own test without Rust checks.
for path in scripts/linux-update.sh scripts/install-linux-updater.sh tests/linux_update_test.sh \
    scripts/systemd/ai.awna.radio.updater.service scripts/systemd/ai.awna.radio.updater.timer; do
    reset
    mkdir -p "$(dirname "$repo/$path")"
    printf '# touched\n' >> "$repo/$path"
    list --tier touched --list || fail "$path: exit $?"
    has "$path" 'bash tests/linux_update_test.sh'
    lacks "$path" 'cargo test'
    lacks "$path" 'bash tests/release_test.sh'
done

# A document no check reads runs only the repo-wide scans.
reset
printf 'x\n' > "$repo/NOTES.md"
list --tier touched --list || fail "docs: exit $?"
always docs
lacks docs 'cargo test'
lacks docs 'cargo clippy'
lacks docs "$ui_install"
lacks docs "$ui_test"

# A change in the screen package installs it from its lock file and runs its tests, and no Rust check.
reset
mkdir -p "$repo/ui/src"
printf 'x\n' > "$repo/ui/src/touched.ts"
: > "$tmp/calls/pnpm-version"
list --tier touched --list || fail "ui: exit $?"
[ ! -s "$tmp/calls/pnpm-version" ] || fail 'ui --list: asked pnpm its version'
always ui
before ui "$ui_install" "$ui_types"
before ui "$ui_types" "$ui_test"
before ui "$daemon_build" 'export RADIO_UI_DAEMON=<the radio just built>'
before ui 'export RADIO_UI_DAEMON=<the radio just built>' "$ui_test"
lacks ui 'cargo test'
lacks ui 'cargo clippy'
lacks ui 'bash tests/release_test.sh'

# The lock file, or a path the tier does not know, runs the full tier.
for path in Cargo.lock unknown.txt; do
    reset
    printf '\n' >> "$repo/$path"
    list --tier touched --list || fail "$path: exit $?"
    has "$path" 'cargo clippy --all-targets --locked -- -D warnings'
    has "$path" 'cargo test --locked'
    has "$path" 'cargo test --locked -p radio-client -p radio-rooms'
    has "$path" "$fuzz_test"
    has "$path" 'bash tests/release_test.sh'
    has "$path" 'bash tests/term_check_test.sh'
    has "$path" 'bash tests/ci_local_test.sh'
    has "$path" 'bash tests/verify_main_test.sh'
    has "$path" 'bash tests/linux_update_test.sh'
    has "$path" "$ui_install"
    has "$path" "$ui_test"
done

# No change at all still runs the repo-wide scans.
reset
list --tier touched --list || fail "clean: exit $?"
always clean
lacks clean 'cargo test'

# A base that does not resolve runs the full tier rather than nothing.
reset
(cd "$repo" && RADIO_CI_BASE=no-such-ref bash scripts/ci-local.sh --tier touched --list > "$tmp/out" 2> "$tmp/err") \
    || fail "no base: exit $?"
has 'no base' 'cargo test --locked'
grep -F -q 'no-such-ref' "$tmp/err" || fail 'no base: the base is not named'

# A dependents query that fails or finds nothing runs the full tier rather than no Rust check.
for mode in fail empty; do
    reset
    printf '// touched\n' >> "$repo/crates/radio-rooms/src/lib.rs"
    STUB_TREE=$mode list --tier touched --list || fail "tree $mode: exit $?"
    has "tree $mode" 'cargo test --locked'
done

# A change list that cannot be read runs the full tier rather than no check.
reset
printf '// touched\n' >> "$repo/crates/radio-rooms/src/lib.rs"
(cd "$repo" && PATH="$tmp/gitbin:$PATH" RADIO_CI_BASE=HEAD bash scripts/ci-local.sh --tier touched --list \
    > "$tmp/out" 2> "$tmp/err") || fail "diff fails: exit $?"
has 'diff fails' 'cargo test --locked'

# A base that reads as an option is refused, and runs the full tier.
reset
(cd "$repo" && RADIO_CI_BASE=--all bash scripts/ci-local.sh --tier touched --list > "$tmp/out" 2> "$tmp/err") \
    || fail "option base: exit $?"
has 'option base' 'cargo test --locked'

# The full tier lists every step, the whole workspace at once.
reset
list --list || fail "full: exit $?"
always full
has full 'cargo test --locked'
before full "$relay_build" 'cargo test --locked'
has full 'cargo test --locked -p radio-client -p radio-rooms'
has full 'cargo test --locked -p radio'
has full 'cargo clippy --locked -p radio --all-targets -- -D warnings'
has full 'cargo clippy --locked -p radio-link --features relay --all-targets -- -D warnings'
has full 'cargo test --locked -p radio-link --features relay'
has full "$fuzz_test"
has full 'bash tests/ci_local_test.sh'
has full 'bash tests/verify_main_test.sh'
has full 'bash tests/linux_update_test.sh'
before full "$ui_install" "$ui_types"
before full "$daemon_build" "$ui_test"

# The resolved feature graph is checked even when only documentation changed.
reset
printf 'x\n' > "$repo/NOTES.md"
(cd "$repo" && STUB_CHECKS=pass STUB_SERVER=1 RADIO_CI_BASE=HEAD bash scripts/ci-local.sh --tier touched \
    > "$tmp/out" 2> "$tmp/err")
result=$?
[ "$result" -eq 1 ] || fail "server feature: exit $result, want 1"
grep -F -q 'the radio app builds the relay server' "$tmp/err" || fail 'server feature: no refusal'
(cd "$repo" && STUB_CHECKS=pass RADIO_CI_BASE=HEAD bash scripts/ci-local.sh --tier touched \
    > "$tmp/out" 2> "$tmp/err") || fail "no server feature: exit $?"

# The screen package is installed only by pnpm 11.5.3 or later, which reads its install settings.
# The term check scans the fixture, which holds this file and the other cases' term, so these runs
# use a term of their own, built here so that no file ever holds it whole.
printf '%s%s\n' zqx vbn > "$tmp/ui-terms.txt"
mkdir "$tmp/darwin"
printf '#!/bin/sh\necho Darwin\n' > "$tmp/darwin/uname"
chmod 755 "$tmp/darwin/uname"
ui_run() {
    reset
    mkdir -p "$repo/ui"
    printf 'x\n' > "$repo/ui/touched.ts"
    : > "$tmp/calls/pnpm"
    : > "$tmp/calls/pnpm-version"
    (cd "$repo" && PATH="${3:-$tmp/darwin:$PATH}" STUB_CHECKS=pass STUB_PNPM_VERSION="$1" RADIO_STRICT="$2" \
        RADIO_TERMS_FILE="$tmp/ui-terms.txt" RADIO_CI_BASE=HEAD "$BASH" scripts/ci-local.sh --tier touched \
        > "$tmp/out" 2> "$tmp/err")
    status=$?
}
# A PATH with the other stand-ins and the system's tools, and no pnpm at all.
mkdir "$tmp/nopnpm"
for tool in cargo shellcheck gitleaks; do
    ln -s "$tmp/bin/$tool" "$tmp/nopnpm/$tool"
done
ln -s "$BASH" "$tmp/nopnpm/bash"
# A Mac, on every host: elsewhere a strict run without pnpm exits 75 before any step.
printf '#!/bin/sh\necho Darwin\n' > "$tmp/nopnpm/uname"
chmod 755 "$tmp/nopnpm/uname"
# The system's tools, but never a pnpm it may hold.
for dir in /usr/bin /bin; do
    for path in "$dir"/*; do
        name=${path##*/}
        [ "$name" != pnpm ] && [ ! -e "$tmp/nopnpm/$name" ] && [ ! -L "$tmp/nopnpm/$name" ] \
            && ln -s "$path" "$tmp/nopnpm/$name"
    done
done
PATH="$tmp/nopnpm" command -v pnpm > /dev/null 2>&1 && fail 'nopnpm: a pnpm is on the stand-in PATH'
ui_run 11.5.3 1 "$tmp/nopnpm"
[ "$status" -eq 1 ] || fail "strict no pnpm: exit $status, want 1"
grep -F -q 'pnpm is missing (RADIO_STRICT=1)' "$tmp/err" || fail 'strict no pnpm: no reason'
ui_run 11.5.3 '' "$tmp/nopnpm"
[ "$status" -eq 0 ] || fail "no pnpm: exit $status, want 0"
grep -F -q 'pnpm is missing, skipping the screen package tests' "$tmp/out" || fail 'no pnpm: no skip'
ui_run 11.5.3 1
[ "$status" -eq 0 ] || fail "pnpm 11: exit $status, want 0"
grep -F -x -q 'pnpm --dir ui install --frozen-lockfile' "$tmp/calls/pnpm" || fail 'pnpm 11: no install'
grep -F -x -q "$ui_types" "$tmp/calls/pnpm" || fail 'pnpm 11: no type check'
grep -F -x -q 'pnpm --dir ui test' "$tmp/calls/pnpm" || fail 'pnpm 11: no test'
[ "$(cat "$tmp/calls/daemon")" = /built/here/radio ] || fail 'pnpm 11: the tests are not told where the daemon is'
STUB_DAEMON='' ui_run 11.5.3 1
[ "$status" -eq 1 ] || fail "no daemon built: exit $status, want 1"
grep -F -q 'cargo names no radio it built' "$tmp/err" || fail 'no daemon built: no reason'
[ "$(wc -l < "$tmp/calls/pnpm-version")" -eq 1 ] || fail 'pnpm 11: did not ask its version once'
mkdir "$tmp/nocargo"
cp -R "$tmp/nopnpm/." "$tmp/nocargo"
rm "$tmp/nocargo/cargo"
ln -s "$tmp/bin/pnpm" "$tmp/nocargo/pnpm"
PATH="$tmp/nocargo" command -v cargo > /dev/null 2>&1 && fail 'nocargo: a cargo is on the stand-in PATH'
RADIO_UI_DAEMON=/caller/radio ui_run 11.5.3 '' "$tmp/nocargo"
[ "$status" -eq 0 ] || fail "no cargo: exit $status, want 0"
[ -z "$(cat "$tmp/calls/daemon")" ] || fail 'no cargo: the smoke test runs a daemon the gate did not build'
for version in 11.10.0 12.0.0 00011.0005.0003 11.5.000000000000000000000000000003 999999999999999999999999999999.0.0; do
    ui_run "$version" 1
    [ "$status" -eq 0 ] || fail "pnpm $version: exit $status, want 0"
    grep -F -x -q "$ui_install" "$tmp/calls/pnpm" || fail "pnpm $version: no install"
    [ "$(wc -l < "$tmp/calls/pnpm-version")" -eq 1 ] || fail "pnpm $version: did not ask its version once"
done
for old in 11.5.2 11.1.1 10.28.0 9.15.9 'not a version' fail '' 11.5.3-rc.1 11.5 11.5.3.0 \
    00011.0005.0002 000000000000000000000000000001.99.99; do
    ui_run "$old" 1
    [ "$status" -eq 1 ] || fail "strict pnpm '$old': exit $status, want 1"
    grep -F -q 'pnpm 11.5.3 or later is missing (RADIO_STRICT=1)' "$tmp/err" || fail "strict pnpm '$old': no reason"
    [ ! -s "$tmp/calls/pnpm" ] || fail "strict pnpm '$old': ran $(head -n 1 "$tmp/calls/pnpm")"
done
ui_run 10.28.0 ''
[ "$status" -eq 0 ] || fail "pnpm 10: exit $status, want 0"
grep -F -q 'pnpm 11.5.3 or later is missing, skipping the screen package tests' "$tmp/out" || fail 'pnpm 10: no skip'
[ ! -s "$tmp/calls/pnpm" ] || fail "pnpm 10: ran $(head -n 1 "$tmp/calls/pnpm")"

# Run the gate with made-up limits, without changing this shell's real limits.
limit_run() {
    local soft=$1 hard=$2 raise=${3:-pass}
    shift 2
    if [ "$#" -gt 0 ]; then
        shift
    fi
    : > "$tmp/calls/limits"
    (cd "$repo" && STUB_CHECKS=pass STUB_SOFT="$soft" STUB_HARD="$hard" STUB_RAISE="$raise" \
        RADIO_CI_BASE=HEAD bash -c '
        ulimit() {
            case "$*" in
                -Sn) printf "%s\n" "$STUB_SOFT" ;;
                -Hn) printf "%s\n" "$STUB_HARD" ;;
                "-Sn "*)
                    printf "%s\n" "$2" >> "$STUB_ROOT/calls/limits"
                    [ "$STUB_RAISE" != fail ]
                    ;;
                *) return 2 ;;
            esac
        }
        export -f ulimit
        bash scripts/ci-local.sh --tier touched "$@"
    ' _ "$@" > "$tmp/out" 2> "$tmp/err") || fail "open-file limit: exit $?"
    if [ "$#" -eq 0 ]; then
        has 'open-file limit' 'ci-local: all passed'
    fi
}
reset
printf 'x\n' > "$repo/NOTES.md"
limit_run 256 unlimited pass --list
[ ! -s "$tmp/calls/limits" ] || fail 'open-file limit: listing changed the limit'
lacks 'open-file limit' 'ci-local: open-file limit'
[ ! -s "$tmp/err" ] || fail 'open-file limit: unexpected stderr'
for hard in unlimited 8192; do
    limit_run 256 "$hard"
    [ "$(cat "$tmp/calls/limits")" = 4096 ] || fail 'open-file limit: not raised to 4096'
    has 'open-file limit' 'ci-local: open-file limit raised from 256 to 4096'
    [ ! -s "$tmp/err" ] || fail 'open-file limit: unexpected stderr'
done
limit_run 256 1024
[ "$(cat "$tmp/calls/limits")" = 1024 ] || fail 'open-file limit: not raised to the hard limit'
has 'open-file limit' 'ci-local: open-file limit raised from 256 to 1024'
[ ! -s "$tmp/err" ] || fail 'open-file limit: unexpected stderr'
for soft in 4096 8192 unlimited; do
    limit_run "$soft" unlimited
    [ ! -s "$tmp/calls/limits" ] || fail 'open-file limit: an adequate limit changed'
    lacks 'open-file limit' 'ci-local: open-file limit'
    [ ! -s "$tmp/err" ] || fail 'open-file limit: unexpected stderr'
done
limit_run 1024 1024
[ ! -s "$tmp/calls/limits" ] || fail 'open-file limit: the hard limit was already reached'
lacks 'open-file limit' 'ci-local: open-file limit'
limit_run 256 unlimited fail
[ "$(cat "$tmp/calls/limits")" = 4096 ] || fail 'open-file limit: no raise attempted'
lacks 'open-file limit' 'ci-local: open-file limit raised'
[ "$(cat "$tmp/err")" = 'ci-local: could not raise the open-file limit (256)' ] \
    || fail 'open-file limit: no failure on stderr'

# Linux cargo checks share a private folder, removed on success and failure.
mkdir "$tmp/linuxbin"
STUB_UNAME=$(command -v uname)
export STUB_UNAME
cat > "$tmp/linuxbin/uname" <<'STUB'
#!/usr/bin/env bash
if [ "${1:-}" = -s ]; then
    echo Linux
else
    exec "$STUB_UNAME" "$@"
fi
STUB
chmod 755 "$tmp/linuxbin/uname"
reset
printf 'x\n' > "$repo/NOTES.md"
for outcome in pass fail; do
    : > "$tmp/calls/tmpdir"
    cargo_fail=0
    [ "$outcome" != fail ] || cargo_fail=1
    (cd "$repo" && PATH="$tmp/linuxbin:$PATH" STUB_CHECKS=pass STUB_TMP_RECORD=1 \
        STUB_CARGO_FAIL="$cargo_fail" RADIO_CI_BASE=HEAD bash scripts/ci-local.sh --tier touched \
        > "$tmp/out" 2> "$tmp/err")
    result=$?
    expected=0
    [ "$outcome" != fail ] || expected=101
    [ "$result" -eq "$expected" ] || fail "Linux temp $outcome: exit $result, want $expected"
    [ -s "$tmp/calls/tmpdir" ] || fail "Linux temp $outcome: no cargo calls"
    [ "$(sort -u "$tmp/calls/tmpdir" | wc -l | tr -d ' ')" = 1 ] \
        || fail "Linux temp $outcome: cargo folders differ"
    IFS=$'\t' read -r cargo_tmp mode < "$tmp/calls/tmpdir"
    case "$cargo_tmp" in
        "$repo"/target/ci-tmp.*) ;;
        *) fail "Linux temp $outcome: folder is not under target" ;;
    esac
    [ "$mode" = 700 ] || fail "Linux temp $outcome: mode is not 700"
    [ ! -e "$cargo_tmp" ] || fail "Linux temp $outcome: folder remains"
done
(cd "$repo" && PATH="$tmp/linuxbin:$PATH" RADIO_CI_BASE=HEAD \
    bash scripts/ci-local.sh --tier touched --list > "$tmp/out" 2> "$tmp/err") \
    || fail "Linux temp listing: exit $?"
has 'Linux temp listing' 'export TMPDIR=<private folder under target/>'

# The native macOS gate keeps the inherited temporary folder.
if [ "$(uname -s)" = Darwin ]; then
    : > "$tmp/calls/tmpdir"
    (cd "$repo" && TMPDIR="$tmp" STUB_CHECKS=pass STUB_TMP_RECORD=1 RADIO_CI_BASE=HEAD \
        bash scripts/ci-local.sh --tier touched > "$tmp/out" 2> "$tmp/err") \
        || fail "inherited temp: exit $?"
    [ -s "$tmp/calls/tmpdir" ] || fail 'inherited temp: no cargo calls'
    [ "$(cut -f1 "$tmp/calls/tmpdir" | sort -u)" = "$tmp" ] || fail 'inherited temp: folder changed'
    [ -d "$tmp" ] || fail 'inherited temp: folder removed'
    list --tier touched --list || fail "inherited temp listing: exit $?"
    lacks 'inherited temp listing' 'export TMPDIR='
fi

# Cleanup never removes folders inherited from the caller's environment.
for mode in listing usage; do
    mkdir -p "$tmp/keep-tmp" "$tmp/keep-cargo-tmp"
    if [ "$mode" = listing ]; then
        expected=0
        (cd "$repo" && env tmp="$tmp/keep-tmp" cargo_tmp="$tmp/keep-cargo-tmp" RADIO_CI_BASE=HEAD \
            bash scripts/ci-local.sh --tier touched --list > "$tmp/out" 2> "$tmp/err")
    else
        expected=2
        (cd "$repo" && env tmp="$tmp/keep-tmp" cargo_tmp="$tmp/keep-cargo-tmp" \
            bash scripts/ci-local.sh --bogus > "$tmp/out" 2> "$tmp/err")
    fi
    result=$?
    [ "$result" -eq "$expected" ] || fail "inherited cleanup $mode: exit $result, want $expected"
    [ -d "$tmp/keep-tmp" ] || fail "inherited cleanup $mode: tmp folder removed"
    [ -d "$tmp/keep-cargo-tmp" ] || fail "inherited cleanup $mode: cargo_tmp folder removed"
done

# Bad arguments are refused.
for args in '--tier' '--tier fast' '--bogus'; do
    # shellcheck disable=SC2086
    (cd "$repo" && bash scripts/ci-local.sh $args > /dev/null 2>&1)
    status=$?
    [ "$status" -eq 2 ] || fail "args '$args': exit $status, want 2"
done

# A stand-in uname keeps the host cases the same on every host.
mkdir -p "$tmp/osbin" "$tmp/run/calls" "$tmp/home"
cat > "$tmp/osbin/uname" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "${STUB_UNAME:-Linux}"
STUB
chmod 755 "$tmp/osbin/uname"
printf 'quuxword\n' > "$tmp/terms.txt"
only() {
    local tool
    rm -rf "$tmp/only"
    mkdir "$tmp/only"
    # The touched tier sorts its change list before deciding which checks to run,
    # and the gate's exit cleanup removes its temporary folders.
    for tool in bash dirname basename git sort rm; do
        ln -s "$(command -v "$tool")" "$tmp/only/$tool"
    done
    ln -s "$tmp/osbin/uname" "$tmp/only/uname"
    for tool in shellcheck gitleaks cargo pnpm; do
        [ "$tool" = "${1:-}" ] || ln -s "$tmp/bin/$tool" "$tmp/only/$tool"
    done
}
gate() {
    : > "$tmp/run/calls/ran"
    (cd "$repo" && STUB_ROOT="$tmp/run" PATH="$tmp/only" RADIO_CI_BASE="${GATE_BASE:-HEAD}" \
        "$BASH" scripts/ci-local.sh "$@" > "$tmp/out" 2> "$tmp/err")
    status=$?
}
cannot_run() {
    [ "$status" -eq 75 ] || fail "$1: exit $status, want 75"
    [ ! -s "$tmp/out" ] || fail "$1: printed a step"
    [ "$(wc -l < "$tmp/err")" -eq 1 ] || fail "$1: stderr is not one line"
    grep -F -q -- "$2" "$tmp/err" || fail "$1: no reason: $2"
    grep -F -q 'ci-local: this Linux host cannot run the gate: ' "$tmp/err" \
        || fail "$1: no host diagnostic"
    grep -F -q '; exit 75, so a Mac runs it' "$tmp/err" || fail "$1: no exit diagnostic"
    [ ! -s "$tmp/run/calls/ran" ] || fail "$1: ran a check"
}
shellcheck_ran() {
    [ "$status" -eq 1 ] || fail "$1: exit $status, want 1"
    grep -q '^shellcheck ' "$tmp/run/calls/ran" || fail "$1: shellcheck did not run"
}

# A host that is not a Mac runs the full tier.
reset
only
STUB_UNAME=Linux RADIO_STRICT='' gate
shellcheck_ran 'Linux full'

# A host that is not a Mac runs the strict full tier when every prerequisite is present.
reset
only
STUB_UNAME=Linux RADIO_STRICT=1 RADIO_TERMS_FILE="$tmp/terms.txt" gate
shellcheck_ran 'strict full'

# The full tier also needs a Mac when a strict prerequisite is missing.
reset
only gitleaks
STUB_UNAME=Linux RADIO_STRICT=1 RADIO_TERMS_FILE="$tmp/terms.txt" gate
cannot_run 'strict full, gitleaks missing' 'gitleaks is missing (RADIO_STRICT=1)'

# A host that is not a Mac cannot run strict checks without each required tool.
for tool in shellcheck gitleaks cargo pnpm; do
    reset
    printf 'x\n' > "$repo/NOTES.md"
    only "$tool"
    STUB_UNAME=Linux RADIO_STRICT=1 RADIO_TERMS_FILE="$tmp/terms.txt" gate --tier touched
    cannot_run "$tool missing" "$tool is missing (RADIO_STRICT=1)"
done

for version in 11.5.2 11.1.1 10.28.0 fail; do
    reset
    printf 'x\n' > "$repo/NOTES.md"
    only
    STUB_PNPM_VERSION="$version" STUB_UNAME=Linux RADIO_STRICT=1 RADIO_TERMS_FILE="$tmp/terms.txt" gate --tier touched
    cannot_run "pnpm $version" 'pnpm 11.5.3 or later is missing (RADIO_STRICT=1)'
done
reset
only
STUB_PNPM_VERSION=10.28.0 STUB_UNAME=Linux RADIO_STRICT='' gate
shellcheck_ran 'Linux full, pnpm 10'

# A host that is not a Mac exits 75 before the touched tier reads its base.
reset
printf 'x\n' > "$repo/NOTES.md"
only gitleaks
STUB_UNAME=Linux RADIO_STRICT=1 RADIO_TERMS_FILE="$tmp/terms.txt" GATE_BASE=nope/none gate --tier touched
cannot_run 'touched, bad base' 'gitleaks is missing (RADIO_STRICT=1)'

# A host that is not a Mac cannot run strict checks without the term list.
reset
printf 'x\n' > "$repo/NOTES.md"
only
(
    unset XDG_CONFIG_HOME RADIO_TERMS_FILE
    STUB_UNAME=Linux RADIO_STRICT=1 HOME="$tmp/home" gate --tier touched
    cannot_run 'terms missing' "no term list at $tmp/home/.config/radio-dev/terms.txt (RADIO_STRICT=1)"
    exit "$failed"
) || failed=1

# The term list's place follows XDG_CONFIG_HOME.
reset
printf 'x\n' > "$repo/NOTES.md"
only
(
    unset XDG_CONFIG_HOME RADIO_TERMS_FILE
    STUB_UNAME=Linux RADIO_STRICT=1 HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/xdg" gate --tier touched
    cannot_run 'terms missing, XDG' "no term list at $tmp/xdg/radio-dev/terms.txt (RADIO_STRICT=1)"
    exit "$failed"
) || failed=1

# RADIO_TERMS_FILE names the term list.
reset
printf 'x\n' > "$repo/NOTES.md"
only
(
    unset XDG_CONFIG_HOME RADIO_TERMS_FILE
    STUB_UNAME=Linux RADIO_STRICT=1 HOME="$tmp/home" RADIO_TERMS_FILE="$tmp/no-terms.txt" gate --tier touched
    cannot_run 'terms missing, file' "no term list at $tmp/no-terms.txt (RADIO_STRICT=1)"
    exit "$failed"
) || failed=1

# A host that is not a Mac runs touched checks without strict prerequisites.
reset
printf 'x\n' > "$repo/NOTES.md"
only
STUB_UNAME=Linux RADIO_STRICT='' gate --tier touched
shellcheck_ran 'touched'

# A host that is not a Mac skips a missing tool or term list unless the run is strict.
reset
printf 'x\n' > "$repo/NOTES.md"
only gitleaks
(
    unset XDG_CONFIG_HOME RADIO_TERMS_FILE
    STUB_UNAME=Linux RADIO_STRICT='' HOME="$tmp/home" gate --tier touched
    shellcheck_ran 'not strict, missing'
    exit "$failed"
) || failed=1

# A host that is not a Mac runs strict touched checks when prerequisites are present.
reset
printf 'x\n' > "$repo/NOTES.md"
only
STUB_UNAME=Linux RADIO_STRICT=1 RADIO_TERMS_FILE="$tmp/terms.txt" gate --tier touched
shellcheck_ran 'strict touched'

# A host that is not a Mac does not treat an empty term list as a host limitation.
reset
printf 'x\n' > "$repo/NOTES.md"
only
: > "$tmp/terms.txt"
STUB_UNAME=Linux RADIO_STRICT=1 RADIO_TERMS_FILE="$tmp/terms.txt" gate --tier touched
[ "$status" -ne 75 ] || fail 'empty terms: exit 75'

# A Mac runs the full tier.
reset
only
STUB_UNAME=Darwin RADIO_STRICT='' gate
shellcheck_ran 'Mac full'

# A Mac keeps the existing strict failure when shellcheck is missing.
reset
only shellcheck
STUB_UNAME=Darwin RADIO_STRICT=1 gate
[ "$status" -eq 1 ] || fail "Mac missing shellcheck: exit $status, want 1"
grep -F -q 'shellcheck is missing (RADIO_STRICT=1)' "$tmp/err" || fail 'Mac: no missing tool reason'
if grep -F -q 'exit 75' "$tmp/err"; then
    fail 'Mac: unexpected exit 75 diagnostic'
fi

# A host that is not a Mac lists the release test as before.
reset
only
STUB_UNAME=Linux RADIO_STRICT='' gate --list
[ "$status" -eq 0 ] || fail "Linux list: exit $status, want 0"
has 'Linux list' 'bash tests/release_test.sh'
[ ! -s "$tmp/run/calls/ran" ] || fail 'Linux list: ran a check'

# --list runs nothing, so a strict list on a host that is not a Mac never exits 75.
reset
only gitleaks
(
    unset XDG_CONFIG_HOME RADIO_TERMS_FILE
    STUB_UNAME=Linux RADIO_STRICT=1 HOME="$tmp/home" gate --list
    [ "$status" -ne 75 ] || fail 'strict list: exit 75'
    if grep -F -q 'exit 75' "$tmp/err"; then
        fail 'strict list: exit 75 diagnostic'
    fi
    [ ! -s "$tmp/run/calls/ran" ] || fail 'strict list: ran a check'
    exit "$failed"
) || failed=1

if [ -s "$tmp/calls/ran" ]; then
    fail "--list ran a check: $(head -n 3 "$tmp/calls/ran")"
fi
if [ "$failed" -ne 0 ]; then
    exit 1
fi
echo 'ci_local_test: all passed'

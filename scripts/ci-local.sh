#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cleanup() {
    rm -rf "${tmp:-}" "${cargo_tmp:-}"
}
tmp=
cargo_tmp=
trap cleanup EXIT

usage() {
    echo 'usage: scripts/ci-local.sh [--tier full|touched] [--list]' >&2
    exit 2
}
tier=full
listing=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --tier)
            [ "$#" -ge 2 ] || usage
            case "$2" in full | touched) tier=$2 ;; *) usage ;; esac
            shift 2
            ;;
        --list)
            listing=1
            shift
            ;;
        *) usage ;;
    esac
done

readonly PNPM_MIN_VERSION=11.5.3
pnpm_status=''
# Accept only a plain version at or above the floor, asking pnpm once per run.
pnpm_is_new_enough() {
    if [ -n "$pnpm_status" ]; then
        return "$pnpm_status"
    fi
    pnpm_status=1
    local version part required index
    local -a parts minimum
    version=$(pnpm --version 2> /dev/null) || return 1
    [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || return 1
    IFS=. read -r -a parts <<< "$version" || return 1
    IFS=. read -r -a minimum <<< "$PNPM_MIN_VERSION" || return 1
    for index in 0 1 2; do
        part=${parts[$index]}
        # Remove leading zeros; compare digit counts before using bounded integer comparisons.
        part=${part#"${part%%[!0]*}"}
        part=${part:-0}
        required=${minimum[$index]}
        if [ "${#part}" -gt "${#required}" ]; then
            pnpm_status=0
            return 0
        fi
        [ "${#part}" -ge "${#required}" ] || return 1
        if [ "$part" -gt "$required" ]; then
            pnpm_status=0
            return 0
        fi
        [ "$part" -ge "$required" ] || return 1
    done
    pnpm_status=0
}

# Exit 75 means this host cannot run the gate, so a remote gate moves on to a Mac.
# --list runs nothing, so it lists as before.
if [ "$listing" -eq 0 ]; then
    host=$(uname -s)
    if [ "$host" != Darwin ]; then
        reason=''
        if [ "${RADIO_STRICT:-}" = 1 ]; then
            for tool in shellcheck gitleaks cargo pnpm; do
                if ! command -v "$tool" > /dev/null 2>&1; then
                    reason="$tool is missing (RADIO_STRICT=1)"
                    break
                fi
            done
            if [ -z "$reason" ]; then
                if ! pnpm_is_new_enough; then
                    reason="pnpm $PNPM_MIN_VERSION or later is missing (RADIO_STRICT=1)"
                fi
            fi
            if [ -z "$reason" ]; then
                # This is the path term-check.sh reads.
                terms=${RADIO_TERMS_FILE:-${XDG_CONFIG_HOME:-${HOME:-}/.config}/radio-dev/terms.txt}
                if [ ! -f "$terms" ] || [ ! -r "$terms" ]; then
                    reason="no term list at $terms (RADIO_STRICT=1)"
                fi
            fi
        fi
        if [ -n "$reason" ]; then
            printf 'ci-local: this %s host cannot run the gate: %s; exit 75, so a Mac runs it\n' \
                "$host" "$reason" >&2
            exit 75
        fi
    fi
fi

skipped=0
missing() {
    if [ "${RADIO_STRICT:-}" = 1 ]; then
        printf 'ci-local: %s is missing (RADIO_STRICT=1)\n' "$1" >&2
        exit 1
    fi
    printf 'ci-local: %s is missing, skipping %s\n' "$1" "$2"
    skipped=$((skipped + 1))
}
# Print a step, then run it unless --list asked only for the steps.
run() {
    printf '%s\n' "$*"
    if [ "$listing" -eq 0 ]; then
        "$@"
    fi
}
# The package a crate folder holds; empty when the folder no longer holds one.
package_in() {
    sed -n 's/^name = "\(.*\)"$/\1/p' "crates/$1/Cargo.toml" 2> /dev/null | head -n 1 || true
}

# What the run checks. The full tier checks everything; the touched tier only what the change since
# the base (RADIO_CI_BASE, default origin/main) can break. The repo-wide scans run in both.
all_shell_tests=(term_check_test release_test ci_local_test verify_main_test linux_update_test)
shell_tests=("${all_shell_tests[@]}")
crates=()
fuzz=1
relay=1
app_alone=1
ui=1
if [ "$tier" = touched ]; then
    base=${RADIO_CI_BASE:-origin/main}
    everything=0
    relay=0
    app_alone=0
    ui=0
    touched_crates=()
    touched_shell=()
    fork=''
    case "$base" in -*) ;; *) fork=$(git merge-base "$base" HEAD 2> /dev/null) || fork='' ;; esac
    # A base at or past HEAD hides the committed changes from the list; the default is origin/main.
    if [ -n "$fork" ] && changed=$({
        git diff --name-only --no-renames "$fork" &&
            git ls-files --others --exclude-standard
    } | sort -u); then
        while IFS= read -r path; do
            [ -n "$path" ] || continue
            case "$path" in
                crates/radio-relay/* | crates/radio-link/src/relay*.rs | crates/radio-link/src/wire.rs | crates/radio-link/Cargo.toml | crates/radio-link/src/endpoint.rs | crates/radio-link/src/link.rs | crates/radio-link/tests/relay_only.rs | crates/radio-link/src/node.rs | crates/radio-link/tests/network_node.rs | crates/radio-link/tests/hostile_relay.rs | crates/radio-link/tests/common/*) relay=1 ;;
            esac
            case "$path" in
                crates/radio-link/*) app_alone=1 ;;
            esac
            case "$path" in
                crates/*/*)
                    folder=${path#crates/}
                    touched_crates+=("$(package_in "${folder%%/*}")")
                    ;;
                # Files the crates' own tests read.
                contract/* | CONTRACT.md) touched_crates+=(radio-client) ;;
                README.md) touched_crates+=(radio) ;;
                fuzz/*) touched_crates+=(radio-link) ;;
                ui/*) ui=1 ;;
                scripts/term-check.sh | tests/term_check_test.sh) touched_shell+=(term_check_test) ;;
                scripts/release.sh | tests/release_test.sh) touched_shell+=(release_test) ;;
                scripts/ci-local.sh | tests/ci_local_test.sh) touched_shell+=(ci_local_test) ;;
                scripts/verify-main.sh | tests/verify_main_test.sh) touched_shell+=(verify_main_test) ;;
                scripts/release-check.sh) touched_shell+=(verify_main_test release_test) ;;
                scripts/linux-update.sh | scripts/install-linux-updater.sh | scripts/systemd/* | tests/linux_update_test.sh)
                    touched_shell+=(linux_update_test)
                    ;;
                *.md | LICENSE | .gitignore) ;;
                *) everything=1 ;;
            esac
        done <<< "$changed"
    else
        printf 'ci-local: the base %s does not resolve, or the changes since it cannot be read; checking everything\n' \
            "$base" >&2
        everything=1
    fi
    for crate in "${touched_crates[@]+"${touched_crates[@]}"}"; do
        [ -n "$crate" ] || everything=1
    done
    if [ "$everything" -eq 0 ] && [ "${#touched_crates[@]}" -gt 0 ]; then
        if command -v cargo > /dev/null 2>&1; then
            # The changed crates and every workspace crate that depends on them, dev-dependencies included.
            here=$(pwd -P)
            tree=''
            for crate in $(printf '%s\n' "${touched_crates[@]}" | sort -u); do
                found=$(cargo tree --locked --workspace -i "$crate" -e normal,build,dev --prefix none --format '{p}') \
                    || everything=1
                tree+="$found"$'\n'
            done
            while IFS= read -r crate; do
                crates+=("$crate")
            done < <(printf '%s' "$tree" | awk -v folder="($here/crates/" 'index($0, folder) { print $1 }' | sort -u)
            # A query that finds not even the changed crate itself is not to be trusted.
            [ "${#crates[@]}" -gt 0 ] || everything=1
        else
            everything=1
        fi
    fi
    if [ "$everything" -eq 1 ]; then
        tier=full
        relay=1
        app_alone=1
        ui=1
        crates=()
    else
        shell_tests=()
        for test in "${all_shell_tests[@]}"; do
            if [[ " ${touched_shell[*]-} " == *" $test "* ]]; then
                shell_tests+=("$test")
            fi
        done
        # The fuzz targets depend on radio-link, and the screen's smoke test runs the daemon.
        fuzz=0
        for crate in "${crates[@]+"${crates[@]}"}"; do
            [ "$crate" != radio-link ] || fuzz=1
            [ "$crate" != radio ] || ui=1
        done
    fi
fi

if command -v shellcheck > /dev/null 2>&1; then
    echo 'shellcheck scripts/*.sh tests/*.sh'
    if [ "$listing" -eq 0 ]; then
        shellcheck scripts/*.sh tests/*.sh
    fi
else
    missing shellcheck 'the shell checks'
fi

for test in "${shell_tests[@]+"${shell_tests[@]}"}"; do
    run bash "tests/$test.sh"
done
echo 'bash scripts/term-check.sh'
if [ "$listing" -eq 0 ]; then
    term_status=0
    term_output=$(bash scripts/term-check.sh) || term_status=$?
    printf '%s\n' "$term_output"
    if [ "$term_status" -ne 0 ]; then
        exit "$term_status"
    fi
    if [[ "$term_output" == *", skipped" ]]; then
        skipped=$((skipped + 1))
    fi
fi

if command -v gitleaks > /dev/null 2>&1; then
    if git rev-parse --verify -q HEAD > /dev/null; then
        run gitleaks git --redact --no-banner .
        echo "{ git log --all --format=%B; git for-each-ref refs/tags --format='%(contents)'; } | gitleaks stdin --redact --no-banner"
        if [ "$listing" -eq 0 ]; then
            { git log --all --format=%B; git for-each-ref refs/tags --format='%(contents)'; } | gitleaks stdin --redact --no-banner
        fi
    fi
    echo 'gitleaks dir --redact --no-banner <tmp>'
    if [ "$listing" -eq 0 ]; then
        tmp=$(mktemp -d)
        mkdir "$tmp/tree"
        git ls-files -z --cached --others --exclude-standard > "$tmp/paths"
        while IFS= read -r -d '' path; do
            if [ -f "$path" ]; then
                printf '%s\0' "$path"
            fi
        done < "$tmp/paths" | tar --null -T - -cf - | tar -xf - -C "$tmp/tree"
        gitleaks dir --redact --no-banner "$tmp/tree"
    fi
else
    missing gitleaks 'the secret scan'
fi

if command -v cargo > /dev/null 2>&1; then
    if [ "$(uname -s)" = Linux ]; then
        if [ "$listing" -eq 1 ]; then
            echo 'export TMPDIR=<private folder under target/>'
        else
            mkdir -p target
            cargo_tmp=$(mktemp -d "$PWD/target/ci-tmp.XXXXXX")
            export TMPDIR="$cargo_tmp"
        fi
    fi
    if [ "$listing" -eq 0 ]; then
        soft=$(ulimit -Sn)
        if [ "$soft" != unlimited ] && [ "$soft" -lt 4096 ]; then
            hard=$(ulimit -Hn)
            limit=4096
            if [ "$hard" != unlimited ] && [ "$hard" -lt "$limit" ]; then
                limit=$hard
            fi
            if [ "$limit" -gt "$soft" ]; then
                if ulimit -Sn "$limit" 2> /dev/null; then
                    printf 'ci-local: open-file limit raised from %s to %s\n' "$soft" "$limit"
                else
                    printf 'ci-local: could not raise the open-file limit (%s)\n' "$soft" >&2
                fi
            fi
        fi
    fi
    echo 'cargo tree --locked -p radio -e features -i iroh-relay'
    if [ "$listing" -eq 0 ]; then
        features=$(cargo tree --locked -p radio -e features -i iroh-relay)
        if [[ "$features" == *'feature "server"'* ]]; then
            echo 'the radio app builds the relay server' >&2
            exit 1
        fi
    fi
    run cargo fmt --all --check
    run cargo fmt --manifest-path fuzz/Cargo.toml --check
    # Some of the radio tests start the relay program and build it if they must, against a time limit.
    # Built here first, it takes as long as it needs.
    relay_build=(cargo build --locked -p radio-relay)
    # Workspace feature unification differs from the shipped client, rooms store and daemon;
    # check those configurations separately, and enable the relay explicitly for its tests.
    if [ "$tier" = full ]; then
        run cargo clippy --all-targets --locked -- -D warnings
        run "${relay_build[@]}"
        run cargo test --locked
        run cargo test --locked -p radio-client -p radio-rooms
    elif [ "${#crates[@]}" -gt 0 ]; then
        packages=()
        alone=()
        for crate in "${crates[@]}"; do
            packages+=(-p "$crate")
            case "$crate" in radio-client | radio-rooms) alone+=(-p "$crate") ;; esac
        done
        run cargo clippy --all-targets --locked "${packages[@]}" -- -D warnings
        if [[ " ${crates[*]} " == *' radio '* ]]; then
            run "${relay_build[@]}"
        fi
        run cargo test --locked "${packages[@]}"
        # radio-link's one_builder test reads every crate's sources, so it runs for any crate's change.
        if [ "$fuzz" -eq 0 ]; then
            run cargo test --locked -p radio-link --test one_builder
        fi
        if [ "${#alone[@]}" -gt 0 ] && [ "${#alone[@]}" -lt "${#packages[@]}" ]; then
            run cargo test --locked "${alone[@]}"
        fi
    fi
    if [ "$app_alone" -eq 1 ]; then
        run cargo test --locked -p radio
        run cargo clippy --locked -p radio --all-targets -- -D warnings
    fi
    if [ "$relay" -eq 1 ]; then
        run cargo clippy --locked -p radio-link --features relay --all-targets -- -D warnings
        run cargo test --locked -p radio-link --features relay
    fi
    if [ "$fuzz" -eq 1 ]; then
        run cargo clippy --manifest-path fuzz/Cargo.toml --all-targets --locked -- -D warnings
        run cargo test --manifest-path fuzz/Cargo.toml --locked
    fi
else
    missing cargo 'the Rust checks'
fi

# The screen package, installed from its own lock file, so a dependency change it does not record fails here.
# Only pnpm 11.5.3 or later installs it: older ones refuse a build script allowed by its git address.
if [ "$ui" -eq 1 ]; then
    if ! command -v pnpm > /dev/null 2>&1; then
        missing pnpm 'the screen package tests'
    else
        if [ "$listing" -eq 1 ] || pnpm_is_new_enough; then
            run pnpm --dir ui install --frozen-lockfile
            # An app's own type check reads these sources, so an error here fails that app's build.
            run pnpm --dir ui exec vue-tsc --noEmit
            # The smoke test runs the screen on this daemon, never on one the caller names; with no cargo (never
            # a strict run) it is skipped.
            unset RADIO_UI_DAEMON
            if command -v cargo > /dev/null 2>&1; then
                run cargo build --locked -p radio
                echo 'export RADIO_UI_DAEMON=<the radio just built>'
                if [ "$listing" -eq 0 ]; then
                    # Cargo's own answer, since a target folder or a build target can move it.
                    RADIO_UI_DAEMON=$(cargo build --locked -p radio --bin radio --message-format=json \
                        | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p')
                    [ -n "$RADIO_UI_DAEMON" ] || { echo 'ci-local: cargo names no radio it built' >&2; exit 1; }
                    export RADIO_UI_DAEMON
                fi
            fi
            run pnpm --dir ui test
        else
            missing "pnpm $PNPM_MIN_VERSION or later" 'the screen package tests'
        fi
    fi
fi

if [ "$listing" -eq 1 ]; then
    exit 0
fi
if [ "$skipped" -eq 0 ]; then
    echo 'ci-local: all passed'
else
    printf 'ci-local: all passed, %s skipped\n' "$skipped"
fi

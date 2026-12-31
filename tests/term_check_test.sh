#!/usr/bin/env bash
set -u -o pipefail

system_grep=$(command -v grep)
real_ggrep=$(command -v ggrep || true)

root=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
unset RADIO_STRICT
# A gate may set these so that git reads the history as it is. The repositories made here need their
# own grafts file and replace refs, and the check has to catch both by itself.
unset GIT_GRAFT_FILE GIT_NO_REPLACE_OBJECTS
terms="$tmp/terms.txt"
term_title=Bramble'wick'
term_lower=bramble'wick'
term_upper=BRAMBLE'WICK'
phrase='lane ''Q'
term_edge=Quilla'sha'
printf '# invented terms\n\n%s\n%s\n%s\n' "$term_title" "$phrase" "$term_edge" > "$terms"
failed=0

new_case() {
    case_number=$1
    term_path=''
    if [ "$pass" = system ]; then
        term_path="$tmp/shim-system:$PATH"
    fi
    repo="$tmp/$pass-case-$case_number"
    mkdir -p "$repo/scripts"
    git init -q "$repo"
    git -C "$repo" config user.name Test
    git -C "$repo" config user.email test@example.invalid
    git -C "$repo" config commit.gpgsign false
    # The copied checker is fixture tooling, not a file under test.
    printf 'scripts/\n' > "$repo/.git/info/exclude"
    if [ -f "$root/scripts/term-check.sh" ]; then
        cp "$root/scripts/term-check.sh" "$repo/scripts/term-check.sh"
    fi
    cd "$repo" || exit 1
    export RADIO_TERMS_FILE="$terms"
    unset RADIO_STRICT
}

commit_file() {
    git add -- "$1" && git commit -qm 'add text'
}

hello() {
    printf 'hello\n' > hello.txt
    commit_file hello.txt
}

expect() {
    local name=$1 expected=$2 wanted=$3 output actual
    shift 3
    output=$(PATH="${term_path:-$PATH}" "$BASH" scripts/term-check.sh "$@" 2>&1)
    actual=$?
    if [ "$actual" -ne "$expected" ]; then
        printf 'term_check_test: FAIL %s/%s: expected exit %s, got %s\n' "$pass" "$name" "$expected" "$actual"
        failed=1
    fi
    if ! printf '%s\n' "$output" | grep -F -q -- "$wanted"; then
        printf 'term_check_test: FAIL %s/%s: expected diagnostic absent\n' "$pass" "$name"
        failed=1
    fi
    case "$case_number" in
        5)
            output=$(printf '%s\n' "$output" | sed "s/^term-check: the path $term_lower.txt names a private term$/term-check: the path [redacted] names a private term/")
            ;;
        21)
            output=$(printf '%s\n' "$output" | sed 's/^term-check: the path lane_q.txt names a private term$/term-check: the path [redacted] names a private term/')
            ;;
        22)
            output=$(printf '%s\n' "$output" | sed 's/^term-check: the link docs points at a private term$/term-check: the link [redacted] points at a private term/')
            ;;
    esac
    if printf '%s\n' "$output" | grep -F -i -q -e "$term_lower" -e "$phrase"; then
        printf 'term_check_test: FAIL %s/%s: output exposed a private term\n' "$pass" "$name"
        failed=1
    fi
}

run_cases() {
    local pass=$1

new_case 1
hello
expect committed 0 'term-check: clean (1 files, 1 commits)'

new_case 2
printf 'hello\nthe %s app\n' "$term_upper" > notes.txt
commit_file notes.txt
expect content 1 'term-check: notes.txt:2 names a private term'

new_case 3
hello
printf '%s\n' "$term_title" > draft.md
expect untracked 1 'term-check: draft.md:1 names a private term'

new_case 4
hello
printf 'skip.txt\n' > .gitignore
commit_file .gitignore
printf '%s\n' "$term_title" > skip.txt
expect ignored 0 'term-check: clean'

new_case 5
printf 'hello\n' > "$term_lower.txt"
commit_file "$term_lower.txt"
expect path 1 "term-check: the path $term_lower.txt names a private term"

new_case 6
printf 'hello\n' > hello.txt
git add hello.txt
git commit -qm "add $phrase notes"
sha=$(git rev-parse --short=7 HEAD)
expect history 1 "term-check: commit $sha names a private term in its message"

new_case 7
printf '%ss\nplane Quiet\nlane Quiet\n' "$term_title" > words.txt
commit_file words.txt
expect whole-words 0 'term-check: clean'

new_case 8
hello
export RADIO_TERMS_FILE="$tmp/missing.txt"
expect missing-list 0 "term-check: no term list at $RADIO_TERMS_FILE, skipped"

new_case 9
hello
export RADIO_TERMS_FILE="$tmp/missing.txt" RADIO_STRICT=1
expect strict-missing-list 1 "term-check: no term list at $RADIO_TERMS_FILE"

new_case 10
hello
printf '# invented terms\n\n  # comment\n' > "$tmp/empty.txt"
export RADIO_TERMS_FILE="$tmp/empty.txt" RADIO_STRICT=1
expect strict-empty-list 1 "term-check: the term list at $RADIO_TERMS_FILE is empty"

new_case 11
hello
export RADIO_TERMS_FILE="$tmp/empty.txt"
expect empty-list 0 "term-check: the term list at $RADIO_TERMS_FILE is empty, skipped"

new_case 12
hello
printf 'Fix Lane q wording\n' > "$tmp/message.txt"
expect message-hit 1 'term-check: the message names a private term' --message "$tmp/message.txt"

new_case 13
hello
printf 'Fix the wording\n' > "$tmp/message.txt"
expect message-clean 0 'term-check: the message is clean' --message "$tmp/message.txt"

new_case 14
printf 'hello\n' > gone.txt
commit_file gone.txt
rm gone.txt
expect deleted 0 'term-check: clean'

new_case 15
printf 'hello\n' > hello.txt
expect unborn 0 'term-check: clean (1 files, 0 commits)'

new_case 16
printf '%s\r\n' "$term_title" > "$tmp/windows.txt"
export RADIO_TERMS_FILE="$tmp/windows.txt"
printf '%s\n' "$term_lower" > words.txt
commit_file words.txt
expect line-endings 1 'names a private term'

new_case 17
printf '%s\n' "$term_title" > notes.txt
commit_file notes.txt
printf 'hello\n' > notes.txt
commit_file notes.txt
expect removed-content 1 'the history holds a file naming a private term'

new_case 18
printf 'hello\n' > "$term_lower.txt"
commit_file "$term_lower.txt"
git mv "$term_lower.txt" clean.txt
git commit -qm 'rename text'
expect renamed-path 1 'the history holds a path naming a private term'

new_case 19
printf 'let %s_client = 1;\n' "$term_lower" > code.rs
commit_file code.rs
expect underscore-identifier 1 'code.rs:1 names a private term'

new_case 20
printf 'struct %sClient;\n' "$term_title" > code.rs
commit_file code.rs
expect camel-identifier 1 'code.rs:1 names a private term'

new_case 21
printf 'hello\n' > lane_q.txt
commit_file lane_q.txt
expect identifier-path 1 'the path'

new_case 22
ln -s "$term_lower-notes" docs
commit_file docs
expect dangling-link 1 'the link docs points at a private term'

new_case 23
printf '%s\n' "$term_title" > "$tmp/target.txt"
ln -s "$tmp/target.txt" outside
commit_file outside
expect outside-link 0 'term-check: clean'

new_case 24
printf 'a\0%s\0' "$term_title" > blob.bin
commit_file blob.bin
expect binary 1 'blob.bin (binary) names a private term'

new_case 25
printf 'Rename %sClient\n' "$term_title" > "$tmp/message.txt"
expect message-identifier 1 'the message names a private term' --message "$tmp/message.txt"

new_case 26
printf 'invoice_total\nNot%ss\n' "$term_title" > words.txt
commit_file words.txt
expect identifier-whole-words 0 'term-check: clean'

new_case 27
printf 'a\0%s\0' "$term_title" > blob.bin
commit_file blob.bin
git rm -q blob.bin
git commit -qm 'remove binary'
expect removed-binary 1 'the history holds a file naming a private term'

new_case 28
printf 'notes.txt binary\n' > .gitattributes
printf '%s\n' "$term_title" > notes.txt
git add .gitattributes notes.txt
git commit -qm 'add notes'
git rm -q .gitattributes notes.txt
git commit -qm 'remove notes'
expect attributed-binary 1 'the history holds a file naming a private term'

new_case 29
hello
git checkout -q -b side
printf '%s\n' "$term_title" > notes.txt
commit_file notes.txt
git checkout -q -
expect side-branch 1 'the history holds a file naming a private term'

new_case 30
hello
git tag -a v1 -m "$term_title release"
expect tag-message 1 'tag '
expect tag-message-diagnostic 1 'names a private term in its message'

new_case 31
name=$(printf 'a\n%s.txt' "$term_lower")
: > "$name"
commit_file "$name"
git mv "$name" clean.txt
git commit -qm 'rename text'
expect newline-path 1 'the history holds a path naming a private term'

new_case 32
printf 'let HTTP%s = 1;\n' "$term_title" > code.rs
commit_file code.rs
expect acronym-identifier 1 'code.rs:1 names a private term'

new_case 33
printf 'let %s2_client = 1;\n' "$term_lower" > code.rs
commit_file code.rs
expect digit-identifier 1 'code.rs:1 names a private term'

new_case 34
hello
expect missing-message 2 "can't read the message file" --message "$tmp/absent.txt"

new_case 35
printf 'clean\n' > notes.txt
commit_file notes.txt
sha=$(git rev-parse HEAD:notes.txt)
rm ".git/objects/${sha:0:2}/${sha:2}"
expect missing-blob 2 'git could not'

new_case 36
printf 'hello\n' > hello.txt
git add hello.txt
git -c user.name="$term_title" commit -qm 'add text'
expect author-identity 0 'term-check: clean'

new_case 37
hello
blob=$(printf 'x\n' | git hash-object -w --stdin)
tree=$(printf '100644 blob %s\t%s.txt\n' "$blob" "$term_lower" | git mktree)
git tag -a t1 -m 'a tree' "$tree"
expect tagged-tree-path 1 'the history holds a path naming a private term'

new_case 38
printf 'x\377\376\nmy%s\n' "$term_title" > odd.txt
commit_file odd.txt
export LC_ALL=en_US.UTF-8
expect invalid-utf8-content 1 'odd.txt:2 names a private term'
unset LC_ALL

new_case 39
printf 'a\0%s\0' "$term_title" > blob.bin
commit_file blob.bin
git rm -q blob.bin
git commit -qm 'remove binary'
export LC_ALL=en_US.UTF-8
expect utf8-removed-binary 1 'the history holds a file naming a private term'
unset LC_ALL

new_case 40
printf '%s\n' "$term_title" > notes.txt
commit_file notes.txt
original=$(git rev-parse HEAD)
git rm -q notes.txt
git commit -qm 'remove notes'
replacement=$(git commit-tree "$(git rev-parse 'HEAD^{tree}')" -m clean)
git replace "$original" "$replacement"
expect replaced-history 1 'the history holds a file naming a private term'

new_case 41
hello
: > "$(git rev-parse --git-path info/grafts)"
expect grafts-file 2 'grafts file'

new_case 42
printf 'clean\n' > notes.txt
commit_file notes.txt
sha=$(git rev-parse HEAD:notes.txt)
chmod u+w ".git/objects/${sha:0:2}/${sha:2}"
printf 'garbage' > ".git/objects/${sha:0:2}/${sha:2}"
expect corrupt-blob 2 'git could not'

new_case 43
hello
git tag -a inner -m "$term_title inner"
git tag -a outer -m clean inner
git tag -d inner > /dev/null
expect nested-tag-message 1 'names a private term in its message'

new_case 44
hello
git branch "$term_lower"
expect ref-name 1 'a ref name names a private term'

new_case 45
printf 'author %s Corp <x@y.example> 1700000000 +0000\n' "$term_title" > notes.txt
commit_file notes.txt
git rm -q notes.txt
git commit -qm 'remove notes'
expect removed-identity-line 1 'the history holds a file naming a private term'

new_case 46
hello
printf 'changed\n' >> hello.txt
git add hello.txt
printf 'update\n\ntagger ok <%s@corp.example> 1 +0000\n' "$term_lower" > "$tmp/message.txt"
git commit -q -F "$tmp/message.txt"
expect message-identity-line 1 'names a private term in its message'

new_case 47
hello
tree=$(git rev-parse 'HEAD^{tree}')
printf 'changed\n' >> hello.txt
git add hello.txt
printf 'update\n\n40\n%s\n' "$tree" > "$tmp/message.txt"
git commit -q -F "$tmp/message.txt"
expect message-batch-lookalike 0 'term-check: clean'

new_case 48
hello
c=$(printf 'no newline' | git commit-tree 'HEAD^{tree}' -p HEAD)
git reset -q --hard "$c"
expect message-no-final-newline 0 'term-check: clean'

new_case 49
hello
c=$(printf 'ends with %s' "$term_title" | git commit-tree 'HEAD^{tree}' -p HEAD)
git reset -q --hard "$c"
expect message-no-final-newline-hit 1 'names a private term in its message'

new_case 50
hello
c=$(printf 'no newline' | git commit-tree 'HEAD^{tree}' -p HEAD)
git reset -q --hard "$c"
printf 'changed\n' >> hello.txt
commit_file hello.txt
expect message-no-final-newline-followed 0 'term-check: clean'

new_case 51
hello
c=$(printf 'no newline' | git commit-tree 'HEAD^{tree}' -p HEAD)
git reset -q --hard "$c"
printf 'changed\n' >> hello.txt
git add hello.txt
git commit -qm "add $term_title text"
expect message-no-final-newline-followed-hit 1 'names a private term in its message'

new_case 52
hello
c=$(printf 'tree %s\nparent %s\nauthor Test <test@example.invalid> 1 +0000\ncommitter Test <test@example.invalid> 1 +0000\n\nsafe\0 %s here\n' \
    "$(git rev-parse 'HEAD^{tree}')" "$(git rev-parse HEAD)" "$term_title" \
    | git hash-object -t commit -w --literally --stdin)
git reset -q --hard "$c"
expect message-nul-hit 2 'holds a NUL byte'

new_case 53
hello
c=$(printf 'tree %s\nparent %s\nauthor Test <test@example.invalid> 1 +0000\ncommitter Test <test@example.invalid> 1 +0000\n\nsafe\0 here\n' \
    "$(git rev-parse 'HEAD^{tree}')" "$(git rev-parse HEAD)" \
    | git hash-object -t commit -w --literally --stdin)
git reset -q --hard "$c"
expect message-nul-clean 2 'holds a NUL byte'

joined="q9${term_title}7Q"
integrity_body="${joined}$(printf '%*s' "$((86 - ${#joined}))" '' | tr ' ' A)"
[ "${#integrity_body}" -eq 86 ] || { echo 'term_check_test: bad sha512 fixture length'; exit 1; }

new_case 54
printf '    resolution: {integrity: sha512-%s==}\n' "$integrity_body" > pnpm-lock.yaml
commit_file pnpm-lock.yaml
expect integrity-camel 0 'term-check: clean (1 files, 1 commits)'

new_case 55
whole="+${term_title}/"
whole_body="${whole}$(printf '%*s' "$((86 - ${#whole}))" '' | tr ' ' A)"
[ "${#whole_body}" -eq 86 ] || { echo 'term_check_test: bad whole-word fixture length'; exit 1; }
printf '    resolution: {integrity: sha512-%s==}\n' "$whole_body" > pnpm-lock.yaml
commit_file pnpm-lock.yaml
expect integrity-whole-word 1 'term-check: pnpm-lock.yaml:1 names a private term'

new_case 56
printf 'token: %s\n' "$joined" > notes.txt
commit_file notes.txt
expect camel-outside-integrity 1 'term-check: notes.txt:1 names a private term'

new_case 57
short_body="${joined}$(printf '%*s' "$((40 - ${#joined}))" '' | tr ' ' A)"
[ "${#short_body}" -eq 40 ] || { echo 'term_check_test: bad short fixture length'; exit 1; }
printf '    resolution: {integrity: sha512-%s==}\n' "$short_body" > pnpm-lock.yaml
commit_file pnpm-lock.yaml
expect integrity-wrong-length 1 'term-check: pnpm-lock.yaml:1 names a private term'

new_case 58
# The term sits inside the 86 characters, and the run goes on past them, so it is no integrity string.
printf '    resolution: {integrity: sha512-%s==AAAA}\n' "$integrity_body" > pnpm-lock.yaml
commit_file pnpm-lock.yaml
expect integrity-longer-run 1 'term-check: pnpm-lock.yaml:1 names a private term'

new_case 59
sha256_body="${joined}$(printf '%*s' "$((43 - ${#joined}))" '' | tr ' ' A)"
[ "${#sha256_body}" -eq 43 ] || { echo 'term_check_test: bad sha256 fixture length'; exit 1; }
printf '    resolution: {integrity: sha256-%s=}\n' "$sha256_body" > pnpm-lock.yaml
commit_file pnpm-lock.yaml
expect integrity-sha256-not-skipped 1 'term-check: pnpm-lock.yaml:1 names a private term'

new_case 60
printf '    resolution: {integrity: sha512-%s==}\n' "$integrity_body" > "$tmp/message.txt"
expect message-integrity-camel 0 'term-check: the message is clean' --message "$tmp/message.txt"

new_case 61
printf 'see %s512-%s==\n' "$term_edge" "$(printf '%86s' '' | tr ' ' A)" > notes.txt
commit_file notes.txt
expect integrity-left-edge 1 'term-check: notes.txt:1 names a private term'

new_case 62
printf '    resolution: {integrity: sha512-%s==}\n' "${integrity_body%?}" > pnpm-lock.yaml
commit_file pnpm-lock.yaml
expect integrity-85 1 'term-check: pnpm-lock.yaml:1 names a private term'

new_case 63
printf '    resolution: {integrity: sha512-%sA==}\n' "$integrity_body" > pnpm-lock.yaml
commit_file pnpm-lock.yaml
expect integrity-87 1 'term-check: pnpm-lock.yaml:1 names a private term'

new_case 64
printf '    resolution: {integrity: sha512-%s==\n' "$integrity_body" > pnpm-lock.yaml
commit_file pnpm-lock.yaml
expect integrity-end-of-line 0 'term-check: clean (1 files, 1 commits)'

new_case 65
printf 'x sha512-%s==\n' "$integrity_body" > notes.txt
commit_file notes.txt
expect integrity-after-space 0 'term-check: clean (1 files, 1 commits)'

}

mkdir -p "$tmp/shim-system"
printf '#!/bin/sh\nexec "%s" "$@"\n' "$system_grep" > "$tmp/shim-system/ggrep"
chmod +x "$tmp/shim-system/ggrep"
run_cases default
run_cases system

pass=selection
new_case ggrep-preferred
mkdir -p "$tmp/shim-preferred"
printf '#!/bin/sh\nprintf "called\\n" >> "%s"\nexec "%s" "$@"\n' \
    "$tmp/ggrep.log" "${real_ggrep:-$system_grep}" > "$tmp/shim-preferred/ggrep"
chmod +x "$tmp/shim-preferred/ggrep"
term_path="$tmp/shim-preferred:$PATH"
printf '%s\n' "$term_title" > notes.txt
commit_file notes.txt
expect ggrep-preferred 1 'notes.txt:1 names a private term'
if [ ! -s "$tmp/ggrep.log" ]; then
    printf 'term_check_test: FAIL %s/ggrep-preferred: ggrep was not called\n' "$pass"
    failed=1
fi

new_case broken-ggrep
hello
mkdir -p "$tmp/shim-broken"
printf '#!/bin/sh\nexit 2\n' > "$tmp/shim-broken/ggrep"
chmod +x "$tmp/shim-broken/ggrep"
term_path="$tmp/shim-broken:$PATH"
expect broken-ggrep 2 'failed its self-test'

new_case blind-ggrep
hello
mkdir -p "$tmp/shim-blind"
printf '#!/bin/sh\nexit 1\n' > "$tmp/shim-blind/ggrep"
chmod +x "$tmp/shim-blind/ggrep"
term_path="$tmp/shim-blind:$PATH"
expect blind-ggrep 2 'failed its self-test'

new_case ggrep-ignores-w
hello
mkdir -p "$tmp/shim-ignores-w"
printf '#!%s\n' "$BASH" > "$tmp/shim-ignores-w/ggrep"
cat >> "$tmp/shim-ignores-w/ggrep" <<'SHIM'
args=()
for arg in "$@"; do
    if [ "$arg" != -w ]; then
        args+=("$arg")
    fi
done
SHIM
# The array expands when the generated shim runs.
# shellcheck disable=SC2016
printf 'exec "%s" "${args[@]}"\n' "$system_grep" >> "$tmp/shim-ignores-w/ggrep"
chmod +x "$tmp/shim-ignores-w/ggrep"
term_path="$tmp/shim-ignores-w:$PATH"
expect ggrep-ignores-w 2 'failed its self-test'

new_case ggrep-first-pattern-only
hello
mkdir -p "$tmp/shim-first-pattern"
printf '#!%s\n' "$BASH" > "$tmp/shim-first-pattern/ggrep"
cat >> "$tmp/shim-first-pattern/ggrep" <<'SHIM'
pattern=$(mktemp "$(dirname "$0")/pattern.XXXXXX")
args=()
while [ "$#" -gt 0 ]; do
    if [ "$1" = -f ]; then
        shift
        sed -n '1p' "$1" > "$pattern"
        args+=(-f "$pattern")
    else
        args+=("$1")
    fi
    shift
done
SHIM
# The array expands when the generated shim runs.
# shellcheck disable=SC2016
printf 'exec "%s" "${args[@]}"\n' "$system_grep" >> "$tmp/shim-first-pattern/ggrep"
chmod +x "$tmp/shim-first-pattern/ggrep"
term_path="$tmp/shim-first-pattern:$PATH"
expect ggrep-first-pattern-only 2 'failed its self-test'

new_case no-ggrep
mkdir -p "$tmp/shim-no-ggrep"
for tool in bash git sed perl awk tr wc mktemp rm readlink cut sort dirname; do
    tool_path=$(command -v "$tool") || exit 1
    ln -s "$tool_path" "$tmp/shim-no-ggrep/$tool" || exit 1
done
printf '#!/bin/sh\nprintf "called\\n" >> "%s"\nexec "%s" "$@"\n' \
    "$tmp/grep.log" "$system_grep" > "$tmp/shim-no-ggrep/grep"
chmod +x "$tmp/shim-no-ggrep/grep"
term_path="$tmp/shim-no-ggrep"
printf '%s\n' "$term_title" > notes.txt
commit_file notes.txt
expect no-ggrep 1 'notes.txt:1 names a private term'
if [ ! -s "$tmp/grep.log" ]; then
    printf 'term_check_test: FAIL %s/no-ggrep: grep was not called\n' "$pass"
    failed=1
fi

# A logging grep: the per-file pass runs `grep -I` on each file, and the batched pass runs none.
mkdir -p "$tmp/shim-log"
printf '#!/bin/sh\nprintf "%%s\\n" "$*" >> "%s"\nexec "%s" "$@"\n' \
    "$tmp/grep-calls.log" "$system_grep" > "$tmp/shim-log/grep"
chmod +x "$tmp/shim-log/grep"

new_case batch-clean
printf 'hello\n' > a.txt
printf 'plain words\n' > b.txt
ln -s hello-notes notes
printf 'hello\n' > gone.txt
git add a.txt b.txt notes gone.txt
git commit -qm 'add text'
rm gone.txt
printf 'untracked\n' > u.txt
: > "$tmp/grep-calls.log"
term_path="$tmp/shim-log:$PATH"
expect batch-clean 0 'term-check: clean (4 files, 1 commits)'
if grep -q -e '^-I ' -e ' -I ' "$tmp/grep-calls.log"; then
    printf 'term_check_test: FAIL %s/batch-clean: the per-file pass ran on a clean tree\n' "$pass"
    failed=1
fi

new_case batch-hit
printf 'hello\n' > a.txt
printf 'hello\nthe %s app\n' "$term_upper" > b.txt
ln -s "$term_lower-notes" docs
printf 'struct %sClient;\n' "$term_title" > e.rs
git add a.txt b.txt docs e.rs
git commit -qm 'add text'
printf '%s\n' "$term_title" > z.md
: > "$tmp/grep-calls.log"
output=$(PATH="$tmp/shim-log:$PATH" "$BASH" scripts/term-check.sh 2>&1)
actual=$?
wanted=$(printf '%s\n' \
    'term-check: z.md:1 names a private term' \
    'term-check: b.txt:2 names a private term' \
    'term-check: the link docs points at a private term' \
    'term-check: e.rs:1 names a private term')
if [ "$actual" -ne 1 ]; then
    printf 'term_check_test: FAIL %s/batch-hit: expected exit 1, got %s\n' "$pass" "$actual"
    failed=1
fi
if [ "$(printf '%s\n' "$output" | grep -v '^term-check: the history ')" != "$wanted" ]; then
    printf 'term_check_test: FAIL %s/batch-hit: the per-file diagnostics changed\n' "$pass"
    failed=1
fi
if ! grep -q -e '^-I ' -e ' -I ' "$tmp/grep-calls.log"; then
    printf 'term_check_test: FAIL %s/batch-hit: the per-file pass did not run\n' "$pass"
    failed=1
fi

# Each batched file ends in a newline, so a term at a file's very end still reads as a whole word.
new_case batch-file-end
printf 'last %s' "$term_lower" > c.txt
commit_file c.txt
term_path=''
expect batch-file-end 1 'term-check: c.txt:1 names a private term'

# Each batched path ends in a newline, so a term at the start of the next file still reads as one.
new_case batch-path-end
printf 'hello\n' > a.txt
printf '%s first\n' "$term_lower" > b.txt
git add a.txt b.txt
git commit -qm 'add text'
expect batch-path-end 1 'term-check: b.txt:1 names a private term'

# The split pass reads 1 MB at a time; a camel-case split that falls on that boundary still happens.
new_case chunk-boundary
hello
{
    head -c 1048573 /dev/zero | tr '\0' x
    printf 'foo%sBar\n' "$term_title"
} > "$tmp/message.txt"
expect chunk-boundary 1 'the message names a private term' --message "$tmp/message.txt"

# A write that fails (a full disk, a file-size limit) fails the check closed.
# The split copy of this file is larger than the limit, and the file is not.
new_case write-limit
{
    yes 'aB aB aB aB' | head -c 600000
    printf 'x%sZ\n' "$term_title"
} > big.txt
output=$(trap '' XFSZ; ulimit -f 700; "$BASH" scripts/term-check.sh 2>&1)
actual=$?
if [ "$actual" -ne 2 ]; then
    printf 'term_check_test: FAIL %s/write-limit: expected exit 2, got %s\n' "$pass" "$actual"
    failed=1
fi

new_case batch-unreadable
printf 'hello\n' > a.txt
commit_file a.txt
chmod 000 a.txt
term_path=''
expect batch-unreadable 2 'a.txt'
chmod 644 a.txt

if [ "$failed" -ne 0 ]; then
    exit 1
fi
printf 'term_check_test: all passed\n'

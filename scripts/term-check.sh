#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export GIT_NO_REPLACE_OBJECTS=1

root=$(cd "$(dirname "$0")/.." && pwd)
if [ "$#" -ne 0 ] && { [ "$#" -ne 2 ] || [ "$1" != --message ]; }; then
    echo 'usage: term-check.sh [--message <file>]' >&2
    exit 2
fi

terms=${RADIO_TERMS_FILE:-${XDG_CONFIG_HOME:-$HOME/.config}/radio-dev/terms.txt}
if [ ! -f "$terms" ] || [ ! -r "$terms" ]; then
    if [ "${RADIO_STRICT:-}" = 1 ]; then
        printf 'term-check: no term list at %s\n' "$terms" >&2
        exit 1
    fi
    printf 'term-check: no term list at %s, skipped\n' "$terms"
    exit 0
fi

list=$(mktemp)
paths=''
batch=''
batch_count=''
scan=$(mktemp)
normalized=$(mktemp)
objects=''
history=''
messages=''
probe_list=''
probe_hit=''
probe_phrase=''
probe_word=''
probe_miss=''
trap 'rm -f "$list" "$paths" "$batch" "$batch_count" "$scan" "$objects" "$history" "$normalized" "$messages" "$probe_list" "$probe_hit" "$probe_phrase" "$probe_word" "$probe_miss"' EXIT
sed -e 's/\r$//' -e 's/[[:space:]]*$//' -e '/^[[:space:]]*#/d' -e '/^$/d' "$terms" > "$list"
if [ ! -s "$list" ]; then
    if [ "${RADIO_STRICT:-}" = 1 ]; then
        printf 'term-check: the term list at %s is empty\n' "$terms" >&2
        exit 1
    fi
    printf 'term-check: the term list at %s is empty, skipped\n' "$terms"
    exit 0
fi

term_grep='grep'
p=$(command -v ggrep || true)
case "$p" in
    /*) term_grep="$p" ;;
esac
probe_list=$(mktemp)
probe_hit=$(mktemp)
probe_phrase=$(mktemp)
probe_word=$(mktemp)
probe_miss=$(mktemp)
printf 'zqxprobe\nlane zqx\n' > "$probe_list"
printf 'a ZQXprobe b\n' > "$probe_hit"
printf 'x LANE ZQX y\n' > "$probe_phrase"
printf 'zqxprobes zqxprobe\n' > "$probe_word"
printf 'zqxprobes\nxzqxprobe\nzqxprobe_1\nlane zqxs\n' > "$probe_miss"
probe_hit_status=0
probe_miss_status=0
for probe_input in "$probe_hit" "$probe_phrase" "$probe_word"; do
    "$term_grep" -a -F -i -w -f "$probe_list" -- "$probe_input" > /dev/null || probe_hit_status=$?
done
"$term_grep" -a -F -i -w -f "$probe_list" -- "$probe_miss" > /dev/null || probe_miss_status=$?
if [ "$probe_hit_status" -ne 0 ] || [ "$probe_miss_status" -ne 1 ]; then
    printf 'term-check: %s failed its self-test\n' "$term_grep" >&2
    exit 2
fi

# normalize <file>: the file with identifier words split apart, on stdout.
# The split pass skips complete sha512 integrity strings, which lockfiles hold.
# It reads about 1 MB at a time, always up to a line's end, and no pattern
# spans a newline, so it splits exactly as a line-by-line pass would. The two
# lookbehind forms insert the same spaces as `s/([a-z0-9])([A-Z])/$1 $2/g` and
# `s/([A-Za-z])([0-9])/$1 $2/g` (each pair's two classes are disjoint, so no
# match overlaps the next), and scan many times faster.
normalize() {
    PERL5OPT='' PERL_UNICODE='' PERLIO='' PERL5LIB='' PERLLIB='' perl -C0 -e '
        binmode STDIN;
        binmode STDOUT;
        while (defined(my $c = do { local $/ = \1048576; <STDIN> })) {
            if (substr($c, -1) ne "\n") {
                my $rest = <STDIN>;
                $c .= $rest if defined $rest;
            }
            $c =~ s#(^|[^A-Za-z0-9_])sha512-[A-Za-z0-9+/]{86}==([^A-Za-z0-9+/=]|$)#$1 $2#mg;
            $c =~ s/_/ /g;
            $c =~ s/(?<=[a-z0-9])([A-Z])/ $1/g;
            $c =~ s/([A-Z])([A-Z][a-z])/$1 $2/g;
            $c =~ s/(?<=[A-Za-z])([0-9])/ $1/g;
            $c =~ s/([0-9])([A-Za-z])/$1 $2/g;
            print $c or exit 2;
        }
        close(STDOUT) or exit 2;
    ' < "$1"
}

# nul_lines <file>: the file with every NUL byte turned into a newline, on stdout.
nul_lines() {
    PERL5OPT='' PERL_UNICODE='' PERLIO='' PERL5LIB='' PERLLIB='' perl -C0 -e '
        binmode STDIN;
        binmode STDOUT;
        local $/ = \1048576;
        while (<STDIN>) {
            tr/\0/\n/;
            print or exit 2;
        }
        close(STDOUT) or exit 2;
    ' < "$1"
}

# tree_batch <root> <count file> < <NUL-separated paths>: for each path that is
# a link or a regular file, its link target or its contents, then the path
# itself, each followed by a newline so no match crosses from one into the
# next, on stdout; the number of such paths goes to <count file>. Any read
# error exits nonzero.
tree_batch() {
    PERL5OPT='' PERL_UNICODE='' PERLIO='' PERL5LIB='' PERLLIB='' perl -C0 -e '
        my ($root, $count) = @ARGV;
        binmode STDIN;
        binmode STDOUT;
        local $/ = "\0";
        my $files = 0;
        while (defined(my $path = <STDIN>)) {
            chomp $path;
            my $full = "$root/$path";
            if (-l $full) {
                my $target = readlink $full;
                defined $target or exit 2;
                print "$target\n" or exit 2;
            } elsif (-f _) {
                open(my $fh, "<:raw", $full) or exit 2;
                while (1) {
                    my $n = read($fh, my $buf, 1048576);
                    defined $n or exit 2;
                    last if $n == 0;
                    print $buf or exit 2;
                }
                close($fh) or exit 2;
                print "\n" or exit 2;
            } else {
                next;
            }
            $files++;
            print "$path\n" or exit 2;
        }
        open(my $out, ">", $count) or exit 2;
        print $out "$files\n" or exit 2;
        close($out) or exit 2;
        close(STDOUT) or exit 2;
    ' "$1" "$2"
}

# hits <file>: 0 on a hit, 1 on none; any grep error exits 2.
hits() {
    local status
    if "$term_grep" -a -F -i -w -f "$list" -- "$1" > /dev/null; then
        return 0
    else
        status=$?
        [ "$status" -eq 1 ] || exit 2
    fi
    normalize "$1" > "$normalized" || exit 2
    if "$term_grep" -a -F -i -w -f "$list" -- "$normalized" > /dev/null; then
        return 0
    else
        status=$?
        [ "$status" -eq 1 ] || exit 2
    fi
    return 1
}

if [ "$#" -eq 2 ]; then
    if [ ! -f "$2" ] || [ ! -r "$2" ]; then
        echo "term-check: can't read the message file" >&2
        exit 2
    fi
    if hits "$2"; then
        echo 'term-check: the message names a private term'
        exit 1
    fi
    echo 'term-check: the message is clean'
    exit 0
fi

paths=$(mktemp)
git -C "$root" ls-files -z --cached --others --exclude-standard > "$paths"
files=0
commits=0
hit=0
# One pass over every file at once; the per-file pass below runs only when it
# hits or fails, so its diagnostics stay exactly as they were.
batch=$(mktemp)
batch_count=$(mktemp)
batch_clean=0
if tree_batch "$root" "$batch_count" < "$paths" > "$batch"; then
    batch_status=0
    (hits "$batch") || batch_status=$?
    if [ "$batch_status" -eq 1 ] && read -r files < "$batch_count"; then
        case "$files" in
            '' | *[!0-9]*) files=0 ;;
            *) batch_clean=1 ;;
        esac
    fi
fi
if [ "$batch_clean" -eq 0 ]; then
    files=0
    while IFS= read -r -d '' path; do
        if [ ! -L "$root/$path" ] && [ ! -f "$root/$path" ]; then
            continue
        fi
        files=$((files + 1))
        if [ -L "$root/$path" ]; then
            readlink "$root/$path" > "$scan" || exit 2
            if hits "$scan"; then
                printf 'term-check: the link %s points at a private term\n' "$path"
                hit=1
            fi
        else
            text_status=0
            grep -I -e '' -- "$root/$path" > /dev/null || text_status=$?
            if [ "$text_status" -gt 1 ]; then
                exit 2
            fi
            if hits "$root/$path"; then
                if [ "$text_status" -eq 0 ]; then
                    lines=$({
                        grep -a -F -i -w -I -n -f "$list" -- "$root/$path" || { [ "$?" -eq 1 ] || exit 2; }
                        normalize "$root/$path" > "$normalized" || exit 2
                        grep -a -F -i -w -n -f "$list" -- "$normalized" || { [ "$?" -eq 1 ] || exit 2; }
                    } | cut -d: -f1 | sort -n -u) || exit 2
                    while IFS= read -r line; do
                        printf 'term-check: %s:%s names a private term\n' "$path" "$line"
                    done <<< "$lines"
                else
                    printf 'term-check: %s (binary) names a private term\n' "$path"
                fi
                hit=1
            fi
        fi
        printf '%s\n' "$path" > "$scan"
        if hits "$scan"; then
            printf 'term-check: the path %s names a private term\n' "$path"
            hit=1
        fi
    done < "$paths"
fi

grafts=$(git -C "$root" rev-parse --git-path info/grafts) || exit 2
case "$grafts" in
    /*) ;;
    *) grafts="$root/$grafts" ;;
esac
if [ -f "$grafts" ]; then
    echo 'term-check: a grafts file rewrites the history; remove it first' >&2
    exit 2
fi
git -C "$root" for-each-ref --format='%(refname)' > "$scan" || exit 2
if hits "$scan"; then
    echo 'term-check: a ref name names a private term'
    hit=1
fi

objects=$(mktemp)
if ! git -C "$root" rev-list --all --objects --no-object-names \
    | git -C "$root" cat-file --batch-check='%(objecttype) %(objectname)' > "$objects"; then
    echo 'term-check: git could not list the history' >&2
    exit 2
fi
if ! awk '$1 != "commit" && $1 != "tree" && $1 != "blob" && $1 != "tag" { exit 1 }' "$objects"; then
    echo 'term-check: git could not read the history' >&2
    exit 2
fi
history=$(mktemp)
if ! awk '$1 == "blob" { print $2 }' "$objects" \
    | git -C "$root" cat-file --batch='' >> "$history"; then
    echo 'term-check: git could not read the history' >&2
    exit 2
fi
messages=$(mktemp)
if ! awk '$1 == "commit" || $1 == "tag" { print $2 }' "$objects" \
    | git -C "$root" cat-file --batch='%(objectsize)' > "$messages"; then
    echo 'term-check: git could not read the history' >&2
    exit 2
fi
if [ "$(wc -c < "$messages")" -ne "$(tr -d '\000' < "$messages" | wc -c)" ]; then
    echo 'term-check: a commit or tag holds a NUL byte; git refuses those, so this check does too' >&2
    exit 2
fi
if ! awk '
        {
            if ($0 !~ /^[0-9]+$/) exit 1
            n = $0 + 0
            consumed = 0
            header = 1
            while (consumed < n) {
                if ((getline) <= 0) exit 1
                consumed += length($0) + 1
                if (consumed > n + 1) exit 1
                if ($0 == "") header = 0
                if (!header || $0 !~ /^(author|committer|tagger) .* <[^>]*> [0-9]+ [+-][0-9]{4}$/)
                    print
            }
            if (consumed == n && ((getline) <= 0 || $0 != "")) exit 1
        }
    ' "$messages" >> "$history"; then
    echo 'term-check: git could not read the history' >&2
    exit 2
fi
if ! git -C "$root" log --all -m --no-renames --name-only -z --format= >> "$history"; then
    echo 'term-check: git could not read the history' >&2
    exit 2
fi
if ! git -C "$root" rev-list --all --objects >> "$history"; then
    echo 'term-check: git could not read the history' >&2
    exit 2
fi
nul_lines "$history" > "$scan" || exit 2
if hits "$scan"; then
    history_hit=$hit
    hit=0
    while read -r kind sha; do
        case "$kind" in
            commit|tag)
                if ! git -C "$root" cat-file "$kind" "$sha" | sed '1,/^$/d' > "$scan"; then
                    printf 'term-check: git could not read %s %s\n' "$kind" "${sha:0:7}" >&2
                    exit 2
                fi
                if [ "$kind" = commit ]; then
                    commits=$((commits + 1))
                fi
                diagnostic="$kind ${sha:0:7} names a private term in its message"
                ;;
            tree)
                if ! git -C "$root" ls-tree -z --name-only "$sha" | tr '\0' '\n' > "$scan"; then
                    printf 'term-check: git could not read %s %s\n' "$kind" "${sha:0:7}" >&2
                    exit 2
                fi
                diagnostic="the history holds a path naming a private term (tree ${sha:0:7})"
                ;;
            blob)
                if ! git -C "$root" cat-file blob "$sha" > "$scan"; then
                    printf 'term-check: git could not read %s %s\n' "$kind" "${sha:0:7}" >&2
                    exit 2
                fi
                diagnostic="the history holds a file naming a private term (blob ${sha:0:7})"
                ;;
            *)
                echo 'term-check: git could not list the history' >&2
                exit 2
                ;;
        esac
        if hits "$scan"; then
            printf 'term-check: %s\n' "$diagnostic"
            hit=1
        fi
    done < "$objects"
    if [ "$hit" -eq 0 ]; then
        echo 'term-check: the history names a private term'
        hit=1
    fi
    if [ "$history_hit" -ne 0 ]; then
        hit=1
    fi
else
    commits=$(awk '$1 == "commit"' "$objects" | wc -l | tr -d '[:space:]')
fi

if [ "$hit" -ne 0 ]; then
    exit 1
fi
printf 'term-check: clean (%s files, %s commits)\n' "$files" "$commits"

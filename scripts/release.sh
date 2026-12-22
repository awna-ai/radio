#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

usage() {
    echo 'usage: scripts/release.sh <vX.Y.Z> [--publish]' >&2
    exit 2
}
if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
    usage
fi
tag=$1
[[ "$tag" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || usage
publish=0
if [ "$#" -eq 2 ]; then
    [ "$2" = --publish ] || usage
    publish=1
fi
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY
unset GIT_ALTERNATE_OBJECT_DIRECTORIES GH_REPO GH_HOST RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
unset GZIP TAR_OPTIONS TAR_WRITER_OPTIONS
# The first picks the SDK that rustc links with, the second the oldest macOS it builds for. The notes would show neither.
unset SDKROOT MACOSX_DEPLOYMENT_TARGET
while IFS= read -r variable; do
    case "$variable" in CARGO_PROFILE_*|CARGO_BUILD_*|CARGO_TARGET_*) unset "$variable" ;; esac
done < <(compgen -e)
root=$(cd "$(dirname "$0")/.." && pwd -P)
fail() {
    printf 'release: %s\n' "$1" >&2
    exit 1
}
os=$(uname -s 2> /dev/null) || fail 'releases are built on macOS or Linux'
case "$os" in
    Darwin)
        targets=(aarch64-apple-darwin x86_64-apple-darwin)
        arches=(arm64 x86_64)
        tools=(cargo rustup lipo strip codesign shasum tar gzip otool perl)
        prefix=macos
        ;;
    Linux)
        [ "$publish" -eq 0 ] || fail '--publish runs on macOS; on Linux, build without it and keep the archives'
        targets=(x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu)
        arches=(x86_64 arm64)
        tools=(cargo rustup x86_64-linux-gnu-strip aarch64-linux-gnu-strip shasum tar gzip perl)
        prefix=linux
        ;;
    *) fail 'releases are built on macOS or Linux' ;;
esac
commit=$(git -C "$root" rev-parse --verify -q "refs/tags/$tag^{commit}") || fail "no tag $tag"
bash "$root/scripts/release-check.sh" --remote origin "$commit" || exit 1
# Every archive entry carries this time, so one build packs to the same bytes whenever it is packed.
packed_at=$(git -C "$root" show -s --no-show-signature --format=%ct "$commit" 2> /dev/null) || fail "could not read the time of $tag"
[[ "$packed_at" =~ ^[0-9]+$ ]] || fail "could not read the time of $tag"
terms=${RADIO_TERMS_FILE:-${XDG_CONFIG_HOME:-$HOME/.config}/radio-dev/terms.txt}
[ -f "$terms" ] && [ -r "$terms" ] || fail "no term list at $terms"

# Keep the list private and remove every temporary file, including on a refusal.
temp_dir=${TMPDIR:-/tmp}
temp_dir=${temp_dir%/}
list=$(mktemp "$temp_dir/radio-release.XXXXXX")
work=''
long=''
short=''
gh_error=''
cleanup() {
    rm -f "$list" "$long" "$short" "$gh_error"
    if [ -n "$work" ]; then
        git -C "$root" worktree remove --force "$work/src" > /dev/null 2>&1 || true
        git -C "$root" worktree prune > /dev/null 2>&1 || true
        rm -rf "$work"
    fi
}
trap cleanup EXIT
long=$(mktemp "$temp_dir/radio-release.XXXXXX")
short=$(mktemp "$temp_dir/radio-release.XXXXXX")
sed -e 's/\r$//' -e 's/[[:space:]]*$//' -e 's/^[[:space:]]*//' -e '/^[[:space:]]*#/d' -e '/^$/d' "$terms" > "$list" || fail "no term list at $terms"
[ -s "$list" ] || fail "no term list at $terms"
readonly whole_file_min_length=5
awk -v min="$whole_file_min_length" 'length($0) >= min' "$list" > "$long" || fail 'could not split the term list'
awk -v min="$whole_file_min_length" 'length($0) < min' "$list" > "$short" || fail 'could not split the term list'

if [ "$publish" -eq 1 ]; then
    tools+=(gh sw_vers xcodebuild xcrun rustc)
fi
for tool in "${tools[@]}"; do
    command -v "$tool" > /dev/null 2>&1 || fail "$tool is missing"
done
installed=$(rustup target list --installed 2> /dev/null) || fail 'could not list targets'
missing=0
for target in "${targets[@]}"; do
    if ! printf '%s\n' "$installed" | grep -F -x -q -- "$target"; then
        printf 'release: the %s target is missing; add it with: rustup target add %s\n' "$target" "$target" >&2
        missing=1
    fi
done
[ "$missing" -eq 0 ] || exit 1
# Resolve annotated tags on the same repository that receives the release.
tag_on_github() {
    local object kind sha depth=0 endpoint="repos/$repo/git/ref/tags/$tag"
    local diagnostic="$tag is not on $repo at $commit${1:-}"
    while :; do
        gh api "$endpoint" --jq '.object.type + " " + .object.sha' > "$gh_error" 2>&1 || fail "$diagnostic"
        object=$(cat "$gh_error") || fail "$diagnostic"
        kind=${object%% *}
        sha=${object#* }
        case "$kind" in
            commit)
                [ "$sha" = "$commit" ] || fail "$diagnostic"
                return ;;
            tag)
                [ "$depth" -lt 4 ] || fail "$diagnostic"
                depth=$((depth + 1))
                endpoint="repos/$repo/git/tags/$sha"
                ;;
            *) fail "$diagnostic" ;;
        esac
    done
}
if [ "$publish" -eq 1 ]; then
    url=$(git -C "$root" config --get remote.origin.url) || fail 'origin is not a GitHub repository'
    case "$url" in
        git@github.com:*) repo=${url#git@github.com:} ;;
        ssh://git@github.com/*) repo=${url#ssh://git@github.com/} ;;
        https://github.com/*) repo=${url#https://github.com/} ;;
        *) fail 'origin is not a GitHub repository' ;;
    esac
    repo=${repo%.git}
    [[ "$repo" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] || fail 'origin is not a GitHub repository'
    gh_error=$(mktemp "$temp_dir/radio-release.XXXXXX")
    tag_on_github
    if gh release view "$tag" -R "$repo" --json tagName > /dev/null 2> "$gh_error"; then
        fail "$tag already has a release (a draft counts); remove it with: gh release delete $tag -R $repo --yes"
    else
        status=$?
        if [ "$status" -ne 1 ] || ! grep -F -q 'release not found' "$gh_error"; then
            fail "could not ask GitHub about $tag"
        fi
    fi
fi
# Print the pattern's first group from the first line of a tool's output that matches whole, and nothing else of it:
# the notes are public, and a tool's output can name a folder, an account or a computer.
tool_version() {
    local failure="could not read the $1 version" pattern="^$2\$" output line
    shift 2
    output=$("$@" 2> /dev/null) || fail "$failure"
    while IFS= read -r line; do
        if [[ "$line" =~ $pattern ]]; then
            printf '%s\n' "${BASH_REMATCH[1]}"
            return
        fi
    done <<< "$output"
    fail "$failure"
}
# ld prints its version on stderr.
linker() {
    xcrun --sdk macosx ld -v 2>&1
}
work=$(mktemp -d "$temp_dir/radio-release.XXXXXX")
work=$(cd "$work" && pwd -P)
git -C "$root" worktree add -q --detach "$work/src" "$commit" 2> /dev/null || fail 'could not copy the tag'
cd "$work/src"
id=$(cargo pkgid -p radio 2> /dev/null) || fail 'could not read the workspace version'
version=${id##*[#@]}
[ "v$version" = "$tag" ] || fail "$tag is not the workspace version $version"
if [ "$publish" -eq 1 ]; then
    # Read in the copy of the tag, whose pinned Rust rustc then names.
    number='[0-9]+(\.[0-9]+)*'
    macos_version=$(tool_version macOS "($number)" sw_vers -productVersion) || exit 1
    xcode_version=$(tool_version Xcode "Xcode ($number)" xcodebuild -version) || exit 1
    linker_version=$(tool_version linker "@\(#\)PROGRAM:ld +PROJECT:(ld-$number)" linker) || exit 1
    sdk_version=$(tool_version SDK "($number)" xcrun --sdk macosx --show-sdk-version) || exit 1
    rust_version=$(tool_version Rust "(rustc $number \([0-9a-f]+ [0-9]{4}-[0-9]{2}-[0-9]{2}\))" rustc -V) || exit 1
fi
unset RUSTFLAGS CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR CARGO_BUILD_RUSTFLAGS
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home"$'\x1f'"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"$'\x1f'"--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup"$'\x1f'"--remap-path-prefix=$work=/build"
export CARGO_ENCODED_RUSTFLAGS
# A v0 crate hash is dropped only before a crate of this build; a crate missing here keeps its hash, so the scan refuses.
crate_failure='could not read the crates of this build; fetch them with: cargo fetch --locked'
cargo metadata --locked --offline --format-version 1 --filter-platform "${targets[0]}" --filter-platform "${targets[1]}" > "$work/metadata" 2> /dev/null || fail "$crate_failure"
grep -o -E '"kind":\[[^]]*"(lib|rlib|dylib|bin)"[^]]*\],"crate_types":\[[^]]*\],"name":"[^"]+"' "$work/metadata" > "$work/targets" 2> /dev/null || fail "$crate_failure"
{
    sed -E 's/.*"name":"([^"]+)"$/\1/' "$work/targets" | tr - _
    printf '%s\n' std core alloc compiler_builtins panic_unwind panic_abort unwind std_detect rustc_demangle hashbrown \
        addr2line gimli object miniz_oxide adler2 memchr cfg_if libc rustc_std_workspace_core rustc_std_workspace_alloc __rustc
} | sort -u > "$work/crates" 2> /dev/null || fail "$crate_failure"
grep -F -x -q radio "$work/crates" 2> /dev/null || fail "$crate_failure"
if grep -v -E -q '^[A-Za-z_][A-Za-z0-9_]*$' "$work/crates" 2> /dev/null; then
    fail "$crate_failure"
fi
# v0 writes a separator _ between the length and a name that starts with _.
crate_names=$(awk '{ printf "%s%d%s%s", (NR > 1 ? "|" : ""), length($0), (substr($0, 1, 1) == "_" ? "_" : ""), $0 }' "$work/crates") || fail "$crate_failure"

# Both targets share one graph. Follow normal edges even through workspace crates.
notice_error=$(perl - "$work/metadata" "$work/THIRD-PARTY-NOTICES" 2> /dev/null <<'PERL'
use strict;
use warnings;
use JSON::PP;
use File::Spec;
use Fcntl qw(O_RDONLY O_NOFOLLOW O_NONBLOCK);
use Cwd qw(realpath);

open my $input, "<:raw", $ARGV[0] or die;
my $data = decode_json(do { local $/; <$input> });
my %workspace = map { $_ => 1 } @{$data->{workspace_members}};
my %packages = map { $_->{id} => $_ } @{$data->{packages}};
my @roots = grep { $_->{name} eq "radio" && $workspace{$_->{id}} } @{$data->{packages}};
@roots == 1 or die;
ref $data->{resolve}{nodes} eq "ARRAY" or die;
my %nodes = map { $_->{id} => $_ } @{$data->{resolve}{nodes}};
my @pending = ($roots[0]{id});
my (%seen, @linked);
while (@pending) {
    my $id = pop @pending;
    next if $seen{$id}++;
    my $package = $packages{$id} or die;
    my $node = $nodes{$id} or die;
    push @linked, $package unless $workspace{$id};
    ref $node->{deps} eq "ARRAY" or die;
    for my $dep (@{$node->{deps}}) {
        ref $dep->{dep_kinds} eq "ARRAY" or die;
        push @pending, $dep->{pkg} if grep { exists $_->{kind} && !defined $_->{kind} } @{$dep->{dep_kinds}};
    }
}

sub candidates {
    my ($dir) = @_;
    opendir my $dh, $dir or die;
    return map { "$dir/$_" } grep { /^(licen[cs]e|copying|notice|unlicense|copyright|third)/i } readdir $dh;
}

sub refuse {
    print "$_[0]\n";
    exit 0;
}

my $missing = 0;
my @blocks;
my $total = 0;
my $too_large = "the third-party notices are over 16 MiB";
for my $pkg (sort {
    $a->{name} cmp $b->{name} || $a->{version} cmp $b->{version} || $a->{id} cmp $b->{id}
} @linked) {
    my $heading = "$pkg->{name} $pkg->{version}";
    defined $pkg->{source} && $pkg->{source} =~ /\A(?:registry|sparse|git)\+/
        or refuse("the crate $heading comes from a folder on this computer");
    my (undef, $folder) = File::Spec->splitpath($pkg->{manifest_path});
    my $dir = realpath($folder) or die;
    my $root = $dir;
    while (!-f "$root/.cargo-ok") {
        my $parent = realpath("$root/..") or die;
        if ($parent eq $root) {
            $root = $dir;
            last;
        }
        $root = $parent;
    }
    my @paths = candidates($dir);
    @paths = candidates($root) if !@paths && $root ne $dir;
    push @paths, File::Spec->rel2abs($pkg->{license_file}, $dir) if defined $pkg->{license_file};
    my (@files, %included);
    for my $path (@paths) {
        my $name = (File::Spec->splitpath($path))[2];
        $name =~ /\A[A-Za-z0-9._+-]+\z/ or refuse("a licence file of $heading has a name the notices can't hold");
        my $message = "the licence file $name of $heading";
        my $error = "$message can't be read";
        my $real = realpath($path) // refuse($error);
        $real eq $root || index($real, "$root/") == 0 or refuse("$message leads outside its package");
        next if -d $real || $included{$name}{$real}++;
        @files < 16 or refuse("$heading has more than 16 licence files");
        my ($dev, $ino) = (stat $real)[0,1];
        defined $ino or refuse($error);
        sysopen my $fh, $real, O_RDONLY | O_NOFOLLOW | O_NONBLOCK or refuse($error);
        -f $fh or refuse($error);
        my ($opened_dev, $opened_ino) = (stat $fh)[0,1];
        defined $opened_ino && $dev == $opened_dev && $ino == $opened_ino or refuse($error);
        my $size = read $fh, my $bytes, 262145;
        defined $size or refuse($error);
        $size <= 262144 or refuse("$message is over 256 KiB");
        $size == -s $fh or refuse($error);
        $bytes !~ /\0/ or refuse("$message holds a NUL byte");
        push @files, [$name, $bytes];
    }
    @files = sort { $a->[0] cmp $b->[0] } @files;
    ++$missing unless @files;
    my $names = @files ? join(", ", map { $_->[0] } @files) : "none in the package";
    my $license = $pkg->{license} // "not stated";
    my $repository = $pkg->{repository} // "not stated";
    my $block = "=" x 80 . "\n$heading\nLicence: $license\nSource: $pkg->{source}\nRepository: $repository\nFiles: ";
    utf8::encode($block);
    $block .= "$names\n" . "-" x 80 . "\n";
    for my $file (@files) {
        $block .= "--- $file->[0] ---\n$file->[1]";
        $block .= "\n" unless $file->[1] =~ /\n\z/;
    }
    $total += length $block;
    $total <= 16777216 or refuse($too_large);
    push @blocks, $block;
}

my $count = scalar @linked;
my $header = <<HEADER;
Third-party notices for radio $roots[0]{version}

The crates below are every crate that the radio package reaches through its normal dependencies in this
workspace, which can be more than the binary in this archive links. Each crate's licence and notice files follow
its heading, as its package ships them. Radio's own licence is in LICENSE; the Rust standard library's licences
are those of the Rust project.

$count crates; $missing of them ship no licence file, and their licence is the one their entry names.

HEADER
$total + length($header) <= 16777216 or refuse($too_large);
open my $out, ">:raw", $ARGV[1] or die;
print $out $header, @blocks or die;
close $out or die;
PERL
) || fail 'could not write the third-party notices'
[ -z "$notice_error" ] || fail "$notice_error"
for path in "$HOME" "$work" "$root"; do
    if grep -a -F -q -- "$path" "$work/THIRD-PARTY-NOTICES" > /dev/null 2>&1; then
        fail 'the third-party notices hold a build path'
    else
        status=$?
        [ "$status" -eq 1 ] || fail 'could not scan the third-party notices'
    fi
done

for words in "$long" "$short"; do
    [ -s "$words" ] || continue
    flags=(-a -F -i)
    if [ "$words" = "$short" ]; then flags+=(-w); fi
    if grep "${flags[@]}" -f "$words" -- "$work/THIRD-PARTY-NOTICES" > /dev/null 2>&1; then
        fail 'the third-party notices name a private term'
    else
        status=$?
        [ "$status" -eq 1 ] || fail 'could not scan the third-party notices'
    fi
done

# The short scan reads one partition of the binary. READ: the header and load commands; __TEXT __cstring, __const,
# __ustring and __oslogstring; __DATA and __DATA_CONST __const, __data, __static_data and __thread_data; in __LINKEDIT the
# symbol strings, the bind, weak-bind and lazy-bind streams and the chained fixups. __TEXT,__text is read on its own, in a
# third file where tab, CR and LF break runs: a literal built in place (x86_64 movabs) is text there, a tab beside chance
# letters is not. SKIP, code and tables: every other section of instructions; __eh_frame, __unwind_info and
# __gcc_except_tab; __got, __la_symbol_ptr and __thread_vars; in __LINKEDIT rebase, the export trie (it stores names in
# fragments, so a crate hash can lose its Cs there; every exported name is whole in the symbol strings), function
# starts, data in code, the symbol entries, the indirect symbols and the code signature. A region with file bytes on
# neither list refuses the release: a section of another name, a read name carrying instructions, relocations, a load
# command otool can't name, or a table of one that isn't listed. So does a skipped region over a read one. Bytes between
# regions are read. Adding a region to READ only widens the scan; a move to SKIP, or out of READ, is the owner's call.
# Long terms, paths and an account name of the same length keep the whole file.
partition() {
    local size verdict where layout_failure="could not read the $target load commands"
    otool -l "$1" > "$work/load-commands" 2> /dev/null || fail "$layout_failure"
    size=$(wc -c < "$1") || fail "$layout_failure"
    size=${size//[[:space:]]/}
    awk -v size="$size" '
        function hex(s,   v, i) {
            s = tolower(s)
            sub(/^0x/, "", s)
            v = 0
            for (i = 1; i <= length(s); i++) v = v * 16 + index("0123456789abcdef", substr(s, i, 1)) - 1
            return v
        }
        # kind: trie and code fail with their own messages; other with the layout one.
        function region(list, kind, off, len) {
            seen[kind] = 1
            if (lc == "" || off !~ /^[0-9]+$/ || len !~ /^[0-9]+$/) { bad[kind] = 1; return }
            if (len + 0 == 0) return
            if (list == "unlisted") { if (!has_unlisted) unlisted = lc; has_unlisted = 1; return }
            if (off + len > size + 0) { bad[kind] = 1; return }
            n++
            lists[n] = list; offs[n] = off + 0; lens[n] = len + 0; lcs[n] = lc
        }
        function flush(   kind, f, type, name, list, instructions) {
            if (!insect) return
            insect = 0
            kind = (seg == "__TEXT" && sect == "__text") ? "code" : "other"
            if (seg == "" || sect == "" || sz !~ /^0x[0-9a-fA-F]+$/ || fl !~ /^0x[0-9a-fA-F]+$/ || nreloc !~ /^[0-9]+$/) {
                bad[kind] = 1
                return
            }
            region("unlisted", kind, 0, nreloc)
            f = hex(fl)
            type = f % 256
            # Zero-fill (S_ZEROFILL, S_GB_ZEROFILL, S_THREAD_LOCAL_ZEROFILL) has no file bytes.
            if (type == 1 || type == 12 || type == 18) return
            name = seg "," sect
            # S_ATTR_PURE_INSTRUCTIONS or S_ATTR_SOME_INSTRUCTIONS.
            instructions = int(f / 2147483648) % 2 || int(f / 1024) % 2
            if (kind == "code") list = "code"
            else if (name ~ /^__TEXT,__(cstring|const|ustring|oslogstring)$/) list = instructions ? "unlisted" : "read"
            else if (name ~ /^__DATA(_CONST)?,__(const|data|static_data|thread_data)$/) list = instructions ? "unlisted" : "read"
            else if (instructions) list = "skip"
            else if (name ~ /^__TEXT,__(eh_frame|unwind_info|gcc_except_tab)$/) list = "skip"
            else if (name ~ /^__DATA(_CONST)?,__(got|la_symbol_ptr|thread_vars)$/) list = "skip"
            else list = "unlisted"
            region(list, kind, soff, hex(sz))
        }
        function count(n, width) { return n ~ /^[0-9]+$/ ? n * width : n }
        $1 == "Load" && $2 == "command" {
            flush()
            lc = $3
            if (lc !~ /^[0-9]+$/) bad["other"] = 1
            cmd = ""
            delete val
            next
        }
        $1 == "cmd" { cmd = $2; if (cmd !~ /^LC_[A-Z0-9_]+$/) region("unlisted", "other", 0, 1); next }
        $1 == "cmdsize" { if ($2 ~ /^[0-9]+$/) cmds += $2; else bad["other"] = 1; next }
        $1 == "Section" { flush(); insect = 1; sect = ""; seg = ""; sz = ""; soff = ""; fl = ""; nreloc = ""; next }
        insect {
            if ($1 == "sectname") sect = $2
            else if ($1 == "segname") seg = $2
            else if ($1 == "size") sz = $2
            else if ($1 == "offset") soff = $2
            else if ($1 == "flags") fl = $2
            else if ($1 == "nreloc") nreloc = $2
            next
        }
        { val[$1] = $2 }
        cmd ~ /^LC_DYLD_INFO(_ONLY)?$/ && $1 ~ /_size$/ {
            base = substr($1, 1, length($1) - 5)
            if (base == "rebase") region("skip", "other", val["rebase_off"], $2)
            else if (base == "export") region("skip", "trie", val["export_off"], $2)
            else if (base ~ /^(bind|weak_bind|lazy_bind)$/) region("read", "other", val[base "_off"], $2)
            else region("unlisted", "other", val[base "_off"], $2)
        }
        cmd == "LC_SYMTAB" && $1 == "nsyms" { region("skip", "other", val["symoff"], count($2, 16)) }
        cmd == "LC_SYMTAB" && $1 == "strsize" { region("read", "other", val["stroff"], $2) }
        cmd == "LC_DYSYMTAB" && $1 == "nindirectsyms" { region("skip", "other", val["indirectsymoff"], count($2, 4)) }
        cmd == "LC_DYSYMTAB" && $1 ~ /^(ntoc|nmodtab|nextrefsyms|nextrel|nlocrel)$/ { region("unlisted", "other", 0, $2) }
        cmd ~ /^LC_(NOTE|SYMSEG)$/ && $1 == "size" { region("unlisted", "other", 0, $2) }
        cmd == "LC_TWOLEVEL_HINTS" && $1 == "nhints" { region("unlisted", "other", 0, $2) }
        cmd ~ /^LC_ENCRYPTION_INFO(_64)?$/ && $1 == "cryptsize" { region("unlisted", "other", 0, $2) }
        $1 == "datasize" {
            if (cmd == "LC_DYLD_EXPORTS_TRIE") region("skip", "trie", val["dataoff"], $2)
            else if (cmd ~ /^LC_(FUNCTION_STARTS|DATA_IN_CODE|CODE_SIGNATURE)$/) region("skip", "other", val["dataoff"], $2)
            else if (cmd == "LC_DYLD_CHAINED_FIXUPS") region("read", "other", val["dataoff"], $2)
            else region("unlisted", "other", val["dataoff"], $2)
        }
        END {
            flush()
            lc = "header"
            region("read", "other", 0, 32 + cmds)
            if (bad["trie"] || !seen["trie"]) { print "fail trie"; exit }
            if (bad["code"] || !seen["code"]) { print "fail code"; exit }
            if (bad["other"]) { print "fail layout"; exit }
            if (has_unlisted) { print "fail unlisted", unlisted; exit }
            for (i = 1; i <= n; i++) {
                if (lists[i] == "read") continue
                for (j = 1; j <= n; j++) {
                    if (lists[j] == "read" && offs[i] < offs[j] + lens[j] && offs[j] < offs[i] + lens[i]) {
                        print "fail overlap", lcs[i]
                        exit
                    }
                }
            }
            for (i = 1; i <= n; i++) print lists[i], offs[i], lens[i]
            print "ok"
        }
    ' "$work/load-commands" > "$work/regions" 2> /dev/null || fail "$layout_failure"
    verdict=$(tail -n 1 "$work/regions") || fail "$layout_failure"
    where=${verdict##* }
    case "$verdict" in
        ok) ;;
        'fail trie') fail "could not read the $target export trie" ;;
        'fail code') fail "could not read the $target machine code" ;;
        'fail unlisted '*)
            [[ "$where" =~ ^[0-9]+$ ]] || fail "$layout_failure"
            fail "the $target binary has a region the short scan does not list (load command $where)" ;;
        'fail overlap '*)
            [[ "$where" =~ ^[0-9]+$ ]] || fail "$layout_failure"
            fail "the $target binary has a skipped region over a read one (load command $where)" ;;
        *) fail "$layout_failure" ;;
    esac
    # The copy keeps every read byte and zeroes the rest; the code file holds __TEXT,__text alone.
    perl -e '
        my ($bin, $regions, $copy, $code) = @ARGV;
        open(my $in, "<:raw", $bin) or die;
        my $data = do { local $/; <$in> };
        close($in) or die;
        my ($text, $machine) = ($data, "");
        open(my $list, "<", $regions) or die;
        while (my $line = <$list>) {
            my ($kind, $off, $len) = split " ", $line;
            last if $kind eq "ok";
            die unless $kind =~ /^(read|code|skip)$/ && $off =~ /^\d+$/ && $len =~ /^\d+$/;
            next if $kind eq "read";
            $machine .= substr($data, $off, $len) if $kind eq "code";
            substr($text, $off, $len, "\0" x $len);
        }
        for ([$copy, $text], [$code, $machine]) {
            open(my $out, ">:raw", $_->[0]) or die;
            print {$out} $_->[1] or die;
            close($out) or die;
        }
    ' "$1" "$work/regions" "$2" "$3" 2> /dev/null || fail "$layout_failure"
    [ "$(wc -c < "$2" | tr -d '[:space:]')" = "$size" ] || fail "$layout_failure"
}

# READ every byte except SHF_EXECINSTR sections with file bytes; those form the code file,
# where tab, CR and LF break runs. Headers, non-code sections, the section table and gaps stay read.
# Nothing is skipped. Adding a SKIP region is the owner's call.
# Executable sections must be SHT_PROGBITS; compressed sections with file bytes refuse.
partition_elf() {
    local size status layout_failure="could not read the $target section headers"
    size=$(wc -c < "$1") || fail "$layout_failure"
    size=${size//[[:space:]]/}
    if perl -e '
        use strict;
        use warnings;
        my ($bin, $copy, $code) = @ARGV;
        open(my $in, "<:raw", $bin) or die;
        my $data = do { local $/; <$in> };
        close($in) or die;
        my $size = length($data);
        die unless $size >= 64 && substr($data, 0, 7) eq "\x7fELF\x02\x01\x01";
        my $off = unpack("Q<", substr($data, 40, 8));
        my ($width, $count, $names) = unpack("v3", substr($data, 58, 6));
        die unless $width == 64 && $count >= 1 && $names != 0xffff && $names < $count;
        # Subtraction bounds every range before adding, so unsigned offsets cannot wrap.
        die unless $off <= $size && $count <= int(($size - $off) / 64);
        my ($text, $machine) = ($data, "");
        for my $i (0 .. $count - 1) {
            my $section = substr($data, $off + $i * 64, 64);
            my $type = unpack("V", substr($section, 4, 4));
            next if $type == 8; # SHT_NOBITS has no file bytes.
            my $flags = unpack("Q<", substr($section, 8, 8));
            my ($start, $length) = unpack("Q< Q<", substr($section, 24, 16));
            next unless $length;
            die unless $start <= $size && $length <= $size - $start;
            die if $flags & 0x800; # SHF_COMPRESSED bytes cannot be scanned as text.
            if ($flags & 4) {
                die unless $type == 1; # Executable sections must be SHT_PROGBITS.
                $machine .= substr($data, $start, $length) . "\n";
                substr($text, $start, $length, "\0" x $length);
            }
        }
        exit 2 unless length($machine);
        for ([$copy, $text], [$code, $machine]) {
            open(my $out, ">:raw", $_->[0]) or die;
            print {$out} $_->[1] or die;
            close($out) or die;
        }
    ' "$1" "$2" "$3" 2> /dev/null; then
        :
    else
        status=$?
        [ "$status" -ne 2 ] || fail "could not read the $target machine code"
        fail "$layout_failure"
    fi
    [ "$(wc -c < "$2" | tr -d '[:space:]')" = "$size" ] || fail "$layout_failure"
}

normalize() {
    sed -E 's/_/ /g; s/([a-z0-9])([A-Z])/\1 \2/g; s/([A-Z])([A-Z][a-z])/\1 \2/g; s/([A-Za-z])([0-9])/\1 \2/g; s/([0-9])([A-Za-z])/\1 \2/g' "$@"
}

# A failed grep is distinct from a clean scan; never print the matched bytes.
check_terms() {
    local bytes=$1 text=$2 file status words
    local flags
    for words in "$long" "$short"; do
        [ -s "$words" ] || continue
        flags=(-a -F -i)
        file=$bytes
        if [ "$words" = "$short" ]; then
            flags+=(-w)
            file=$text
        fi
        if grep "${flags[@]}" -f "$words" -- "$file" > /dev/null 2>&1; then
            fail "the $target binary names a private term"
        else
            status=$?
            [ "$status" -eq 1 ] || fail "could not scan the $target binary"
        fi
    done
}

mkdir -p "$work/dist" "$work/stage"
account=$(id -un) || fail 'could not read the account name'
if [ "${#account}" -lt "$whole_file_min_length" ]; then
    printf 'release: the account name is under %s characters, so the binaries are not checked for it\n' "$whole_file_min_length" >&2
fi
for i in 0 1; do
    target=${targets[$i]}
    arch=${arches[$i]}
    cargo build --release --locked -p radio --target "$target" --target-dir "$work/target" >&2 || fail "the $target build failed"
    bin="$work/target/$target/release/radio"
    if [ "$os" = Darwin ]; then
        strip -S "$bin" > /dev/null 2>&1 || fail "could not strip the $target binary"
        actual=$(lipo -archs "$bin" 2> /dev/null) || fail "could not read the $target architecture"
        [ "$actual" = "$arch" ] || fail "the $target binary is not $arch"
    else
        "${target%%-*}-linux-gnu-strip" --strip-debug "$bin" > /dev/null 2>&1 || fail "could not strip the $target binary"
        actual=$(perl -e '
            open(my $in, "<:raw", $ARGV[0]) or die;
            read($in, my $header, 64) == 64 or die;
            close($in) or die;
            die unless substr($header, 0, 4) eq "\x7fELF" && substr($header, 5, 2) eq "\x01\x01";
            print unpack("v", substr($header, 18, 2)) or die;
        ' "$bin" 2> /dev/null) || fail "could not read the $target architecture"
        case "$arch:$actual" in
            x86_64:62|arm64:183) ;;
            *) fail "the $target binary is not $arch" ;;
        esac
    fi
    for path in "$HOME" "$work" "$root"; do
        if grep -a -F -q -- "$path" "$bin" > /dev/null 2>&1; then
            fail "the $target binary holds a build path"
        else
            status=$?
            [ "$status" -eq 1 ] || fail "could not scan the $target binary"
        fi
    done
    # Check the account whole-file at whole_file_min_length or more, and not at all when shorter.
    if [ "${#account}" -ge "$whole_file_min_length" ]; then
        if grep -a -F -i -q -- "$account" "$bin" > /dev/null 2>&1; then
            fail "the $target binary names this account"
        else
            status=$?
            [ "$status" -eq 1 ] || fail "could not scan the $target binary"
        fi
    fi
    # The copy's printable runs, tab, CR and LF counted as text; not strings -a, which skips Mach-O load commands and
    # __LINKEDIT. No runs fails closed.
    if [ "$os" = Darwin ]; then
        partition "$bin" "$work/text-source" "$work/code"
    else
        partition_elf "$bin" "$work/text-source" "$work/code"
    fi
    tr '\t\r\n' '   ' < "$work/text-source" | grep -a -o -E '[[:print:]]{4,}' > "$work/strings" 2> /dev/null || fail "could not scan the $target binary"
    # Machine code holds no identifiers: only the whole-word check reads its runs, since splitting adds chance matches; no runs fails closed.
    grep -a -o -E '[[:print:]]{4,}' "$work/code" > "$work/code-strings" 2> /dev/null || fail "could not read the $target machine code"
    cat "$work/strings" "$work/code-strings" > "$work/strings-all" 2> /dev/null || fail "could not scan the $target binary"
    check_terms "$bin" "$work/strings-all"
    normalize "$bin" > "$work/normalized" 2> /dev/null || fail "could not scan the $target binary"
    # Split only text identifiers, dropping v0 crate hashes (Cs, 1 to 11 base-62 digits, _ before a crate of this build); code splitting adds chance matches.
    # perl, since a real build's crate list is longer than macOS sed takes in one command.
    CRATE_NAMES=$crate_names perl -pe 's/Cs[0-9A-Za-z]{1,11}_(u?)($ENV{CRATE_NAMES})/ $1$2/g' < "$work/strings" 2> /dev/null | normalize > "$work/strings-normalized" 2> /dev/null || fail "could not scan the $target binary"
    check_terms "$work/normalized" "$work/strings-normalized"
    if [ "$os" = Darwin ]; then
        codesign --force --sign - --identifier ai.awna.radio "$bin" > /dev/null 2>&1 || fail "could not sign the $target binary"
        codesign --verify --strict "$bin" > /dev/null 2>&1 || fail "could not verify the $target signature"
    fi
done

# Both binaries have passed the scans and any signature checks before packing.
for i in 0 1; do
    target=${targets[$i]}
    arch=${arches[$i]}
    bin="$work/target/$target/release/radio"
    folder="radio-$tag-$prefix-$arch"
    mkdir "$work/stage/$folder"
    chmod 755 "$work/stage/$folder"
    cp "$bin" "$work/stage/$folder/radio"
    chmod 755 "$work/stage/$folder/radio"
    cp "$work/src/LICENSE" "$work/stage/$folder/LICENSE"
    chmod 644 "$work/stage/$folder/LICENSE"
    cp "$work/THIRD-PARTY-NOTICES" "$work/stage/$folder/THIRD-PARTY-NOTICES"
    chmod 644 "$work/stage/$folder/THIRD-PARTY-NOTICES"
    entries=("$folder" "$folder/LICENSE" "$folder/THIRD-PARTY-NOTICES" "$folder/radio")
    (cd "$work/stage" && perl -e 'my $time = shift; utime($time, $time, @ARGV) == @ARGV or die' "$packed_at" "${entries[@]}") 2> /dev/null ||
        fail "could not set the times of the $target files"
    if [ "$os" = Darwin ]; then
        tar_flags=(--uid 0 --gid 0 --uname root --gname wheel --no-mac-metadata --no-xattrs)
    else
        tar_flags=(--owner=0 --group=0 --numeric-owner --no-xattrs --no-acls)
    fi
    # Named entries in a fixed order, a format with no room for other times, and a gzip header with no name or time.
    COPYFILE_DISABLE=1 tar "${tar_flags[@]}" --format=ustar --no-recursion -cf - -C "$work/stage" "${entries[@]}" 2> /dev/null |
        gzip -n -9 > "$work/dist/$folder.tar.gz" 2> /dev/null || fail "could not pack the $target binary"
    # tar can leave an entry out with only a warning.
    printf '%s\n' "$folder/" "${entries[@]:1}" > "$work/entries"
    tar -tzf "$work/dist/$folder.tar.gz" 2> /dev/null | cmp -s "$work/entries" - || fail "the $target archive does not hold the files packed"
done
cd "$work/dist"
shasum -a 256 "radio-$tag-$prefix-${arches[0]}.tar.gz" "radio-$tag-$prefix-${arches[1]}.tar.gz" > SHA256SUMS 2> /dev/null || fail 'could not checksum the archives'
shasum -a 256 -c SHA256SUMS > /dev/null 2>&1 || fail 'archive checksums differ'
out="$root/target/release-dist/$tag"
mkdir -p "$(dirname "$out")"
rm -rf "$out"
mkdir -p "$out"
cp -p "$work/dist/"* "$out/"
cd "$root"
if [ "$publish" -eq 0 ]; then
    printf 'release: built %s in %s\n  radio-%s-%s-%s.tar.gz\n  radio-%s-%s-%s.tar.gz\n  SHA256SUMS\n' "$tag" "$out" "$tag" "$prefix" "${arches[0]}" "$tag" "$prefix" "${arches[1]}"
    if [ "$os" = Darwin ]; then
        printf 'release: to publish it, run: bash scripts/release.sh %s --publish\n' "$tag"
    else
        printf 'release: the Linux archives stay on this computer; publishing them is not built yet\n'
    fi
    exit 0
fi
cat > "$work/notes.md" <<NOTES
The \`radio\` daemon for macOS, built from $tag ($commit).

- \`radio-$tag-macos-arm64.tar.gz\`: Apple silicon
- \`radio-$tag-macos-x86_64.tar.gz\`: Intel
- \`SHA256SUMS\`: check a download with \`shasum -a 256 -c SHA256SUMS --ignore-missing\`

Built with macOS $macos_version, Xcode $xcode_version, linker $linker_version, macOS SDK $sdk_version and $rust_version.

Signed ad hoc, not notarised. Ship it inside your app, whose signature and notarisation cover it; see
*For app developers* in the README.
NOTES
(cd "$work/dist" && shasum -a 256 -c SHA256SUMS) > /dev/null 2>&1 || fail "$tag changed before upload"
gh release create "$tag" -R "$repo" --draft --verify-tag --title "radio $tag" --notes-file "$work/notes.md" \
    "$work/dist/radio-$tag-macos-arm64.tar.gz" "$work/dist/radio-$tag-macos-x86_64.tar.gz" "$work/dist/SHA256SUMS" > /dev/null 2>&1 || fail 'gh release create failed'
readback_failure="$tag did not read back; the draft is still there: gh release delete $tag -R $repo --yes"
gh release download "$tag" -R "$repo" --dir "$work/check" --pattern 'radio-*' --pattern SHA256SUMS > /dev/null 2>&1 || fail "$readback_failure"
printf '%s\n' "radio-$tag-macos-arm64.tar.gz" "radio-$tag-macos-x86_64.tar.gz" SHA256SUMS | sort > "$work/expected"
(cd "$work/check" && find . -mindepth 1 -maxdepth 1 -print | sed 's|^./||' | sort) > "$work/actual" || fail "$readback_failure"
cmp -s "$work/expected" "$work/actual" || fail "$readback_failure"
for file in "radio-$tag-macos-arm64.tar.gz" "radio-$tag-macos-x86_64.tar.gz" SHA256SUMS; do
    if [ ! -f "$work/check/$file" ] || ! cmp -s "$work/dist/$file" "$work/check/$file"; then
        fail "$readback_failure"
    fi
done
gh release view "$tag" -R "$repo" --json assets --jq '.assets[].name' > "$work/assets" 2> /dev/null || fail "$readback_failure"
sort "$work/assets" > "$work/actual" || fail "$readback_failure"
cmp -s "$work/expected" "$work/actual" || fail "$readback_failure"
tag_on_github "; the draft is still there: gh release delete $tag -R $repo --yes"
bash "$root/scripts/release-check.sh" --remote origin "$commit" || fail "not published; the draft is still there: gh release delete $tag -R $repo --yes"
gh release edit "$tag" -R "$repo" --draft=false > /dev/null 2>&1 || fail "could not publish the $tag draft"
is_draft=$(gh release view "$tag" -R "$repo" --json isDraft --jq .isDraft 2> /dev/null) || fail "$tag is still a draft"
[ "$is_draft" = false ] || fail "$tag is still a draft"
printf 'release: published %s to %s (3 files, read back)\n' "$tag" "$repo"

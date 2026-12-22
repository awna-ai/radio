#!/usr/bin/env bash
set -u -o pipefail

root=$(cd "$(dirname "$0")/.." && pwd -P)
tmp=$(mktemp -d)
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/calls"
export STUB_ROOT="$tmp"
STUB_GIT=$(command -v git)
export STUB_GIT
STUB_ID=$(command -v id)
export STUB_ID
STUB_MKDIR=$(command -v mkdir)
STUB_TAR=$(command -v tar)
STUB_GZIP=$(command -v gzip)
STUB_PERL=$(command -v perl)
export STUB_MKDIR STUB_TAR STUB_GZIP STUB_PERL
host=$(uname -s)
export PATH="$tmp/bin:$PATH"
term_title=Bramble'wick'
printf '# invented terms\n\n  # comment\n%s  \r\n' "$term_title" > "$tmp/terms.txt"
failed=0
cases=0

cat > "$tmp/bin/id" <<'STUB'
#!/usr/bin/env bash
if [ "$#" -eq 1 ] && [ "$1" = -un ]; then
    printf '%s\n' "${STUB_ACCOUNT:-quillwright}"
else
    exec "$STUB_ID" "$@"
fi
STUB

# Refuse any accidental remote lookup, including while testing the old script.
cat > "$tmp/bin/git" <<'STUB'
#!/usr/bin/env bash
for arg in "$@"; do
    if [ "$arg" = ls-remote ]; then
        case "$*" in
            *' refs/heads/main refs/green/main refs/green/frozen')
                printf '%s\n' "$*" >> "$STUB_ROOT/calls/green"
                [ -f "$STUB_ROOT/green-refs" ] || exit 1
                if [ -f "$STUB_ROOT/green-refs-second" ] && [ "$(wc -l < "$STUB_ROOT/calls/green")" -ge 2 ]; then
                    cat "$STUB_ROOT/green-refs-second"
                else
                    cat "$STUB_ROOT/green-refs"
                fi
                exit 0 ;;
        esac
        printf '%s\n' "$*" >> "$STUB_ROOT/calls/git-remote"
        exit 1
    fi
    if [ "$arg" = fetch ]; then
        printf '%s\n' "$*" >> "$STUB_ROOT/calls/git-fetch"
        exit 1
    fi
done
exec "$STUB_GIT" "$@"
STUB
# With STUB_STAGE_ORDER, the staged files already exist in another order when release.sh fills them.
cat > "$tmp/bin/mkdir" <<'STUB'
#!/usr/bin/env bash
"$STUB_MKDIR" "$@" || exit
case "${STUB_STAGE_ORDER:-0}:${*: -1}" in
    1:*/stage/radio-*)
        for file in THIRD-PARTY-NOTICES LICENSE radio; do : > "${*: -1}/$file"; done
        printf '%s\n' "${*: -1}" >> "$STUB_ROOT/calls/stage-order" ;;
esac
STUB
# The real packers, noting any option variable that reaches them; STUB_PACK breaks one step.
cat > "$tmp/bin/tar" <<'STUB'
#!/usr/bin/env bash
for variable in TAR_OPTIONS TAR_WRITER_OPTIONS; do
    [ -z "${!variable+set}" ] || printf '%s\n' "$variable" >> "$STUB_ROOT/calls/packer-options"
done
case "${STUB_PACK:-}: $* " in
    tar:*' -cf - '*) "$STUB_TAR" "$@"; exit 1 ;;
    short:*' -cf - '*) exec "$STUB_TAR" "${@:1:$#-1}" ;;
esac
exec "$STUB_TAR" "$@"
STUB
cat > "$tmp/bin/gzip" <<'STUB'
#!/usr/bin/env bash
[ -z "${GZIP+set}" ] || printf 'GZIP\n' >> "$STUB_ROOT/calls/packer-options"
"$STUB_GZIP" "$@" || exit
[ "${STUB_PACK:-}" != gzip ]
STUB
cat > "$tmp/bin/perl" <<'STUB'
#!/usr/bin/env bash
case "${STUB_PACK:-}:$*" in times:*'utime('*) exit 1 ;; esac
exec "$STUB_PERL" "$@"
STUB
cat > "$tmp/bin/uname" <<'STUB'
#!/usr/bin/env bash
[ "${STUB_UNAME:-Darwin}" != fail ] || exit 1
printf '%s\n' "${STUB_UNAME:-Darwin}"
STUB
cat > "$tmp/bin/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$STUB_ROOT/calls/cargo"
if [ "$1" = pkgid ]; then
    version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml)
    printf 'path+file://%s/crates/radio#%s\n' "$PWD" "$version"
elif [ "$1" = metadata ]; then
    case "${STUB_METADATA:-}" in
        fail) exit 101 ;;
        empty) printf '{"packages":[]}\n'; exit 0 ;;
        noradio) printf '{"packages":[{"name":"other","targets":[{"kind":["lib"],"crate_types":["lib"],"name":"other"}]}]}\n'; exit 0 ;;
    esac
    printf '{"packages":[{"name":"radio","id":"radio 0.1.0","version":"0.1.0","source":null,"license":null,"repository":"https://example.invalid/radio","manifest_path":"%s/crates/radio/Cargo.toml","targets":[{"kind":["bin"],"crate_types":["bin"],"name":"radio","src_path":"x"},{"kind":["test"],"crate_types":["bin"],"name":"zztest"}]}' "$PWD"
    deps=
    nodes=
    members='"radio 0.1.0"'
    stub_crate() {
        local source='"registry+https://github.com/rust-lang/crates.io-index"' license_file=null
        local name=$1 types=$2 kind=$3 dir="$STUB_ROOT/crates/$1"
        mkdir -p "$dir"
        : > "$dir/.cargo-ok"
        case "$name" in
            "${STUB_NOTICE_BIG:-}") perl -e 'print "x" x 262145' > "$dir/LICENSE-MIT" ;;
            "${STUB_NOTICE_NUL:-}") printf 'a\0b' > "$dir/LICENSE-MIT" ;;
            "${STUB_NOTICE_MANY:-}")
                for i in {1..17}; do : > "$dir/LICENSE-$i"; done ;;
            "${STUB_NOTICE_NOFILE:-}") ;;
            "${STUB_NOTICE_ROOTFILE:-}")
                printf '%s root licence\n' "$name" > "$dir/LICENSE"
                dir="$dir/sub"
                mkdir -p "$dir" ;;
            "${STUB_NOTICE_LINK:-}")
                printf 'outside secret\n' > "$STUB_ROOT/outside-secret"
                ln -s "$STUB_ROOT/outside-secret" "$dir/LICENSE-MIT" ;;
            "${STUB_NOTICE_INLINK:-}")
                printf '%s linked licence\n' "$name" > "$dir/real-licence"
                ln -s "../$name/real-licence" "$dir/LICENSE-MIT" ;;
            *)
                if [ "${STUB_NOTICE_HUGE:-}" = 1 ]; then
                    for i in {1..16}; do perl -e 'print "y" x 262144' > "$dir/LICENSE-$i"; done
                else
                    printf '%s test licence' "$name" > "$dir/LICENSE-MIT"
                fi
                if [ -n "${STUB_NOTICE_PATH:-}" ]; then
                    printf '%s' "$HOME" >> "$dir/LICENSE-MIT"
                    unset STUB_NOTICE_PATH
                fi ;;
        esac
        if [ "$name" = "${STUB_NOTICE_LOCAL:-}" ]; then source=null; fi
        if [ "$name" = "${STUB_NOTICE_LICENSE_FILE:-}" ]; then license_file='"/etc/hosts"'; fi
        if [ "$name" = "${STUB_NOTICE_BADNAME:-}" ]; then : > "$dir/LICENSE x"; fi
        if [ "$name" = "${STUB_NOTICE_THIRD:-}" ]; then printf '%s third party\n' "$name" > "$dir/THIRD_PARTY"; fi
        if [ -n "${STUB_NOTICE_TERM:-}" ]; then printf '%s' "$STUB_NOTICE_TERM" >> "$dir/LICENSE-MIT"; fi
        printf ',{"name":"%s","id":"%s 0.1.0","version":"0.1.0","source":%s,"license_file":%s,"license":"MIT","repository":"https://example.invalid/%s","manifest_path":"%s/Cargo.toml","targets":[{"kind":[%s],"crate_types":[%s],"name":"%s"}]}' "$name" "$name" "$source" "$license_file" "$name" "$dir" "$types" "$types" "$name"
        local kinds='{"kind":'"$kind"',"target":null}'
        if [ -n "${4:-}" ]; then kinds+=',{"kind":'"$4"',"target":null}'; fi
        deps+="${deps:+,}"'{"pkg":"'"$name"' 0.1.0","dep_kinds":['"$kinds"']}'
        nodes+=',{"id":"'"$name"' 0.1.0","deps":[]}'
    }
    for crate in ${STUB_CRATES:-}; do stub_crate "$crate" '"lib"' null; done
    for crate in ${STUB_CDYLIB_CRATES:-}; do stub_crate "$crate" '"lib","cdylib"' null; done
    for crate in ${STUB_CDYLIB_ONLY_CRATES:-}; do stub_crate "$crate" '"cdylib"' null; done
    if [ -n "${STUB_NOTICE_DEV:-}" ]; then
        stub_crate devonly '"lib"' '"dev"'
        stub_crate buildonly '"lib"' '"build"'
    fi
    if [ -n "${STUB_NOTICE_WALK:-}" ]; then
        members+=',"radiolib 0.1.0"'
        printf ',{"name":"radiolib","id":"radiolib 0.1.0","version":"0.1.0","source":null,"manifest_path":"%s/crates/radiolib/Cargo.toml","targets":[]}' "$PWD"
        radio_deps=${deps}${deps:+,}'{"pkg":"radiolib 0.1.0","dep_kinds":[{"kind":null,"target":null}]}'
        deps=
        stub_crate deep '"lib"' null
        nodes+=',{"id":"radiolib 0.1.0","deps":['"$deps"']}'
        deps=$radio_deps
        stub_crate mixed '"lib"' '"dev"' null
    fi
    printf '],"workspace_members":[%s]' "$members"
    if [ "${STUB_METADATA:-}" != noresolve ]; then
        printf ',"resolve":{"nodes":[{"id":"radio 0.1.0","deps":[%s]}%s]}' "$deps" "$nodes"
    fi
    printf '}\n'
else
    git rev-parse HEAD >> "$STUB_ROOT/calls/cargo-head"
    target='' dest=''
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --target) target=$2; shift ;;
            --target-dir) dest=$2; shift ;;
        esac
        shift
    done
    case "$target" in
        aarch64-apple-darwin) arch=arm64 ;;
        x86_64-apple-darwin) arch=x86_64 ;;
        x86_64-unknown-linux-gnu) arch=x86_64 ;;
        aarch64-unknown-linux-gnu) arch=arm64 ;;
        *) exit 1 ;;
    esac
    mkdir -p "$dest/$target/release"
    if [[ "$target" == *-unknown-linux-gnu ]]; then
        perl -e '
            use strict;
            use warnings;
            my $mode = $ENV{STUB_ELF} // "";
            my $machine = $ENV{STUB_ELF_MACHINE} // ($ARGV[0] eq "x86_64" ? 62 : 183);
            my $code = $ENV{STUB_BINARY_CODE} // "stub code";
            my $text = $ENV{STUB_BINARY_TEXT} // "";
            my $names = "\0.text\0.rodata\0.shstrtab\0";
            my $data = "\0" x 64;
            my @sections = ([0, 0, 0, 0, 0]);
            push @sections, [1, 1, ($mode eq "noexec" ? 0 : 4), length($data), length($code)];
            $data .= $code;
            my $flags = $mode eq "execnote" ? 4 : $mode eq "compressed" ? 0x800 : 0;
            push @sections, [7, ($mode eq "execnote" ? 7 : 1), $flags, length($data), length($text)];
            $data .= $text;
            push @sections, [15, 3, 0, length($data), length($names)];
            $data .= $names;
            if ($mode eq "twocode") {
                my $next = "letters";
                push @sections, [1, 1, 4, length($data), length($next)];
                $data .= $next;
            }
            if ($mode eq "outside" || $mode eq "nobits") {
                push @sections, [0, ($mode eq "nobits" ? 8 : 1), 0, 1048576, 1048576];
            }
            my $table = length($data);
            for my $s (@sections) {
                $data .= pack("V V Q< Q< Q< Q< V V Q< Q<", $s->[0], $s->[1], $s->[2], 0,
                    $s->[3], $s->[4], 0, 0, 1, 0);
            }
            substr($data, 0, 64, pack("a16 v v V Q< Q< Q< V v v v v v v",
                "\x7fELF" . pack("C3", ($mode eq "badclass" ? 1 : 2), 1, 1),
                2, $machine, 1, 0, 0, $table, 0, 64, 0, 0, 64,
                ($mode eq "shnum0" ? 0 : scalar @sections), 3));
            $data = "not an ELF file" if $mode eq "notelf";
            binmode STDOUT or die;
            print $data or die;
        ' "$arch" > "$dest/$target/release/radio"
    else
        # The dots stand for the Mach-O header and load commands, so no other region starts inside them.
        printf 'arch=%s\n%s\n%s\n' "$arch" ............................... "${STUB_BINARY_TEXT:-}" > "$dest/$target/release/radio"
        if [ -n "${STUB_BINARY_TRIE:-}" ]; then
            printf '\001%s\002\n' "$STUB_BINARY_TRIE" >> "$dest/$target/release/radio"
        fi
        if [ -n "${STUB_REGION:-}" ]; then
            printf '\001%s%s\002\n' "${STUB_REGION##*|}" "${STUB_REGION_AFTER:-}" >> "$dest/$target/release/radio"
        fi
        # Real machine code always holds some printable runs.
        printf '\001%s\002\n' "${STUB_BINARY_CODE:-stub code}" >> "$dest/$target/release/radio"
    fi
    printf '%s\n' "$dest" >> "$STUB_ROOT/calls/cargo-dirs"
    if [ "${STUB_EMBED_WORK:-0}" = 1 ]; then
        dirname "$dest" >> "$dest/$target/release/radio"
    fi
    if [ -n "${STUB_BINARY_TAIL:-}" ]; then
        printf '%s' "$STUB_BINARY_TAIL" >> "$dest/$target/release/radio"
    fi
    # The attribute proves the macOS archive leaves extended attributes out.
    if command -v xattr > /dev/null 2>&1; then
        xattr -w com.example.test 1 "$dest/$target/release/radio"
    fi
    chmod 755 "$dest/$target/release/radio"
    while IFS= read -r variable; do
        case "$variable" in
            SDKROOT|MACOSX_DEPLOYMENT_TARGET|RUSTC|CARGO_PROFILE_*|CARGO_BUILD_*|CARGO_TARGET_*)
                printf '%s\n' "$variable" >> "$STUB_ROOT/calls/cargo-overrides" ;;
        esac
    done < <(compgen -e)
    flags=${CARGO_ENCODED_RUSTFLAGS:-}
    printf 'RUSTFLAGS=%s; CARGO_ENCODED_RUSTFLAGS=%s\n' "${RUSTFLAGS:-}" "${flags//$'\x1f'/ | }" >> "$STUB_ROOT/calls/cargo-env"
fi
STUB
cat > "$tmp/bin/rustup" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$STUB_ROOT/calls/rustup"
targets='aarch64-apple-darwin x86_64-apple-darwin'
if [ "${STUB_UNAME:-}" = Linux ]; then
    targets='x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu'
fi
printf '%s\n' "${STUB_TARGETS-$targets}" | tr ' ' '\n'
STUB
# The tools whose versions the release notes name. STUB_TOOL picks one by name, or all, and STUB_TOOL_MODE breaks it;
# in every mode but empty its output still holds the right version, and in most of them private text beside it.
cat > "$tmp/bin/tool-version" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
name=$1 line=$2
shift 2
mode=''
case "${STUB_TOOL:-}" in "$name"|all) mode=$STUB_TOOL_MODE ;; esac
private="$HOME/src quillwright hollow-mini.local"
case "$mode" in
    empty) exit 0 ;;
    before) line="$private $line" ;;
    after) line="$line $private" ;;
    lines)
        printf 'warning: %s\n' "$private"
        # An address on stderr has the shape of a version.
        printf '10.0.0.5\n' >&2 ;;
esac
printf '%s\n' "$line" "$@"
case "$mode" in
    lines) printf 'note: %s\n' "$private" ;;
    fail) exit 1 ;;
esac
STUB
cat > "$tmp/bin/sw_vers" <<'STUB'
#!/usr/bin/env bash
[ "$*" = -productVersion ] || exit 1
exec tool-version sw_vers 27.1.4
STUB
cat > "$tmp/bin/xcodebuild" <<'STUB'
#!/usr/bin/env bash
[ "$*" = -version ] || exit 1
exec tool-version xcodebuild 'Xcode 27.2' 'Build version 27B55'
STUB
# ld prints its version on stderr. The SDK is the one rustc links with, which xcrun names only when asked for macosx.
cat > "$tmp/bin/xcrun" <<'STUB'
#!/usr/bin/env bash
case "$*" in
    '--sdk macosx --show-sdk-version') exec tool-version sdk 27.3 ;;
    '--sdk macosx ld -v') exec tool-version ld '@(#)PROGRAM:ld PROJECT:ld-27106.1' 'BUILD 20:06:39 Nov 10 2026' >&2 ;;
esac
exit 1
STUB
cat > "$tmp/bin/rustc" <<'STUB'
#!/usr/bin/env bash
[ "$*" = -V ] || exit 1
git rev-parse HEAD >> "$STUB_ROOT/calls/rustc-head"
exec tool-version rustc 'rustc 1.99.0 (0123456ab 2026-09-28)'
STUB
cat > "$tmp/bin/lipo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$STUB_ROOT/calls/lipo"
if [ -n "${STUB_LIPO_ARCH:-}" ]; then
    printf '%s\n' "$STUB_LIPO_ARCH"
else
    sed -n 's/^arch=//p' "$2"
fi
STUB
cat > "$tmp/bin/codesign" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$STUB_ROOT/calls/codesign"
STUB
cat > "$tmp/bin/strip" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$STUB_ROOT/calls/strip"
[ "${STUB_STRIP_FAIL:-0}" != 1 ] || exit 1
[ "$#" -eq 2 ] && [ "$1" = -S ] || exit 1
sed '/^debugmap=/d' "$2" > "$STUB_ROOT/stripped"
cat "$STUB_ROOT/stripped" > "$2"
chmod 755 "$2"
STUB
for arch in x86_64 aarch64; do
    cat > "$tmp/bin/$arch-linux-gnu-strip" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s %s\n' "${0##*/}" "$*" >> "$STUB_ROOT/calls/linux-strip"
[ "$#" -eq 2 ] && [ "$1" = --strip-debug ] || exit 1
[ "${STUB_STRIP_FAIL:-0}" != 1 ] || exit 1
STUB
done
cat > "$tmp/bin/grep" <<'STUB'
#!/usr/bin/env bash
for arg in "$@"; do
    case "${STUB_GREP_FAIL:-0}:$arg" in
        1:-a|terms:-f|'runs:[[:print:]]{4,}') exit 2 ;;
        'noruns:[[:print:]]{4,}') exit 1 ;;
    esac
done
exec /usr/bin/grep "$@"
STUB
# Real binaries keep the export trie in LC_DYLD_INFO_ONLY (x86_64 here) or LC_DYLD_EXPORTS_TRIE (arm64 here), and their
# machine code in the __TEXT,__text section, whose size otool prints in hex.
cat > "$tmp/bin/otool" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$STUB_ROOT/calls/otool"
[ "${STUB_OTOOL:-}" != fail ] || exit 1
[ "$#" -eq 2 ] && [ "$1" = -l ] || exit 1
off=0 size=0
if [ -n "${STUB_BINARY_TRIE:-}" ]; then
    off=$(LC_ALL=C /usr/bin/grep -a -b -o -F -- "$STUB_BINARY_TRIE" "$2" | head -1 | cut -d: -f1)
    size=$(printf '%s' "$STUB_BINARY_TRIE" | wc -c | tr -d ' ')
fi
code=${STUB_BINARY_CODE:-stub code}
code_off=$(LC_ALL=C /usr/bin/grep -a -b -o -F -- "$code" "$2" | head -1 | cut -d: -f1)
code_size=$(printf '%s' "$code" | wc -c | tr -d ' ')
code_size=$(printf '0x%016x' "$code_size")
# The other sections cover the binary's string text, so zeroing the wrong one hides a term there.
text_off=0 text_size=0
if [ -n "${STUB_BINARY_TEXT:-}" ]; then
    text_off=$(LC_ALL=C /usr/bin/grep -a -b -o -F -- "$STUB_BINARY_TEXT" "$2" | head -1 | cut -d: -f1 || true)
    text_size=$(printf '%s' "$STUB_BINARY_TEXT" | wc -c | tr -d ' ')
    [ -n "$text_off" ] || text_off=0 text_size=0
fi
text_size=$(printf '0x%016x' "$text_size")
const_flags=0x00000000 cmdsize=0 str_off=0 str_size=0
case "${STUB_OTOOL:-}" in
    none) printf 'Load command 0\n      cmd LC_SEGMENT_64\n  cmdsize 72\n'; exit 0 ;;
    beyond) off=$(wc -c < "$2" | tr -d ' ') size=1 ;;
    word) size=many ;;
    codebeyond) code_off=$(wc -c < "$2" | tr -d ' ') code_size=0x1 ;;
    codeword) code_size=many ;;
    noflags) const_flags='' ;;
    cmdword) cmdsize=many ;;
    cmdbig) cmdsize=20 ;;
    readbeyond) str_off=$(wc -c < "$2" | tr -d ' ') str_size=1 ;;
esac
# One more region, from STUB_REGION='<kind>|<a>|<b>|<flags>|<marker>', covering its marker in the binary.
region_off=0 region_size=0
if [ -n "${STUB_REGION:-}" ]; then
    IFS='|' read -r region_kind region_a region_b region_flags region_marker <<< "$STUB_REGION"
    if [ -n "$region_marker" ]; then
        region_off=$(LC_ALL=C /usr/bin/grep -a -b -o -F -- "$region_marker" "$2" | head -1 | cut -d: -f1)
        region_size=$(printf '%s' "$region_marker" | wc -c | tr -d ' ')
    fi
fi
lc0=0
[ "${STUB_OTOOL:-}" != lcword ] || lc0=zero
printf 'Load command %s\n      cmd LC_SEGMENT_64\n  cmdsize %s\n  segname __TEXT\n   vmaddr 0x0000000100000000\n' "$lc0" "$cmdsize"
if [ "${STUB_OTOOL:-}" != nocode ]; then
    printf 'Section\n  sectname __text\n   segname __TEXT\n      addr 0x0000000100000ac0\n      size %s\n' "$code_size"
    printf '    offset %s\n     align 2^6 (64)\n    reloff 0\n    nreloc 0\n     flags 0x80000400\n' "$code_off"
fi
printf 'Section\n  sectname __const\n   segname __TEXT\n      addr 0x0000000100900000\n      size %s\n' "$text_size"
printf '    offset %s\n     align 2^4 (16)\n    reloff 0\n    nreloc 0\n' "$text_off"
[ -z "$const_flags" ] || printf '     flags %s\n' "$const_flags"
printf 'Load command 1\n      cmd LC_SEGMENT_64\n  cmdsize 0\n  segname __DATA\n'
printf 'Section\n  sectname __data\n   segname __DATA\n      addr 0x0000000100a00000\n      size %s\n' "$text_size"
printf '    offset %s\n     align 2^3 (8)\n    reloff 0\n    nreloc 0\n     flags 0x00000000\n' "$text_off"
# Zero-fill holds no file bytes, whatever its size; otool prints its offset as 0.
for zerofill in __bss:0x00000001 __gbzero:0x0000000c __thread_bss:0x00000012; do
    printf 'Section\n  sectname %s\n   segname __DATA\n      addr 0x0000000100b00000\n      size 0x0000000000100000\n' "${zerofill%%:*}"
    printf '    offset 0\n     align 2^3 (8)\n    reloff 0\n    nreloc 0\n     flags %s\n' "${zerofill#*:}"
done
if /usr/bin/grep -q '^arch=x86_64$' "$2"; then
    printf 'Load command 4\n            cmd LC_DYLD_INFO_ONLY\n        cmdsize 0\n     rebase_off 0\n    rebase_size 0\n'
    printf '       bind_off 0\n      bind_size 0\n  weak_bind_off 0\n weak_bind_size 0\n  lazy_bind_off 0\n lazy_bind_size 0\n'
    printf '     export_off %s\n    export_size %s\n' "$off" "$size"
else
    printf 'Load command 4\n      cmd LC_DYLD_EXPORTS_TRIE\n  cmdsize 0\n  dataoff %s\n datasize %s\n' "$off" "$size"
fi
printf 'Load command 5\n     cmd LC_SYMTAB\n cmdsize 0\n  symoff 0\n   nsyms 0\n  stroff %s\n strsize %s\n' "$str_off" "$str_size"
case "${region_kind:-}" in
    section)
        printf 'Load command 6\n      cmd LC_SEGMENT_64\n  cmdsize 0\n  segname %s\n' "$region_a"
        printf 'Section\n  sectname %s\n   segname %s\n      addr 0x0000000100c00000\n      size 0x%016x\n' "$region_b" "$region_a" "$region_size"
        printf '    offset %s\n     align 2^3 (8)\n    reloff 0\n    nreloc 0\n     flags %s\n' "$region_off" "$region_flags"
        ;;
    relocs)
        printf 'Load command 6\n      cmd LC_SEGMENT_64\n  cmdsize 0\n  segname __DATA\n'
        printf 'Section\n  sectname __data\n   segname __DATA\n      addr 0x0000000100c00000\n      size 0x%016x\n' "$region_size"
        printf '    offset %s\n     align 2^3 (8)\n    reloff %s\n    nreloc 2\n     flags 0x00000000\n' "$region_off" "$region_off"
        ;;
    count) printf 'Load command 6\n      cmd %s\n  cmdsize 0\n  %s %s\n' "$region_a" "$region_b" "$region_size" ;;
    data) printf 'Load command 6\n      cmd %s\n  cmdsize 0\n  dataoff %s\n datasize %s\n' "$region_a" "$region_off" "$region_size" ;;
    info)
        printf 'Load command 6\n            cmd LC_DYLD_INFO_ONLY\n        cmdsize 0\n'
        for field in rebase bind weak_bind lazy_bind export; do
            if [ "$field" = "$region_a" ]; then
                printf '  %s_off %s\n  %s_size %s\n' "$field" "$region_off" "$field" "$region_size"
            else
                printf '  %s_off 0\n  %s_size 0\n' "$field" "$field"
            fi
        done
        ;;
    symbols) printf 'Load command 6\n     cmd LC_SYMTAB\n cmdsize 0\n  symoff %s\n   nsyms %s\n  stroff 0\n strsize 0\n' "$region_off" $((region_size / 16)) ;;
    strings) printf 'Load command 6\n     cmd LC_SYMTAB\n cmdsize 0\n  symoff 0\n   nsyms 0\n  stroff %s\n strsize %s\n' "$region_off" "$region_size" ;;
    dysymtab)
        printf 'Load command 6\n            cmd LC_DYSYMTAB\n        cmdsize 0\n      ilocalsym 0\n      nlocalsym 0\n'
        for field in tocoff:ntoc modtaboff:nmodtab extrefsymoff:nextrefsyms indirectsymoff:nindirectsyms extreloff:nextrel locreloff:nlocrel; do
            if [ "${field%%:*}" = "$region_a" ]; then
                count=1
                [ "$region_a" != indirectsymoff ] || count=$((region_size / 4))
                printf '  %s %s\n  %s %s\n' "${field%%:*}" "$region_off" "${field#*:}" "$count"
            else
                printf '  %s 0\n  %s 0\n' "${field%%:*}" "${field#*:}"
            fi
        done
        ;;
esac
STUB
cat > "$tmp/bin/strings" <<'STUB'
#!/usr/bin/env bash
# A scan that relied on strings would miss every term.
exit 0
STUB
cat > "$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$STUB_ROOT/calls/gh"
printf 'GH_REPO=%s\n' "${GH_REPO:-}" >> "$STUB_ROOT/calls/gh-env"
if [ "$1" = api ]; then
    endpoint=$2
    repository=${endpoint#repos/}
    repository=${repository%%/git/*}
    printf '%s\n' "$repository" >> "$STUB_ROOT/calls/api-repos"
    case "$endpoint" in
        repos/*/git/ref/tags/*)
            tag=${endpoint#*/git/ref/tags/}
            if ! sha=$(git -C "$STUB_ORIGIN" rev-parse --verify -q "refs/tags/$tag"); then
                echo 'gh: Not Found (HTTP 404)' >&2
                exit 1
            fi
            printf '%s %s\n' "$(git -C "$STUB_ORIGIN" cat-file -t "$sha")" "$sha"
            ;;
        repos/*/git/tags/*)
            sha=${endpoint#*/git/tags/}
            git -C "$STUB_ORIGIN" cat-file tag "$sha" | awk '
                /^object / { object=$2 }
                /^type / { type=$2 }
                /^$/ { print type " " object; exit }
            '
            ;;
        *) exit 1 ;;
    esac
    exit 0
fi
case "$2" in
    view)
        if [[ " $* " == *' --json assets '* ]]; then
            find "$STUB_ROOT/server" -type f -exec basename {} \;
            if [ "${STUB_GH_EXTRA_ASSET:-0}" = 1 ]; then echo extra.txt; fi
            exit 0
        fi
        if [[ " $* " == *' --json isDraft '* ]]; then
            if [ "${STUB_GH_STILL_DRAFT:-0}" = 1 ]; then echo true; else echo false; fi
            exit 0
        fi
        if [ "${STUB_GH_VIEW_ERROR:-0}" = 1 ]; then
            echo 'HTTP 401' >&2
            exit 1
        fi
        [ "${STUB_GH_EXISTS:-0}" = 1 ] && exit 0
        echo 'release not found' >&2
        exit 1
        ;;
    create)
        mkdir -p "$STUB_ROOT/server"
        shift 3
        while [ "$#" -gt 0 ]; do
            case "$1" in
                --verify-tag|--draft) ;;
                -R) shift ;;
                --title) shift ;;
                --notes-file) cp "$2" "$STUB_ROOT/notes.md"; shift ;;
                *) cp "$1" "$STUB_ROOT/server/" ;;
            esac
            shift
        done
        ;;
    edit) ;;
    download)
        tag=$3
        shift 3
        dest=''
        while [ "$#" -gt 0 ]; do
            case "$1" in
                --dir) dest=$2; shift ;;
                --pattern) shift ;;
            esac
            shift
        done
        if [ "${STUB_GH_MOVE_TAG:-0}" = 1 ]; then
            tree=$(git -C "$STUB_ORIGIN" rev-parse 'HEAD^{tree}')
            moved=$(git -C "$STUB_ORIGIN" commit-tree "$tree" -m moved)
            git -C "$STUB_ORIGIN" tag -f -a -m moved "$tag" "$moved" > /dev/null
        fi
        mkdir -p "$dest"
        cp "$STUB_ROOT/server/"* "$dest/"
        if [ "${STUB_GH_CORRUPT:-0}" = 1 ]; then
            printf x >> "$dest/SHA256SUMS"
        fi
        if [ "${STUB_GH_CORRUPT_ARCHIVE:-0}" = 1 ]; then
            printf x >> "$dest/radio-v0.1.0-macos-arm64.tar.gz"
        fi
        if [ "${STUB_GH_DROP:-0}" = 1 ]; then
            rm "$dest/radio-v0.1.0-macos-x86_64.tar.gz"
        fi
        if [ "${STUB_GH_EXTRA:-0}" = 1 ]; then
            printf x > "$dest/radio-extra.txt"
        fi
        ;;
    *) exit 1 ;;
esac
STUB
chmod 755 "$tmp/bin/"*

fail() {
    printf 'release_test: FAIL %s: %s\n' "$case_number" "$1"
    failed=1
}

# A helper that isn't defined on this host must fail the test, not pass unseen. bash runs this in a child process,
# where setting failed would be lost, so it leaves a line that the end of the test reads. Bash 3.2 has no such hook.
# shellcheck disable=SC2329
command_not_found_handle() {
    printf 'release_test: FAIL %s: no command %s\n' "${case_number:-setup}" "$1" >> "$tmp/not-found"
    return 127
}

new_case() {
    case_number=$1
    cases=$((cases + 1))
    unset STUB_UNAME STUB_ELF STUB_ELF_MACHINE STUB_ACCOUNT STUB_PACK STUB_TOOL STUB_TOOL_MODE
    unset SDKROOT MACOSX_DEPLOYMENT_TARGET
    repo="$tmp/case-$case_number"
    mkdir -p "$repo/scripts"
    rm -rf "$tmp/calls" "$tmp/server"
    rm -f "$tmp/green-refs-second"
    rm -rf "$tmp/tmpdir"
    mkdir "$tmp/calls" "$tmp/tmpdir"
    export TMPDIR="$tmp/tmpdir"
    unset STUB_ORIGIN STUB_GH_EXTRA_ASSET STUB_GH_MOVE_TAG
    unset CARGO_HOME RUSTUP_HOME RUSTC CARGO_BUILD_JOBS CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER CARGO_PROFILE_RELEASE_LTO
    unset STUB_EMBED_WORK STUB_GREP_FAIL STUB_GH_STILL_DRAFT STUB_GH_VIEW_ERROR
    unset STUB_GH_CORRUPT_ARCHIVE STUB_GH_DROP STUB_GH_EXTRA GH_REPO
    unset STUB_BINARY_TEXT STUB_BINARY_TAIL STUB_TARGETS STUB_LIPO_ARCH STUB_GH_EXISTS STUB_GH_CORRUPT STUB_STRIP_FAIL
    unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS STUB_BINARY_TRIE STUB_OTOOL STUB_METADATA STUB_CRATES
    rm -rf "$tmp/crates"
    unset STUB_NOTICE_WALK STUB_NOTICE_LOCAL STUB_NOTICE_BADNAME STUB_NOTICE_BIG STUB_NOTICE_NUL
    unset STUB_NOTICE_HUGE STUB_NOTICE_MANY STUB_NOTICE_THIRD STUB_NOTICE_TERM STUB_NOTICE_LICENSE_FILE
    unset STUB_NOTICE_DEV STUB_NOTICE_NOFILE STUB_NOTICE_ROOTFILE STUB_NOTICE_LINK STUB_NOTICE_INLINK STUB_NOTICE_PATH
    unset STUB_CDYLIB_CRATES STUB_CDYLIB_ONLY_CRATES STUB_BINARY_CODE STUB_REGION STUB_REGION_AFTER
    export RADIO_TERMS_FILE="$tmp/terms.txt"
    git init -q -b main "$repo" || exit 1
    git -C "$repo" remote add origin git@github.com:example-org/example-repo.git
    git -C "$repo" config user.name Test
    git -C "$repo" config user.email test@example.invalid
    git -C "$repo" config commit.gpgsign false
    printf '[workspace.package]\nversion = "0.1.0"\n' > "$repo/Cargo.toml"
    printf 'MIT test licence v1\n' > "$repo/LICENSE"
    if [ -f "$root/scripts/release.sh" ]; then
        cp "$root/scripts/release.sh" "$repo/scripts/release.sh"
    fi
    if [ -f "$root/scripts/release-check.sh" ]; then
        cp "$root/scripts/release-check.sh" "$repo/scripts/release-check.sh"
    fi
    git -C "$repo" add .
    git -C "$repo" commit -qm 'add source' || exit 1
    git -C "$repo" tag -a -m v0.1.0 v0.1.0 || exit 1
    printf 'MIT test licence v2\n' > "$repo/LICENSE"
    git -C "$repo" commit -qam 'update licence' || exit 1
    fixture_head=$(git -C "$repo" rev-parse HEAD)
    printf '%s\t%s\n' "$fixture_head" refs/heads/main "$fixture_head" refs/green/main > "$tmp/green-refs"
    printf 'scratch\n' > "$repo/scratch.txt"
    out="$repo/target/release-dist/v0.1.0"
}

run() {
    output=$(bash "$repo/scripts/release.sh" "$@" 2> "$tmp/stderr")
    run_status=$?
    output=$(printf '%s\n' "$output"; cat "$tmp/stderr")
    [ -z "$(find "$tmp/tmpdir" -mindepth 1 -print)" ] || fail 'temporary files not removed'
    [ "$(git -C "$repo" worktree list | wc -l)" -eq 1 ] || fail 'worktree not removed'
}

expect() {
    local expected=$1 wanted=$2 actual
    shift 2
    run "$@"
    actual=$run_status
    [ "$actual" -eq "$expected" ] || fail "expected exit $expected, got $actual"
    printf '%s\n' "$output" | grep -F -q -- "$wanted" || fail 'expected diagnostic absent'
    if printf '%s\n' "$output" | grep -F -i -q -- "$term_title"; then
        fail 'output exposed a private term'
    fi
}

refused() {
    expect "$@"
    [ ! -e "$out" ] || fail 'refused build created a dist'
}

origin() {
    git init --bare -q "$tmp/origin-$case_number.git" || exit 1
    export STUB_ORIGIN="$tmp/origin-$case_number.git"
    git -C "$STUB_ORIGIN" config user.name Test
    git -C "$STUB_ORIGIN" config user.email test@example.invalid
    git -C "$STUB_ORIGIN" config commit.gpgsign false
    git -C "$STUB_ORIGIN" symbolic-ref HEAD refs/heads/main
    git -C "$repo" push -q "$STUB_ORIGIN" main || exit 1
    if [ "$1" = tag ]; then
        git -C "$repo" push -q "$STUB_ORIGIN" v0.1.0 || exit 1
    fi
}

no_create() {
    if [ -f "$tmp/calls/gh" ] && grep -q '^release create ' "$tmp/calls/gh"; then
        fail 'created a release after refusal'
    fi
}

no_build() {
    if [ -f "$tmp/calls/cargo" ] && grep -q '^build ' "$tmp/calls/cargo"; then
        fail 'built after publish refusal'
    fi
}

no_edit() {
    if [ -f "$tmp/calls/gh" ] && grep -q '^release edit ' "$tmp/calls/gh"; then
        fail 'published before successful read-back'
    fi
}

# Give the tag's commit a committer time that no other time in the fixture shares.
date_tag() {
    local dated next
    dated=$(GIT_AUTHOR_DATE='1000000000 +0000' GIT_COMMITTER_DATE="$1 +0000" \
        git -C "$repo" commit-tree 'v0.1.0^{tree}' -m dated) || exit 1
    GIT_COMMITTER_DATE='1222222222 +0000' git -C "$repo" tag -f -a -m v0.1.0 v0.1.0 "$dated" > /dev/null || exit 1
    next=$(git -C "$repo" commit-tree 'HEAD^{tree}' -p "$dated" -m next) || exit 1
    git -C "$repo" reset -q --hard "$next" || exit 1
    printf '%s\t%s\n' "$next" refs/heads/main "$next" refs/green/main > "$tmp/green-refs"
}

# Read the raw headers: tar's own listing sorts nothing, but it hides extension headers and the exact time.
check_packing() {
    local archive=$1 folder=$2 time=$3
    [ "$(perl -e 'open my $in, "<:raw", $ARGV[0] or die; read $in, my $head, 8; print unpack "H*", $head' "$archive")" = 1f8b080000000000 ] ||
        fail 'gzip header holds a name or a time'
    gzip -dc "$archive" | perl -e '
        use strict;
        use warnings;
        binmode STDIN;
        my ($head, $body);
        while ((read(STDIN, $head, 512) // 0) == 512 && $head =~ /[^\0]/) {
            my ($name, $size, $time, $type, $magic) = unpack "Z100 x24 Z12 Z12 x8 a1 x100 a8", $head;
            print join(" ", $name, oct $time =~ s/ //gr, $type, $magic eq "ustar\x{0}00" ? "ustar" : "other"), "\n";
            my $blocks = int((oct($size =~ s/ //gr) + 511) / 512);
            read(STDIN, $body, $blocks * 512) if $blocks;
        }
    ' > "$tmp/actual"
    printf '%s\n' "$folder/ $time 5 ustar" "$folder/LICENSE $time 0 ustar" \
        "$folder/THIRD-PARTY-NOTICES $time 0 ustar" "$folder/radio $time 0 ustar" > "$tmp/expected"
    cmp -s "$tmp/expected" "$tmp/actual" || fail 'archive entry order, times or kinds differ'
}

# One build packed twice gives one SHA256SUMS, whatever the clock, the staging order or the packers' own variables.
check_same_packs() {
    local folder
    export STUB_UNAME=$1
    shift
    date_tag 1111111111
    expect 0 'release: built v0.1.0' v0.1.0
    cp "$out/SHA256SUMS" "$tmp/first-sums" || fail 'first pack absent'
    sleep 1
    STUB_STAGE_ORDER=1 GZIP=-1 TAR_OPTIONS=--mtime=@0 TAR_WRITER_OPTIONS=gzip:compression-level=1 \
        expect 0 'release: built v0.1.0' v0.1.0
    [ "$(sort -u "$tmp/calls/stage-order" | wc -l)" -eq 2 ] || fail 'staging order was not changed'
    [ ! -f "$tmp/calls/packer-options" ] || fail 'an option variable reached a packer'
    cmp -s "$tmp/first-sums" "$out/SHA256SUMS" || fail 'two packs of one build differ'
    for folder in "$@"; do check_packing "$out/$folder.tar.gz" "$folder" 1111111111; done
}

check_notices() {
    local folder=$1 missing=$2 crate file
    shift 2
    tar -xOzf "$out/$folder.tar.gz" "$folder/THIRD-PARTY-NOTICES" > "$tmp/notices" 2> /dev/null || fail 'notices absent'
    cat > "$tmp/wanted" <<EOF
Third-party notices for radio 0.1.0

The crates below are every crate that the radio package reaches through its normal dependencies in this
workspace, which can be more than the binary in this archive links. Each crate's licence and notice files follow
its heading, as its package ships them. Radio's own licence is in LICENSE; the Rust standard library's licences
are those of the Rust project.

$# crates; $missing of them ship no licence file, and their licence is the one their entry names.

EOF
    for crate in "$@"; do
        file=${files:-LICENSE-MIT}
        if [ "$missing" = 1 ] && [ "$crate" = beta ]; then file='none in the package'; fi
        cat >> "$tmp/wanted" <<EOF
================================================================================
$crate 0.1.0
Licence: MIT
Source: registry+https://github.com/rust-lang/crates.io-index
Repository: https://example.invalid/$crate
Files: $file
--------------------------------------------------------------------------------
EOF
        if [ "$file" = 'LICENSE-MIT, THIRD_PARTY' ]; then
            printf '%s\n' '--- LICENSE-MIT ---' "$crate test licence" '--- THIRD_PARTY ---' "$crate third party" >> "$tmp/wanted"
        elif [ "$file" != 'none in the package' ]; then
            printf '%s\n' "--- $file ---" "$crate ${text:-test} licence" >> "$tmp/wanted"
        fi
    done
    cmp -s "$tmp/wanted" "$tmp/notices" || fail 'notices differ'
}

# The release notes hold the tools' line once, whole, and none of the private text the stand-ins print.
check_tools_line() {
    local line='Built with macOS 27.1.4, Xcode 27.2, linker ld-27106.1, macOS SDK 27.3 and rustc 1.99.0 (0123456ab 2026-09-28).'
    local private
    [ "$(grep -F -x -c -- "$line" "$tmp/notes.md")" -eq 1 ] || fail 'tools line differs'
    [ "$(grep -c 'Built with' "$tmp/notes.md")" -eq 1 ] || fail 'tools line count differs'
    for private in "$HOME" quillwright hollow-mini; do
        if grep -F -q -- "$private" "$tmp/notes.md"; then fail 'notes hold private text'; fi
    done
}

macos_cases() {
new_case 1
refused 2 usage:
refused 2 usage: v1.2
refused 2 usage: v01.2.3
refused 2 usage: v0.1.0 --bogus
refused 2 usage: v0.1.0 --publish extra

new_case 2
refused 1 'release: no tag v9.9.9' v9.9.9

new_case 3
git -C "$repo" tag v0.2.0 'v0.1.0^{commit}'
refused 1 'is not the workspace version 0.1.0' v0.2.0
[ ! -e "$repo/target/release-dist/v0.2.0" ] || fail 'refused version created a dist'

new_case 4
export STUB_TARGETS=aarch64-apple-darwin
refused 1 'rustup target add x86_64-apple-darwin' v0.1.0
if [ -f "$tmp/calls/cargo" ] && grep -q '^build ' "$tmp/calls/cargo"; then
    fail 'built with a missing target'
fi

new_case 5
export RADIO_TERMS_FILE="$tmp/absent.txt"
refused 1 'release: no term list' v0.1.0

new_case 6
export RUSTFLAGS=--bogus
export CARGO_HOME="$tmp/cargo-home" RUSTUP_HOME="$tmp/rustup-home"
export SDKROOT=/bogus MACOSX_DEPLOYMENT_TARGET=99.0 RUSTC=bogus CARGO_BUILD_JOBS=1 CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=bogus CARGO_PROFILE_RELEASE_LTO=true
expect 0 'release: to publish it, run: bash scripts/release.sh v0.1.0 --publish' v0.1.0
printf '%s\n' radio-v0.1.0-macos-arm64.tar.gz radio-v0.1.0-macos-x86_64.tar.gz SHA256SUMS | sort > "$tmp/expected"
if [ -d "$out" ]; then
    (cd "$out" && find . -type f | sed 's|^./||' | sort) > "$tmp/actual"
    cmp -s "$tmp/expected" "$tmp/actual" || fail 'dist file names differ'
    (cd "$out" && shasum -a 256 -c SHA256SUMS) > /dev/null 2>&1 || fail 'checksums differ'
    for arch in arm64 x86_64; do
        folder="radio-v0.1.0-macos-$arch"
        archive="$folder.tar.gz"
        printf '%s\n' "$output" | grep -F -q -- "$archive" || fail 'archive absent from output'
        printf '%s\n' "$folder/" "$folder/LICENSE" "$folder/THIRD-PARTY-NOTICES" "$folder/radio" | sort > "$tmp/expected"
        for pattern in '._' com.example.test xattr; do
            count=$(gzip -dc "$out/$archive" | LC_ALL=C grep -a -F -c -- "$pattern")
            [ "$count" -eq 0 ] || fail 'archive holds extended metadata'
        done
        tar -tzf "$out/$archive" | sort > "$tmp/actual"
        cmp -s "$tmp/expected" "$tmp/actual" || fail 'archive entries differ'
        tar -tvzf "$out/$archive" > "$tmp/listing"
        [ "$(grep -c 'root[[:space:]]*wheel' "$tmp/listing")" -eq 4 ] || fail 'archive owner differs'
        grep -q "^-rwxr-xr-x.*$folder/radio$" "$tmp/listing" || fail 'binary mode differs'
        grep -q "^drwxr-xr-x.*$folder/$" "$tmp/listing" || fail 'folder mode differs'
        grep -q "^-rw-r--r--.*$folder/LICENSE$" "$tmp/listing" || fail 'licence mode differs'
        grep -q "^-rw-r--r--.*$folder/THIRD-PARTY-NOTICES$" "$tmp/listing" || fail 'notices mode differs'
        check_notices "$folder" 0
        mkdir "$tmp/extract-$arch"
        tar -xzf "$out/$archive" -C "$tmp/extract-$arch"
        [ "$(cat "$tmp/extract-$arch/$folder/LICENSE")" = 'MIT test licence v1' ] || fail 'licence is not from tag'
        grep -q "^arch=$arch$" "$tmp/extract-$arch/$folder/radio" || fail 'binary architecture differs'
    done
else
    fail 'dist absent'
fi
printf '%s\n' "$output" | grep -F -q SHA256SUMS || fail 'checksum file absent from output'
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    if [ ! -f "$tmp/calls/cargo" ] || ! grep -q "^build --release --locked -p radio --target $target --target-dir " "$tmp/calls/cargo"; then
        fail 'build flags differ'
    fi
done
if [ -f "$tmp/calls/cargo-head" ]; then
    tag_commit=$(git -C "$repo" rev-parse 'v0.1.0^{commit}')
    [ "$(grep -F -x -c "$tag_commit" "$tmp/calls/cargo-head")" -eq 2 ] || fail 'build is not from tag'
else
    fail 'build source absent'
fi
if [ -f "$tmp/calls/cargo-env" ]; then
    [ "$(wc -l < "$tmp/calls/cargo-env")" -eq 2 ] || fail 'build environment count differs'
    [ "$(grep -c '^RUSTFLAGS=; ' "$tmp/calls/cargo-env")" -eq 2 ] || fail 'inherited rust flags'
    build_work=$(dirname "$(head -1 "$tmp/calls/cargo-dirs")")
    expected_flags="RUSTFLAGS=; CARGO_ENCODED_RUSTFLAGS=--remap-path-prefix=$HOME=/home | --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo | --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup | --remap-path-prefix=$build_work=/build"
    [ "$(grep -F -x -c -- "$expected_flags" "$tmp/calls/cargo-env")" -eq 2 ] || fail 'remap flags differ'
else
    fail 'build environment absent'
fi
if [ ! -f "$tmp/calls/codesign" ] || [ "$(grep -c -- '--sign - --identifier ai.awna.radio' "$tmp/calls/codesign")" -ne 2 ]; then
    fail 'ad hoc signing calls differ'
fi
if [ -f "$tmp/calls/strip" ]; then
    [ "$(wc -l < "$tmp/calls/strip")" -eq 2 ] || fail 'strip call count differs'
    sed -E 's|^-S .*/target/|-S |' "$tmp/calls/strip" > "$tmp/actual"
    printf '%s\n' '-S aarch64-apple-darwin/release/radio' '-S x86_64-apple-darwin/release/radio' > "$tmp/expected"
    cmp -s "$tmp/expected" "$tmp/actual" || fail 'strip arguments differ'
else
    fail 'strip calls absent'
fi
if [ -f "$tmp/calls/otool" ]; then
    sed -E 's|^-l .*/target/|-l |' "$tmp/calls/otool" > "$tmp/actual"
    printf '%s\n' '-l aarch64-apple-darwin/release/radio' '-l x86_64-apple-darwin/release/radio' > "$tmp/expected"
    cmp -s "$tmp/expected" "$tmp/actual" || fail 'otool arguments differ'
else
    fail 'otool calls absent'
fi
grep -F -x -q 'metadata --locked --offline --format-version 1 --filter-platform aarch64-apple-darwin --filter-platform x86_64-apple-darwin' "$tmp/calls/cargo" || fail 'metadata arguments differ'
[ ! -f "$tmp/calls/cargo-overrides" ] || fail 'inherited build overrides'
[ ! -f "$tmp/calls/gh" ] || fail 'local build called gh'
[ "$(git -C "$repo" worktree list --porcelain | grep -c '^worktree ')" -eq 1 ] || fail 'worktree not removed'
[ -f "$repo/scratch.txt" ] || fail 'dirty file removed'

new_case same-packs
check_same_packs Darwin radio-v0.1.0-macos-arm64 radio-v0.1.0-macos-x86_64

arm=radio-v0.1.0-macos-arm64
new_case notices
export STUB_CRATES='beta alpha'
expect 0 'release: built v0.1.0' v0.1.0
check_notices "$arm" 0 alpha beta
for path in "$tmp" "$HOME" "$repo"; do
    if grep -a -F -q -- "$path" "$tmp/notices"; then fail 'notices hold a path'; fi
done
cp "$tmp/notices" "$tmp/arm-notices"
check_notices radio-v0.1.0-macos-x86_64 0 alpha beta
cmp -s "$tmp/arm-notices" "$tmp/notices" || fail 'notices differ between targets'

new_case notices-kinds
export STUB_CRATES=alpha STUB_NOTICE_DEV=1
expect 0 'release: built v0.1.0' v0.1.0
check_notices "$arm" 0 alpha

new_case notices-nofile
export STUB_CRATES='alpha beta' STUB_NOTICE_NOFILE=beta
expect 0 'release: built v0.1.0' v0.1.0
check_notices "$arm" 1 alpha beta

new_case notices-root
export STUB_CRATES=alpha STUB_NOTICE_ROOTFILE=alpha
expect 0 'release: built v0.1.0' v0.1.0
files=LICENSE text=root check_notices "$arm" 0 alpha

new_case notices-link-out
export STUB_CRATES=alpha STUB_NOTICE_LINK=alpha
refused 1 'the licence file LICENSE-MIT of alpha 0.1.0 leads outside its package' v0.1.0
if printf '%s\n' "$output" | grep -F -q 'outside secret' || grep -a -r -F -q 'outside secret' "$repo/target" 2> /dev/null; then
    fail 'outside content exposed'
fi

new_case notices-link-in
export STUB_CRATES=alpha STUB_NOTICE_INLINK=alpha
expect 0 'release: built v0.1.0' v0.1.0
text=linked check_notices "$arm" 0 alpha

new_case notices-path
export STUB_CRATES=alpha STUB_NOTICE_PATH=1
refused 1 'the third-party notices hold a build path' v0.1.0

new_case notices-metadata
export STUB_METADATA=noresolve
refused 1 'could not write the third-party notices' v0.1.0

new_case notices-walk
export STUB_NOTICE_WALK=1
expect 0 'release: built v0.1.0' v0.1.0
check_notices "$arm" 0 deep mixed

new_case notices-third
export STUB_CRATES=alpha STUB_NOTICE_THIRD=alpha
expect 0 'release: built v0.1.0' v0.1.0
files='LICENSE-MIT, THIRD_PARTY' check_notices "$arm" 0 alpha

new_case notices-local
export STUB_CRATES=alpha STUB_NOTICE_LOCAL=alpha
refused 1 'the crate alpha 0.1.0 comes from a folder on this computer' v0.1.0

new_case notices-name
export STUB_CRATES=alpha STUB_NOTICE_BADNAME=alpha
refused 1 "has a name the notices can't hold" v0.1.0

new_case notices-big
export STUB_CRATES=alpha STUB_NOTICE_BIG=alpha
refused 1 'is over 256 KiB' v0.1.0

new_case notices-nul
export STUB_CRATES=alpha STUB_NOTICE_NUL=alpha
refused 1 'holds a NUL byte' v0.1.0

new_case notices-many
export STUB_CRATES=alpha STUB_NOTICE_MANY=alpha
refused 1 'has more than 16 licence files' v0.1.0

new_case notices-total
export STUB_CRATES='a1 a2 a3 a4 a5' STUB_NOTICE_HUGE=1
refused 1 'the third-party notices are over 16 MiB' v0.1.0

new_case notices-term
export STUB_CRATES=alpha STUB_NOTICE_TERM="$term_title"
refused 1 'the third-party notices name a private term' v0.1.0

new_case notices-short-term
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_CRATES=alpha STUB_NOTICE_TERM=' see zqv here'
refused 1 'the third-party notices name a private term' v0.1.0
printf '%s\n' "$output" | grep -F -q zqv && fail 'output exposed a short private term'

new_case notices-short-inword
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_CRATES=alpha STUB_NOTICE_TERM=' see xzqvx here'
expect 0 'release: built v0.1.0' v0.1.0

new_case notices-license-file
export STUB_CRATES=alpha STUB_NOTICE_LICENSE_FILE=alpha
refused 1 'leads outside its package' v0.1.0

new_case 7
export STUB_BINARY_TEXT="$HOME/src/lib.rs"
refused 1 'holds a build path' v0.1.0
if printf '%s\n' "$output" | grep -F -q -- "$HOME/src"; then
    fail 'output exposed the build path'
fi

new_case 8
export STUB_BINARY_TEXT="the ${term_title}App"
refused 1 'names a private term' v0.1.0

new_case 9
export STUB_LIPO_ARCH=x86_64
refused 1 'release: the aarch64-apple-darwin binary is not arm64' v0.1.0

new_case 10
expect 0 'release: built v0.1.0' v0.1.0
if [ -f "$out/SHA256SUMS" ]; then
    cp "$out/SHA256SUMS" "$tmp/prior-sums"
    export STUB_BINARY_TEXT="$HOME/src/lib.rs"
    expect 1 'holds a build path' v0.1.0
    cmp -s "$tmp/prior-sums" "$out/SHA256SUMS" || fail 'failed build changed prior dist'
else
    fail 'prior dist absent'
fi

new_case 11
origin main
expect 0 'release: built v0.1.0' v0.1.0
cp "$out/SHA256SUMS" "$tmp/prior-sums"
builds_before=$(grep -c '^build ' "$tmp/calls/cargo")
expect 1 'is not on example-org/example-repo at' v0.1.0 --publish
cmp -s "$tmp/prior-sums" "$out/SHA256SUMS" || fail 'publish refusal changed prior dist'
[ "$(grep -c '^build ' "$tmp/calls/cargo")" -eq "$builds_before" ] || fail 'built after tag refusal'
no_create

new_case 12
origin tag
export STUB_GH_EXISTS=1
expect 1 'already has a release' v0.1.0 --publish
no_create

new_case 13
origin tag
export GH_REPO=other/repo
expect 0 'release: published v0.1.0 to example-org/example-repo (3 files, read back)' v0.1.0 --publish
grep -F -x -A 1 'Signed ad hoc, not notarised. Ship it inside your app, whose signature and notarisation cover it; see' "$tmp/notes.md" |
    grep -F -x -q '*For app developers* in the README.' || fail 'notes README pointer differs'
if grep -F -q -e 'docs/' -e 'app-developers.md' "$tmp/notes.md"; then
    fail 'notes name the removed guide'
fi
if [ -f "$tmp/calls/gh" ]; then
    [ ! -f "$tmp/calls/git-remote" ] || fail 'used ls-remote'
    grep -F -q "release create v0.1.0 -R example-org/example-repo --draft --verify-tag --title radio v0.1.0 --notes-file " "$tmp/calls/gh" || fail 'create options differ'
    create_line=$(sed -n '/^release create /p' "$tmp/calls/gh")
    upload_work=$(printf '%s\n' "$create_line" | sed -n 's|.*--notes-file \(.*\)/notes.md .*|\1|p')
    [[ "$upload_work" == "$tmp/tmpdir/"* ]] || fail 'upload is not from the private temp folder'
    printf '%s\n' "$create_line" | grep -F -q "$upload_work/dist/radio-v0.1.0-macos-arm64.tar.gz $upload_work/dist/radio-v0.1.0-macos-x86_64.tar.gz $upload_work/dist/SHA256SUMS" || fail 'upload paths or order differ'
    [ "$(grep -v '^api ' "$tmp/calls/gh" | grep -F -c -- '-R example-org/example-repo')" -eq "$(grep -v -c '^api ' "$tmp/calls/gh")" ] || fail 'gh repository differs'
    [ -f "$tmp/calls/api-repos" ] && [ "$(grep -F -x -c example-org/example-repo "$tmp/calls/api-repos")" -eq "$(wc -l < "$tmp/calls/api-repos")" ] || fail 'api repository differs'
    [ "$(grep -c '^api repos/example-org/example-repo/git/ref/tags/v0.1.0 ' "$tmp/calls/gh")" -eq 2 ] || fail 'tag lookup count differs'
    grep -F -x -q 'release edit v0.1.0 -R example-org/example-repo --draft=false' "$tmp/calls/gh" || fail 'draft publish absent'
    download_line=$(sed -n '/^release download /=' "$tmp/calls/gh")
    edit_line=$(sed -n '/^release edit /=' "$tmp/calls/gh")
    [ -n "$edit_line" ] && [ "$edit_line" -gt "$download_line" ] || fail 'published before download'
    tag_line=$(sed -n '\|^api repos/example-org/example-repo/git/ref/tags/v0.1.0 |=' "$tmp/calls/gh" | tail -1)
    [ -n "$tag_line" ] && [ "$tag_line" -gt "$download_line" ] && [ "$tag_line" -lt "$edit_line" ] || fail 'tag not rechecked before publishing'
    [ "$(find "$tmp/server" -type f | wc -l)" -eq 3 ] || fail 'uploaded file count differs'
    [ "$(grep -c '^GH_REPO=$' "$tmp/calls/gh-env")" -eq "$(wc -l < "$tmp/calls/gh-env")" ] || fail 'inherited gh repository'
else
    fail 'publish calls absent'
fi

check_tools_line
if [ -f "$tmp/calls/rustc-head" ]; then
    [ "$(cat "$tmp/calls/rustc-head")" = "$(git -C "$repo" rev-parse 'v0.1.0^{commit}')" ] || fail 'rustc version is not from tag'
else
    fail 'rustc version not read'
fi

new_case tools-lines
origin tag
export STUB_TOOL=all STUB_TOOL_MODE=lines
expect 0 'release: published v0.1.0' v0.1.0 --publish
check_tools_line

for tool in sw_vers:macOS xcodebuild:Xcode ld:linker sdk:SDK rustc:Rust; do
    for mode in fail empty before after; do
        new_case "tools-${tool%%:*}-$mode"
        origin tag
        export STUB_TOOL=${tool%%:*} STUB_TOOL_MODE=$mode
        refused 1 "release: could not read the ${tool#*:} version" v0.1.0 --publish
        if printf '%s\n' "$output" | grep -F -q -e quillwright -e hollow-mini; then fail 'output holds private text'; fi
        no_build
        no_create
    done
done

# Only the notes need the versions, so a build that isn't published asks for none.
new_case tools-local
export STUB_TOOL=all STUB_TOOL_MODE=fail
expect 0 'release: built v0.1.0' v0.1.0

new_case 14
origin tag
export STUB_GH_CORRUPT=1
expect 1 'did not read back' v0.1.0 --publish
no_edit
printf '%s\n' "$output" | grep -F -q 'gh release delete' || fail 'draft removal command absent'

new_case 15
export STUB_BINARY_TEXT="debugmap=$HOME/lib/libstd.rlib"
expect 0 'release: built v0.1.0' v0.1.0
printf '%s\n' radio-v0.1.0-macos-arm64.tar.gz radio-v0.1.0-macos-x86_64.tar.gz SHA256SUMS | sort > "$tmp/expected"
if [ -d "$out" ]; then
    (cd "$out" && find . -type f | sed 's|^./||' | sort) > "$tmp/actual"
    cmp -s "$tmp/expected" "$tmp/actual" || fail 'dist file names differ'
else
    fail 'dist absent'
fi

new_case 16
export STUB_STRIP_FAIL=1
refused 1 'release: could not strip the aarch64-apple-darwin binary' v0.1.0
[ ! -f "$tmp/calls/codesign" ] || fail 'signed after strip failed'

new_case 17
STUB_BINARY_TEXT="built by $(id -un)"
export STUB_BINARY_TEXT
refused 1 'release: the aarch64-apple-darwin binary names this account' v0.1.0

new_case 18
export STUB_GREP_FAIL=1
refused 1 'could not scan' v0.1.0
export STUB_GREP_FAIL=terms
refused 1 'could not scan' v0.1.0

new_case 19
export STUB_BINARY_TEXT="$repo/x"
refused 1 'holds a build path' v0.1.0

new_case 20
export STUB_EMBED_WORK=1
refused 1 'holds a build path' v0.1.0

new_case 21
export STUB_BINARY_TEXT="value${term_title}disable"
refused 1 'names a private term' v0.1.0

new_case 22
export STUB_BINARY_TEXT=BRAMBLE'wick'
refused 1 'names a private term' v0.1.0

new_case 23
STUB_BINARY_TEXT="builtby$(id -un)x"
export STUB_BINARY_TEXT
refused 1 'names this account' v0.1.0
STUB_BINARY_TEXT="builtby$(id -un | tr '[:lower:]' '[:upper:]')x"
export STUB_BINARY_TEXT
refused 1 'names this account' v0.1.0

new_case 24
printf '%s\nzq\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=xzqx
expect 0 'release: built v0.1.0' v0.1.0
export STUB_BINARY_TEXT='a zq b'
expect 1 'names a private term' v0.1.0

new_case 25
origin tag
export STUB_GH_VIEW_ERROR=1
refused 1 'could not ask GitHub' v0.1.0 --publish
no_create
no_build

new_case 26
origin tag
export STUB_GH_CORRUPT_ARCHIVE=1
expect 1 'did not read back' v0.1.0 --publish
no_edit

new_case 27
origin tag
export STUB_GH_DROP=1
expect 1 'did not read back' v0.1.0 --publish
no_edit

new_case 28
origin tag
export STUB_GH_STILL_DRAFT=1
expect 1 'is still a draft' v0.1.0 --publish

new_case 29
origin tag
git -C "$repo" config remote.origin.url https://github.com/example-org/example-repo
expect 0 'release: published v0.1.0 to example-org/example-repo' v0.1.0 --publish
grep -F -q -- '-R example-org/example-repo' "$tmp/calls/gh" || fail 'gh repository absent'

new_case 30
origin tag
git -C "$repo" config remote.origin.url git@gitlab.example:example-org/example-repo.git
refused 1 'origin is not a GitHub repository' v0.1.0 --publish
no_build

new_case 31
origin tag
export STUB_GH_EXISTS=1
refused 1 'gh release delete v0.1.0 -R example-org/example-repo --yes' v0.1.0 --publish
no_build

# A missing file also fails cmp; an extra file specifically tests the exact list.
new_case 32
origin tag
export STUB_GH_EXTRA=1
expect 1 'did not read back' v0.1.0 --publish
no_edit

new_case 33
printf 'zq\n' > "$tmp/normalized-terms.txt"
export RADIO_TERMS_FILE="$tmp/normalized-terms.txt" STUB_BINARY_TEXT=ZqThing
refused 1 'names a private term' v0.1.0

new_case 34
printf '   %s\n' "$term_title" > "$tmp/indented-terms.txt"
export RADIO_TERMS_FILE="$tmp/indented-terms.txt" STUB_BINARY_TEXT="$term_title"
refused 1 'names a private term' v0.1.0

new_case 35
origin tag
export STUB_GH_MOVE_TAG=1
expect 1 'is not on example-org/example-repo at' v0.1.0 --publish
printf '%s\n' "$output" | grep -F -q 'gh release delete' || fail 'draft removal command absent'
no_edit

new_case 36
origin tag
export STUB_GH_EXTRA_ASSET=1
expect 1 'did not read back' v0.1.0 --publish
no_edit

new_case 37
origin tag
tree=$(git -C "$STUB_ORIGIN" rev-parse 'HEAD^{tree}')
moved=$(git -C "$STUB_ORIGIN" commit-tree "$tree" -m moved)
git -C "$STUB_ORIGIN" tag -f -a -m moved v0.1.0 "$moved" > /dev/null
refused 1 'is not on example-org/example-repo at' v0.1.0 --publish
no_build
no_create

new_case 38
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01zqv\x02'
expect 0 'release: built v0.1.0' v0.1.0

new_case 39
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01call zqv now\x02'
refused 1 'names a private term' v0.1.0

new_case 40
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01callZqvNow\x02'
refused 1 'names a private term' v0.1.0

# A long term in bare bytes is caught; case 45 distinguishes the raw long scan from a text scan.
new_case 41
export STUB_BINARY_TEXT=$'\x01'"$term_title"$'\x02'
refused 1 'names a private term' v0.1.0

new_case 42
export STUB_GREP_FAIL=runs
refused 1 'could not scan' v0.1.0

new_case 43
export STUB_GREP_FAIL=noruns
refused 1 'could not scan' v0.1.0

new_case 44
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TAIL=$'\x01call zqv'
refused 1 'names a private term' v0.1.0

new_case 45
printf '%s\n%s\n' "$term_title" "Fennel"$'\xc3\xa9'"moor" > "$tmp/long-terms.txt"
export RADIO_TERMS_FILE="$tmp/long-terms.txt" STUB_BINARY_TEXT=$'\x01'"Fennel"$'\xc3\xa9'"moor"$'\x02'
refused 1 'names a private term' v0.1.0

new_case 46
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01line one\nzqv\nline two\x02'
refused 1 'names a private term' v0.1.0

new_case 47
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01col\tzqv\tcol\x02'
refused 1 'names a private term' v0.1.0

new_case 48
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01\r\nzqv\r\n\x02'
refused 1 'names a private term' v0.1.0

new_case 49
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9_5radio4main\x02'
expect 0 'release: built v0.1.0' v0.1.0

new_case 50
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01_RNvNtCs1a2b_3zqv4main\x02'
refused 1 'names a private term' v0.1.0

new_case 51
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01loadCsZqv_now\x02'
refused 1 'names a private term' v0.1.0

new_case 52
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9_u5radio4main\x02'
expect 0 'release: built v0.1.0' v0.1.0

new_case 53
printf '%s\n' "$term_title" > "$tmp/long-terms.txt"
export RADIO_TERMS_FILE="$tmp/long-terms.txt" STUB_BINARY_TEXT=$'\x01_RNvNtCs1a'"$term_title"$'9_5radio4main\x02'
refused 1 'names a private term' v0.1.0

# The export trie stores names in fragments; a short term there is chance, and each exported name is whole in the symbol table.
new_case 54
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TRIE='edge zqv edge'
expect 0 'release: built v0.1.0' v0.1.0

new_case 55
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TRIE='edge zqv edge' STUB_BINARY_TEXT=$'\x01_call_zqv_now\x02'
refused 1 'names a private term' v0.1.0

new_case 56
export STUB_BINARY_TRIE="edge ${term_title} edge"
refused 1 'names a private term' v0.1.0

new_case 57
export STUB_OTOOL=fail
refused 1 'could not read the aarch64-apple-darwin load commands' v0.1.0

new_case 58
export STUB_OTOOL=none
refused 1 'could not read the aarch64-apple-darwin export trie' v0.1.0

new_case 59
export STUB_OTOOL=beyond
refused 1 'could not read the aarch64-apple-darwin export trie' v0.1.0

new_case 60
export STUB_OTOOL=word
refused 1 'could not read the aarch64-apple-darwin export trie' v0.1.0

# A crate hash is dropped only before a crate of this build, so a crate missing from the list keeps its hash.
new_case 61
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9_7zzother4main\x02'
refused 1 'names a private term' v0.1.0
export STUB_CRATES='zzfirst zzother'
expect 0 'release: built v0.1.0' v0.1.0

new_case 62
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9_6zztest4main\x02'
refused 1 'names a private term' v0.1.0
export STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9_3std2io\x02'
expect 0 'release: built v0.1.0' v0.1.0

new_case 63
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9abcdef_5radio4main\x02'
refused 1 'names a private term' v0.1.0
export STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9abcde_5radio4main\x02'
expect 0 'release: built v0.1.0' v0.1.0

# A Cs inside a type name is not a crate hash.
new_case 64
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01getCsvZqv_3x\x02'
refused 1 'names a private term' v0.1.0
export STUB_BINARY_TEXT=$'\x01CsZqvCs1_2\x02'
refused 1 'names a private term' v0.1.0

new_case 65
export STUB_METADATA=fail
refused 1 'could not read the crates of this build' v0.1.0
no_build
export STUB_METADATA=empty
refused 1 'could not read the crates of this build' v0.1.0
export STUB_METADATA=noradio
refused 1 'could not read the crates of this build' v0.1.0
unset STUB_METADATA
export STUB_CRATES='zzfine bad.name'
refused 1 'could not read the crates of this build' v0.1.0
export STUB_CRATES='zzfine bad-name'
expect 0 'release: built v0.1.0' v0.1.0

# A real build lists about 250 crates, past what one sed command can hold.
new_case 66
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
STUB_CRATES=$(seq -f 'zzcrate%g' 1 300 | tr '\n' ' ')
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_CRATES STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9_10zzcrate3004main\x02'
expect 0 'release: built v0.1.0' v0.1.0

# A lib target that is also a cdylib is a crate of the build; a cdylib alone is not.
new_case 67
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_CDYLIB_ONLY_CRATES=zzcdylib STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9_8zzcdylib4main\x02'
refused 1 'names a private term' v0.1.0
unset STUB_CDYLIB_ONLY_CRATES
export STUB_CDYLIB_CRATES=zzcdylib
expect 0 'release: built v0.1.0' v0.1.0

# v0 writes a separator _ before a name that starts with _.
new_case 68
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_CRATES=_zzunder STUB_BINARY_TEXT=$'\x01_RNvNtCs1aZqv9_8__zzunder4main\x02'
expect 0 'release: built v0.1.0' v0.1.0

# The toolchain's own pseudo-crate for allocator shims.
new_case 69
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01_RNvCs1aZqv9_7___rustc12___rust_alloc\x02'
expect 0 'release: built v0.1.0' v0.1.0

# In machine code a short word next to a tab is chance: tab, CR and LF break runs in __TEXT,__text, not in string text.
new_case 70
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x01zqv\tab\x02'
refused 1 'names a private term' v0.1.0
unset STUB_BINARY_TEXT
export STUB_BINARY_CODE=$'zqv\tab code'
expect 0 'release: built v0.1.0' v0.1.0
export STUB_BINARY_CODE=$'zqv\r\nab code'
expect 0 'release: built v0.1.0' v0.1.0

new_case 71
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_CODE=$'zqv\tab code' STUB_BINARY_TEXT=$'\x01_call_zqv_now\x02'
refused 1 'names a private term' v0.1.0

new_case 72
export STUB_BINARY_CODE="code ${term_title} code"
refused 1 'names a private term' v0.1.0

new_case 73
export STUB_OTOOL=nocode
refused 1 'could not read the aarch64-apple-darwin machine code' v0.1.0

new_case 74
export STUB_OTOOL=codebeyond
refused 1 'could not read the aarch64-apple-darwin machine code' v0.1.0

new_case 75
export STUB_OTOOL=codeword
refused 1 'could not read the aarch64-apple-darwin machine code' v0.1.0

new_case code-digit-joined
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_CODE=$'\x035zqv\x03'
expect 0 'release: built v0.1.0' v0.1.0

new_case text-digit-joined
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_TEXT=$'\x015zqv\x02'
refused 1 'names a private term' v0.1.0

# Machine code catches a short term with a space, punctuation or a non-printable byte on each side.
new_case 76
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_CODE='zqv: bad '
refused 1 'names a private term' v0.1.0
export STUB_BINARY_CODE=$'\x03callZqvNow\x03'
expect 0 'release: built v0.1.0' v0.1.0
export STUB_BINARY_CODE=$'\x03call_zqv_now\x03'
expect 0 'release: built v0.1.0' v0.1.0

# Real machine code always has printable runs; none means the section was not read.
new_case 77
export STUB_BINARY_CODE=$'\x03zqv\x03'
refused 1 'could not read the aarch64-apple-darwin machine code' v0.1.0

# The short scan reads one partition of the binary: each READ region is read, each SKIP region is not, and a region on
# neither list refuses the release. Each marker is 16 bytes, so it fills whole symbol entries (16) and indirect ones (4).
region_cases() {
    local number=$1 status=$2 wanted=$3 marker=$4 region
    shift 4
    new_case "$number"
    printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
    export RADIO_TERMS_FILE="$tmp/short-terms.txt"
    for region in "$@"; do
        case_number="$number ($region)"
        export STUB_REGION="$region|$marker"
        if [ "$status" -eq 0 ]; then
            expect 0 "$wanted" v0.1.0
        else
            refused "$status" "$wanted" v0.1.0
        fi
    done
}

region_cases 78 1 'names a private term' 'read zqv region.' \
    'section|__TEXT|__cstring|0x00000002' 'section|__TEXT|__const|0x00000000' 'section|__TEXT|__ustring|0x00000000' \
    'section|__TEXT|__oslogstring|0x00000002' 'section|__DATA|__const|0x00000000' \
    'section|__DATA_CONST|__const|0x00000000' 'section|__DATA|__data|0x00000000' \
    'section|__DATA|__static_data|0x00000000' 'section|__DATA|__thread_data|0x00000011' \
    'strings|||' 'info|bind||' 'info|weak_bind||' 'info|lazy_bind||' 'data|LC_DYLD_CHAINED_FIXUPS||'

region_cases 79 0 'release: built v0.1.0' 'skip region. zqv' \
    'section|__TEXT|__stubs|0x80000408' 'section|__TEXT|__stub_helper|0x80000400' \
    'section|__TEXT|__zzpure|0x80000000' 'section|__DATA|__zzsome|0x00000400' \
    'section|__TEXT|__eh_frame|0x6800000b' 'section|__TEXT|__unwind_info|0x00000000' \
    'section|__TEXT|__gcc_except_tab|0x00000000' 'section|__DATA_CONST|__got|0x00000006' \
    'section|__DATA|__got|0x00000006' 'section|__DATA|__la_symbol_ptr|0x00000007' \
    'section|__DATA|__thread_vars|0x00000013' 'info|rebase||' 'info|export||' 'data|LC_DYLD_EXPORTS_TRIE||' \
    'data|LC_FUNCTION_STARTS||' 'data|LC_DATA_IN_CODE||' 'data|LC_CODE_SIGNATURE||' 'symbols|||' \
    'dysymtab|indirectsymoff||'

region_cases 80 1 'region the short scan does not list (load command 6)' 'other region....' \
    'section|__TEXT|__literal16|0x0000000e' 'section|__DATA|__text|0x00000000' 'section|__TEXT|__zzcode|0x00000000' \
    'section|__DATA|__mod_init_func|0x00000009' 'data|LC_SEGMENT_SPLIT_INFO||' 'data|LC_DYLD_ZZNEW||' \
    'dysymtab|tocoff||' 'dysymtab|modtaboff||' 'dysymtab|extrefsymoff||' 'dysymtab|extreloff||' 'dysymtab|locreloff||' \
    'section|__TEXT|__const|0x80000400' 'section|__DATA_CONST|__const|0x00000400' 'count|?(0x99)|zzfield|' 'relocs|||' \
    'count|LC_TWOLEVEL_HINTS|nhints|' 'count|LC_SYMSEG|size|' 'count|LC_NOTE|size|' 'count|LC_ENCRYPTION_INFO_64|cryptsize|'

# A region with no bytes is no region, whatever its kind.
region_cases 81 0 'release: built v0.1.0' '' 'data|LC_SEGMENT_SPLIT_INFO||' 'section|__TEXT|__literal16|0x0000000e'

# Long terms keep the whole file, skipped regions included.
new_case 82
export STUB_REGION="section|__TEXT|__unwind_info|0x00000000|xx ${term_title} xx"
refused 1 'names a private term' v0.1.0

# Zeroing a skipped region must never hide read bytes: the header and load commands, or a read section.
new_case 83
export STUB_REGION='data|LC_FUNCTION_STARTS|||arch='
refused 1 'skipped region over a read one (load command 6)' v0.1.0
export STUB_BINARY_TEXT='plain text here.' STUB_REGION='section|__TEXT|__unwind_info|0x00000000|plain text here.'
refused 1 'skipped region over a read one (load command 6)' v0.1.0
unset STUB_REGION
export STUB_BINARY_CODE='plain text here.'
refused 1 'skipped region over a read one (load command 0)' v0.1.0

new_case 84
export STUB_OTOOL=noflags STUB_BINARY_TEXT='plain text here.'
refused 1 'could not read the aarch64-apple-darwin load commands' v0.1.0
export STUB_OTOOL=cmdword
refused 1 'could not read the aarch64-apple-darwin load commands' v0.1.0
export STUB_OTOOL=readbeyond
refused 1 'could not read the aarch64-apple-darwin load commands' v0.1.0
export STUB_OTOOL=lcword
refused 1 'could not read the aarch64-apple-darwin load commands' v0.1.0

# A skipped region is zeroed to its last byte and no further: a term right after it is read.
new_case 85
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_REGION_AFTER='zqv read'
for region in 'symbols|||' 'dysymtab|indirectsymoff||' 'info|rebase||' 'data|LC_CODE_SIGNATURE||' \
    'section|__TEXT|__unwind_info|0x00000000'; do
    case_number="85 ($region)"
    export STUB_REGION="$region|skip region....."
    refused 1 'names a private term' v0.1.0
done

# The header and load commands run to 32 bytes past the sum of every cmdsize, and a skipped region inside them refuses.
new_case 86
export STUB_OTOOL=cmdbig STUB_BINARY_TRIE='edge trie edge'
refused 1 'skipped region over a read one (load command 4)' v0.1.0

# The full check gates every build before any toolchain or publishing call.
new_case green-current
expect 0 'SHA256SUMS' v0.1.0
[ -f "$tmp/calls/green" ] && [ "$(wc -l < "$tmp/calls/green")" -eq 1 ] || fail 'green was not read exactly once'
[ ! -f "$tmp/calls/git-fetch" ] || fail 'green check fetched'

for mode in unchecked frozen absent unreadable sideways publish; do
    new_case "green-$mode"
    # Tag the newest commit, whose workspace version still matches the tag.
    git -C "$repo" tag -d v0.1.0 > /dev/null
    git -C "$repo" tag -a -m v0.1.0 v0.1.0
    head=$(git -C "$repo" rev-parse HEAD)
    parent=$(git -C "$repo" rev-parse HEAD^)
    printf '%s\t%s\n' "$head" refs/heads/main "$parent" refs/green/main > "$tmp/green-refs"
    case "$mode" in
        unchecked)
            export RADIO_TERMS_FILE="$tmp/missing-terms"
            message='has not passed the full check on main yet' ;;
        publish) message='has not passed the full check on main yet' ;;
        frozen)
            printf '%s\t%s\n' "$head" refs/green/frozen >> "$tmp/green-refs"
            message="releases are frozen at ${head:0:12}: main went red twice there. Revert or fix it, and wait for the next green." ;;
        absent)
            printf '%s\t%s\n' "$head" refs/heads/main > "$tmp/green-refs"
            message='nothing on main has passed the full check yet.' ;;
        unreadable) rm "$tmp/green-refs"; message='could not read origin' ;;
        sideways)
            orphan=$(printf 'orphan\n' | git -C "$repo" commit-tree "$head^{tree}")
            printf '%s\t%s\n' "$orphan" refs/heads/main "$head" refs/green/main > "$tmp/green-refs"
            message="green ${head:0:12} is not on origin/main; move it back onto main by hand (git push origin +<a main commit>:refs/green/main)." ;;
    esac
    if [ "$mode" = publish ]; then
        refused 1 "$message" v0.1.0 --publish
        [ ! -f "$tmp/calls/gh" ] || fail 'publishing tool called before green'
    else
        refused 1 "$message" v0.1.0
    fi
    no_build
    [ ! -f "$tmp/calls/git-fetch" ] || fail 'green refusal fetched'
done

# Publishing checks green a second time, after the tag is checked again.
new_case green-current-publish
origin tag
expect 0 'release: published v0.1.0' v0.1.0 --publish
[ -f "$tmp/calls/green" ] && [ "$(wc -l < "$tmp/calls/green")" -eq 2 ] || fail 'publish did not read green exactly twice'

new_case green-freezes-during-build
origin tag
head=$(git -C "$repo" rev-parse HEAD)
cp "$tmp/green-refs" "$tmp/green-refs-second"
printf '%s\t%s\n' "$head" refs/green/frozen >> "$tmp/green-refs-second"
expect 1 "releases are frozen at ${head:0:12}: main went red twice there. Revert or fix it, and wait for the next green." v0.1.0 --publish
[ -f "$tmp/calls/green" ] && [ "$(wc -l < "$tmp/calls/green")" -eq 2 ] || fail 'freeze did not read green exactly twice'
printf '%s\n' "$output" | grep -F -q 'release-check: releases are frozen' || fail 'freeze diagnostic absent'
printf '%s\n' "$output" | grep -F -q 'the draft is still there: gh release delete v0.1.0' || fail 'draft cleanup diagnostic absent'
grep -q '^release create ' "$tmp/calls/gh" || fail 'draft was not created'
no_edit

}

if [ "$host" = Darwin ]; then
    macos_cases
else
    printf 'release_test: the macOS cases run only on macOS (this host is %s)\n' "$host"
fi

# Account names use the same minimum length as whole-file private terms.
for account in qz quil; do
    new_case "account-short-$account"
    export STUB_UNAME="$host" STUB_ACCOUNT="$account" STUB_BINARY_TEXT="built by $account"
    expect 0 'release: built v0.1.0' v0.1.0
    notice='release: the account name is under 5 characters, so the binaries are not checked for it'
    [ "$(grep -F -x -c -- "$notice" "$tmp/stderr")" -eq 1 ] || fail 'short account notice not printed once to stderr'
done

for casing in lower upper; do
    new_case "account-boundary-$casing"
    export STUB_UNAME="$host" STUB_ACCOUNT=quilw STUB_BINARY_TEXT='built by quilw'
    if [ "$casing" = upper ]; then
        export STUB_BINARY_TEXT='built by QUILW'
    fi
    refused 1 'names this account' v0.1.0
    if grep -F -q 'the account name is under' "$tmp/stderr"; then
        fail 'notice printed for a checked account'
    fi
done
unset STUB_ACCOUNT

# Linux uses ELF fixtures and the real archive and checksum tools.
new_case linux-build
export STUB_UNAME=Linux
expect 0 'release: the Linux archives stay on this computer; publishing them is not built yet' v0.1.0
if [ -d "$out" ]; then
    printf '%s\n' radio-v0.1.0-linux-x86_64.tar.gz radio-v0.1.0-linux-arm64.tar.gz SHA256SUMS | sort > "$tmp/expected"
    (cd "$out" && find . -type f | sed 's|^./||' | sort) > "$tmp/actual"
    cmp -s "$tmp/expected" "$tmp/actual" || fail 'Linux dist file names differ'
    (cd "$out" && shasum -a 256 -c SHA256SUMS) > /dev/null 2>&1 || fail 'Linux checksums differ'
    for arch in x86_64 arm64; do
        folder="radio-v0.1.0-linux-$arch"
        archive="$out/$folder.tar.gz"
        printf '%s\n' "$output" | grep -F -q "$folder.tar.gz" || fail 'Linux archive absent from output'
        printf '%s\n' "$folder/" "$folder/LICENSE" "$folder/THIRD-PARTY-NOTICES" "$folder/radio" | sort > "$tmp/expected"
        tar -tzf "$archive" | sort > "$tmp/actual"
        cmp -s "$tmp/expected" "$tmp/actual" || fail 'Linux archive entries differ'
        tar --numeric-owner -tvzf "$archive" > "$tmp/listing"
        [ "$(grep -E -c '^[^[:space:]]+[[:space:]]+(0[[:space:]]+)?0[[:space:]/]+0[[:space:]]' "$tmp/listing")" -eq 4 ] || fail 'Linux archive owner differs'
        grep -q "^drwxr-xr-x.*$folder/$" "$tmp/listing" || fail 'Linux folder mode differs'
        grep -q "^-rwxr-xr-x.*$folder/radio$" "$tmp/listing" || fail 'Linux binary mode differs'
        grep -q "^-rw-r--r--.*$folder/LICENSE$" "$tmp/listing" || fail 'Linux licence mode differs'
        grep -q "^-rw-r--r--.*$folder/THIRD-PARTY-NOTICES$" "$tmp/listing" || fail 'notices mode differs'
        check_notices "$folder" 0
    done
else
    fail 'Linux dist absent'
fi
for tool in codesign lipo otool; do
    [ ! -f "$tmp/calls/$tool" ] || fail 'Linux called a macOS tool'
done
for arch in x86_64 aarch64; do
    if [ ! -f "$tmp/calls/linux-strip" ] || [ "$(grep -c "^$arch-linux-gnu-strip --strip-debug " "$tmp/calls/linux-strip")" -ne 1 ]; then
        fail 'Linux strip arguments differ'
    fi
    grep -q "^build --release --locked -p radio --target $arch-unknown-linux-gnu --target-dir " "$tmp/calls/cargo" || fail 'Linux build flags differ'
done
if printf '%s\n' "$output" | grep -F -q -- --publish; then fail 'Linux suggested publishing'; fi

new_case linux-same-packs
check_same_packs Linux radio-v0.1.0-linux-x86_64 radio-v0.1.0-linux-arm64

# A pack that stops, or leaves an entry out while tar still succeeds, is never checksummed.
for step in times tar gzip short; do
    new_case "pack-$step"
    export STUB_UNAME=Linux STUB_PACK=$step
    case "$step" in
        times) refused 1 'could not set the times of the x86_64-unknown-linux-gnu files' v0.1.0 ;;
        short) refused 1 'the x86_64-unknown-linux-gnu archive does not hold the files packed' v0.1.0 ;;
        *) refused 1 'could not pack the x86_64-unknown-linux-gnu binary' v0.1.0 ;;
    esac
done

new_case linux-publish
export STUB_UNAME=Linux
refused 1 '--publish runs on macOS; on Linux, build without it and keep the archives' v0.1.0 --publish
no_build
[ ! -f "$tmp/calls/green" ] || fail 'Linux publishing ran the release check'
[ ! -f "$tmp/calls/gh" ] || fail 'Linux publishing called gh'

for host in Plan9 fail; do
    new_case "host-$host"
    export STUB_UNAME=$host
    refused 1 'releases are built on macOS or Linux' v0.1.0
    no_build
done

new_case linux-private-text
export STUB_UNAME=Linux STUB_BINARY_TEXT="value${term_title}disable"
refused 1 'names a private term' v0.1.0

new_case linux-code-tabs
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export STUB_UNAME=Linux RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_CODE=$'abcd\tzqv\tefgh'
expect 0 'release: built v0.1.0' v0.1.0

new_case linux-code-digit-joined
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export STUB_UNAME=Linux RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_CODE='5zqv'
expect 0 'release: built v0.1.0' v0.1.0

new_case linux-code-run
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export STUB_UNAME=Linux RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_CODE='call zqv now'
refused 1 'names a private term' v0.1.0
printf '%s\n' "$output" | grep -F -q zqv && fail 'output exposed a short private term'

new_case linux-code-edges
printf '%s\nzqv\n' "$term_title" > "$tmp/short-terms.txt"
export STUB_UNAME=Linux STUB_ELF=twocode RADIO_TERMS_FILE="$tmp/short-terms.txt" STUB_BINARY_CODE='call zqv'
refused 1 'names a private term' v0.1.0
printf '%s\n' "$output" | grep -F -q zqv && fail 'output exposed a short private term'

new_case linux-execnote
export STUB_UNAME=Linux STUB_ELF=execnote STUB_BINARY_TEXT='plain note'
refused 1 'could not read the x86_64-unknown-linux-gnu section headers' v0.1.0

new_case linux-compressed
export STUB_UNAME=Linux STUB_ELF=compressed STUB_BINARY_TEXT='plain bytes'
refused 1 'could not read the x86_64-unknown-linux-gnu section headers' v0.1.0

new_case linux-machine
export STUB_UNAME=Linux STUB_ELF_MACHINE=183
refused 1 'the x86_64-unknown-linux-gnu binary is not x86_64' v0.1.0

for mode in notelf noexec outside shnum0 badclass nobits; do
    new_case "linux-$mode"
    export STUB_UNAME=Linux STUB_ELF=$mode
    case "$mode" in
        notelf) refused 1 'could not read the x86_64-unknown-linux-gnu architecture' v0.1.0 ;;
        noexec) refused 1 'could not read the x86_64-unknown-linux-gnu machine code' v0.1.0 ;;
        nobits) expect 0 'release: built v0.1.0' v0.1.0 ;;
        *) refused 1 'could not read the x86_64-unknown-linux-gnu section headers' v0.1.0 ;;
    esac
done

new_case linux-strip-failure
export STUB_UNAME=Linux STUB_STRIP_FAIL=1
refused 1 'could not strip the x86_64-unknown-linux-gnu binary' v0.1.0

new_case linux-missing-strip
export STUB_UNAME=Linux
mv "$tmp/bin/aarch64-linux-gnu-strip" "$tmp/strip-saved"
if command -v aarch64-linux-gnu-strip > /dev/null 2>&1; then
    printf 'release_test: linux-missing-strip skipped: this host has its own aarch64-linux-gnu-strip\n'
    cases=$((cases - 1))
else
    refused 1 'aarch64-linux-gnu-strip is missing' v0.1.0
    no_build
fi
mv "$tmp/strip-saved" "$tmp/bin/aarch64-linux-gnu-strip"

if [ -s "$tmp/not-found" ]; then
    cat "$tmp/not-found"
    failed=1
fi
if [ "$failed" -ne 0 ] || [ "$cases" -eq 0 ]; then
    exit 1
fi
printf 'release_test: all passed (%s cases)\n' "$cases"

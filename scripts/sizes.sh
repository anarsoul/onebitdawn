#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 Vasily Khoruzhick
# Print what the firmware takes of the chip and fail when a limit is
# passed: the main stack, which is what the statics leave of DRAM,
# under STACK_MIN, or the application image over the ota_0 slot of
# partitions.csv. The code in RAM (.rwtext) comes off the stack, so it
# is printed and has no limit of its own. Needs readelf (binutils';
# READELF names another, llvm-readelf does as well).
# Usage: scripts/sizes.sh [elf] [image]
#        the release build's ELF and target/onebitdawn-ota.bin
#        (scripts/ota.sh makes it) when not given; with no image there,
#        only the sections are checked.
#
# STACK_MIN is seven times the deepest use measured (agents/sizes.md):
# what a run of statics may take before somebody is asked, lowered only
# in a change that means to. In a GitHub job the figures go in the
# job's summary too.
set -eu

STACK_MIN=$((64 * 1024))

cd "$(dirname "$0")/.."
elf=${1:-target/riscv32imc-unknown-none-elf/release/onebitdawn}
image=${2:-target/onebitdawn-ota.bin}
readelf=${READELF:-readelf}

[ -f "$elf" ] || { echo "sizes: no $elf: cargo build --release first" >&2; exit 2; }

# A section's size in bytes; nothing if the ELF has no such section.
section() {
    "$readelf" -S -W "$elf" | sed 's/^ *\[ *[0-9]*\] *//' | awk -v name="$1" '$1 == name { print $5; exit }' \
        | { read -r hex && echo $((16#$hex)) || true; }
}

stack=$(section .stack)
rwtext=$(section .rwtext)
text=$(section .text)
rodata=$(section .rodata)
data=$(section .data)
bss=$(section .bss)
for v in stack rwtext text rodata data bss; do
    [ -n "${!v}" ] || { echo "sizes: no .$v section in $elf" >&2; exit 2; }
done

slot=$(awk -F, '$1 ~ /^ota_0 *$/ { gsub(/ /, "", $5); print $5 }' partitions.csv)
[ -n "$slot" ] || { echo "sizes: no ota_0 in partitions.csv" >&2; exit 2; }
slot=$((slot))

image_bytes=
if [ -f "$image" ]; then
    image_bytes=$(wc -c < "$image")
fi

rows=$(
    printf '.stack|%d|at least %d\n' "$stack" "$STACK_MIN"
    printf '.rwtext|%d|comes off the stack\n' "$rwtext"
    printf '.data + .bss|%d|\n' $((data + bss))
    printf '.text + .rodata|%d|\n' $((text + rodata))
    if [ -n "$image_bytes" ]; then
        printf 'image|%d|at most %d (ota_0), %d free\n' "$image_bytes" "$slot" $((slot - image_bytes))
    fi
)
echo "$rows" | awk -F'|' '{ printf "%-16s %8d bytes  %s\n", $1, $2, $3 }'
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
    {
        echo '| | bytes | limit |'
        echo '| --- | ---: | --- |'
        echo "$rows" | awk -F'|' '{ printf "| `%s` | %d | %s |\n", $1, $2, $3 }'
    } >> "$GITHUB_STEP_SUMMARY"
fi

fail=0
if [ "$stack" -lt "$STACK_MIN" ]; then
    echo "sizes: .stack is $stack bytes, under $STACK_MIN: a static or code in RAM took it (agents/sizes.md)" >&2
    fail=1
fi
if [ -n "$image_bytes" ]; then
    if [ "$image_bytes" -gt "$slot" ]; then
        echo "sizes: the image is over the ota_0 slot of $slot bytes" >&2
        fail=1
    fi
else
    echo "sizes: no $image, the image is not checked"
fi
exit $fail

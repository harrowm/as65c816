#!/usr/bin/env bash
# Build every example and put the programs on a ProDOS disk image for an Apple IIgs emulator.
#
#   examples/build-disk.sh [-o DISK.po] [-i EXISTING.po] [-v VOLUME]
#
# Each subfolder of examples/ may hold, for a program NAME:
#   NAME-as65c816.s  with NAME.toml   built by this assembler (native syntax)
#   FOLDER-VARIANT-as65c816.s          a variant of the native program (3dcube-sin: its sine table by
#                                      sin()), built with FOLDER.toml, and called CUBE.SIN.SYSTEM
#   NAME-asar.asm                      built by this assembler in asar's dialect (`--asar`)
#   NAME-ca65.s      with NAME.cfg     built by ca65 + ld65, if they are installed
#   NAME-wla.s                         built by this assembler in WLA-DX's dialect (`--dialect wla`)
#   NAME-merlin.s                      built by this assembler in Merlin 32's dialect (`--dialect merlin`)
# (The dialects of an example assemble to the same bytes, so any of them runs the same;
# having all of them on the disk lets you check that on the machine. The WLA-DX ROM is padded out
# to its bank size; it is cut to the size of the Merlin program when there is one.)
#
# Each program is a ProDOS 8 system file (type $FF, a name ending `.SYSTEM`, loaded and started at
# $2000), so GS/OS and ProDOS 8 launch it: double-click it in the Finder, or choose it in a program
# selector, or `-CUBE.N.SYSTEM` from BASIC. The name is the program's, then the dialect (N native, A asar,
# C ca65, W WLA-DX, M Merlin): CUBE.N.SYSTEM. The programs end by asking ProDOS 8 to QUIT, back to whatever started them.
# `-i` adds the programs to a copy of a disk you already have (a ProDOS or GS/OS system disk) so the
# result can be started directly; without it the volume is blank and not bootable: start the emulator
# from your system disk and mount this one as a second drive.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$here")
out="$here/examples.po"
base=""
volume="EXAMPLES"
while getopts "o:i:v:h" opt; do
  case $opt in
    o) out=$OPTARG ;;
    i) base=$OPTARG ;;
    v) volume=$OPTARG ;;
    *) sed -n '2,15p' "$0"; exit 2 ;;
  esac
done

asm=${AS65C816:-}
if [ -z "$asm" ]; then
  # Always build: an old binary would not know the layout options these examples use.
  (cd "$root" && cargo build --release -q) && asm="$root/target/release/as65c816"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
files=()

# ProDOS names are 15 characters at most: `3dcube`, native, is CUBE.N.SYSTEM (`3d` dropped, 6 letters).
# A variant of a program (`3dcube-sin`) is named for the variant instead of the dialect: CUBE.SIN.SYSTEM.
prodos_name() {
  local dir=$1 variant=$2 stem
  stem=$(sed -E 's/^[0-9]+d?//' <<<"$dir" | tr '[:lower:]' '[:upper:]' | tr -c 'A-Z0-9\n' '.' | cut -c1-6)
  printf '%s.%s.SYSTEM' "$stem" "$variant"
}
variant_of() { # FOLDER NAME -> N for the program itself, or the upper-case tail (SIN) for a variant
  local tail=${2#"$1"}
  if [ -z "$tail" ]; then echo N; else tr '[:lower:]' '[:upper:]' <<<"${tail#-}" | tr -c 'A-Z0-9\n' '.' | cut -c1-8; fi
}

# Our assemblers write the image from address 0, and a BIN file must start at its load address.
# (A program with no direct-page data starts at $2000 already.)
from_2000() {
  if cmp -s -n 8192 "$1" /dev/zero; then tail -c +$((0x2000 + 1)) "$1" >"$1.2000" && mv "$1.2000" "$1"; fi
}

add() { # DIR VARIANT BINARY
  local name; name=$(prodos_name "$1" "$2")
  files+=("$name:$3:0xFF:0x0000")
  printf '  %-16s %6d bytes\n' "$name" "$(wc -c <"$3")"
}

for dir in "$here"/*/; do
  dir=${dir%/}; folder=$(basename "$dir")
  # A folder with a `.no-disk` file holds a program that is not a ProDOS 8 system file (an OMF load file).
  [ -f "$dir/.no-disk" ] && { echo "$folder (not a system file: skipped)"; continue; }
  echo "$folder"
  shopt -s nullglob
  for src in "$dir"/*-as65c816.s; do
    name=$(basename "$src" -as65c816.s)
    variant=$(variant_of "$folder" "$name")
    # (A variant uses the layout of its program: 3dcube-sin.s is built with 3dcube.toml.)
    args=()
    if [ -f "$dir/$name.toml" ]; then args=(--config "$dir/$name.toml")
    elif [ -f "$dir/$folder.toml" ]; then args=(--config "$dir/$folder.toml"); fi
    if "$asm" build "$src" --no-project ${args[@]+"${args[@]}"} -o "$work/$name-nat.bin" 2>"$work/err"; then
      from_2000 "$work/$name-nat.bin"; add "$folder" "$variant" "$work/$name-nat.bin"
    else echo "  FAILED: $(basename "$src")"; head -5 "$work/err" | sed 's/^/    /'; fi
  done
  for src in "$dir"/*-asar.asm; do
    if "$asm" build "$src" --no-project --asar -o "$work/$folder-asar.bin" 2>"$work/err"; then
      from_2000 "$work/$folder-asar.bin"; add "$folder" A "$work/$folder-asar.bin"
    else echo "  FAILED: $(basename "$src")"; head -5 "$work/err" | sed 's/^/    /'; fi
  done
  merlin_size=0
  for src in "$dir"/*-merlin.s; do
    if "$asm" build "$src" --no-project --dialect merlin -o "$work/$folder-merlin.bin" 2>"$work/err"; then
      merlin_size=$(wc -c <"$work/$folder-merlin.bin")
      from_2000 "$work/$folder-merlin.bin"; add "$folder" M "$work/$folder-merlin.bin"
    else echo "  FAILED: $(basename "$src")"; head -5 "$work/err" | sed 's/^/    /'; fi
  done
  for src in "$dir"/*-wla.s; do
    if "$asm" build "$src" --no-project --dialect wla -o "$work/$folder-wla.bin" 2>"$work/err"; then
      [ "$merlin_size" -gt 0 ] && { head -c "$merlin_size" "$work/$folder-wla.bin" >"$work/$folder-wla.cut" && mv "$work/$folder-wla.cut" "$work/$folder-wla.bin"; }
      from_2000 "$work/$folder-wla.bin"; add "$folder" W "$work/$folder-wla.bin"
    else echo "  FAILED: $(basename "$src")"; head -5 "$work/err" | sed 's/^/    /'; fi
  done
  for src in "$dir"/*-ca65.s; do
    name=$(basename "$src" -ca65.s)
    if command -v ca65 >/dev/null && command -v ld65 >/dev/null && [ -f "$dir/$name.cfg" ]; then
      ca65 "$src" -o "$work/$folder.o" && ld65 -C "$dir/$name.cfg" -o "$work/$folder-ca65.bin" "$work/$folder.o" \
        && add "$folder" C "$work/$folder-ca65.bin"
    else
      echo "  (ca65/ld65 not installed: skipping $(basename "$src"))"
    fi
  done
  shopt -u nullglob
done

if [ ${#files[@]} -eq 0 ]; then echo "nothing was built" >&2; exit 1; fi
if [ -n "$base" ]; then cp "$base" "$out"; else python3 -I "$here/prodos.py" new "$out" --name "$volume"; fi
python3 -I "$here/prodos.py" add "$out" "${files[@]}"
echo "wrote $out"
python3 -I "$here/prodos.py" ls "$out"

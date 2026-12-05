#!/bin/sh
# Brings an icon of the free Hugeicons set (stroke-rounded, MIT: LICENSE.md) into the editor:
# copies it to crates/motioon-editor/assets/icons/<name>.svg. Its color is already
# `currentColor`, so the editor tints it. Register it in crates/motioon-editor/src/icons.rs after.
#
#   resources/hugeicons/use-icon.sh <set icon> [<name in the editor>]
#   resources/hugeicons/use-icon.sh delete-02 trash-2
#
# Find one by what it is: ls resources/hugeicons/stroke-rounded | grep -i <word>
set -eu
here=$(cd "$(dirname "$0")" && pwd)
icon=$1
name=${2:-$1}
src="$here/stroke-rounded/$icon.svg"
[ -f "$src" ] || { echo "no stroke-rounded/$icon.svg in the set" >&2; exit 1; }
dst="$here/../../crates/motioon-editor/assets/icons/$name.svg"
cp "$src" "$dst"
echo "stroke-rounded/$icon -> assets/icons/$name.svg"

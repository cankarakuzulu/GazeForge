#!/bin/sh
# usage: sh tests/run_gates.sh GODOT WORK LIBRARY.glb CHARACTER.glb [CHARACTER.glb ...]
# Runs every test of this project on every path it has: copies the addons and tests into WORK (its addons, tests,
# chars, anim, reports and .godot folders are replaced), imports the characters with the GazeForge plugin and the
# humanoid animation LIBRARY.glb (Quaternius' Universal Animation Library rig) with a bone map, then runs each test that
# applies to a character (read from its glTF extensions) once on the editor import (res://chars/NAME.glb) and once at
# run time (the CHARACTER.glb path as given, so give it absolute), the physics and cloth tests a third time through the
# gazeforge_physics extension alone; rest_parity_test.gd and humanoid_test.gd compare both paths in one run. A
# character with animations is imported with the key optimizer off (rest_parity_test.gd). A run passes on its test's
# PASS line with no SCRIPT ERROR in its output; the last line says ALL PASS only when every run passed, and the exit
# code is the number of runs that did not.

GODOT=$1
WORK=$2
LIB=$3
shift 3
HERE=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$WORK"
rm -rf "$WORK/addons" "$WORK/tests" "$WORK/chars" "$WORK/anim" "$WORK/reports" "$WORK/.godot"
cp -r "$HERE/addons" "$HERE/tests" "$HERE/project.godot" "$WORK/"
mkdir -p "$WORK/chars" "$WORK/anim" "$WORK/reports"
cp "$LIB" "$WORK/anim/library.glb"
for c in "$@"; do
	cp "$c" "$WORK/chars/"
done
cd "$WORK" || exit 1
REPORTS=$(cd reports && pwd -W 2>/dev/null || pwd)

json_has() {
	n=$(od -An -t u4 -j 12 -N 4 "chars/$1.glb" | tr -d ' ')
	head -c $((20 + n)) "chars/$1.glb" | tail -c "$n" | grep -a -q "$2"
}

for c in "$@"; do
	name=$(basename "$c" .glb)
	if json_has "$name" '"animations":\['; then
		"$GODOT" --headless --path . --script res://tests/key_optimizer_off.gd -- "res://chars/$name.glb" > /dev/null 2>&1
	fi
done
"$GODOT" --headless --path . --import 2>&1 | grep "GazeForge:"
"$GODOT" --headless --path . --script res://tests/retarget_setup.gd -- res://anim/library.glb res://anim/library_mapped.glb 2>&1 | grep "RETARGET"
"$GODOT" --headless --path . --import 2>&1 | grep "GazeForge:"

RUNS=0
FAILED=0
run() {
	label=$1
	tag=$2
	shift 2
	out=$("$GODOT" --headless --fixed-fps 60 --path . --script "$@" 2>&1)
	verdict=$(printf '%s\n' "$out" | grep -E "^$tag (PASS|FAIL)" | tail -n 1)
	errors=$(printf '%s\n' "$out" | grep -c "SCRIPT ERROR")
	RUNS=$((RUNS + 1))
	case "$verdict" in
	"$tag PASS"*)
		if [ "$errors" = 0 ]; then
			echo "PASS $label"
			return
		fi
		;;
	esac
	FAILED=$((FAILED + 1))
	echo "FAIL $label: ${verdict:-no verdict}; $errors script errors" | cut -c1-600
}

for c in "$@"; do
	name=$(basename "$c" .glb)
	editor="res://chars/$name.glb"
	if json_has "$name" '"GAZEFORGE_lod":'; then
		run "lod editor $name" LOD res://tests/lod_test.gd -- "$editor" "$REPORTS/lod_editor_$name.json"
		run "lod runtime $name" LOD res://tests/lod_test.gd -- "$c" "$REPORTS/lod_runtime_$name.json"
	fi
	if json_has "$name" '"GAZEFORGE_humanoid":'; then
		run "humanoid both $name" HUMANOID res://tests/humanoid_test.gd -- "$c" "$editor"
		run "rest parity both $name" "REST PARITY" res://tests/rest_parity_test.gd -- "$editor" "$c" "$REPORTS/rest_parity_$name.json"
		run "retarget editor $name" RETARGET res://tests/retarget_test.gd -- res://anim/library.glb res://anim/library_mapped.glb "$editor" "$REPORTS/retarget_editor_$name.json"
		run "retarget runtime $name" RETARGET res://tests/retarget_test.gd -- res://anim/library.glb res://anim/library_mapped.glb "$c" "$REPORTS/retarget_runtime_$name.json"
		if json_has "$name" '"GAZEFORGE_lod":'; then
			run "bounds editor $name" BOUNDS res://tests/bounds_test.gd -- res://anim/library_mapped.glb "$editor" "$REPORTS/bounds_editor_$name.json"
			run "bounds runtime $name" BOUNDS res://tests/bounds_test.gd -- res://anim/library_mapped.glb "$c" "$REPORTS/bounds_runtime_$name.json"
		fi
		if json_has "$name" '"cloth":\[{' && json_has "$name" '"springs":\[{'; then
			run "character editor $name" CHARACTER res://tests/character_test.gd -- "$editor" "$REPORTS/character_editor_$name.json"
			run "character runtime $name" CHARACTER res://tests/character_test.gd -- "$c" "$REPORTS/character_runtime_$name.json"
		fi
	fi
	if json_has "$name" '"springs":\[{'; then
		run "physics editor $name" PHYSICS res://tests/physics_test.gd -- "$editor" "$REPORTS/physics_editor_$name.json"
		run "physics runtime $name" PHYSICS res://tests/physics_test.gd -- "$c" "$REPORTS/physics_runtime_$name.json"
		run "physics standalone $name" PHYSICS res://tests/physics_test.gd -- "$c" "$REPORTS/physics_standalone_$name.json" standalone
	fi
	if json_has "$name" '"cloth":\[{'; then
		run "cloth editor $name" CLOTH res://tests/cloth_test.gd -- "$editor" "$REPORTS/cloth_editor_$name.json"
		run "cloth runtime $name" CLOTH res://tests/cloth_test.gd -- "$c" "$REPORTS/cloth_runtime_$name.json"
		run "cloth standalone $name" CLOTH res://tests/cloth_test.gd -- "$c" "$REPORTS/cloth_standalone_$name.json" standalone
	fi
done
run "skin runtime" RUNTIME res://tests/runtime_test.gd
run "skin import" IMPORT res://tests/import_test.gd

if [ "$FAILED" = 0 ]; then
	echo "GATES ALL PASS: $RUNS runs"
else
	echo "GATES FAIL: $FAILED of $RUNS runs"
fi
exit "$FAILED"

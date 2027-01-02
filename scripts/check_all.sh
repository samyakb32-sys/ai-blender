#!/usr/bin/env bash
# Checks every stage and every part of engine3d, one PASS/FAIL line each.
#
#   scripts/check_all.sh            # everything except the benchmark smoke run
#   CHECK_BENCH=1 scripts/check_all.sh
#
# PYTHON must point at an interpreter with the engine3d wheel, pytest and (for the
# Blender bridge) Blender on PATH; checks whose tools are missing report SKIP.
# GPU tests skip when no adapter is found; set E3_REQUIRE_GPU=1 to make them fail instead.
# Logs go to $CHECK_DIR (default: a temporary directory, printed at the end).
set -u
cd "$(dirname "$0")/.."
PY=${PYTHON:-python3}
D=${CHECK_DIR:-$(mktemp -d)}
mkdir -p "$D/logs" "$D/out"
fails=0
run() {
  local name=$1; shift
  if "$@" > "$D/logs/$name.log" 2>&1; then echo "PASS $name"
  else echo "FAIL $name ($D/logs/$name.log)"; fails=$((fails + 1)); fi
}
skip() { echo "SKIP $1 ($2)"; }

# Rust: format, lints (both boolean kernels), tests incl. doctests, schemas up to date.
run fmt cargo fmt --check
run clippy cargo clippy --workspace --all-targets -- -D warnings
run clippy_boolmesh cargo clippy -p engine3d-cli --no-default-features --features boolmesh --all-targets -- -D warnings
run build_release cargo build --release -p engine3d-cli
run tests cargo test --workspace
# Random and damaged input against the debug build (overflow checks on).
run fuzz bash -c "cargo build -q -p engine3d-cli && $PY scripts/fuzz.py --seconds 20"
# And many more edits with the fast one.
run fuzz_fast $PY scripts/fuzz.py --seconds 20 --seed 7 --exe target/release/engine3d
run schemas_current bash -c "./target/release/engine3d schema --write '$D/out/schemas' && diff -r '$D/out/schemas' schemas"

# Stage examples. Some contain one deliberately rejected request, so the CLI exits 1;
# the check is that exactly the documented error codes come back and nothing else fails.
example() {
  local file=$1 expect=$2 assets=${3:-} out="$D/out/$(basename "$1" .jsonl)"
  mkdir -p "$out"
  ./target/release/engine3d apply "$file" --out "$out" --assets "${assets:-$out}" > "$out/responses.jsonl"
  "$PY" - "$out/responses.jsonl" "$expect" <<'PYEOF'
import json, sys
rs = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
# A refused request, or an output that failed.
bad = [x for r in rs for x in ([r] if not r.get("ok") else r.get("outputs", [])) if not x.get("ok")]
codes = [(x.get("error") or {}).get("code") for x in bad]
want = [c for c in sys.argv[2].split(",") if c]
print(len(rs), "responses; rejected:", codes)
assert rs and codes == want, f"rejections {codes}, want {want}"
PYEOF
}
run example_stage1 example examples/stage1_instances.jsonl PARENT_CYCLE
run example_stage3 example examples/stage3_studio.jsonl ""
run example_stage4 example examples/stage4_plate.jsonl UNKNOWN_TAG
run example_stage5 example examples/stage5_arm.jsonl IN_USE
run example_smooth_shapes example examples/smooth_shapes.jsonl ""
run example_glass example examples/glass.jsonl ""
run example_area_lights example examples/area_lights.jsonl ""
run example_painted_fox example examples/painted_fox.jsonl ""
run example_cafe example examples/cafe.jsonl INVALID_VALUE
run example_sky example examples/sky.jsonl INVALID_VALUE
run example_cloth example examples/cloth.jsonl INVALID_VALUE
run example_character example examples/character.jsonl INVALID_VALUE
run example_wave example examples/wave.jsonl INVALID_VALUE
run example_follow example examples/follow.jsonl INVALID_VALUE
run example_animals example examples/animals.jsonl INVALID_VALUE
run example_creatures example examples/creatures.jsonl INVALID_VALUE
run example_birds example examples/birds.jsonl INVALID_VALUE
run example_city example examples/city.jsonl INVALID_VALUE
run example_sculpt example examples/sculpt.jsonl INVALID_VALUE
run example_lens example examples/lens.jsonl UNKNOWN_NODE
run example_tear example examples/tear.jsonl INVALID_VALUE
run example_baked example examples/baked.jsonl INVALID_VALUE
run example_game example examples/game.jsonl INVALID_VALUE
run example_exr example examples/exr.jsonl INVALID_VALUE
run example_limp example examples/limp.jsonl INVALID_VALUE
run example_riders example examples/riders.jsonl INVALID_VALUE
run example_perching example examples/perching.jsonl INVALID_VALUE
run example_feathers example examples/feathers.jsonl INVALID_VALUE
run example_landing example examples/landing.jsonl INVALID_VALUE
    run example_flock example examples/flock.jsonl INVALID_VALUE
    run example_tracks example examples/tracks.jsonl INVALID_VALUE
    run example_lamps example examples/lamps.jsonl INVALID_VALUE
run example_travel example examples/travel.jsonl INVALID_OP
run example_models example examples/models.jsonl INVALID_VALUE
run example_terrace example examples/terrace.jsonl DUPLICATE_ID
run example_cafe_front example examples/cafe_front.jsonl INVALID_VALUE
run example_bracket example examples/bracket.jsonl INVALID_VALUE
run example_parts example examples/parts.jsonl INVALID_VALUE
run example_laser_cut example examples/laser_cut.jsonl INVALID_VALUE
run example_cad_file example examples/cad_file.jsonl INVALID_VALUE
run example_draft example examples/draft.jsonl INVALID_VALUE
run example_printing example examples/printing.jsonl INVALID_VALUE
run example_logos example examples/logos.jsonl EMPTY_RESULT examples/assets
run example_drawings example examples/drawings.jsonl INVALID_VALUE
run example_compose example examples/compose.jsonl UNKNOWN_NODE
run example_floor_plan example examples/floor_plan.jsonl INVALID_VALUE
run example_track example examples/track.jsonl INVALID_VALUE examples
if command -v ffmpeg > /dev/null; then run example_videos example examples/videos.jsonl IO
else skip example_videos "ffmpeg not installed"; fi
run example_labels example examples/labels.jsonl UNKNOWN_NODE
run example_decals example examples/decals.jsonl INVALID_VALUE
run example_bake example examples/bake.jsonl INVALID_VALUE
run example_paint example examples/paint.jsonl INVALID_VALUE
run example_home_things example examples/home_things.jsonl INVALID_OP
run example_scans example examples/scans.jsonl INVALID_VALUE examples/assets
run example_layers example examples/layers.jsonl INVALID_VALUE
run example_cutout example examples/cutout.jsonl INVALID_VALUE
run example_lantern example examples/lantern.jsonl INVALID_VALUE
run example_speak example examples/speak.jsonl INVALID_VALUE
run example_finishes example examples/finishes.jsonl INVALID_VALUE
run example_cartoon example examples/cartoon.jsonl INVALID_VALUE
run example_grade example examples/grade.jsonl INVALID_VALUE
run example_scripts example examples/scripts.jsonl INVALID_VALUE
run example_trees example examples/trees.jsonl INVALID_VALUE
run example_see_through example examples/see_through.jsonl INVALID_VALUE
run example_loft example examples/loft.jsonl INVALID_VALUE
run example_along example examples/along.jsonl INVALID_VALUE
run example_hero example examples/hero.jsonl INVALID_VALUE
run example_water example examples/water.jsonl ""
run example_floating example examples/floating.jsonl INVALID_VALUE
run example_soft example examples/soft.jsonl INVALID_VALUE
run example_lightning example examples/lightning.jsonl INVALID_VALUE
run example_modify example examples/modify.jsonl INVALID_VALUE
run example_retopo example examples/retopo.jsonl INVALID_VALUE
run example_breaking example examples/breaking.jsonl INVALID_VALUE
run example_walk example examples/walk.jsonl INVALID_VALUE
run example_people example examples/people.jsonl INVALID_VALUE
run example_portrait example examples/portrait.jsonl ""
run example_swing example examples/swing.jsonl INVALID_VALUE
run example_carry example examples/carry.jsonl INVALID_VALUE
run example_cafe example examples/cafe.jsonl INVALID_VALUE
run example_dance example examples/dance.jsonl INVALID_VALUE examples/assets
run example_film example examples/film.jsonl INVALID_VALUE
run example_exchange example examples/exchange.jsonl INVALID_VALUE
run example_bent example examples/bent.jsonl INVALID_OP examples/assets
run example_garden example examples/garden.jsonl INVALID_OP examples/assets
run example_relics example examples/relics.jsonl INVALID_OP examples/assets
run example_digger example examples/digger.jsonl INVALID_OP examples/assets
run example_meadow_toy example examples/meadow_toy.jsonl INVALID_OP examples/assets
run example_sketch_shelf example examples/sketch_shelf.jsonl INVALID_OP examples/assets
run example_weave example examples/weave.jsonl INVALID_OP examples/assets
run example_blend_file example examples/blend_file.jsonl INVALID_VALUE examples/assets
run example_to_blender example examples/to_blender.jsonl INVALID_VALUE
run example_materials example examples/materials.jsonl ""
run example_hair example examples/hair.jsonl INVALID_VALUE
run example_fire example examples/fire.jsonl INVALID_VALUE
run example_particles example examples/particles.jsonl INVALID_VALUE
run example_camera example examples/camera.jsonl UNKNOWN_NODE
run example_photo example examples/photo.jsonl IO examples
run example_physics example examples/physics.jsonl UNKNOWN_NODE
run example_joints example examples/joints.jsonl INVALID_VALUE
run example_ropes example examples/ropes.jsonl INVALID_VALUE
run example_cuts example examples/cuts.jsonl INVALID_VALUE
run example_animate example examples/animate.jsonl INVALID_VALUE
run example_night example examples/night.jsonl INVALID_VALUE
run example_screens example examples/screens.jsonl INVALID_VALUE
run example_flat example examples/flat.jsonl INVALID_VALUE
run example_unwrap example examples/unwrap.jsonl INVALID_VALUE
run example_low_poly example examples/low_poly.jsonl INVALID_VALUE
run example_landscape example examples/landscape.jsonl INVALID_VALUE
run example_lake example examples/lake.jsonl INVALID_VALUE
run example_meadow example examples/meadow.jsonl INVALID_VALUE
run example_beach example examples/beach.jsonl WRONG_KIND
run example_ocean example examples/ocean.jsonl INVALID_VALUE
run example_machines example examples/machines.jsonl INVALID_VALUE
run example_web_page example examples/web_page.jsonl UNKNOWN_CAMERA
if node -e 'require("playwright")' 2> /dev/null; then
  run web_page_opens node scripts/check_page.js "$D/out/web_page/park.html"
else skip web_page_opens "no Playwright for node"; fi
run example_formulas example examples/formulas.jsonl INVALID_VALUE
run example_faces example examples/faces.jsonl UNKNOWN_TAG
run example_gears example examples/gears.jsonl INVALID_VALUE
run example_bevel example examples/bevel_after_boolean.jsonl ""
run example_constraints example examples/constraints_dining.jsonl IN_USE
run example_constraint_rules example examples/constraints_rules.jsonl CONSTRAINT_UNREACHABLE
run example_constraint_orientation example examples/constraints_orientation.jsonl CONSTRAINT_CYCLE
run example_constraint_cameras example examples/constraints_cameras.jsonl WRONG_KIND
run example_final example examples/final.jsonl INVALID_VALUE
run example_constraint_groups example examples/constraints_groups.jsonl INVALID_VALUE
run example_turntable bash -c "mkdir -p '$D/out/tt' && ./target/release/engine3d apply docs/design/turntable.json --out '$D/out/tt'"
run example_stage6_mcp bash -c "./target/release/engine3d mcp --out '$D/out/mcp' < examples/stage6_mcp.jsonl > '$D/out/mcp.jsonl' && \
  $PY -c \"import json; rs=[json.loads(l) for l in open('$D/out/mcp.jsonl')]; assert len(rs) == 10 and all('error' not in r for r in rs), rs\""

# Python module, Blender bridge.
if "$PY" -c "import engine3d, pytest" 2>/dev/null; then run python_module "$PY" -m pytest -q crates/python/tests
else skip python_module "engine3d wheel or pytest not installed in $PY"; fi
if "$PY" -c "import engine3d, numpy, PIL" 2>/dev/null; then
  run example_reading_corner "$PY" examples/reading_corner.py "$D/out/corner" --draft
else skip example_reading_corner "engine3d wheel, numpy or pillow not installed in $PY"; fi
if command -v blender >/dev/null && "$PY" -c "import engine3d, pytest" 2>/dev/null; then
  run blender_bridge "$PY" -m pytest -q bridge/blender/tests
else skip blender_bridge "blender or the engine3d wheel missing"; fi

# Benchmark harness and agent suite (offline parts).
run agent_selftest python3 -m bench.e3bench.agent --selftest
run agent_scripted python3 -m bench.e3bench.agent --agent scripted --detail brief,full
if "$PY" -c "import pytest" 2>/dev/null; then run agent_pytest "$PY" -m pytest -q bench/tests
else skip agent_pytest "pytest not installed"; fi
run tokens python3 -m bench.e3bench.tokens
if [ "${CHECK_BENCH:-0}" = 1 ]; then
  run bench_smoke python3 -m bench.e3bench.runner --samples 3 --warmups 1 --out "$D/out/bench"
fi

echo "logs: $D/logs; failures: $fails"
exit $((fails > 0))

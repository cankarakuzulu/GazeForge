use serde_json::{Value, json};

use crate::Ctx;
use crate::commands::{obj, shape};
use crate::error::ApiError;

use super::Options;
use super::anim_clip;

fn text(description: &str) -> Value {
    json!({"type": "string", "minLength": 1, "description": description})
}

fn run(input: &Value, task: fn(&Options) -> Result<Value, String>) -> Result<Value, ApiError> {
    task(&super::api::options(input)).map_err(|e| ApiError::invalid(e).hint("commands.list shows the input schema of each animation command"))
}

pub fn sample_input() -> Value {
    obj(
        json!({"clip": text("path of a gazeforge-anim/1 clip file"),
               "t": {"type": "number", "description": "time in seconds; outside the clip it holds the first or last key"},
               "out": text("optional path to write the sampled pose as a gazeforge-pose/1 file"),
               "character": text("optional path of the character glb; a clip with reach tracks needs it (its rig)")}),
        &["clip", "t"],
    )
}

pub fn sample_output() -> Value {
    shape(json!({"pose": {"description": "gazeforge-pose/1: q_local / t_local per bone"},
                 "weights": {"type": "array", "description": "morph weights {mesh, target, v}"},
                 "values": {"description": "named values"}, "length": {"type": "number"}}))
}

pub fn sample(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    run(input, anim_clip::sample_command)
}

pub fn edit_input() -> Value {
    obj(
        json!({"clip": text("optional path of the clip to edit; without it the edit starts from an empty clip (30 fps, 2 s)"),
               "ops": {"type": "array", "minItems": 1, "items": {"type": "object"},
                       "description": "edits in order, the designer timeline's own: {op: new, name, fps, length} | {op: key, track, t, value, ease?, handles?} | {op: remove, picks} | {op: move, picks, dt} | {op: paste, picks, at} (copies the picked keys and events and pastes them with the same spacing, the first at time at) | {op: ease, picks, ease, handles?} | {op: length, length, fps} | {op: name, name} | {op: face, clip, start, take?} (a face take on the timeline; without take it moves the face track) | {op: face_remove} | {op: event, t, name}. track is a track header: {kind: bone, bone} (value q_local [x, y, z, w]), {kind: move, bone} (t_local [x, y, z]), {kind: weight, mesh, target} or {kind: value, name} (a number). picks is [{id, t}] with id bone/NAME, move/NAME, weight/MESH/TARGET, value/NAME, reach/END or event/NAME. A key snaps to the frame; handles are 4 numbers for the cubic ease"},
               "out": text("path to write the edited clip")}),
        &["ops", "out"],
    )
}

pub fn edit_output() -> Value {
    shape(json!({"ops": {"type": "integer"}, "tracks": {"type": "integer"}, "length": {"type": "number"}, "fps": {"type": "number"}, "out": {"type": "string"}}))
}

pub fn edit(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    let ops = input["ops"].as_array().cloned().unwrap_or_default();
    let base = match input["clip"].as_str() {
        Some(p) => serde_json::from_str(&std::fs::read_to_string(p).map_err(|e| ApiError::invalid(format!("{p}: {e}")))?).map_err(|e| ApiError::invalid(format!("{p}: {e}")))?,
        None => gf_geom::clip_edit::empty_clip("clip", 30.0, 2.0),
    };
    let out = input["out"].as_str().unwrap_or_default();
    anim_clip::edit_doc(base, &ops, out).map_err(|e| ApiError::invalid(e).hint("each op is one the designer timeline makes; the error names the op index"))
}

pub fn import_input() -> Value {
    obj(
        json!({"character": text("path of a .glb that holds the animation"),
               "animation": text("name of the animation in the file"),
               "out": text("path to write the clip"),
               "fps": {"type": "number", "minimum": 0.001, "description": "frame rate of the clip (default: estimated from the key times)"},
               "frames": {"type": "string", "enum": ["on", "off"], "description": "on: a key on every frame as in the file; off (default): keys reduced where linear interpolation holds"}}),
        &["character", "animation", "out"],
    )
}

pub fn import(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    run(input, anim_clip::import_command)
}

pub fn bake_input() -> Value {
    obj(
        json!({"clip": text("path of a gazeforge-anim/1 clip file"),
               "character": text("path of the character .glb to add the animation to"),
               "out": text("path to write the .glb with the animation"),
               "name": text("name of the animation in the .glb (default: the clip name)")}),
        &["clip", "character", "out"],
    )
}

pub fn bake(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    run(input, anim_clip::bake_command)
}

pub fn retarget_input() -> Value {
    obj(
        json!({"clip": text("path of a gazeforge-anim/1 clip file"),
               "from": text("path of the character .glb the clip was made on (its sha256 must equal the clip's character.glb_sha256 when the clip has one)"),
               "to": text("path of the character .glb to move the clip to"),
               "out": text("path to write the retargeted clip")}),
        &["clip", "from", "to", "out"],
    )
}

pub fn retarget_output() -> Value {
    shape(json!({"out": {"type": "string"}, "presets": {"description": "the humanoid map found on each skeleton, or null"},
                 "scale": {"type": "number", "description": "leg length of to / leg length of from"},
                 "renamed": {"description": "source bone -> target bone where the names differ"},
                 "skipped": {"type": "array", "description": "tracks the target cannot take, by track id"}}))
}

pub fn retarget(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    run(input, anim_clip::retarget_command)
}

pub fn capture_solve_input() -> Value {
    obj(
        json!({"take": text("path of a gazeforge-take/1 file whose frames carry 3D points (p3: [x, y, z, visibility] per point; space world or camera_cv, optional camera basis), or of a .bvh file (read as animation.bvh_take reads it)"),
               "up": text("for a .bvh take only: the file's up axis, y (default, the BVH convention) or z"),
               "character": text("path of the character .glb (a humanoid rig the humanoid map knows)"),
               "out": text("path to write the clip (gazeforge-anim/1; one key per solved frame before reduce)"),
               "name": text("clip name (default capture)"),
               "min_vis": text("points under this visibility are not used (0 to 1, default 0.5)"),
               "smooth": text("smooth the points over frames before the solve: a centred local line fit, Gaussian weights of this many frames (sigma; default 2, 0 = off)"),
               "ground": text("on (default) or off: find foot contacts, hold each contact foot on the floor with a reach track, and move the hips up and down so the highest contact foot is on the floor and every contact foot is within reach (in place: no travel); the floor is the lowest point of the character's feet and shoes in the rest pose, and a foot's height is its lowest skinned vertex (the foot and toe bones' vertices near the sole), or its joints when the character has no skinned mesh"),
               "reduce": text("on (default) or off: remove keys while every bone stays within reduce_deg and the hips within reduce_mm of the one-key-per-frame result at every frame"),
               "reduce_deg": text("rotation tolerance of the key reduction, degrees (default 0.5)"),
               "reduce_mm": text("translation tolerance of the key reduction, millimetres (default 2)")}),
        &["take", "character", "out"],
    )
}

pub fn capture_solve_output() -> Value {
    shape(json!({"out": {"type": "string"}, "preset": {"type": "string", "description": "the humanoid map found on the rig"},
                 "solved_frames": {"type": "integer"}, "skipped_frames": {"type": "array", "description": "frames without both hips and both shoulders"},
                 "keys": {"description": "keys written per bone (move/<hips> and reach/<foot> for grounding)"},
                 "sole_points": {"type": "integer", "description": "skinned vertices of the feet and shoes that the grounding measures (0 with ground off, or when the character has no skinned mesh)"},
                 "ground": {"description": "with ground on: contacts (frame runs per foot), take (leg length found in the take, metres), hips_dy_m (lowest and highest hips move); null with ground off"},
                 "reduced": {"description": "with reduce on: deg, mm, keys_before, keys_after, tracks (keys before and after per track), not_linear (tracks left as they are); null with reduce off"}}))
}

pub fn capture_solve(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    run(input, super::anim_capture::solve_command)
}

pub fn reduce_input() -> Value {
    obj(
        json!({"clip": text("path of the clip"),
               "out": text("path to write the reduced clip"),
               "deg": text("rotation tolerance, degrees (default 0.5)"),
               "mm": text("translation tolerance, millimetres (default 2)"),
               "glb": text("the clip's character; with it the tolerance holds at the limb ends in world space")}),
        &["clip", "out"],
    )
}

pub fn reduce_output() -> Value {
    shape(json!({"out": {"type": "string"},
                 "reduced": {"description": "deg, mm, space (limb_ends with a glb, else local), keys_before, keys_after, tracks (keys before and after per track), not_linear (bone and move tracks with a non-linear ease, left as they are), limb_ends (ends, max_deg, max_mm, rounds, keys_added, unresolved)"}}))
}

pub fn reduce(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    run(input, super::anim_capture::reduce_command)
}

pub fn bvh_take_input() -> Value {
    obj(
        json!({"bvh": text("path of the BVH file"),
               "out": text("path to write the take (gazeforge-take/1, world space)"),
               "up": text("the file's up axis: y (default, the BVH convention) or z")}),
        &["bvh", "out"],
    )
}

pub fn bvh_take_output() -> Value {
    shape(json!({"out": {"type": "string"}, "preset": {"type": "string"}, "joints": {"type": "integer"}, "frames": {"type": "integer"}, "fps": {"type": "number"},
                 "missing": {"description": "humanoid bones the take needs that the file does not have (their points are left empty)"}}))
}

pub fn bvh_take(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    run(input, super::anim_capture::bvh_take_command)
}

pub fn compare_input() -> Value {
    obj(
        json!({"a": text("path of the first clip (its frame times are the ones compared)"),
               "b": text("path of the second clip"),
               "character": text("path of the character .glb: adds world-space angles and samples reach tracks"),
               "bones": text("comma-separated bone names to compare (default every bone either clip turns)"),
               "out": text("path to write the report")}),
        &["a", "b"],
    )
}

pub fn compare_output() -> Value {
    shape(json!({"frames": {"type": "integer"}, "local": {"description": "angle between the clips' local rotations over every bone and frame: median_deg, p95_deg, max_deg"},
                 "world": {"description": "the same for world rotations (with character), or null"},
                 "step": {"description": "how much the local error changes from one frame to the next (jitter): median_deg, p95_deg, max_deg"},
                 "bones": {"description": "per bone: local and world statistics"}}))
}

pub fn compare(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    run(input, super::anim_capture::compare_command)
}

pub fn file_output() -> Value {
    shape(json!({"out": {"type": "string"}, "report": {"description": "what was written and what was skipped"}}))
}

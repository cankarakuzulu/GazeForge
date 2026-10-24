@tool
class_name GazeForgeCharacterExtension
extends GLTFDocumentExtension

const Humanoid := preload("res://addons/gazeforge_humanoid/gazeforge_humanoid_extension.gd")
const Physics := preload("res://addons/gazeforge_physics/gazeforge_physics_extension.gd")
const Lod := preload("res://addons/gazeforge/gazeforge_lod.gd")
const Rename := preload("res://addons/gazeforge/gazeforge_rename.gd")
const RestFixer := preload("res://addons/gazeforge/gazeforge_rest_fixer.gd")
const Settings := preload("res://addons/gazeforge/gazeforge_import_settings.gd")
const META := "gazeforge_character"
const SETTING_RENAME := "gazeforge/humanoid/rename_bones"
const SETTING_REST_FIX := "gazeforge/humanoid/runtime_rest_fix"
const HANDLED := [Lod.EXTENSION, Humanoid.EXTENSION, Physics.EXTENSION]


func _get_supported_extensions() -> PackedStringArray:
	return PackedStringArray(HANDLED)


func _import_post(state: GLTFState, root: Node) -> Error:
	var report := build(state, root)
	for e in report.get("errors", []):
		push_error("GazeForge: %s" % e)
	return OK


static func build(state: GLTFState, root: Node) -> Dictionary:
	var exts: Dictionary = state.json.get("extensions", {})
	if not HANDLED.any(func(e): return exts.has(e)):
		return {}
	var errors := PackedStringArray()
	var report := {"errors": errors}
	root.set_meta(META, true)
	var names := Humanoid.godot_names(state)
	var skeleton: Skeleton3D = null
	var map: BoneMap = null
	if exts.get(Humanoid.EXTENSION) is Dictionary:
		var h := Humanoid.build(root, exts[Humanoid.EXTENSION], names)
		if h.has("error"):
			errors.append("%s: %s; the character imports without a bone map" % [Humanoid.EXTENSION, h["error"]])
		else:
			skeleton = h["skeleton"]
			map = h["bone_map"]
			RestFixer.record_origin(root, skeleton)
	if exts.get(Physics.EXTENSION) is Dictionary and root.find_child(Physics.SIMULATOR, true, false) == null:
		var p := Physics.build(root, exts[Physics.EXTENSION], Physics.joint_names(state.json), Physics.pins_of(state, exts[Physics.EXTENSION]))
		if p.has("error"):
			errors.append("%s: %s; the character imports without its physics" % [Physics.EXTENSION, p["error"]])
		errors.append_array(p.get("errors", PackedStringArray()))
	if exts.get(Lod.EXTENSION) is Dictionary:
		var l := Lod.prepare(root, exts[Lod.EXTENSION], state.json, names)
		if l.has("error"):
			errors.append("%s: %s; every level imports visible" % [Lod.EXTENSION, l["error"]])
	# The editor import finds a node's import options by its path ("PATH:Character/Skeleton3D") after the extensions
	# ran, so renaming the skeleton node here would hide the bone map and rest fixer settings from it; there Godot's own
	# renamer makes it the unique GeneralSkeleton.
	if map != null and bool(ProjectSettings.get_setting(SETTING_RENAME, true)):
		report["rename"] = Rename.apply(root, skeleton, map, not Engine.is_editor_hint())
		if not Engine.is_editor_hint() and bool(ProjectSettings.get_setting(SETTING_REST_FIX, true)):
			report["rest_fix"] = RestFixer.apply(root, skeleton, map.profile, bool(Settings.setting(Settings.SETTING_SILHOUETTE, true)),
					float(Settings.setting(Settings.SETTING_THRESHOLD, 15.0)))
	report.merge(finish(root))
	return report


static func finish(root: Node) -> Dictionary:
	var errors := PackedStringArray()
	var origin := RestFixer.restore_origin(root)
	var physics := Physics.resolve(root)
	errors.append_array(physics["errors"])
	var lod := Lod.apply(root)
	if lod.has("error"):
		errors.append("%s: %s" % [Lod.EXTENSION, lod["error"]])
	return {"errors": errors, "origin": origin, "physics": physics, "lod": lod}

@tool
class_name GazeForgeImportSettings
extends RefCounted

const MARK := "gazeforge/configured"
const MAPS := "res://addons/gazeforge_humanoid/bone_maps/%s.tres"
const SETTING_AUTO := "gazeforge/import/auto_setup"
const SETTING_RENAME := "gazeforge/humanoid/rename_bones"
const SETTING_SILHOUETTE := "gazeforge/humanoid/fix_silhouette"
const SETTING_THRESHOLD := "gazeforge/humanoid/fix_silhouette_threshold_deg"


const DEFAULTS := {
	"gazeforge/import/auto_setup": true,
	"gazeforge/humanoid/rename_bones": true,
	"gazeforge/humanoid/fix_silhouette": true,
	"gazeforge/humanoid/fix_silhouette_threshold_deg": 15.0,
	"gazeforge/humanoid/runtime_rest_fix": true,
	"gazeforge/lod/fov_y_deg": 75.0,
	"gazeforge/lod/margin": 0.05,
	"gazeforge/lod/fade_mode": 0,
	"gazeforge/lod/bounds_reach": 1.25,
}


static func setting(name: String, default):
	return ProjectSettings.get_setting(name, default)


static func register_settings() -> void:
	for name in DEFAULTS:
		if not ProjectSettings.has_setting(name):
			ProjectSettings.set_setting(name, DEFAULTS[name])
		ProjectSettings.set_initial_value(name, DEFAULTS[name])
		var info := {"name": name, "type": typeof(DEFAULTS[name])}
		if name == "gazeforge/lod/fade_mode":
			info["hint"] = PROPERTY_HINT_ENUM
			info["hint_string"] = "Disabled,Self,Dependencies"
		ProjectSettings.add_property_info(info)


static func read_json(path: String) -> Dictionary:
	var f := FileAccess.open(path, FileAccess.READ)
	if f == null:
		return {}
	var parsed
	if path.get_extension().to_lower() == "glb":
		if f.get_length() < 20 or f.get_32() != 0x46546C67:
			return {}
		f.get_32()
		f.get_32()
		var length := f.get_32()
		f.get_32()
		parsed = JSON.parse_string(f.get_buffer(length).get_string_from_utf8())
	else:
		parsed = JSON.parse_string(f.get_as_text())
	return parsed if parsed is Dictionary else {}


static func godot_name(name: String) -> String:
	return name.validate_node_name()


# The importer puts the Skeleton3D where the skin's top joint hangs, named Skeleton3D; the import option key is the
# path from the scene's root node to it.
static func skeleton_path(json: Dictionary) -> String:
	var skins: Array = json.get("skins", [])
	var nodes: Array = json.get("nodes", [])
	if skins.is_empty():
		return ""
	var joints := {}
	for j in skins[0].get("joints", []):
		joints[int(j)] = true
	var parent := {}
	for i in nodes.size():
		for c in (nodes[i] as Dictionary).get("children", []):
			parent[int(c)] = i
	var top := -1
	for j in joints:
		if not joints.has(parent.get(j, -1)):
			top = j
			break
	if top < 0:
		return ""
	var names := PackedStringArray()
	var at: int = parent.get(top, -1)
	while at >= 0:
		names.insert(0, godot_name(str(nodes[at].get("name", "node%d" % at))))
		at = parent.get(at, -1)
	names.append("Skeleton3D")
	return "PATH:" + "/".join(names)


static func prepare(path: String) -> Dictionary:
	if not bool(setting(SETTING_AUTO, true)):
		return {"skipped": "auto setup off"}
	var lower := path.to_lower()
	if not (lower.ends_with(".glb") or lower.ends_with(".gltf")):
		return {}
	var json := read_json(path)
	var exts: Dictionary = json.get("extensions", {})
	if not (exts.has("GAZEFORGE_lod") or exts.has("GAZEFORGE_humanoid")):
		return {}
	var cf := ConfigFile.new()
	var import_path := path + ".import"
	var fresh := not FileAccess.file_exists(import_path)
	if not fresh and cf.load(import_path) != OK:
		return {"error": "cannot read %s" % import_path}
	if bool(cf.get_value("params", MARK, false)):
		return {"skipped": "already configured"}
	var done := {}
	# Godot treats a glb whose .import exists but lacks gltf/texture_map_mode as imported before 4.6 and maps its
	# textures the old way (EditorSceneFormatImporterGLTF::handle_compatibility_options), so a new file gets the
	# new-import default written out.
	if fresh:
		cf.set_value("params", "gltf/texture_map_mode", GLTFDocument.TEXTURE_MAP_MODE_REMAP_TO_STANDARD_MATERIAL)
	if exts.has("GAZEFORGE_lod"):
		cf.set_value("params", "meshes/generate_lods", false)
		done["generate_lods"] = false
	var humanoid = exts.get("GAZEFORGE_humanoid")
	if humanoid is Dictionary and not bool(setting(SETTING_RENAME, true)):
		done["bone_map"] = "none: %s is off" % SETTING_RENAME
	elif humanoid is Dictionary:
		var map_path := MAPS % str(humanoid.get("preset", ""))
		var node := skeleton_path(json)
		if not ResourceLoader.exists(map_path):
			push_error("GazeForge: %s has humanoid preset '%s' and no bone map ships for it (%s); it imports without retargeting" % [path, humanoid.get("preset"), map_path])
		elif node == "":
			push_error("GazeForge: %s has no skin, so no skeleton to retarget" % path)
		else:
			var subresources: Dictionary = cf.get_value("params", "_subresources", {})
			var nodes: Dictionary = subresources.get("nodes", {})
			var options: Dictionary = nodes.get(node, {})
			if options.get("retarget/bone_map") == null:
				options["retarget/bone_map"] = load(map_path)
				options["retarget/rest_fixer/fix_silhouette/enable"] = bool(setting(SETTING_SILHOUETTE, true))
				options["retarget/rest_fixer/fix_silhouette/threshold"] = float(setting(SETTING_THRESHOLD, 15.0))
				done["bone_map"] = map_path
				done["skeleton"] = node
			nodes[node] = options
			subresources["nodes"] = nodes
			cf.set_value("params", "_subresources", subresources)
	cf.set_value("params", MARK, true)
	if cf.save(import_path) != OK:
		return {"error": "cannot write %s" % import_path}
	return done

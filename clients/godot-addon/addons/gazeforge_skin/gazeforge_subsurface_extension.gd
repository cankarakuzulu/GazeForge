@tool
class_name GazeForgeSubsurfaceExtension
extends GLTFDocumentExtension

const EXTENSION := "GAZEFORGE_subsurface"
const DEFAULTS := {"strength": 0.5, "skin": true}


func _get_supported_extensions() -> PackedStringArray:
	return PackedStringArray([EXTENSION])


func _import_post_parse(state: GLTFState) -> Error:
	var materials_json: Array = state.json.get("materials", [])
	var materials := state.get_materials()
	for i in mini(materials_json.size(), materials.size()):
		var entry = materials_json[i]
		if not entry is Dictionary or not entry.get("extensions") is Dictionary:
			continue
		var ext = entry["extensions"].get(EXTENSION)
		if ext == null:
			continue
		if not materials[i] is BaseMaterial3D:
			push_error("%s: material %d '%s' is not a BaseMaterial3D; left as it is" % [EXTENSION, i, str(entry.get("name", ""))])
			continue
		apply(materials[i], ext if ext is Dictionary else {})
	state.set_materials(materials)
	return OK


static func apply(material: BaseMaterial3D, ext: Dictionary) -> void:
	material.subsurf_scatter_enabled = true
	material.subsurf_scatter_strength = clampf(float(ext.get("strength", DEFAULTS["strength"])), 0.0, 1.0)
	material.subsurf_scatter_skin_mode = bool(ext.get("skin", DEFAULTS["skin"]))

@tool
class_name GazeForgeLod
extends RefCounted

const EXTENSION := "GAZEFORGE_lod"
const META := "gazeforge_lod"
const SKELETON_META := "gazeforge_lod_skeleton"
const SETTING_FOV := "gazeforge/lod/fov_y_deg"
const SETTING_MARGIN := "gazeforge/lod/margin"
const SETTING_FADE := "gazeforge/lod/fade_mode"
const SETTING_REACH := "gazeforge/lod/bounds_reach"
const Physics := preload("res://addons/gazeforge_physics/gazeforge_physics_extension.gd")


static func setting(name: String, default):
	return ProjectSettings.get_setting(name, default)


static func prepare(root: Node, ext: Dictionary, json: Dictionary, names: Dictionary) -> Dictionary:
	var nodes: Array = json.get("nodes", [])
	var parts := []
	for part in ext.get("parts", []):
		var levels := PackedStringArray()
		for n in part.get("nodes", []):
			if int(n) < 0 or int(n) >= nodes.size():
				return {"error": "part %s names node %d, the file has %d" % [part.get("name"), int(n), nodes.size()]}
			var original := str(nodes[int(n)].get("name", ""))
			levels.append(str(names.get(original, original)))
		parts.append({"name": str(part.get("name", "")), "nodes": levels})
	var sizes: Array = ext.get("screen_sizes", [])
	var bounds: Dictionary = ext.get("bounds", {})
	if sizes.size() < 2 or parts.is_empty() or not bounds.has("min"):
		return {"error": "needs screen_sizes, parts and bounds"}
	var finest: Node3D = null
	for part in parts:
		finest = root.find_child(part["nodes"][0], true, false) as Node3D
		if finest != null:
			break
	if finest == null:
		return {"error": "no node %s in the scene" % parts[0]["nodes"][0]}
	var to_mesh := Physics.node_to(root, finest).affine_inverse()
	var lo := Physics.vec(bounds["min"])
	var hi := Physics.vec(bounds["max"])
	var box := to_mesh * AABB(lo, hi - lo)
	var data := {"parts": parts, "screen_sizes": sizes, "radius": float(bounds.get("radius", (hi - lo).length() * 0.5)),
			"height": hi.y - lo.y, "box_mesh": box, "anchor": -1}
	var skeleton := skeleton_of(finest)
	if skeleton != null and skeleton.get_bone_count() > 0:
		data["anchor"] = skeleton.get_parentless_bones()[0]
		skeleton.set_meta(SKELETON_META, true)
	root.set_meta(META, data)
	return data


static func skeleton_of(node: Node) -> Skeleton3D:
	var path: NodePath
	if node is MeshInstance3D:
		path = (node as MeshInstance3D).skeleton
	elif node is ImporterMeshInstance3D:
		path = (node as ImporterMeshInstance3D).skeleton_path
	if path.is_empty():
		return null
	return node.get_node_or_null(path) as Skeleton3D


static func switch_distances(data: Dictionary, fov_y_deg: float) -> PackedFloat64Array:
	var out := PackedFloat64Array()
	var half := tan(deg_to_rad(fov_y_deg) * 0.5)
	for s in (data["screen_sizes"] as Array).slice(1):
		out.append(float(data["radius"]) / (float(s) * half))
	return out


# Godot measures a node's distance from the centre of its AABB, and the levels' own boxes differ by millimetres: every
# level node gets the character's box as custom_aabb, so all switch at once (the head and body must, or the neck seam
# opens between levels). With the fade off the margins are hysteresis, equal on both sides of a switch. The same box
# replaces the skinned box Godot culls by, so it is a cube of bounds_reach heights each way around the character's
# centre: any pose a clip reaches from the root stays inside, and the centre the ranges measure from does not move.
static func apply(root: Node) -> Dictionary:
	if not root.has_meta(META):
		return {}
	var data: Dictionary = root.get_meta(META)
	var switch := switch_distances(data, float(setting(SETTING_FOV, 75.0)))
	var margin := float(setting(SETTING_MARGIN, 0.05))
	var fade := int(setting(SETTING_FADE, GeometryInstance3D.VISIBILITY_RANGE_FADE_DISABLED))
	var box := world_box(root, data)
	if box.has("error"):
		return box
	var aabb: AABB = box["aabb"]
	var reach := float(setting(SETTING_REACH, 1.25)) * float(data.get("height", aabb.size.y)) * Vector3.ONE
	aabb = AABB(aabb.get_center() - reach, reach * 2.0)
	var placed := 0
	var missing := PackedStringArray()
	for part in data["parts"]:
		var levels: PackedStringArray = part["nodes"]
		for k in levels.size():
			var node := root.find_child(levels[k], true, false) as GeometryInstance3D
			if node == null:
				missing.append(levels[k])
				continue
			var begin := 0.0 if k == 0 else switch[k - 1]
			var end := 0.0 if k >= switch.size() else switch[k]
			node.visibility_range_begin = begin
			node.visibility_range_end = end
			node.visibility_range_begin_margin = begin * margin
			node.visibility_range_end_margin = end * margin
			node.visibility_range_fade_mode = fade
			node.custom_aabb = Physics.node_to(root, node).affine_inverse() * aabb
			placed += 1
	for cloth in root.find_children("*", "SoftBody3D", true, false):
		var source := cloth.get_node_or_null(cloth.get("range_source")) as GeometryInstance3D if cloth.get("range_source") != null else null
		if source != null:
			cloth.visibility_range_begin = source.visibility_range_begin
			cloth.visibility_range_end = source.visibility_range_end
			cloth.visibility_range_begin_margin = source.visibility_range_begin_margin
			cloth.visibility_range_end_margin = source.visibility_range_end_margin
			cloth.visibility_range_fade_mode = source.visibility_range_fade_mode
	var out := {"nodes": placed, "switch_m": switch, "centre": aabb.get_center()}
	if not missing.is_empty():
		out["error"] = "no level nodes %s" % ", ".join(missing)
	return out


# The box is kept in the finest mesh's space and carried to the scene through the skeleton's top bone (rest times
# bind), so it follows wherever Godot's retarget import moves the skeleton (it drops the Character node's translation
# and folds its scale into the bones).
static func world_box(root: Node, data: Dictionary) -> Dictionary:
	var box: AABB = data["box_mesh"]
	var skeleton: Skeleton3D = null
	for s in root.find_children("*", "Skeleton3D", true, false):
		if s.has_meta(SKELETON_META):
			skeleton = s
			break
	var to_root := Transform3D.IDENTITY
	if skeleton != null and int(data["anchor"]) >= 0:
		var binds := Physics.bind_poses(root, skeleton)
		var anchor := int(data["anchor"])
		if not binds.has(anchor):
			return {"error": "no skin binds the skeleton's top bone %s" % skeleton.get_bone_name(anchor)}
		to_root = Physics.node_to(root, skeleton) * skeleton.get_bone_global_rest(anchor) * (binds[anchor] as Transform3D)
	else:
		var finest := root.find_child((data["parts"][0]["nodes"] as PackedStringArray)[0], true, false)
		if finest == null:
			return {"error": "no finest level node"}
		to_root = Physics.node_to(root, finest)
	return {"aabb": to_root * box}

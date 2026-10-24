@tool
class_name GazeForgePhysicsExtension
extends GLTFDocumentExtension

const EXTENSION := "GAZEFORGE_physics"
const SIMULATOR := "GazeForgeSprings"
const FRAME_NODE := "Character"
const PIN_LIMIT := 0.5
const COLLIDER_META := "gazeforge_collider"
const CHARACTER_META := "gazeforge_character"
const Cloth := preload("res://addons/gazeforge_physics/gazeforge_cloth.gd")


func _get_supported_extensions() -> PackedStringArray:
	return PackedStringArray([EXTENSION])


func _import_post(state: GLTFState, root: Node) -> Error:
	var ext = (state.json.get("extensions", {}) as Dictionary).get(EXTENSION)
	if not ext is Dictionary or root.has_meta(CHARACTER_META):
		return OK
	var result := build(root, ext, joint_names(state.json), pins_of(state, ext))
	if result.has("error"):
		push_error("%s: %s; the character imports without its physics" % [EXTENSION, result["error"]])
	for e in result.get("errors", []):
		push_error("%s: %s" % [EXTENSION, e])
	return OK


static func pins_of(state: GLTFState, ext: Dictionary) -> Dictionary:
	var pins := {}
	for c in ext.get("cloth", []):
		var nodes: Array = c.get("nodes", [])
		if not nodes.is_empty():
			pins[str(nodes[0])] = float_attribute(state, str(nodes[0]), str(c.get("pin", "_PIN")))
	return pins


static func float_attribute(state: GLTFState, node_name: String, attribute: String) -> PackedFloat32Array:
	var json: Dictionary = state.json
	var out := PackedFloat32Array()
	for node in json.get("nodes", []):
		if str(node.get("name", "")) != node_name or not node.has("mesh"):
			continue
		var prim: Dictionary = json["meshes"][int(node["mesh"])]["primitives"][0]
		if not prim.get("attributes", {}).has(attribute):
			return out
		var acc: Dictionary = json["accessors"][int(prim["attributes"][attribute])]
		var view: Dictionary = json["bufferViews"][int(acc["bufferView"])]
		var buf: PackedByteArray = state.buffers[int(view.get("buffer", 0))]
		var base := int(view.get("byteOffset", 0)) + int(acc.get("byteOffset", 0))
		var stride := int(view.get("byteStride", 4))
		for i in int(acc["count"]):
			out.append(buf.decode_float(base + i * stride))
		return out
	return out


static func joint_names(json: Dictionary) -> PackedStringArray:
	var out := PackedStringArray()
	var skins: Array = json.get("skins", [])
	var nodes: Array = json.get("nodes", [])
	if skins.is_empty():
		return out
	for n in skins[0].get("joints", []):
		out.append(str(nodes[int(n)].get("name", "")) if int(n) < nodes.size() else "")
	return out


static func build(root: Node, ext: Dictionary, names: PackedStringArray, pins := {}) -> Dictionary:
	var out := {}
	if not (ext.get("springs", []) as Array).is_empty():
		out = build_springs(root, ext, names)
		if out.has("error"):
			return out
	if not (ext.get("cloth", []) as Array).is_empty():
		var cloth := build_cloth(root, ext, pins)
		if cloth.has("error"):
			return cloth
		out.merge(cloth)
	var resolved := resolve(root)
	if not resolved["errors"].is_empty():
		out["errors"] = resolved["errors"]
	out["resolved"] = resolved
	return out


static func missing_bones(skeleton: Skeleton3D, colliders: Array) -> PackedStringArray:
	var out := PackedStringArray()
	for c in colliders:
		if skeleton.find_bone(str(c.get("bone", ""))) < 0:
			out.append(str(c.get("bone", "")))
	return out


static func build_cloth(root: Node, ext: Dictionary, pins: Dictionary) -> Dictionary:
	var colliders: Array = ext.get("colliders", [])
	var made := []
	for c in ext.get("cloth", []):
		var nodes: Array = c.get("nodes", [])
		if nodes.is_empty():
			continue
		var mi := root.find_child(str(nodes[0]), true, false) as Node3D
		var source := mesh_of(mi)
		if source.is_empty():
			return {"error": "cloth %s: no mesh node %s" % [str(c.get("wearable")), str(nodes[0])]}
		var array_mesh: ArrayMesh = source["mesh"]
		var skeleton := mi.get_node_or_null(source["skeleton"]) as Skeleton3D
		if skeleton == null:
			skeleton = mi.get_parent() as Skeleton3D
		var pin: PackedFloat32Array = pins.get(str(nodes[0]), PackedFloat32Array())
		if skeleton == null or source["skin"] == null or pin.size() != array_mesh.surface_get_array_len(0):
			return {"error": "cloth %s: needs a skinned mesh under a skeleton and one pin weight per vertex (%d weights, %d vertices)" % [str(c.get("wearable")), pin.size(), array_mesh.surface_get_array_len(0)]}
		var pinned := PackedInt32Array()
		for i in pin.size():
			if pin[i] >= PIN_LIMIT:
				pinned.append(i)
		var missing := missing_bones(skeleton, colliders)
		if not missing.is_empty():
			return {"error": "cloth %s: the skeleton has no bone for colliders %s" % [str(c.get("wearable")), ", ".join(missing)]}
		var to_skeleton := frame_to_skeleton(root, skeleton)
		var scale := to_skeleton.basis.get_scale().x
		var bodies := []
		for k in colliders:
			bodies.append({"bone": skeleton.find_bone(str(k["bone"])), "bone_name": str(k["bone"]), "radius_mesh": float(k.get("radius", 0.05)) * scale,
					"head_mesh": to_skeleton * vec(k.get("head")), "tail_mesh": to_skeleton * vec(k.get("tail"))})
		var cloth := Cloth.new()
		cloth.name = "%s_Cloth" % str(c.get("wearable", mi.name))
		cloth.cloth_mesh = array_mesh
		cloth.mesh_transform = mi.transform
		cloth.transform = mi.transform
		cloth.skin_source = source["skin"]
		cloth.pinned = pinned
		cloth.colliders = bodies
		mi.get_parent().add_child(cloth)
		cloth.owner = root
		cloth.skeleton_path = NodePath("..") if mi.get_parent() == skeleton else cloth.get_path_to(skeleton)
		cloth.range_source = cloth.get_path_to(mi)
		mi.visible = false
		made.append(cloth)
	return {"cloth": made}


static func build_springs(root: Node, ext: Dictionary, names: PackedStringArray) -> Dictionary:
	var springs: Array = ext.get("springs", [])
	var chains := []
	for s in springs:
		var joints: Array = s.get("joints", [])
		if joints.size() < 2:
			return {"error": "spring %s has fewer than two joints" % str(s.get("chain"))}
		var bone_names := PackedStringArray()
		for j in joints:
			if int(j) < 0 or int(j) >= names.size():
				return {"error": "spring %s names joint %d, the skin has %d" % [str(s.get("chain")), int(j), names.size()]}
			bone_names.append(names[int(j)])
		chains.append(bone_names)
	var skeleton := find_skeleton(root, chains[0][0])
	if skeleton == null:
		return {"error": "no Skeleton3D has the bone %s" % chains[0][0]}
	for bone_names in chains:
		for k in bone_names.size():
			var b := skeleton.find_bone(bone_names[k])
			if b < 0:
				return {"error": "the skeleton has no bone %s" % bone_names[k]}
			if k > 0 and skeleton.get_bone_parent(b) != skeleton.find_bone(bone_names[k - 1]):
				return {"error": "%s is not the child of %s, so it is not a chain" % [bone_names[k], bone_names[k - 1]]}
	var to_skeleton := frame_to_skeleton(root, skeleton)
	var world := world_scale(root, skeleton)
	var defaults: Dictionary = ext.get("spring_defaults", {})
	var sim := SpringBoneSimulator3D.new()
	sim.name = SIMULATOR
	skeleton.add_child(sim)
	sim.owner = root
	sim.setting_count = chains.size()
	for i in chains.size():
		sim.set_root_bone_name(i, chains[i][0])
		sim.set_end_bone_name(i, chains[i][chains[i].size() - 1])
		sim.set_root_bone(i, skeleton.find_bone(chains[i][0]))
		sim.set_end_bone(i, skeleton.find_bone(chains[i][chains[i].size() - 1]))
		sim.set_stiffness(i, float(defaults.get("stiffness", 1.0)))
		sim.set_drag(i, float(defaults.get("drag", 0.4)))
		sim.set_gravity(i, float(defaults.get("gravity", 0.1)))
		sim.set_radius(i, float(springs[i].get("hit_radius_m", defaults.get("hit_radius_m", 0.02))) * world)
		sim.set_enable_all_child_collisions(i, true)
	var missing := missing_bones(skeleton, ext.get("colliders", []))
	if not missing.is_empty():
		sim.free()
		return {"error": "the skeleton has no bone for colliders %s" % ", ".join(missing)}
	var made := 0
	var capsules := []
	var scale := to_skeleton.basis.get_scale().x
	for c in ext.get("colliders", []):
		var bone := skeleton.find_bone(str(c.get("bone", "")))
		var capsule := SpringBoneCollisionCapsule3D.new()
		capsule.name = "Collider_%s" % c.get("bone")
		sim.add_child(capsule)
		capsule.owner = root
		capsule.bone_name = str(c.get("bone"))
		capsule.bone = bone
		capsule.set_meta(COLLIDER_META, {"bone": bone, "head": to_skeleton * vec(c.get("head")), "tail": to_skeleton * vec(c.get("tail")),
				"radius": float(c.get("radius", 0.05)) * scale})
		capsules.append(capsule)
		made += 1
	var excluded := []
	for i in chains.size():
		excluded.append([])
	var shrunk := 0
	for i in chains.size():
		for r in springs[i].get("collider_radii", []):
			var k := int(r.get("collider", -1))
			if k < 0 or k >= capsules.size():
				return {"error": "spring %s shrinks collider %d, the file has %d" % [str(springs[i].get("chain")), k, capsules.size()]}
			if capsules[k] == null:
				continue
			var own := (capsules[k] as SpringBoneCollisionCapsule3D).duplicate() as SpringBoneCollisionCapsule3D
			own.name = "%s_chain%d" % [capsules[k].name, i]
			var data: Dictionary = (capsules[k].get_meta(COLLIDER_META) as Dictionary).duplicate()
			data["radius"] = float(r.get("radius", 0.0)) * scale
			own.set_meta(COLLIDER_META, data)
			sim.add_child(own)
			own.owner = root
			excluded[i].append(capsules[k])
			for other in chains.size():
				if other != i:
					excluded[other].append(own)
			shrunk += 1
	for i in chains.size():
		excluded[i].sort_custom(func(a, b): return a.get_index() < b.get_index())
		sim.set_exclude_collision_count(i, excluded[i].size())
		for e in excluded[i].size():
			sim.set_exclude_collision_path(i, e, NodePath(excluded[i][e].name))
	return {"simulator": sim, "chains": chains.size(), "colliders": made, "shrunk": shrunk}


# The editor import hands _import_post ImporterMeshInstance3D nodes (they become MeshInstance3D later); a run-time
# GLTFDocument scene has MeshInstance3D already.
static func mesh_of(node: Node) -> Dictionary:
	if node is MeshInstance3D and node.mesh is ArrayMesh:
		return {"mesh": node.mesh, "skin": node.skin, "skeleton": node.skeleton}
	if node is ImporterMeshInstance3D and node.mesh != null:
		return {"mesh": node.mesh.get_mesh(), "skin": node.skin, "skeleton": node.skeleton_path}
	return {}


static func find_skeleton(node: Node, bone: String) -> Skeleton3D:
	if node is Skeleton3D and (node as Skeleton3D).find_bone(bone) >= 0:
		return node
	for child in node.get_children():
		var found := find_skeleton(child, bone)
		if found != null:
			return found
	return null


static func frame_to_skeleton(root: Node, skeleton: Skeleton3D) -> Transform3D:
	var frame := root.find_child(FRAME_NODE, true, false) as Node3D
	if root is Node3D and root.name == FRAME_NODE:
		frame = root
	var up := Transform3D.IDENTITY
	var node: Node = skeleton
	while node != null and node != frame and node != root:
		if node is Node3D:
			up = (node as Node3D).transform * up
		node = node.get_parent()
	if node == frame or frame == null:
		return up.affine_inverse()
	var frame_up := Transform3D.IDENTITY
	var f: Node = frame
	while f != null and f != root:
		if f is Node3D:
			frame_up = (f as Node3D).transform * frame_up
		f = f.get_parent()
	return up.affine_inverse() * frame_up


# SpringBoneCollision3D applies position_offset, radius and mid_height in world units (rotated by the bone, not scaled by
# the skeleton), and the simulator's joint radius likewise: measured on Godot 4.7.2 with a skeleton scaled x2, a sphere's
# centre landed at offset / 2 in skeleton space and a chain settled at radius / 2 from it. The character's root carries
# its similarity scale, so every length is multiplied by the skeleton's scale in the imported scene; scaling the character
# again in a game leaves the colliders at the imported size.
static func world_scale(root: Node, skeleton: Skeleton3D) -> float:
	var basis := Basis.IDENTITY
	var node: Node = skeleton
	while node != null:
		if node is Node3D:
			basis = (node as Node3D).transform.basis * basis
		if node == root:
			break
		node = node.get_parent()
	return basis.get_scale().x


static func vec(a) -> Vector3:
	return Vector3(float(a[0]), float(a[1]), float(a[2])) if a is Array and a.size() == 3 else Vector3.ZERO


# Colliders are kept as points of the skin's mesh space and bone indices, and placed through the skin's bind poses, not
# the rests: Godot's retarget import renames the bones, rewrites rests and binds together and moves the Character's
# scale into the skeleton, after which a bone-local offset taken at import is wrong while bind * point stays where the
# skin draws it.
static func resolve(root: Node) -> Dictionary:
	var errors := PackedStringArray()
	var done := {"capsules": 0, "settings": 0, "cloth_colliders": 0, "errors": errors}
	for sim in root.find_children("*", "SpringBoneSimulator3D", true, false):
		var skeleton := sim.get_parent() as Skeleton3D
		if sim.name != SIMULATOR or skeleton == null:
			continue
		var count := skeleton.get_bone_count()
		for i in sim.setting_count:
			var a: int = sim.get_root_bone(i)
			var b: int = sim.get_end_bone(i)
			if a < 0 or a >= count or b < 0 or b >= count:
				errors.append("spring setting %d has bones %d..%d, the skeleton has %d" % [i, a, b, count])
				continue
			sim.set_root_bone_name(i, skeleton.get_bone_name(a))
			sim.set_end_bone_name(i, skeleton.get_bone_name(b))
			sim.set_root_bone(i, a)
			sim.set_end_bone(i, b)
			done["settings"] += 1
		var binds := bind_poses(root, skeleton)
		for cap in sim.get_children():
			if not (cap is SpringBoneCollisionCapsule3D and cap.has_meta(COLLIDER_META)):
				continue
			var p := place(root, skeleton, binds, cap.get_meta(COLLIDER_META))
			if p.has("error"):
				errors.append("capsule %s: %s" % [cap.name, p["error"]])
				continue
			cap.bone_name = p["name"]
			cap.bone = p["bone"]
			cap.radius = p["radius"]
			cap.mid_height = p["mid_height"]
			cap.position_offset = p["offset"]
			cap.rotation_offset = p["rotation"]
			done["capsules"] += 1
	for cloth in root.find_children("*", "SoftBody3D", true, false):
		if cloth.get_script() != Cloth:
			continue
		var skeleton := cloth.get_node_or_null(cloth.skeleton_path) as Skeleton3D
		if skeleton == null:
			errors.append("cloth %s has no skeleton at %s" % [cloth.name, cloth.skeleton_path])
			continue
		var binds := bind_poses(root, skeleton)
		for c in cloth.colliders:
			var p := place(root, skeleton, binds, {"bone": c["bone"], "head": c["head_mesh"], "tail": c["tail_mesh"], "radius": c["radius_mesh"]})
			if p.has("error"):
				errors.append("cloth %s collider %s: %s" % [cloth.name, c.get("bone_name"), p["error"]])
				continue
			c["bone_name"] = p["name"]
			c["head"] = p["head_local"]
			c["tail"] = p["tail_local"]
			c["radius"] = p["radius_local"]
			done["cloth_colliders"] += 1
	return done


static func place(root: Node, skeleton: Skeleton3D, binds: Dictionary, data: Dictionary) -> Dictionary:
	var b := int(data["bone"])
	if b < 0 or b >= skeleton.get_bone_count():
		return {"error": "bone index %d, the skeleton has %d bones" % [b, skeleton.get_bone_count()]}
	if not binds.has(b):
		return {"error": "no skin of the skeleton binds bone %s" % skeleton.get_bone_name(b)}
	var bind: Transform3D = binds[b]
	var to_root := node_to(root, skeleton) * skeleton.get_bone_global_rest(b)
	var turn := to_root.basis.orthonormalized()
	var head: Vector3 = to_root * (bind * (data["head"] as Vector3))
	var tail: Vector3 = to_root * (bind * (data["tail"] as Vector3))
	var axis := turn.inverse() * (tail - head)
	return {"bone": b, "name": skeleton.get_bone_name(b), "offset": turn.inverse() * ((head + tail) * 0.5 - to_root.origin),
			"mid_height": axis.length(), "radius": float(data["radius"]) * (to_root.basis * bind.basis).get_scale().x,
			"rotation": Quaternion(Vector3.UP, axis.normalized()) if axis.length() > 1e-6 else Quaternion.IDENTITY,
			"head_local": bind * (data["head"] as Vector3), "tail_local": bind * (data["tail"] as Vector3),
			"radius_local": float(data["radius"]) * bind.basis.get_scale().x}


static func bind_poses(root: Node, skeleton: Skeleton3D) -> Dictionary:
	var out := {}
	for mi in root.find_children("*", "", true, false):
		var path: NodePath
		if mi is MeshInstance3D:
			path = (mi as MeshInstance3D).skeleton
		elif mi is ImporterMeshInstance3D:
			path = (mi as ImporterMeshInstance3D).skeleton_path
		else:
			continue
		var skin: Skin = mi.skin
		if skin == null or path.is_empty() or mi.get_node_or_null(path) != skeleton:
			continue
		for j in skin.get_bind_count():
			var bone := skin.get_bind_bone(j)
			if bone < 0:
				bone = skeleton.find_bone(skin.get_bind_name(j))
			if bone >= 0 and not out.has(bone):
				out[bone] = skin.get_bind_pose(j)
	return out


static func node_to(root: Node, node: Node) -> Transform3D:
	var t := Transform3D.IDENTITY
	var at := node
	while at != null and at != root:
		if at is Node3D:
			t = (at as Node3D).transform * t
		at = at.get_parent()
	return t

extends SceneTree

# usage: godot --headless --fixed-fps 60 --path clients/godot-addon --script res://tests/character_test.gd -- CHARACTER.glb [REPORT.json]
# CHARACTER.glb is a GazeForge export with a humanoid body rig, a cloth item and spring-bone hair (made by the exporter,
# not shipped). A res:// path is loaded as the editor imported it with the GazeForge plugin (the bones renamed to Godot's
# humanoid profile and the rest fixed by Godot's retarget import); any other path is loaded at run time through the
# GazeForge runtime (bones renamed and the rest fixed by the addon). The rest fix re-poses the arms, so every reference
# below is rigid against the bone it checks. Passes when:
# - the profile's required bones exist by their profile names on the skeleton GeneralSkeleton, and nothing GazeForge
#   logged an error; the hips' rest stands within 1 mm of where the file's scene stands the bone mapped to Hips (the
#   rest fix drops the Character node's translation, the addon puts it back);
# - every collider of the file became a capsule on a bone of the skeleton (none skipped), named as the file's bone after
#   the rename, with the file's radius; and each capsule keeps its place on its bone: its distances to its bone's head
#   and its child bones' heads at rest match the file's within 1 mm, and so do its distances to the twelve nearest
#   vertices weighted wholly (0.999) to its bone, drawn through Godot's skin, where the bone has four such vertices;
# - every spring chain became a setting whose root, end and joints are bones of the skeleton, and turning the bone the
#   first chain hangs from 60 degrees makes its tip lag more than 5 mm with the simulator on; and turning that bone both
#   ways, the chains' joints go into the capsules they collide with (each chain's own exclusions applied) by less than
#   half as much as with the capsules removed (when that is more than 5 mm; joints within 3 cm of their chain's root are
#   left out);
# - the cloth item became a GazeForgeCloth pinning the vertices with _PIN >= 0.5; its pinned points sit within 1 mm of
#   where the item's own skin draws the same vertex (matched by position: the editor import reorders vertices); and
#   bending the spine 35 degrees either way, its free cloth (further than 10 cm from a pin) reaches at most 1 mm deeper
#   into the capsule bodies than at rest, and less than half as deep as with the bodies' collision off (when that is
#   more than 5 mm).

const Runtime := preload("res://addons/gazeforge/gazeforge_runtime.gd")
const Cloth := preload("res://addons/gazeforge_physics/gazeforge_cloth.gd")
const ErrorLog := preload("res://tests/error_log.gd")
const REQUIRED := ["Hips", "Spine", "Head", "LeftShoulder", "LeftUpperArm", "LeftLowerArm", "LeftHand", "RightShoulder", "RightUpperArm",
	"RightLowerArm", "RightHand", "LeftUpperLeg", "LeftLowerLeg", "LeftFoot", "RightUpperLeg", "RightLowerLeg", "RightFoot"]
const PLACE_MM := 1.0
const PIN_MM := 1.0
const RIGID := 0.999
const NEAREST := 12
const TURN_DEG := 60.0
const BEND_DEG := 35.0
const RAMP := 30.0
const SETTLE := 60
const SWING := 90
const ROOT_ZONE_M := 0.03
const PIN_ZONE_M := 0.1
const CLOTH_LIMIT_MM := 1.0

var errors_seen := ErrorLog.new()


func _initialize() -> void:
	OS.add_logger(errors_seen)
	run.call_deferred()


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var glb: String = args[0] if args.size() > 0 else ""
	var report_path: String = args[1] if args.size() > 1 else ""
	var problems := PackedStringArray()
	var report := {"glb": glb}
	var file := read_glb(glb)
	var root: Node = null
	if glb.begins_with("res://"):
		report["path"] = "editor import"
		var scene = load(glb)
		root = (scene as PackedScene).instantiate() if scene is PackedScene else null
	else:
		report["path"] = "runtime GazeForge.load_character"
		var rt := Runtime.new()
		get_root().add_child(rt)
		root = rt.load_character(glb)
		rt.queue_free()
	if root == null or file.is_empty():
		finish(report, PackedStringArray(["%s did not load" % glb]), report_path)
		return
	get_root().add_child(root)
	for k in 5:
		await physics_frame
	var json: Dictionary = file["json"]
	var phys: Dictionary = json["extensions"]["GAZEFORGE_physics"]
	var table: Dictionary = json["extensions"]["GAZEFORGE_humanoid"]["godot"]
	var renamed := {}
	for p in table:
		renamed[str(table[p])] = str(p)
	var skeleton := root.find_child("GeneralSkeleton", true, false) as Skeleton3D
	if skeleton == null:
		finish(report, PackedStringArray(["no skeleton named GeneralSkeleton"]), report_path)
		return
	report["skeleton_unique"] = skeleton.unique_name_in_owner
	for p in REQUIRED:
		if skeleton.find_bone(p) < 0:
			problems.append("no bone %s" % p)
	var moving := {}
	for s in phys.get("springs", []):
		moving[str(s.get("wearable", ""))] = true
	for c in phys.get("cloth", []):
		moving[str(c.get("wearable", ""))] = true
	var still := []
	for part in json["extensions"]["GAZEFORGE_lod"]["parts"]:
		if not moving.has(str(part["name"])):
			still.append(str(json["nodes"][int(part["nodes"][0])]["name"]))
	report["skin_reference"] = still
	var body := skin_reference(root, skeleton, json, still)
	if body.has("error"):
		finish(report, PackedStringArray([body["error"]]), report_path)
		return
	report["file_to_world_scale"] = body["scale"]
	var sim := root.find_child("GazeForgeSprings", true, false) as SpringBoneSimulator3D
	var colliders: Array = phys["colliders"]
	var capsules := []
	if sim == null:
		problems.append("no GazeForgeSprings")
	else:
		capsules = sim.get_children().filter(func(n): return n is SpringBoneCollisionCapsule3D and not str(n.name).contains("_chain"))
	report["capsules"] = capsules.size()
	report["colliders"] = colliders.size()
	if capsules.size() != colliders.size():
		problems.append("%d capsules for %d colliders" % [capsules.size(), colliders.size()])
	var file_joints := {}
	for n in joint_names(json):
		file_joints[n] = (file_frame(json, n) * trs(node_named(json, n))).origin
	var hips_file := str(table.get("Hips", ""))
	if file_joints.has(hips_file) and skeleton.find_bone("Hips") >= 0:
		var hips_at := skeleton.global_transform * skeleton.get_bone_global_rest(skeleton.find_bone("Hips")).origin
		var off := hips_at.distance_to(root.global_transform * (file_joints[hips_file] as Vector3)) * 1000.0
		report["hips_off_file_mm"] = off
		if off > PLACE_MM:
			problems.append("the hips stand %.2f mm from where the file stands %s" % [off, hips_file])
	else:
		problems.append("no Hips to place against the file's %s" % hips_file)
	var placement := []
	var worst_place := 0.0
	for c in colliders:
		var original := str(c["bone"])
		var want := str(renamed.get(original, original))
		var cap: SpringBoneCollisionCapsule3D = null
		for n in capsules:
			if str(n.name) == "Collider_%s" % original:
				cap = n
		if cap == null:
			problems.append("no capsule for collider %s" % original)
			continue
		var b := cap.get_bone()
		if b < 0 or skeleton.get_bone_name(b) != want or str(cap.bone_name) != want:
			problems.append("capsule %s is on bone %d '%s' (name '%s'), the file's %s is %s after the rename" % [cap.name, b, skeleton.get_bone_name(b) if b >= 0 else "", cap.bone_name, original, want])
			continue
		var radius := float(c["radius"]) * float(body["scale"])
		if absf(cap.radius - radius) > 0.0001:
			problems.append("capsule %s radius %.4f, the file's %.4f" % [cap.name, cap.radius, radius])
		var centre: Vector3 = (body["to_file"] as Transform3D) * ((vec(c["head"]) + vec(c["tail"])) * 0.5)
		var at := capsule_world(skeleton, cap).origin
		var row := {"collider": original, "bone": want}
		var off := 0.0
		var marks := [original]
		for child in json_children(json, original):
			marks.append(child)
		for m in marks:
			var g := skeleton.find_bone(str(renamed.get(m, m)))
			if g < 0:
				problems.append("collider %s: the file's joint %s has no bone" % [original, m])
				continue
			var before := (file_joints[m] as Vector3).distance_to(centre)
			var after := (skeleton.global_transform * skeleton.get_bone_global_rest(g).origin).distance_to(at)
			off = maxf(off, absf(after - before))
		row["joints_off_mm"] = off * 1000.0
		row["joints"] = marks.size()
		var near := nearest_rigid(body, centre, b)
		row["rigid_vertices"] = near.size()
		if near.size() >= 4:
			var voff := 0.0
			for i in near:
				var before := (body["file"][i] as Vector3).distance_to(centre)
				var after := (skinned(body, skeleton, i) as Vector3).distance_to(at)
				voff = maxf(voff, absf(after - before))
			row["vertices_off_mm"] = voff * 1000.0
			off = maxf(off, voff)
		placement.append(row)
		worst_place = maxf(worst_place, off * 1000.0)
	report["capsule_place"] = placement
	report["capsule_place_worst_mm"] = worst_place
	if worst_place > PLACE_MM:
		problems.append("a capsule is %.2f mm off its place against the skin" % worst_place)
	var springs: Array = phys.get("springs", [])
	var joints := joint_names(json)
	if sim != null:
		report["settings"] = sim.setting_count
		if sim.setting_count != springs.size():
			problems.append("%d settings for %d springs" % [sim.setting_count, springs.size()])
		for i in mini(sim.setting_count, springs.size()):
			var rb := sim.get_root_bone(i)
			var eb := sim.get_end_bone(i)
			if rb < 0 or eb < 0 or skeleton.get_bone_name(rb) != str(sim.get_root_bone_name(i)) or skeleton.get_bone_name(eb) != str(sim.get_end_bone_name(i)):
				problems.append("setting %d runs %s..%s (%d..%d), not bones of the skeleton" % [i, sim.get_root_bone_name(i), sim.get_end_bone_name(i), rb, eb])
			var want_root := str(renamed.get(joints[int(springs[i]["joints"][0])], joints[int(springs[i]["joints"][0])]))
			if str(sim.get_root_bone_name(i)) != want_root:
				problems.append("setting %d starts at %s, the file's chain at %s" % [i, sim.get_root_bone_name(i), want_root])
			for j in sim.get_joint_count(i):
				if sim.get_joint_bone(i, j) < 0 or skeleton.find_bone(str(sim.get_joint_bone_name(i, j))) < 0:
					problems.append("setting %d joint %d '%s' is not a bone" % [i, j, sim.get_joint_bone_name(i, j)])
		if sim.setting_count > 0:
			var swing_on := await swing(skeleton, sim, true)
			var swing_off := await swing(skeleton, sim, false)
			report["swing_on"] = swing_on
			report["swing_off"] = swing_off
			if swing_on["lag_mm"] < 5.0:
				problems.append("the first chain's tip lags only %.2f mm with the simulator on" % swing_on["lag_mm"])
			if swing_off["lag_mm"] > 0.5:
				problems.append("with the simulator off the tip still moves %.2f mm against its parent" % swing_off["lag_mm"])
			var depth := {}
			for turn in [TURN_DEG, -TURN_DEG]:
				var on_ := await contact(skeleton, sim, turn, true)
				var off_ := await contact(skeleton, sim, turn, false)
				depth["%+d" % int(turn)] = {"capsules_on_mm": on_["mm"], "capsules_off_mm": off_["mm"], "on_where": on_["where"]}
				if off_["mm"] > 5.0 and on_["mm"] > off_["mm"] * 0.5:
					problems.append("turning %+d deg the chains go %.1f mm into the capsules with them and %.1f mm without" % [int(turn), on_["mm"], off_["mm"]])
			report["spring_depth"] = depth
	var cloths := root.find_children("*", "SoftBody3D", true, false).filter(func(n): return n.get_script() == Cloth)
	var cloth_entries: Array = phys.get("cloth", [])
	report["cloth_items"] = cloths.size()
	if cloths.size() != cloth_entries.size():
		problems.append("%d cloth nodes for %d cloth items" % [cloths.size(), cloth_entries.size()])
	elif not cloths.is_empty():
		var cloth: Cloth = cloths[0]
		var pin := attribute(file, str(cloth_entries[0]["nodes"][0]), "_PIN")
		var want_pins := PackedInt32Array()
		for i in pin.size():
			if pin[i] >= 0.5:
				want_pins.append(i)
		report["pinned"] = cloth.pinned.size()
		if cloth.pinned != want_pins:
			problems.append("the cloth pins %d points, the file %d" % [cloth.pinned.size(), want_pins.size()])
		var colliders_on := cloth.get_children().filter(func(n): return n is AnimatableBody3D).size()
		report["cloth_bodies"] = colliders_on
		if colliders_on != colliders.size():
			problems.append("the cloth has %d capsule bodies for %d colliders" % [colliders_on, colliders.size()])
		for k in SETTLE:
			await physics_frame
		var cape := skin_reference(root, skeleton, json, [str(cloth_entries[0]["nodes"][0])])
		var by_place := {}
		for v in (cape["mesh"] as PackedVector3Array).size():
			by_place[cape["mesh"][v].snapped(Vector3.ONE * 1e-6)] = v
		var cloth_verts: PackedVector3Array = cloth.cloth_mesh.surface_get_arrays(0)[Mesh.ARRAY_VERTEX]
		var pin_off := 0.0
		var pin_to_body := 0.0
		var pin_worst := {}
		var unmatched := 0
		for n in cloth.pinned.size():
			var i := cloth.pinned[n]
			var v: int = by_place.get(cloth_verts[i].snapped(Vector3.ONE * 1e-6), -1)
			if v < 0:
				unmatched += 1
				continue
			var d := cloth.get_point_transform(i).distance_to(cape["world"][v])
			if d > pin_off:
				pin_worst = {"vertex": i, "drawn_vertex": v, "point": cloth.get_point_transform(i), "skin": cape["world"][v]}
			pin_off = maxf(pin_off, d)
			var before := nearest_distance(body["file"], cape["file"][v])
			var after := nearest_distance(body["world"], cloth.get_point_transform(i))
			pin_to_body = maxf(pin_to_body, absf(after - before))
		report["pinned_off_skin_mm"] = pin_off * 1000.0
		report["pinned_worst"] = pin_worst
		report["pinned_to_body_distance_change_mm"] = pin_to_body * 1000.0
		if unmatched > 0:
			problems.append("%d pinned cloth vertices are not vertices of the drawn item" % unmatched)
		if pin_off * 1000.0 > PIN_MM:
			problems.append("a pinned cloth point is %.2f mm off where the item's own skin draws it" % (pin_off * 1000.0))
		var bends := {}
		for deg in [BEND_DEG, -BEND_DEG]:
			bends["%+d" % int(deg)] = {"with_bodies": await bend(cloth, skeleton, deg)}
		var bodies := cloth.get_children().filter(func(n): return n is AnimatableBody3D)
		var layers := bodies.map(func(b): return b.collision_layer)
		for b in bodies:
			b.collision_layer = 0
		for deg in [BEND_DEG, -BEND_DEG]:
			bends["%+d" % int(deg)]["without_bodies"] = await bend(cloth, skeleton, deg)
		for k in bodies.size():
			bodies[k].collision_layer = layers[k]
		report["cloth_bends"] = bends
		for key in bends:
			var on: Dictionary = bends[key]["with_bodies"]
			var off: Dictionary = bends[key]["without_bodies"]
			if on["deepest_mm"] > CLOTH_LIMIT_MM:
				problems.append("bending %s the cloth goes %.2f mm into the body" % [key, on["deepest_mm"]])
			if off["deepest_mm"] > 5.0 and on["deepest_mm"] > off["deepest_mm"] * 0.5:
				problems.append("bending %s the cloth goes %.1f mm in with the bodies and %.1f mm without" % [key, on["deepest_mm"], off["deepest_mm"]])
	var errors := PackedStringArray()
	for e in errors_seen.take():
		if e.contains("GazeForge") or e.contains("GAZEFORGE"):
			errors.append(e)
	report["gazeforge_errors"] = errors
	if not errors.is_empty():
		problems.append("GazeForge logged errors: %s" % "; ".join(errors))
	finish(report, problems, report_path)


func node_named(json: Dictionary, node_name: String) -> Dictionary:
	for node in json["nodes"]:
		if str(node.get("name", "")) == node_name:
			return node
	return {}


func json_children(json: Dictionary, node_name: String) -> PackedStringArray:
	var out := PackedStringArray()
	var joints := joint_names(json)
	for c in node_named(json, node_name).get("children", []):
		var n := str(json["nodes"][int(c)].get("name", ""))
		if n in joints:
			out.append(n)
	return out


func file_frame(json: Dictionary, node_name: String) -> Transform3D:
	var nodes: Array = json["nodes"]
	var parent := {}
	for i in nodes.size():
		for c in nodes[i].get("children", []):
			parent[int(c)] = i
	var at := -1
	for i in nodes.size():
		if str(nodes[i].get("name", "")) == node_name:
			at = parent.get(i, -1)
	var to_file := Transform3D.IDENTITY
	while at >= 0:
		to_file = trs(nodes[at]) * to_file
		at = parent.get(at, -1)
	return to_file


func skin_reference(root: Node, skeleton: Skeleton3D, json: Dictionary, names: Array) -> Dictionary:
	var to_file := file_frame(json, names[0])
	var ref := {"to_file": to_file, "scale": to_file.basis.get_scale().x, "file": PackedVector3Array(), "mesh": PackedVector3Array(), "influences": [], "world": PackedVector3Array()}
	for node_name in names:
		var mi := root.find_child(node_name, true, false) as MeshInstance3D
		if mi == null or mi.skin == null:
			return {"error": "no skinned %s" % node_name}
		var bind_bone := PackedInt32Array()
		for j in mi.skin.get_bind_count():
			var b := mi.skin.get_bind_bone(j)
			bind_bone.append(b if b >= 0 else skeleton.find_bone(mi.skin.get_bind_name(j)))
		for s in mi.mesh.get_surface_count():
			var arrays := mi.mesh.surface_get_arrays(s)
			var verts: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
			var bones: PackedInt32Array = arrays[Mesh.ARRAY_BONES]
			var weights: PackedFloat32Array = arrays[Mesh.ARRAY_WEIGHTS]
			var per := bones.size() / verts.size()
			for i in verts.size():
				var one := []
				for k in per:
					var w := weights[i * per + k]
					if w > 0.0:
						var j := bones[i * per + k]
						one.append([bind_bone[j], w, mi.skin.get_bind_pose(j) * verts[i]])
				ref["influences"].append(one)
				ref["file"].append(to_file * verts[i])
				ref["mesh"].append(verts[i])
	for i in (ref["file"] as PackedVector3Array).size():
		ref["world"].append(skinned(ref, skeleton, i))
	return ref


func skinned(ref: Dictionary, skeleton: Skeleton3D, i: int) -> Vector3:
	var p := Vector3.ZERO
	for inf in ref["influences"][i]:
		p += (skeleton.get_bone_global_pose(inf[0]) * (inf[2] as Vector3)) * inf[1]
	return skeleton.global_transform * p


func nearest_rigid(ref: Dictionary, centre: Vector3, bone: int) -> Array:
	var found := []
	for i in (ref["file"] as PackedVector3Array).size():
		for inf in ref["influences"][i]:
			if inf[1] >= RIGID and inf[0] == bone:
				found.append([(ref["file"][i] as Vector3).distance_to(centre), i])
	found.sort_custom(func(a, b): return a[0] < b[0])
	return found.slice(0, NEAREST).map(func(e): return e[1])


func nearest_distance(points: PackedVector3Array, p: Vector3) -> float:
	var best := INF
	for q in points:
		best = minf(best, q.distance_squared_to(p))
	return sqrt(best)


func swing(skeleton: Skeleton3D, sim: SpringBoneSimulator3D, active: bool) -> Dictionary:
	sim.active = active
	sim.reset()
	var tip := sim.get_end_bone(0)
	var parent := skeleton.get_bone_parent(sim.get_root_bone(0))
	var rest_rotation := skeleton.get_bone_pose_rotation(parent)
	var seen := {"local": Vector3.ZERO, "samples": 0}
	var sample := func() -> void:
		seen["local"] = skeleton.get_bone_global_pose(parent).affine_inverse() * skeleton.get_bone_global_pose(tip).origin
		seen["samples"] += 1
	skeleton.skeleton_updated.connect(sample)
	for k in SETTLE:
		await process_frame
	var settled: Vector3 = seen["local"]
	var lag := 0.0
	for k in SWING:
		skeleton.set_bone_pose_rotation(parent, rest_rotation * Quaternion(Vector3.RIGHT, deg_to_rad(TURN_DEG) * minf(1.0, float(k + 1) / RAMP)))
		await process_frame
		lag = maxf(lag, (seen["local"] as Vector3).distance_to(settled))
	skeleton.set_bone_pose_rotation(parent, rest_rotation)
	for k in SETTLE:
		await process_frame
	skeleton.skeleton_updated.disconnect(sample)
	return {"active": active, "parent": skeleton.get_bone_name(parent), "tip": skeleton.get_bone_name(tip), "lag_mm": lag * 1000.0, "samples": seen["samples"]}


func contact(skeleton: Skeleton3D, sim: SpringBoneSimulator3D, turn_deg: float, collide: bool) -> Dictionary:
	var capsules := sim.get_children().filter(func(n): return n is SpringBoneCollisionCapsule3D)
	var excluded := []
	for i in sim.setting_count:
		var names := {}
		for e in sim.get_exclude_collision_count(i):
			names[str(sim.get_exclude_collision_path(i, e))] = true
		excluded.append(names)
	if not collide:
		for cap in capsules:
			sim.remove_child(cap)
	sim.active = true
	await process_frame
	sim.reset()
	var joints := []
	for i in sim.setting_count:
		var root_at := skeleton.get_bone_global_rest(sim.get_root_bone(i)).origin
		for j in range(1, sim.get_joint_count(i)):
			var b := sim.get_joint_bone(i, j)
			if skeleton.get_bone_global_rest(b).origin.distance_to(root_at) >= ROOT_ZONE_M:
				joints.append([b, i])
	var shapes := []
	var worst := {"depth": 0.0, "rest": {}, "where": ""}
	var measure := func() -> void:
		shapes.clear()
		for cap in capsules:
			var at := capsule_world(skeleton, cap)
			shapes.append([at.origin, at.basis.y.normalized(), cap.mid_height * 0.5, cap.radius, str(cap.name)])
		for entry in joints:
			var b: int = entry[0]
			var p := skeleton.global_transform * skeleton.get_bone_global_pose(b).origin
			var deepest := -INF
			var which := ""
			for s in shapes:
				if excluded[entry[1]].has(s[4]):
					continue
				var t := clampf((p - s[0]).dot(s[1]), -s[2], s[2])
				var d: float = s[3] - p.distance_to(s[0] + s[1] * t)
				if d > deepest:
					deepest = d
					which = s[4]
			if not worst["rest"].has(b):
				worst["rest"][b] = maxf(deepest, 0.0)
			if deepest - worst["rest"][b] > worst["depth"]:
				worst["depth"] = deepest - worst["rest"][b]
				worst["where"] = "%s into %s" % [skeleton.get_bone_name(b), which]
	var parent := skeleton.get_bone_parent(sim.get_root_bone(0))
	var rest_rotation := skeleton.get_bone_pose_rotation(parent)
	for k in SETTLE:
		await process_frame
	skeleton.skeleton_updated.connect(measure)
	for k in SWING:
		skeleton.set_bone_pose_rotation(parent, rest_rotation * Quaternion(Vector3.RIGHT, deg_to_rad(turn_deg) * minf(1.0, float(k + 1) / RAMP)))
		await process_frame
	skeleton.skeleton_updated.disconnect(measure)
	skeleton.set_bone_pose_rotation(parent, rest_rotation)
	for k in SETTLE:
		await process_frame
	if not collide:
		for cap in capsules:
			sim.add_child(cap)
	return {"mm": worst["depth"] * 1000.0, "where": worst["where"]}


func bend(cloth: Cloth, skeleton: Skeleton3D, deg: float) -> Dictionary:
	var bone := skeleton.find_bone("Spine")
	var rest_rotation := skeleton.get_bone_pose_rotation(bone)
	var verts: PackedVector3Array = cloth.cloth_mesh.surface_get_arrays(0)[Mesh.ARRAY_VERTEX]
	var pinned := {}
	for i in cloth.pinned:
		pinned[i] = true
	var free := []
	for i in verts.size():
		if pinned.has(i):
			continue
		var near := false
		for j in cloth.pinned:
			if verts[i].distance_to(verts[j]) < PIN_ZONE_M:
				near = true
				break
		if not near:
			free.append(i)
	var bodies: Array = cloth.get_children().filter(func(n): return n is AnimatableBody3D)
	var start := {}
	for i in free:
		start[i] = depth(bodies, cloth.get_point_transform(i))
	var deepest := 0.0
	var where := ""
	for k in SWING:
		skeleton.set_bone_pose_rotation(bone, rest_rotation * Quaternion(Vector3.RIGHT, deg_to_rad(deg) * minf(1.0, float(k + 1) / RAMP)))
		await physics_frame
		for i in free:
			var d: float = depth(bodies, cloth.get_point_transform(i)) - maxf(start[i], 0.0)
			if d > deepest:
				deepest = d
				where = "point %d" % i
	skeleton.set_bone_pose_rotation(bone, rest_rotation)
	for k in SETTLE:
		await physics_frame
	return {"deepest_mm": deepest * 1000.0, "where": where}


func depth(bodies: Array, p: Vector3) -> float:
	var deepest := -INF
	for b in bodies:
		var shape := (b.get_child(0) as CollisionShape3D).shape as CapsuleShape3D
		var at: Transform3D = b.global_transform
		var axis := at.basis.y.normalized()
		var half := shape.height * 0.5 - shape.radius
		var t := clampf((p - at.origin).dot(axis), -half, half)
		deepest = maxf(deepest, shape.radius - p.distance_to(at.origin + axis * t))
	return deepest


# SpringBoneCollision3D takes its offsets in world units, turned by its bone and not scaled by it (measured on 4.7.2).
func capsule_world(skeleton: Skeleton3D, cap: SpringBoneCollisionCapsule3D) -> Transform3D:
	var bone := skeleton.global_transform * skeleton.get_bone_global_pose(cap.get_bone())
	return Transform3D(bone.basis.orthonormalized(), bone.origin) * Transform3D(Basis(cap.rotation_offset), cap.position_offset)


func trs(node: Dictionary) -> Transform3D:
	var t := vec(node.get("translation", [0, 0, 0]))
	var r: Array = node.get("rotation", [0, 0, 0, 1])
	var s := vec(node.get("scale", [1, 1, 1]))
	return Transform3D(Basis(Quaternion(float(r[0]), float(r[1]), float(r[2]), float(r[3]))) * Basis.from_scale(s), t)


func vec(a) -> Vector3:
	return Vector3(float(a[0]), float(a[1]), float(a[2]))


func joint_names(json: Dictionary) -> PackedStringArray:
	var out := PackedStringArray()
	for n in json["skins"][0]["joints"]:
		out.append(str(json["nodes"][int(n)].get("name", "")))
	return out


func read_glb(path: String) -> Dictionary:
	var bytes := FileAccess.get_file_as_bytes(path)
	if bytes.size() < 20 or bytes.decode_u32(0) != 0x46546C67:
		return {}
	var jl := bytes.decode_u32(12)
	var parsed = JSON.parse_string(bytes.slice(20, 20 + jl).get_string_from_utf8())
	return {"json": parsed, "bin": bytes.slice(20 + jl + 8)} if parsed is Dictionary else {}


func accessor_of(file: Dictionary, node_name: String, attribute: String) -> Dictionary:
	var json: Dictionary = file["json"]
	for node in json["nodes"]:
		if str(node.get("name", "")) == node_name and node.has("mesh"):
			return json["accessors"][int(json["meshes"][int(node["mesh"])]["primitives"][0]["attributes"][attribute])]
	return {}


func attribute(file: Dictionary, node_name: String, name: String) -> PackedFloat32Array:
	var acc := accessor_of(file, node_name, name)
	var view: Dictionary = file["json"]["bufferViews"][int(acc["bufferView"])]
	var base := int(view.get("byteOffset", 0)) + int(acc.get("byteOffset", 0))
	var out := PackedFloat32Array()
	for i in int(acc["count"]):
		out.append((file["bin"] as PackedByteArray).decode_float(base + i * int(view.get("byteStride", 4))))
	return out


func finish(report: Dictionary, problems: PackedStringArray, report_path: String) -> void:
	report["problems"] = problems
	report["ok"] = problems.is_empty()
	if report_path != "":
		var f := FileAccess.open(report_path, FileAccess.WRITE)
		f.store_string(JSON.stringify(report, " "))
		f.close()
	print(JSON.stringify(report))
	print("CHARACTER %s" % ("PASS" if problems.is_empty() else "FAIL: " + "; ".join(problems)))
	quit(0 if problems.is_empty() else 1)

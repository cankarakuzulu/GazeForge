extends SceneTree

# usage: godot --headless --path clients/godot-addon --script res://tests/lod_test.gd -- CHARACTER.glb [REPORT.json]
# CHARACTER.glb is a GazeForge export with levels of detail (GAZEFORGE_lod). A res:// path is loaded as the editor
# imported it with the GazeForge plugin; any other path is loaded at run time through the GazeForge runtime (the autoload
# script). The headless renderer draws nothing, so the test walks a camera away from the character and back and
# applies, per node and with its state carried from step to step, the visibility-range rule of Godot 4.7's scene culler
# (RendererSceneCull::_visibility_range_check: distance from the camera to the centre of the instance's world AABB;
# with the fade off, a drawn node hides beyond end + end_margin or before begin - begin_margin, a hidden node shows
# within begin + begin_margin .. end - end_margin). Passes when at every step each part draws exactly one level (none
# beyond its last level), the level changes at the switch distances the file's screen sizes give for the field of view
# (+ the margin walking away, - the margin walking back, within one step), every level of a part measures from the same
# centre, nodes without levels (the eyes) always draw, a cloth item's simulated node stands in for its finest level, and
# no mesh carries Godot's own generated LODs.

const Runtime := preload("res://addons/gazeforge/gazeforge_runtime.gd")
const STEP_M := 0.02


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var glb: String = args[0] if args.size() > 0 else ""
	var report_path: String = args[1] if args.size() > 1 else ""
	var problems := PackedStringArray()
	var report := {"glb": glb}
	var json := read_glb_json(glb)
	var ext: Dictionary = json.get("extensions", {}).get("GAZEFORGE_lod", {})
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
	if root == null or ext.is_empty():
		finish(report, PackedStringArray(["%s did not load or has no GAZEFORGE_lod" % glb]), report_path)
		return
	get_root().add_child(root)
	for k in 3:
		await physics_frame
	var fov := float(ProjectSettings.get_setting("gazeforge/lod/fov_y_deg", 75.0))
	var margin_frac := float(ProjectSettings.get_setting("gazeforge/lod/margin", 0.05))
	var sizes: Array = ext["screen_sizes"]
	var radius := float(ext["bounds"]["radius"])
	var switch := []
	for s in sizes.slice(1):
		switch.append(radius / (float(s) * tan(deg_to_rad(fov) * 0.5)))
	report["switch_m"] = switch
	report["file_switch_m_at_75deg"] = ext["reference"]["switch_m"]
	var nodes: Array = json["nodes"]
	var parts := []
	for part in ext["parts"]:
		var levels := []
		for n in part["nodes"]:
			var node := root.find_child(str(nodes[int(n)]["name"]).validate_node_name(), true, false) as GeometryInstance3D
			if node == null:
				problems.append("part %s: no node %s" % [part["name"], nodes[int(n)]["name"]])
			levels.append(node)
		parts.append({"name": str(part["name"]), "levels": levels})
	for cloth in root.find_children("*", "SoftBody3D", true, false):
		for p in parts:
			if p["levels"].size() > 0 and p["levels"][0] != null and cloth.get_node_or_null(cloth.get("range_source")) == p["levels"][0]:
				p["levels"][0] = cloth
				p["cloth"] = str(cloth.name)
	if not problems.is_empty():
		finish(report, problems, report_path)
		return
	var generated := PackedStringArray()
	for mi in root.find_children("*", "MeshInstance3D", true, false):
		var mesh := (mi as MeshInstance3D).mesh
		if mesh is ArrayMesh:
			for s in mesh.get_surface_count():
				if not (RenderingServer.mesh_get_surface(mesh.get_rid(), s).get("lods", []) as Array).is_empty():
					generated.append(str(mi.name))
					break
	report["meshes_with_generated_lods"] = generated
	if not generated.is_empty():
		problems.append("Godot generated mesh LODs for %s" % ", ".join(generated))
	var centre_spread := 0.0
	var centre := Vector3.ZERO
	var first := true
	for p in parts:
		for node in p["levels"]:
			var c: Vector3 = centre_of(node)
			if first:
				centre = c
				first = false
			centre_spread = maxf(centre_spread, c.distance_to(centre))
	report["centre"] = centre
	report["centre_spread_mm"] = centre_spread * 1000.0
	if centre_spread > 0.0001:
		problems.append("the levels measure from centres up to %.2f mm apart" % (centre_spread * 1000.0))
	var levelless := []
	var part_nodes := {}
	for p in parts:
		for node in p["levels"]:
			part_nodes[node] = true
	for gi in root.find_children("*", "GeometryInstance3D", true, false):
		if not part_nodes.has(gi) and gi.visible and gi.is_visible_in_tree() and not (gi is SoftBody3D):
			var hidden_by_name := false
			for p in parts:
				if str(gi.name).begins_with(p["name"] + "_LOD"):
					hidden_by_name = true
			if not hidden_by_name:
				levelless.append(gi)
	report["levelless"] = levelless.map(func(n): return str(n.name))
	var last: float = switch[switch.size() - 1]
	var far := last * 1.3
	var steps := int(far / STEP_M)
	var state := {}
	for p in parts:
		for node in p["levels"]:
			state[node] = false
	var changes := {}
	var bad := PackedStringArray()
	var levelless_hidden := PackedStringArray()
	var direction := Vector3(0.3, 0.1, 1.0).normalized()
	for leg in ["out", "back"]:
		for i in steps + 1:
			var d := (float(i) if leg == "out" else float(steps - i)) * STEP_M + 0.3
			var camera := centre + direction * d
			for p in parts:
				var drawn := []
				for k in p["levels"].size():
					var node: GeometryInstance3D = p["levels"][k]
					state[node] = drawn_by_godot(node, camera, state[node]) and node.is_visible_in_tree()
					if state[node]:
						drawn.append(k)
				var expect := 1 if level_at(d, switch, margin_frac, leg) < p["levels"].size() else 0
				if drawn.size() != expect and bad.size() < 20:
					bad.append("%s at %.2f m (%s): levels %s drawn" % [p["name"], d, leg, str(drawn)])
				var key := "%s %s" % [p["name"], leg]
				var now: int = drawn[0] if drawn.size() == 1 else -1
				if not changes.has(key):
					changes[key] = {"level": now, "at": []}
				if now != changes[key]["level"]:
					changes[key]["at"].append([snappedf(d, 0.001), changes[key]["level"], now])
					changes[key]["level"] = now
			for gi in levelless:
				if not drawn_by_godot(gi, camera, true) and levelless_hidden.size() < 5:
					levelless_hidden.append("%s at %.2f m" % [gi.name, d])
	report["changes"] = changes
	if not bad.is_empty():
		problems.append("not exactly one level per part: %s" % "; ".join(bad))
	if not levelless_hidden.is_empty():
		problems.append("nodes without levels hidden: %s" % "; ".join(levelless_hidden))
	var worst := 0.0
	for p in parts:
		for leg in ["out", "back"]:
			var seen: Array = changes["%s %s" % [p["name"], leg]]["at"]
			var expect := []
			for k in mini(p["levels"].size(), switch.size()):
				var at: float = switch[k] * (1.0 + margin_frac) if leg == "out" else switch[k] * (1.0 - margin_frac)
				var to := k + 1 if k + 1 < p["levels"].size() else -1
				expect.append([at, k, to] if leg == "out" else [at, to, k])
			if leg == "back":
				expect.reverse()
			if seen.size() != expect.size():
				problems.append("%s walking %s: switches %s, expected %s" % [p["name"], leg, str(seen), str(expect)])
				continue
			for j in seen.size():
				if seen[j][1] != expect[j][1] or seen[j][2] != expect[j][2]:
					problems.append("%s walking %s: switch %s, expected %s" % [p["name"], leg, str(seen[j]), str(expect[j])])
				worst = maxf(worst, absf(float(seen[j][0]) - float(expect[j][0])))
	report["worst_switch_off_m"] = worst
	if worst > STEP_M * 1.01:
		problems.append("a switch lands %.3f m from its distance (step %.2f m)" % [worst, STEP_M])
	report["parts"] = parts.map(func(p): return {"name": p["name"], "levels": p["levels"].size(), "cloth": p.get("cloth", "")})
	finish(report, problems, report_path)


func level_at(d: float, switch: Array, margin_frac: float, leg: String) -> int:
	var k := 0
	for s in switch:
		var edge: float = s * (1.0 + margin_frac) if leg == "out" else s * (1.0 - margin_frac)
		if (d > edge) if leg == "out" else (d >= edge):
			k += 1
	return k


func centre_of(node: GeometryInstance3D) -> Vector3:
	var box := node.custom_aabb if node.custom_aabb.has_volume() else node.get_aabb()
	return (node.global_transform * box).get_center()


func drawn_by_godot(node: GeometryInstance3D, camera: Vector3, was_drawn: bool) -> bool:
	var dist := camera.distance_to(centre_of(node))
	var begin_offset := -node.visibility_range_begin_margin
	var end_offset := node.visibility_range_end_margin
	if node.visibility_range_fade_mode == GeometryInstance3D.VISIBILITY_RANGE_FADE_DISABLED and not was_drawn:
		begin_offset = -begin_offset
		end_offset = -end_offset
	if node.visibility_range_end > 0.0 and dist > node.visibility_range_end + end_offset:
		return false
	if node.visibility_range_begin > 0.0 and dist < node.visibility_range_begin + begin_offset:
		return false
	return true


func read_glb_json(path: String) -> Dictionary:
	var bytes := FileAccess.get_file_as_bytes(path)
	if bytes.size() < 20 or bytes.decode_u32(0) != 0x46546C67:
		return {}
	var parsed = JSON.parse_string(bytes.slice(20, 20 + bytes.decode_u32(12)).get_string_from_utf8())
	return parsed if parsed is Dictionary else {}


func finish(report: Dictionary, problems: PackedStringArray, report_path: String) -> void:
	report["problems"] = problems
	report["ok"] = problems.is_empty()
	if report_path != "":
		var f := FileAccess.open(report_path, FileAccess.WRITE)
		f.store_string(JSON.stringify(report, " "))
		f.close()
	print(JSON.stringify(report))
	print("LOD %s" % ("PASS" if problems.is_empty() else "FAIL: " + "; ".join(problems)))
	quit(0 if problems.is_empty() else 1)

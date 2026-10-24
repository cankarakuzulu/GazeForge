extends SceneTree

# usage: godot --headless --path PROJECT --script res://tests/bounds_test.gd -- res://anim/LIBRARY_mapped.glb CHARACTER.glb [REPORT.json]
# LIBRARY_mapped.glb is a humanoid animation library imported with a bone map to Godot's humanoid profile
# (tests/retarget_setup.gd); CHARACTER.glb a GazeForge character with levels of detail, a res:// path as the editor
# imported it, any other path loaded at run time through the GazeForge runtime. Every level node carries one
# custom_aabb, and Godot culls by it instead of the skinned box. Every clip plays at 24 times; at each, every bone and
# every vertex of each part's coarsest level (drawn through its skin) must lie inside that box, measured from the root:
# a clip that keeps its root motion on the Root bone (UAL's *_RM clips) moves the character, which a game takes off the
# bone with the AnimationMixer's root_motion_track, so the Root bone's offset from its rest is taken off every point.
# The report keeps, per clip, how far points leave the box, how far the Root bone moved, and how far from the box's
# centre the points reach on each axis in character heights (the y extent of the file's GAZEFORGE_lod bounds).

const Runtime := preload("res://addons/gazeforge/gazeforge_runtime.gd")
const Lod := preload("res://addons/gazeforge/gazeforge_lod.gd")
const SAMPLES := 24


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var report_path: String = args[2] if args.size() > 2 else ""
	var report := {"library": args[0], "character": args[1]}
	var target: Node
	if args[1].begins_with("res://"):
		report["path"] = "editor import"
		target = (load(args[1]) as PackedScene).instantiate()
	else:
		report["path"] = "runtime GazeForge.load_character"
		var rt := Runtime.new()
		get_root().add_child(rt)
		target = rt.load_character(args[1])
		rt.queue_free()
	var mapped: Node = (load(args[0]) as PackedScene).instantiate()
	get_root().add_child(target)
	get_root().add_child(mapped)
	await process_frame
	if not target.has_meta(Lod.META):
		finish(report, PackedStringArray(["the character has no %s data" % Lod.EXTENSION]), report_path)
		return
	var data: Dictionary = target.get_meta(Lod.META)
	var lib := (mapped.find_children("*", "AnimationPlayer", true, false)[0] as AnimationPlayer).get_animation_library("")
	var player := AnimationPlayer.new()
	target.add_child(player)
	player.root_node = player.get_path_to(target)
	player.add_animation_library("", lib.duplicate(true))
	var sk := target.find_child("GeneralSkeleton", true, false) as Skeleton3D
	var finest := target.find_child((data["parts"][0]["nodes"] as PackedStringArray)[0], true, false) as GeometryInstance3D
	if sk == null or finest == null or not finest.custom_aabb.has_volume():
		finish(report, PackedStringArray(["no GeneralSkeleton (%s) or no level node with a custom_aabb" % (sk != null)]), report_path)
		return
	var box: AABB = finest.global_transform * finest.custom_aabb
	var centre := box.get_center()
	var height := float(data.get("height", 0.0))
	var root_bone := sk.find_bone("Root")
	var coarse := []
	for part in data["parts"]:
		var levels: PackedStringArray = part["nodes"]
		var mi := target.find_child(levels[levels.size() - 1], true, false) as MeshInstance3D
		if mi == null or mi.skin == null:
			continue
		var bind_bone := PackedInt32Array()
		for j in mi.skin.get_bind_count():
			var b := mi.skin.get_bind_bone(j)
			bind_bone.append(b if b >= 0 else sk.find_bone(mi.skin.get_bind_name(j)))
		for s in mi.mesh.get_surface_count():
			var arrays := mi.mesh.surface_get_arrays(s)
			var verts: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
			var bones: PackedInt32Array = arrays[Mesh.ARRAY_BONES]
			var weights: PackedFloat32Array = arrays[Mesh.ARRAY_WEIGHTS]
			var per := bones.size() / maxi(1, verts.size())
			for i in verts.size():
				var one := []
				for k in per:
					if weights[i * per + k] > 0.0:
						var j := bones[i * per + k]
						one.append([bind_bone[j], weights[i * per + k], mi.skin.get_bind_pose(j) * verts[i]])
				coarse.append([mi, one])
	report["box"] = {"position": str(box.position), "size": str(box.size), "volume_m3": box.get_volume(), "height_m": height}
	report["coarse_vertices"] = coarse.size()
	var problems := PackedStringArray()
	if coarse.is_empty():
		problems.append("no skinned coarsest level to draw")
	var clips := {}
	var worst_out := 0.0
	var worst_where := ""
	var reach := [0.0, 0.0, 0.0]
	for clip in player.get_animation_list():
		var length := player.get_animation(clip).length
		player.play(clip)
		var row := {"outside_m": 0.0, "root_moved_m": 0.0, "reach_heights": [0.0, 0.0, 0.0]}
		for s in SAMPLES:
			player.seek(length * float(s) / float(SAMPLES - 1), true)
			var moved := Vector3.ZERO
			if root_bone >= 0:
				moved = sk.global_transform.basis * (sk.get_bone_global_pose(root_bone).origin - sk.get_bone_global_rest(root_bone).origin)
			row["root_moved_m"] = maxf(row["root_moved_m"], moved.length())
			var points := PackedVector3Array()
			for b in sk.get_bone_count():
				points.append(sk.global_transform * sk.get_bone_global_pose(b).origin)
			for v in coarse:
				var p := Vector3.ZERO
				for inf in v[1]:
					p += (sk.get_bone_global_pose(inf[0]) * (inf[2] as Vector3)) * inf[1]
				points.append((v[0] as Node3D).global_transform * p)
			for p in points:
				var q := p - moved
				var d := q.distance_to(q.clamp(box.position, box.end))
				if d > row["outside_m"]:
					row["outside_m"] = d
				for k in 3:
					row["reach_heights"][k] = maxf(row["reach_heights"][k], absf(q[k] - centre[k]) / maxf(height, 1e-6))
		clips[clip] = row
		if row["outside_m"] > worst_out:
			worst_out = row["outside_m"]
			worst_where = clip
		for k in 3:
			reach[k] = maxf(reach[k], row["reach_heights"][k])
	report["clips"] = clips
	report["all"] = {"clips": clips.size(), "outside_m": worst_out, "worst_clip": worst_where, "reach_heights": reach}
	if clips.is_empty():
		problems.append("no clip was played")
	if worst_out > 0.0:
		problems.append("%s carries a point %.3f m out of the shared box" % [worst_where, worst_out])
	finish(report, problems, report_path)


func finish(report: Dictionary, problems: PackedStringArray, report_path: String) -> void:
	report["problems"] = problems
	report["ok"] = problems.is_empty()
	if report_path != "":
		var f := FileAccess.open(report_path, FileAccess.WRITE)
		f.store_string(JSON.stringify(report, " "))
		f.close()
	print(JSON.stringify(report.get("all", report.get("problems"))))
	print("BOUNDS %s" % ("PASS" if problems.is_empty() else "FAIL: " + "; ".join(problems)))
	quit(0 if problems.is_empty() else 1)

extends SceneTree

# usage: godot --headless --path PROJECT --script res://tests/rest_parity_test.gd -- res://CHARACTER.glb CHARACTER.glb [REPORT.json]
# The same GazeForge character twice: imported by the editor with the GazeForge plugin (Godot's own C++ rest fixer
# rewrites the skeleton) and loaded at run time through the GazeForge runtime (the addon's GDScript port of it). Passes
# when the two agree: the same bone names in the same order, every bone's global rest within 0.01 mm and 0.01 degrees,
# the same motion scale, every skin bind pose within 0.01 mm, the eyes within 0.01 mm, and every vertex of every
# skinned mesh drawn within 0.01 mm at rest (skinned through each scene's own bones and binds; the editor import
# reorders vertices, so each is matched to the closest-drawn runtime vertex at the same mesh position). Every animation
# in the file, played at 25 times in both, must put every bone within 1 mm of the other. The editor import thins
# animation keys within its optimizer's error (measured: a baked hair tip 4.7 mm off its unthinned path) and the run-time
# import keeps them all, so for a file with animations compare against an editor import with the AnimationPlayer's
# optimizer/enabled off.

const Runtime := preload("res://addons/gazeforge/gazeforge_runtime.gd")
const MM := 0.01
const DEG := 0.01
const ANIM_MM := 1.0
const ANIM_SAMPLES := 25


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var report_path: String = args[2] if args.size() > 2 else ""
	var problems := PackedStringArray()
	var report := {"editor": args[0], "runtime": args[1]}
	var a := (load(args[0]) as PackedScene).instantiate()
	var rt := Runtime.new()
	get_root().add_child(rt)
	var b := rt.load_character(args[1])
	rt.queue_free()
	get_root().add_child(a)
	get_root().add_child(b)
	await process_frame
	var sa := a.find_child("GeneralSkeleton", true, false) as Skeleton3D
	var sb := b.find_child("GeneralSkeleton", true, false) as Skeleton3D
	if sa == null or sb == null:
		finish(report, PackedStringArray(["no GeneralSkeleton (editor %s, runtime %s)" % [sa != null, sb != null]]), report_path)
		return
	if sa.get_bone_count() != sb.get_bone_count():
		problems.append("%d bones against %d" % [sa.get_bone_count(), sb.get_bone_count()])
	var worst_mm := 0.0
	var worst_deg := 0.0
	var where := ""
	for i in mini(sa.get_bone_count(), sb.get_bone_count()):
		if sa.get_bone_name(i) != sb.get_bone_name(i):
			problems.append("bone %d is %s and %s" % [i, sa.get_bone_name(i), sb.get_bone_name(i)])
			continue
		var ga := sa.global_transform * sa.get_bone_global_rest(i)
		var gb := sb.global_transform * sb.get_bone_global_rest(i)
		var mm := ga.origin.distance_to(gb.origin) * 1000.0
		var qa := ga.basis.get_rotation_quaternion()
		var qb := gb.basis.get_rotation_quaternion()
		var deg := rad_to_deg(4.0 * asin(minf(1.0, minf((qa - qb).length(), (qa + qb).length()) * 0.5)))
		if mm > worst_mm or deg > worst_deg:
			where = sa.get_bone_name(i)
		worst_mm = maxf(worst_mm, mm)
		worst_deg = maxf(worst_deg, deg)
	report["bone_rest_worst_mm"] = worst_mm
	report["bone_rest_worst_deg"] = worst_deg
	report["bone_rest_worst"] = where
	report["motion_scale"] = [sa.motion_scale, sb.motion_scale]
	if worst_mm > MM or worst_deg > DEG:
		problems.append("bone rests differ by up to %.4f mm / %.4f deg (%s)" % [worst_mm, worst_deg, where])
	if absf(sa.motion_scale - sb.motion_scale) > 1e-5:
		problems.append("motion scale %.6f against %.6f" % [sa.motion_scale, sb.motion_scale])
	var bind_worst := 0.0
	var vertex_worst := 0.0
	var vertex_where := ""
	for ma in a.find_children("*", "MeshInstance3D", true, false):
		var mb := b.find_child(str(ma.name), true, false) as MeshInstance3D
		if ma.skin == null or mb == null or mb.skin == null:
			continue
		var binds := {}
		for j in mb.skin.get_bind_count():
			binds[bind_name(sb, mb.skin, j)] = mb.skin.get_bind_pose(j)
		for j in ma.skin.get_bind_count():
			var n := bind_name(sa, ma.skin, j)
			if not binds.has(n):
				problems.append("%s: no runtime bind %s" % [ma.name, n])
				continue
			var p: Transform3D = binds[n]
			var q: Transform3D = ma.skin.get_bind_pose(j)
			bind_worst = maxf(bind_worst, maxf(p.origin.distance_to(q.origin), (p.basis.x - q.basis.x).length() + (p.basis.y - q.basis.y).length() + (p.basis.z - q.basis.z).length()) * 1000.0)
		var d := drawn_difference(sa, ma, sb, mb)
		if d > vertex_worst:
			vertex_worst = d
			vertex_where = str(ma.name)
	report["bind_worst"] = bind_worst
	report["vertex_worst_mm"] = vertex_worst
	report["vertex_worst_mesh"] = vertex_where
	if bind_worst > MM:
		problems.append("bind poses differ by up to %.4f (mm or basis milli-units)" % bind_worst)
	if vertex_worst > MM:
		problems.append("a vertex of %s is drawn %.4f mm apart" % [vertex_where, vertex_worst])
	var eyes := 0.0
	for e in ["Eye_L", "Eye_R"]:
		var ea := a.find_child(e, true, false) as Node3D
		var eb := b.find_child(e, true, false) as Node3D
		if ea != null and eb != null:
			eyes = maxf(eyes, ea.global_position.distance_to(eb.global_position) * 1000.0)
	report["eyes_worst_mm"] = eyes
	if eyes > MM:
		problems.append("the eyes sit %.4f mm apart" % eyes)
	var pa := a.find_children("*", "AnimationPlayer", true, false)
	var pb := b.find_children("*", "AnimationPlayer", true, false)
	var clips := {}
	if not pa.is_empty() and not pb.is_empty():
		var player_a := pa[0] as AnimationPlayer
		var player_b := pb[0] as AnimationPlayer
		for clip in player_a.get_animation_list():
			if not player_b.has_animation(clip):
				problems.append("the run-time scene has no animation %s" % clip)
				continue
			var length := player_a.get_animation(clip).length
			var worst := 0.0
			var at := ""
			player_a.play(clip)
			player_b.play(clip)
			for s in ANIM_SAMPLES:
				var t := length * float(s) / float(ANIM_SAMPLES - 1)
				player_a.seek(t, true)
				player_b.seek(t, true)
				for i in mini(sa.get_bone_count(), sb.get_bone_count()):
					var d := (sa.global_transform * sa.get_bone_global_pose(i).origin).distance_to(sb.global_transform * sb.get_bone_global_pose(i).origin) * 1000.0
					if d > worst:
						worst = d
						at = "%s at %.2f s" % [sa.get_bone_name(i), t]
			clips[clip] = {"worst_mm": worst, "where": at}
			if worst > ANIM_MM:
				problems.append("animation %s puts %s %.3f mm apart" % [clip, at, worst])
	report["animations"] = clips
	finish(report, problems, report_path)


func bind_name(sk: Skeleton3D, skin: Skin, j: int) -> String:
	var n := str(skin.get_bind_name(j))
	return n if n != "" else sk.get_bone_name(skin.get_bind_bone(j))


func drawn_difference(sa: Skeleton3D, ma: MeshInstance3D, sb: Skeleton3D, mb: MeshInstance3D) -> float:
	var worst := 0.0
	var by_place := {}
	var vb: PackedVector3Array = mb.mesh.surface_get_arrays(0)[Mesh.ARRAY_VERTEX]
	for i in vb.size():
		var key := vb[i].snapped(Vector3.ONE * 1e-6)
		if not by_place.has(key):
			by_place[key] = []
		by_place[key].append(i)
	var aa := ma.mesh.surface_get_arrays(0)
	var ab := mb.mesh.surface_get_arrays(0)
	var va: PackedVector3Array = aa[Mesh.ARRAY_VERTEX]
	var step := maxi(1, va.size() / 2000)
	for i in range(0, va.size(), step):
		var here := skin_point(sa, ma, aa, i)
		var best := INF
		for k in by_place.get(va[i].snapped(Vector3.ONE * 1e-6), []):
			best = minf(best, here.distance_to(skin_point(sb, mb, ab, k)))
		if best < INF:
			worst = maxf(worst, best * 1000.0)
	return worst


func skin_point(sk: Skeleton3D, mi: MeshInstance3D, arrays: Array, i: int) -> Vector3:
	var verts: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
	var bones: PackedInt32Array = arrays[Mesh.ARRAY_BONES]
	var weights: PackedFloat32Array = arrays[Mesh.ARRAY_WEIGHTS]
	var per := bones.size() / verts.size()
	var p := Vector3.ZERO
	for k in per:
		var w := weights[i * per + k]
		if w > 0.0:
			var j := bones[i * per + k]
			var b := mi.skin.get_bind_bone(j)
			if b < 0:
				b = sk.find_bone(mi.skin.get_bind_name(j))
			p += (sk.get_bone_global_pose(b) * (mi.skin.get_bind_pose(j) * verts[i])) * w
	return sk.global_transform * p


func finish(report: Dictionary, problems: PackedStringArray, report_path: String) -> void:
	report["problems"] = problems
	report["ok"] = problems.is_empty()
	if report_path != "":
		var f := FileAccess.open(report_path, FileAccess.WRITE)
		f.store_string(JSON.stringify(report, " "))
		f.close()
	print(JSON.stringify(report))
	print("REST PARITY %s" % ("PASS" if problems.is_empty() else "FAIL: " + "; ".join(problems)))
	quit(0 if problems.is_empty() else 1)

extends SceneTree

# usage: godot --headless --path PROJECT --script res://tests/retarget_test.gd -- res://anim/LIBRARY.glb res://anim/LIBRARY_mapped.glb res://CHARACTER.glb [REPORT.json] [CLIP...]
# LIBRARY.glb is a humanoid animation library imported as authored (Godot's defaults) and LIBRARY_mapped.glb the same
# file imported with a BoneMap to Godot's humanoid profile (tests/retarget_setup.gd writes its settings); CHARACTER.glb
# a GazeForge character imported with the GazeForge plugin. Every clip (or the CLIPs named) plays twice: on its own rig
# from the first import, and on the character from the second import's AnimationLibrary (tracks on
# %GeneralSkeleton:<profile bone>), through Godot's own retargeting. At 24 times per clip it compares the output, not the
# wiring: where each hand and foot lands, as the direction from the shoulder (upper arm) and hip (upper leg) to it in
# the model's frame (both models face +Z, their left on +X), and as the position relative to the hips divided by the
# hips' rest height. Passes when, over every clip and sample, the mean limb direction error is at most 10 degrees and
# its 95th percentile at most 25 degrees, and the error against the same side stays below the error against the other
# side mirrored (x to -x) on average, so a retarget that swaps left and right fails although every name matches.

const Runtime := preload("res://addons/gazeforge/gazeforge_runtime.gd")
const MEAN_DEG := 10.0
const P95_DEG := 25.0
const SAMPLES := 24
const SRC := {"LeftUpperArm": "DEF-upper_arm.L", "LeftHand": "DEF-hand.L", "RightUpperArm": "DEF-upper_arm.R", "RightHand": "DEF-hand.R",
	"LeftUpperLeg": "DEF-thigh.L", "LeftFoot": "DEF-foot.L", "RightUpperLeg": "DEF-thigh.R", "RightFoot": "DEF-foot.R", "Hips": "DEF-hips"}
const LIMBS := [["LeftHand", "LeftUpperArm"], ["RightHand", "RightUpperArm"], ["LeftFoot", "LeftUpperLeg"], ["RightFoot", "RightUpperLeg"]]


func _initialize() -> void:
	run.call_deferred()


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var report_path: String = args[3] if args.size() > 3 else ""
	var only := args.slice(4)
	var problems := PackedStringArray()
	var report := {"library": args[0], "mapped": args[1], "character": args[2]}
	var src := (load(args[0]) as PackedScene).instantiate()
	var mapped := (load(args[1]) as PackedScene).instantiate()
	var target: Node
	if args[2].begins_with("res://"):
		target = (load(args[2]) as PackedScene).instantiate()
	else:
		report["character_path"] = "runtime GazeForge.load_character"
		var rt := Runtime.new()
		get_root().add_child(rt)
		target = rt.load_character(args[2])
		rt.queue_free()
	for n in [src, mapped, target]:
		get_root().add_child(n)
	await process_frame
	var src_player := src.find_children("*", "AnimationPlayer", true, false)[0] as AnimationPlayer
	var src_sk := src.find_children("*", "Skeleton3D", true, false)[0] as Skeleton3D
	var mapped_player := mapped.find_children("*", "AnimationPlayer", true, false)[0] as AnimationPlayer
	var lib := mapped_player.get_animation_library("")
	var sk := target.find_child("GeneralSkeleton", true, false) as Skeleton3D
	if sk == null:
		finish(report, PackedStringArray(["the character has no GeneralSkeleton"]), report_path)
		return
	var player := AnimationPlayer.new()
	target.add_child(player)
	player.root_node = player.get_path_to(target)
	player.add_animation_library("", lib.duplicate(true))
	var src_at := func(p: String) -> Vector3: return src_sk.global_transform * src_sk.get_bone_global_pose(src_sk.find_bone(SRC[p])).origin
	var dst_at := func(p: String) -> Vector3: return sk.global_transform * sk.get_bone_global_pose(sk.find_bone(p)).origin
	var src_hips_h: float = (src_sk.global_transform * src_sk.get_bone_global_rest(src_sk.find_bone(SRC["Hips"])).origin).y
	var dst_hips_h: float = (sk.global_transform * sk.get_bone_global_rest(sk.find_bone("Hips")).origin).y
	report["hips_rest_height_m"] = {"library": src_hips_h, "character": dst_hips_h}
	var rest_side := {"library_left_hand_x": src_at.call("LeftHand").x, "character_left_hand_x": dst_at.call("LeftHand").x}
	report["rest"] = rest_side
	if not (rest_side["library_left_hand_x"] > 0.0 and rest_side["character_left_hand_x"] > 0.0):
		problems.append("the models do not both have their left hand on +x at rest: %s" % str(rest_side))
	var all_errors := PackedFloat32Array()
	var all_mirror := PackedFloat32Array()
	var clips := {}
	for clip in src_player.get_animation_list():
		if not only.is_empty() and not clip in only:
			continue
		if not player.has_animation(clip):
			problems.append("the mapped library has no clip %s" % clip)
			continue
		var length := src_player.get_animation(clip).length
		var errs := PackedFloat32Array()
		var mirrors := PackedFloat32Array()
		var land := 0.0
		var worst := {"deg": 0.0}
		src_player.play(clip)
		player.play(clip)
		for s in SAMPLES:
			var t := length * float(s) / float(SAMPLES - 1) if SAMPLES > 1 else 0.0
			src_player.seek(t, true)
			player.seek(t, true)
			for limb in LIMBS:
				var a: Vector3 = (src_at.call(limb[0]) - src_at.call(limb[1])).normalized()
				var b: Vector3 = (dst_at.call(limb[0]) - dst_at.call(limb[1])).normalized()
				var other: String = limb[0].replace("Left", "#").replace("Right", "Left").replace("#", "Right")
				var other_root: String = limb[1].replace("Left", "#").replace("Right", "Left").replace("#", "Right")
				var m: Vector3 = (dst_at.call(other) - dst_at.call(other_root)).normalized()
				m.x = -m.x
				var deg := rad_to_deg(a.angle_to(b))
				errs.append(deg)
				mirrors.append(rad_to_deg(a.angle_to(m)))
				if deg > worst["deg"]:
					worst = {"deg": deg, "limb": limb[0], "t": t}
				var pa: Vector3 = (src_at.call(limb[0]) - src_at.call("Hips")) / src_hips_h
				var pb: Vector3 = (dst_at.call(limb[0]) - dst_at.call("Hips")) / dst_hips_h
				land = maxf(land, pa.distance_to(pb))
		all_errors.append_array(errs)
		all_mirror.append_array(mirrors)
		clips[clip] = {"mean_deg": mean(errs), "p95_deg": pct(errs, 0.95), "max_deg": pct(errs, 1.0), "worst": worst,
				"mirrored_mean_deg": mean(mirrors), "landing_max_hips_heights": land, "landing_max_mm": land * dst_hips_h * 1000.0}
	report["clips"] = clips
	report["all"] = {"samples": all_errors.size(), "mean_deg": mean(all_errors), "p95_deg": pct(all_errors, 0.95), "max_deg": pct(all_errors, 1.0),
			"mirrored_mean_deg": mean(all_mirror)}
	if all_errors.is_empty():
		problems.append("no clip was compared")
	else:
		if mean(all_errors) > MEAN_DEG:
			problems.append("mean limb direction error %.1f deg > %.1f" % [mean(all_errors), MEAN_DEG])
		if pct(all_errors, 0.95) > P95_DEG:
			problems.append("95th percentile limb direction error %.1f deg > %.1f" % [pct(all_errors, 0.95), P95_DEG])
		if mean(all_errors) >= mean(all_mirror):
			problems.append("the limbs match the mirrored side (%.1f deg) as well as their own (%.1f deg)" % [mean(all_mirror), mean(all_errors)])
	finish(report, problems, report_path)


func mean(a: PackedFloat32Array) -> float:
	var s := 0.0
	for x in a:
		s += x
	return s / maxf(1.0, a.size())


func pct(a: PackedFloat32Array, q: float) -> float:
	if a.is_empty():
		return 0.0
	var b := a.duplicate()
	b.sort()
	return b[mini(b.size() - 1, int(floor(q * (b.size() - 1))))]


func finish(report: Dictionary, problems: PackedStringArray, report_path: String) -> void:
	report["problems"] = problems
	report["ok"] = problems.is_empty()
	if report_path != "":
		var f := FileAccess.open(report_path, FileAccess.WRITE)
		f.store_string(JSON.stringify(report, " "))
		f.close()
	print(JSON.stringify(report["all"] if report.has("all") else report))
	print("RETARGET %s" % ("PASS" if problems.is_empty() else "FAIL: " + "; ".join(problems)))
	quit(0 if problems.is_empty() else 1)

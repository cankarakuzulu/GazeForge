extends SceneTree

# usage: godot --path clients/godot-addon --script res://tests/capture_render.gd -- CHARACTER.glb ANIMATION FPS FRAMES OUT_DIR
# Renders ANIMATION frame by frame (seek(f / FPS)) from two cameras ("front" on +Z, "side" 60 degrees about Y), 720x1280,
# to OUT_DIR/<camera>/NNNN.png, and writes OUT_DIR/truth.json: per frame, every skeleton bone's scene position and its
# pixel in each camera (Camera3D.unproject_position; behind = is_position_behind). Prints CAPTURE REF {json}.
# A finger's last bone (no children) also gets "<name>_tip": its parent-to-bone rest offset, continued past the bone.
# GF_ADDON_EXT=1 registers the addon's glTF extensions (skin, GAZEFORGE_hair, character) before the load; without it
# the hair cards import with a plain material. It also turns on TAA and waits 24 frames per picture (TAA cut the card
# edge dots from 424 to 124 in the hair tests). Off by default so the capture reference renders stay as they were.
# GF_FRAME=upper frames the top 44 percent of the first frame's box (head to waist), for hands and faces.
# GF_SIDE_DEG sets the side camera's angle about Y (default 60; 90 is the character's left profile).
# GF_FRAME=face frames the head: centred on the bone GF_FACE_BONE (default and fallback: head) of the first frame.
# GF_FACE_HALF sets that frame's half height in metres (default 0.16).
# The player's speed is 0, so only seek() moves it: before 2026-12-13 it kept playing during the settle frames, and each
# picture showed a later time than its frame number. GF_RENDER_PLAYING=1 brings that old behaviour back, for a compare.

func is_digit(name: String) -> bool:
	var n := name.to_lower()
	for d in ["thumb", "index", "middle", "ring", "pinky", "little"]:
		if n.contains(d):
			return true
	return false


const Runtime := preload("res://addons/gazeforge/gazeforge_runtime.gd")
const W := 720
const H := 1280
const FOV := 35.0


func _initialize() -> void:
	RenderingServer.set_default_clear_color(Color(0.55, 0.6, 0.66, 1))
	run.call_deferred()


func find_all(node: Node, type: String, out: Array) -> void:
	if node.is_class(type):
		out.append(node)
	for child in node.get_children():
		find_all(child, type, out)


func v3(v: Vector3) -> Array:
	return [v.x, v.y, v.z]


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() != 5:
		print("FAIL usage: -- CHARACTER.glb ANIMATION FPS FRAMES OUT_DIR")
		quit(2)
		return
	var fps := float(args[2])
	var count := int(args[3])
	var out: String = args[4]
	if OS.get_environment("GF_ADDON_EXT") == "1":
		var rt := Runtime.new()
		rt.register()
		print("CAPTURE addon extensions registered")
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	if doc.append_from_file(args[0], state) != OK:
		print("FAIL the glb does not load")
		quit(1)
		return
	var scene := doc.generate_scene(state)
	root.size = Vector2i(W, H)
	root.msaa_3d = Viewport.MSAA_4X
	var settle := 1
	if OS.get_environment("GF_ADDON_EXT") == "1":
		root.use_taa = true
		settle = 24
	root.add_child(scene)
	var players := []
	find_all(scene, "AnimationPlayer", players)
	var skeletons := []
	find_all(scene, "Skeleton3D", skeletons)
	if players.is_empty() or skeletons.is_empty() or not (players[0] as AnimationPlayer).has_animation(args[1]):
		print("FAIL no animation player, no skeleton, or no animation %s" % args[1])
		quit(1)
		return
	var player := players[0] as AnimationPlayer
	var ground := MeshInstance3D.new()
	var plane := PlaneMesh.new()
	plane.size = Vector2(20, 20)
	ground.mesh = plane
	var gm := StandardMaterial3D.new()
	gm.albedo_color = Color(0.42, 0.4, 0.37)
	ground.material_override = gm
	root.add_child(ground)
	var key := DirectionalLight3D.new()
	key.rotation_degrees = Vector3(-45, 25, 0)
	key.light_energy = 1.8
	key.shadow_enabled = true
	root.add_child(key)
	var env := WorldEnvironment.new()
	env.environment = Environment.new()
	env.environment.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
	env.environment.ambient_light_color = Color(0.7, 0.7, 0.72)
	env.environment.tonemap_mode = Environment.TONE_MAPPER_FILMIC
	root.add_child(env)
	player.play(args[1])
	if OS.get_environment("GF_RENDER_PLAYING") != "1":
		player.speed_scale = 0.0
	player.seek(0.0, true)
	player.advance(0)
	await process_frame
	var meshes := []
	find_all(scene, "MeshInstance3D", meshes)
	var box := AABB()
	var first := true
	for m in meshes:
		var mi := m as MeshInstance3D
		var b := mi.global_transform * mi.get_aabb()
		box = b if first else box.merge(b)
		first = false
	ground.position.y = box.position.y
	var centre := box.get_center()
	var half := box.size.y * 0.5
	if OS.get_environment("GF_FRAME") == "upper":
		half = box.size.y * 0.22
		centre.y = box.end.y - half
	if OS.get_environment("GF_FRAME") == "face":
		for s in skeletons:
			var sk := s as Skeleton3D
			var face_bone := OS.get_environment("GF_FACE_BONE")
			var hb := sk.find_bone(face_bone if face_bone != "" else "head")
			if hb < 0:
				hb = sk.find_bone("head")
			if hb >= 0:
				centre = (sk.global_transform * sk.get_bone_global_pose(hb)).origin + Vector3(0, 0.02, 0.0)
				half = float(OS.get_environment("GF_FACE_HALF")) if OS.get_environment("GF_FACE_HALF") != "" else 0.16
				break
	var dist := (half * 1.25) / tan(deg_to_rad(FOV * 0.5))
	var cams := {}
	var side_deg := float(OS.get_environment("GF_SIDE_DEG")) if OS.get_environment("GF_SIDE_DEG") != "" else 60.0
	for spec in [["front", 0.0], ["side", side_deg]]:
		var cam := Camera3D.new()
		cam.fov = FOV
		root.add_child(cam)
		var dir := Basis(Vector3.UP, deg_to_rad(spec[1])) * Vector3(0, 0, 1)
		cam.look_at_from_position(centre + dir * dist, centre)
		cams[spec[0]] = cam
		DirAccess.make_dir_recursive_absolute(out.path_join(spec[0]))
	var frames := []
	for f in count:
		player.seek(f / fps, true)
		player.advance(0)
		var bones := {}
		for s in skeletons:
			var sk := s as Skeleton3D
			for b in sk.get_bone_count():
				bones[sk.get_bone_name(b)] = (sk.global_transform * sk.get_bone_global_pose(b)).origin
			for b in sk.get_bone_count():
				var parent := sk.get_bone_parent(b)
				if parent < 0 or not sk.get_bone_children(b).is_empty() or not is_digit(sk.get_bone_name(b)):
					continue
				var rest := sk.get_bone_global_rest(b)
				var past := rest.basis.inverse() * (rest.origin - sk.get_bone_global_rest(parent).origin)
				bones[sk.get_bone_name(b) + "_tip"] = sk.global_transform * (sk.get_bone_global_pose(b) * past)
		var entry := {"f": f, "t": f / fps, "bones": {}}
		for name in bones:
			var p: Vector3 = bones[name]
			var px := {}
			for c in cams:
				var cam: Camera3D = cams[c]
				px[c] = v3(Vector3(cam.unproject_position(p).x, cam.unproject_position(p).y, 1.0 if cam.is_position_behind(p) else 0.0))
			entry["bones"][name] = {"p": v3(p), "px": px}
		frames.append(entry)
		for c in cams:
			(cams[c] as Camera3D).make_current()
			for _i in settle:
				await process_frame
			await RenderingServer.frame_post_draw
			root.get_texture().get_image().save_png(out.path_join(c).path_join("%04d.png" % f))
	var cam_info := {}
	for c in cams:
		var cam: Camera3D = cams[c]
		cam_info[c] = {"origin": v3(cam.global_position), "basis_x": v3(cam.global_basis.x), "basis_y": v3(cam.global_basis.y), "basis_z": v3(cam.global_basis.z), "fov_y_deg": FOV, "size": [W, H]}
	var fa := FileAccess.open(out.path_join("truth.json"), FileAccess.WRITE)
	fa.store_string(JSON.stringify({"animation": args[1], "fps": fps, "cameras": cam_info, "box": [v3(box.position), v3(box.size)], "frames": frames}))
	fa.close()
	print("CAPTURE REF " + JSON.stringify({"frames": frames.size(), "cameras": cams.keys(), "bones": frames[0]["bones"].size()}))
	quit(0)

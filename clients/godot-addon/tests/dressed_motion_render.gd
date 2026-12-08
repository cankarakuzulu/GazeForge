extends SceneTree

# usage: godot --path ADDON_PROJECT --script res://tests/dressed_motion_render.gd -- DRESSED.glb OUT_DIR [SPEED_M_S] [TURN_DEG_S] [CLIP_FRAMES] [sway]
# A chase camera rides with the dressed character through a static world (a checker ground and posts), at a speed and
# a turn rate, so the world moves on screen as in a driving game. Saves, per anti-aliasing mode, a frame at rest and a
# frame in motion, the full view and the head enlarged. Prints MOTION {json}.

const Hair := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")
const DT := 1.0 / 60.0

var report := {"shots": [], "problems": []}


func _initialize() -> void:
	RenderingServer.set_default_clear_color(Color(0.62, 0.74, 0.86, 1))
	run.call_deferred()


func world() -> Node3D:
	var w := Node3D.new()
	var ground := MeshInstance3D.new()
	var plane := PlaneMesh.new()
	plane.size = Vector2(2000, 2000)
	ground.mesh = plane
	var sh := Shader.new()
	sh.code = "shader_type spatial;\nvoid fragment() {\n\tvec3 wp = (INV_VIEW_MATRIX * vec4(VERTEX, 1.0)).xyz;\n\tfloat c = mod(floor(wp.x * 0.5) + floor(wp.z * 0.5), 2.0);\n\tALBEDO = mix(vec3(0.30, 0.24, 0.17), vec3(0.62, 0.52, 0.37), c);\n\tROUGHNESS = 0.9;\n}\n"
	var m := ShaderMaterial.new()
	m.shader = sh
	ground.material_override = m
	ground.position.y = -1.2
	w.add_child(ground)
	var rng := RandomNumberGenerator.new()
	rng.seed = 7
	for k in 400:
		var post := MeshInstance3D.new()
		var box := BoxMesh.new()
		box.size = Vector3(0.4, rng.randf_range(2.0, 6.0), 0.4)
		post.mesh = box
		var pm := StandardMaterial3D.new()
		pm.albedo_color = Color(0.08, 0.07, 0.06) if k % 2 == 0 else Color(0.95, 0.93, 0.9)
		post.material_override = pm
		var a := rng.randf() * TAU
		var r := rng.randf_range(10.0, 90.0)
		post.position = Vector3(cos(a) * r, -1.2 + box.size.y * 0.5, sin(a) * r)
		w.add_child(post)
	return w


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var out: String = args[1]
	var speed := float(args[2]) if args.size() > 2 else 20.0
	var turn_rate := deg_to_rad(float(args[3]) if args.size() > 3 else 30.0)
	var clip_frames := int(args[4]) if args.size() > 4 else 0
	var sway := args.size() > 5 and args[5] == "sway"
	report["camera_sway"] = "2 cm sideways at 2 Hz, 1 cm vertical at 3 Hz" if sway else "none"
	report["speed_m_s"] = speed
	report["turn_deg_s"] = rad_to_deg(turn_rate)
	DirAccess.make_dir_recursive_absolute(out)
	var ext := Hair.new()
	GLTFDocument.register_gltf_document_extension(ext)
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var scene: Node3D = doc.generate_scene(state) if doc.append_from_file(args[0], state) == OK else null
	GLTFDocument.unregister_gltf_document_extension(ext)
	if scene == null:
		report["problems"].append("the dressed glb does not load")
		print("MOTION " + JSON.stringify(report))
		quit(1)
		return
	root.size = Vector2i(800, 800)
	root.add_child(world())
	var key := DirectionalLight3D.new()
	key.rotation_degrees = Vector3(-40, 30, 0)
	key.light_energy = 2.2
	key.shadow_enabled = true
	root.add_child(key)
	var env := WorldEnvironment.new()
	env.environment = Environment.new()
	env.environment.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
	env.environment.ambient_light_color = Color(0.6, 0.58, 0.55)
	env.environment.tonemap_mode = Environment.TONE_MAPPER_FILMIC
	root.add_child(env)
	var rig := Node3D.new()
	root.add_child(rig)
	rig.add_child(scene)
	var head: MeshInstance3D = null
	for mi in scene.find_children("*", "MeshInstance3D", true, false):
		if mi.name == "Head":
			head = mi
	await process_frame
	var kb := head.global_transform * head.get_aabb()
	var sk := head.get_node(head.skeleton) as Skeleton3D
	var facing := (sk.global_transform.basis * sk.get_bone_global_pose(0).basis).orthonormalized()
	var yaw0 := atan2(facing.z.x, facing.z.z)
	var aim := kb.get_center() + Vector3(0, kb.size.y * 0.1, 0)
	var cam := Camera3D.new()
	rig.add_child(cam)
	cam.fov = 30.0
	cam.look_at_from_position(aim + Basis(Vector3.UP, yaw0) * Vector3(-0.15, 0.1, -1).normalized() * 4.0, aim)
	var cam_base := cam.transform
	var tick := 0
	cam.make_current()
	var forward := Basis(Vector3.UP, yaw0) * Vector3(0, 0, 1)
	var modes := {"msaa2": [Viewport.MSAA_2X, false], "taa": [Viewport.MSAA_DISABLED, true]}
	var head_px := cam.unproject_position(aim)
	for mode in modes:
		root.msaa_3d = modes[mode][0]
		root.use_taa = modes[mode][1]
		for moving in [false, true]:
			rig.transform = Transform3D.IDENTITY
			var yaw := 0.0
			for f in 45:
				if moving:
					yaw += turn_rate * DT
					rig.transform = Transform3D(Basis(Vector3.UP, yaw), rig.transform.origin + Basis(Vector3.UP, yaw) * forward * speed * DT)
					tick += 1
					cam.transform = cam_base.translated_local(Vector3(0.02 * sin(TAU * 2.0 * tick * DT), 0.01 * sin(TAU * 3.0 * tick * DT), 0.0)) if sway else cam_base
				await process_frame
			await RenderingServer.frame_post_draw
			var img := root.get_texture().get_image()
			var tag := "%s_%s" % [mode, "motion" if moving else "still"]
			var c := Rect2i(Vector2i(head_px) - Vector2i(110, 110), Vector2i(220, 220)).intersection(Rect2i(Vector2i.ZERO, img.get_size()))
			if moving and clip_frames > 0:
				DirAccess.make_dir_recursive_absolute(out.path_join(mode + "_clip"))
				for f in clip_frames:
					yaw += turn_rate * DT
					rig.transform = Transform3D(Basis(Vector3.UP, yaw), rig.transform.origin + Basis(Vector3.UP, yaw) * forward * speed * DT)
					tick += 1
					cam.transform = cam_base.translated_local(Vector3(0.02 * sin(TAU * 2.0 * tick * DT), 0.01 * sin(TAU * 3.0 * tick * DT), 0.0)) if sway else cam_base
					await process_frame
					await RenderingServer.frame_post_draw
					root.get_texture().get_image().get_region(c).save_png(out.path_join(mode + "_clip").path_join("%03d.png" % f))
			img.save_png(out.path_join(tag + ".png"))
			var crop := img.get_region(c)
			crop.resize(c.size.x * 3, c.size.y * 3, Image.INTERPOLATE_NEAREST)
			crop.save_png(out.path_join(tag + "_head.png"))
			report["shots"].append(tag)
	print("MOTION " + JSON.stringify(report))
	quit(0)

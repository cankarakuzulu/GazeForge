extends SceneTree

# usage: godot --path ADDON_PROJECT --script res://tests/dressed_aa_render.gd -- DRESSED.glb OUT_DIR [HAIR_NODE] [MODES] [body | lap]
# MODES: a comma list of none, msaa2, fxaa, taa (default: all). A fifth argument "body" frames the whole character; "lap"
# frames the thighs (between thigh_l, thigh_r, calf_l and calf_r) from above.
# Loads a character dressed by `gazeforge dress` at run time with the GAZEFORGE_hair extension, checks that the hair
# node is skinned to the character's skeleton and carries the hair material, then renders the head from close and
# from a chase distance under each anti-aliasing mode (none, MSAA 2x, FXAA, TAA).
# Prints DRESSED {json}; exits 1 when a check fails.

const Hair := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")

var report := {"checks": [], "problems": [], "shots": []}


func _initialize() -> void:
	RenderingServer.set_default_clear_color(Color(0.56, 0.5, 0.42, 1))
	run.call_deferred()


func frames(n: int) -> void:
	for k in n:
		await process_frame


func check(ok: bool, what: String) -> void:
	report["checks"].append({"ok": ok, "what": what})
	if not ok:
		report["problems"].append(what)


func finish() -> void:
	print("DRESSED " + JSON.stringify(report))
	quit(0 if report["problems"].is_empty() else 1)


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var out: String = args[1]
	var hair_name: String = args[2] if args.size() > 2 else "Hair"
	DirAccess.make_dir_recursive_absolute(out)
	var scene: Node3D = null
	if args[0].begins_with("res://"):
		var packed = load(args[0])
		scene = (packed as PackedScene).instantiate() if packed is PackedScene else null
		report["path"] = "editor import"
	else:
		var ext := Hair.new()
		GLTFDocument.register_gltf_document_extension(ext)
		var doc := GLTFDocument.new()
		var state := GLTFState.new()
		var err := doc.append_from_file(args[0], state)
		scene = doc.generate_scene(state) if err == OK else null
		GLTFDocument.unregister_gltf_document_extension(ext)
		report["path"] = "run time"
	check(scene != null, "the dressed glb loads")
	if scene == null:
		finish()
		return
	root.add_child(scene)
	var hair: MeshInstance3D = null
	var head: MeshInstance3D = null
	for m in scene.find_children("*", "MeshInstance3D", true, false):
		if m.name == hair_name:
			hair = m
		elif m.name == "Head":
			head = m
	check(hair != null, "a MeshInstance3D named %s exists" % hair_name)
	check(head != null, "a MeshInstance3D named Head exists")
	if hair == null or head == null:
		finish()
		return
	check(hair.skin != null and hair.get_node_or_null(hair.skeleton) is Skeleton3D, "the hair is skinned to a Skeleton3D")
	check(hair.get_node_or_null(hair.skeleton) == head.get_node_or_null(head.skeleton), "the hair and the head use the same skeleton")
	var mat := hair.get_active_material(0)
	check(mat != null and mat.has_meta(Hair.META), "the hair carries the GAZEFORGE_hair material")
	var fmt: int = (hair.mesh as ArrayMesh).surface_get_format(0) if hair.mesh is ArrayMesh else 0
	check(((fmt >> Mesh.ARRAY_FORMAT_CUSTOM0_SHIFT) & Mesh.ARRAY_FORMAT_CUSTOM_MASK) == Mesh.ARRAY_CUSTOM_RGBA_FLOAT
		and ((fmt >> Mesh.ARRAY_FORMAT_CUSTOM3_SHIFT) & Mesh.ARRAY_FORMAT_CUSTOM_MASK) == Mesh.ARRAY_CUSTOM_RGBA_FLOAT, "the hair surface holds float CUSTOM0 and CUSTOM3")
	var hb := hair.global_transform * hair.get_aabb()
	var kb := head.global_transform * head.get_aabb()
	report["hair_box"] = [hb.position, hb.end]
	report["head_box"] = [kb.position, kb.end]
	check(hb.end.y > kb.end.y and hb.end.y < kb.end.y + 0.06, "the hair top is above the head top by less than 6 cm")
	check(kb.intersects(hb), "the hair box meets the head box")
	var head_mat := head.get_active_material(0) as BaseMaterial3D
	report["head_material"] = head_mat.resource_name if head_mat else ""
	if head_mat and head_mat.resource_name == "HeadSkin":
		var arrays := (head.mesh as ArrayMesh).surface_get_arrays(0)
		check(arrays[Mesh.ARRAY_COLOR] != null and (arrays[Mesh.ARRAY_COLOR] as PackedColorArray).size() > 0, "the head carries the scalp vertex colour")
		var lo := Color(1, 1, 1)
		for c in arrays[Mesh.ARRAY_COLOR] as PackedColorArray:
			lo = Color(minf(lo.r, c.r), minf(lo.g, c.g), minf(lo.b, c.b))
		report["head_vertex_colour_min"] = [lo.r, lo.g, lo.b]
		check(not head_mat.vertex_color_is_srgb, "HeadSkin reads the vertex colour as linear, as glTF stores it")
		check(head_mat.vertex_color_use_as_albedo, "HeadSkin multiplies its albedo by the vertex colour")
		for m in scene.find_children("*", "MeshInstance3D", true, false):
			if m.name == "Body":
				for k in (m as MeshInstance3D).mesh.get_surface_count():
					var bm := (m as MeshInstance3D).get_active_material(k) as BaseMaterial3D
					check(bm == null or not bm.vertex_color_use_as_albedo, "the Body's surface %d does not use vertex colour" % k)
	root.size = Vector2i(800, 800)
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
	var cam := Camera3D.new()
	root.add_child(cam)
	cam.make_current()
	var aim := kb.get_center() + Vector3(0, kb.size.y * 0.1, 0)
	var sk := head.get_node(head.skeleton) as Skeleton3D
	var facing := (sk.global_transform.basis * sk.get_bone_global_pose(0).basis).orthonormalized()
	var turn := Basis(Vector3.UP, atan2(facing.z.x, facing.z.z))
	report["facing_turn_deg"] = rad_to_deg(atan2(facing.z.x, facing.z.z))
	var views := {"close_q": [Vector3(0.6, 0.15, 0.8), 0.75, 30.0], "close_back": [Vector3(-0.4, 0.3, -1), 0.75, 30.0], "chase_4m": [Vector3(-0.3, 0.35, -1), 4.0, 30.0], "chase_6m": [Vector3(-0.3, 0.35, -1), 6.0, 30.0]}
	if args.size() > 4 and args[4] == "body":
		var all := kb
		for mi in scene.find_children("*", "MeshInstance3D", true, false):
			all = all.merge((mi as MeshInstance3D).global_transform * (mi as MeshInstance3D).get_aabb())
		aim = all.get_center()
		var reach := all.size.length() * 1.9
		views = {"body_front_q": [Vector3(0.5, 0.25, 1), reach, 30.0], "body_back_q": [Vector3(-0.5, 0.3, -1), reach, 30.0],
			"body_side": [Vector3(1, 0.1, 0), reach, 30.0], "body_back": [Vector3(0, 0.35, -1), reach, 30.0]}
	if args.size() > 4 and args[4] == "lap":
		var sum := Vector3.ZERO
		for b in ["thigh_l", "thigh_r", "calf_l", "calf_r"]:
			var i := sk.find_bone(b)
			check(i >= 0, "the skeleton has a bone %s" % b)
			if i >= 0:
				sum += sk.global_transform * sk.get_bone_global_pose(i).origin
		aim = sum / 4.0
		views = {"lap_front_high": [Vector3(0, 0.9, 1), 1.0, 30.0], "lap_left": [Vector3(1, 0.7, 0.4), 1.0, 30.0],
			"lap_right": [Vector3(-1, 0.7, 0.4), 1.0, 30.0], "lap_top": [Vector3(0, 1, 0.2), 1.0, 30.0]}
	var modes := {"none": [Viewport.MSAA_DISABLED, Viewport.SCREEN_SPACE_AA_DISABLED, false], "msaa2": [Viewport.MSAA_2X, Viewport.SCREEN_SPACE_AA_DISABLED, false],
		"fxaa": [Viewport.MSAA_DISABLED, Viewport.SCREEN_SPACE_AA_FXAA, false], "taa": [Viewport.MSAA_DISABLED, Viewport.SCREEN_SPACE_AA_DISABLED, true]}
	var wanted: PackedStringArray = args[3].split(",") if args.size() > 3 else PackedStringArray(modes.keys())
	for mode in modes:
		if not wanted.has(mode):
			continue
		var m: Array = modes[mode]
		root.msaa_3d = m[0]
		root.screen_space_aa = m[1]
		root.use_taa = m[2]
		for v in views:
			var spec: Array = views[v]
			cam.fov = spec[2]
			cam.look_at_from_position(aim + turn * (spec[0] as Vector3).normalized() * float(spec[1]), aim)
			await frames(24 if mode == "taa" else 5)
			await RenderingServer.frame_post_draw
			var path := out.path_join("%s_%s.png" % [mode, v])
			root.get_texture().get_image().save_png(path)
			report["shots"].append(path)
	finish()

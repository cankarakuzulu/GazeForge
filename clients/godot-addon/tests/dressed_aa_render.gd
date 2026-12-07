extends SceneTree

# usage: godot --path ADDON_PROJECT --script res://tests/dressed_aa_render.gd -- DRESSED.glb OUT_DIR [HAIR_NODE]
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
	var views := {"close_q": [Vector3(0.6, 0.15, 0.8), 0.75, 30.0], "close_back": [Vector3(-0.4, 0.3, -1), 0.75, 30.0], "chase_4m": [Vector3(-0.3, 0.35, -1), 4.0, 30.0], "chase_6m": [Vector3(-0.3, 0.35, -1), 6.0, 30.0]}
	var modes := {"none": [Viewport.MSAA_DISABLED, Viewport.SCREEN_SPACE_AA_DISABLED, false], "msaa2": [Viewport.MSAA_2X, Viewport.SCREEN_SPACE_AA_DISABLED, false],
		"fxaa": [Viewport.MSAA_DISABLED, Viewport.SCREEN_SPACE_AA_FXAA, false], "taa": [Viewport.MSAA_DISABLED, Viewport.SCREEN_SPACE_AA_DISABLED, true]}
	for mode in modes:
		var m: Array = modes[mode]
		root.msaa_3d = m[0]
		root.screen_space_aa = m[1]
		root.use_taa = m[2]
		for v in views:
			var spec: Array = views[v]
			cam.fov = spec[2]
			cam.look_at_from_position(aim + (spec[0] as Vector3).normalized() * float(spec[1]), aim)
			await frames(24 if mode == "taa" else 5)
			await RenderingServer.frame_post_draw
			var path := out.path_join("%s_%s.png" % [mode, v])
			root.get_texture().get_image().save_png(path)
			report["shots"].append(path)
	finish()

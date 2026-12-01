extends SceneTree

# usage: godot --path ADDON_PROJECT --script res://tests/hair_cards_render.gd -- CARDS.glb OUT_DIR [OTHER.glb ...]
# Loads hair cards made by `gazeforge hair-shade` with the GAZEFORGE_hair extension and any other glb beside them as
# they are, checks the import, and renders three views around the cards with the baked shadow on and off.
# Prints HAIR {json}; exits 1 when a check fails.

const Hair := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")

var report := {"checks": [], "problems": [], "shots": []}


func _initialize() -> void:
	RenderingServer.set_default_clear_color(Color(0.11, 0.11, 0.12, 1))
	run.call_deferred()


func frames(n: int) -> void:
	for k in n:
		await process_frame


func check(ok: bool, what: String) -> void:
	report["checks"].append({"ok": ok, "what": what})
	if not ok:
		report["problems"].append(what)


func load_glb(path: String, with_hair: bool) -> Node3D:
	var ext := Hair.new()
	if with_hair:
		GLTFDocument.register_gltf_document_extension(ext)
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var err := doc.append_from_file(path, state)
	var scene: Node3D = doc.generate_scene(state) if err == OK else null
	if with_hair:
		GLTFDocument.unregister_gltf_document_extension(ext)
	check(scene != null, "%s loads" % path.get_file())
	return scene


func hair_materials(scene: Node) -> Array:
	var out := []
	for m in scene.find_children("*", "MeshInstance3D", true, false):
		var mi := m as MeshInstance3D
		for s in mi.mesh.get_surface_count():
			var mat := mi.get_active_material(s)
			if mat != null and mat.has_meta(Hair.META):
				out.append([mi, s, mat])
	return out


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var out: String = args[1]
	DirAccess.make_dir_recursive_absolute(out)
	var cards := load_glb(args[0], true)
	if cards == null:
		print("HAIR " + JSON.stringify(report))
		quit(1)
		return
	root.add_child(cards)
	var mats := hair_materials(cards)
	check(not mats.is_empty(), "the cards carry the hair material")
	var custom_ok := true
	for entry in mats:
		var mesh := (entry[0] as MeshInstance3D).mesh as ArrayMesh
		var fmt: int = mesh.surface_get_format(entry[1])
		custom_ok = custom_ok and ((fmt >> Mesh.ARRAY_FORMAT_CUSTOM0_SHIFT) & Mesh.ARRAY_FORMAT_CUSTOM_MASK) == Mesh.ARRAY_CUSTOM_RGBA_FLOAT
		custom_ok = custom_ok and ((fmt >> Mesh.ARRAY_FORMAT_CUSTOM3_SHIFT) & Mesh.ARRAY_FORMAT_CUSTOM_MASK) == Mesh.ARRAY_CUSTOM_RGBA_FLOAT
	check(custom_ok, "the card surfaces hold float CUSTOM0 and CUSTOM3")
	for k in range(2, args.size()):
		var other := load_glb(args[k], false)
		if other != null:
			root.add_child(other)
	var box := AABB()
	var first := true
	for m in cards.find_children("*", "MeshInstance3D", true, false):
		var mi := m as MeshInstance3D
		var b := mi.global_transform * mi.get_aabb()
		box = b if first else box.merge(b)
		first = false
	report["cards_box"] = [box.position, box.end]
	root.size = Vector2i(640, 640)
	root.msaa_3d = Viewport.MSAA_4X
	var key := DirectionalLight3D.new()
	key.rotation_degrees = Vector3(-35, 25, 0)
	key.light_energy = 1.4
	key.shadow_enabled = true
	root.add_child(key)
	var rim := DirectionalLight3D.new()
	rim.rotation_degrees = Vector3(-25, 200, 0)
	rim.light_energy = 1.1
	root.add_child(rim)
	var env := WorldEnvironment.new()
	env.environment = Environment.new()
	env.environment.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
	env.environment.ambient_light_color = Color(0.45, 0.45, 0.5)
	env.environment.tonemap_mode = Environment.TONE_MAPPER_FILMIC
	root.add_child(env)
	var cam := Camera3D.new()
	cam.fov = 24.0
	root.add_child(cam)
	cam.make_current()
	var aim := box.get_center() + Vector3(0, box.size.y * 0.15, 0)
	var dist := maxf(box.size.length() * 2.2, 0.6)
	var views := {"q": Vector3(0.57, 0.12, 0.82), "side": Vector3(1, 0.1, 0), "back": Vector3(-0.35, 0.25, -1), "far": Vector3(0.57, 0.12, 0.82)}
	for variant in ["baked", "plain", "taa"]:
		root.use_taa = variant == "taa"
		for entry in mats:
			var mat := entry[2] as ShaderMaterial
			for m in [mat, mat.next_pass]:
				(m as ShaderMaterial).set_shader_parameter("use_baked_shadow", variant != "plain")
		for v in views:
			cam.look_at_from_position(aim + (views[v] as Vector3).normalized() * dist * (4.0 if v == "far" else 1.0), aim)
			await frames(24 if variant == "taa" else 5)
			await RenderingServer.frame_post_draw
			var path := out.path_join("%s_%s.png" % [variant, v])
			root.get_texture().get_image().save_png(path)
			report["shots"].append(path)
	print("HAIR " + JSON.stringify(report))
	quit(0 if report["problems"].is_empty() else 1)

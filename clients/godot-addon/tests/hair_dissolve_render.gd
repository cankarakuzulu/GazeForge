extends SceneTree

# usage: godot --path ADDON_PROJECT --script res://tests/hair_dissolve_render.gd -- DRESSED.glb OUT_DIR [HAIR_NODE]
# Loads a character dressed by `gazeforge dress` with the GAZEFORGE_hair extension and checks the near dissolve of
# the hair (the instance uniform near_dissolve = (gone nearer than, whole farther than), metres from the camera):
# off by default; whole when the hair is farther than the second value; gone when it is nearer than the first;
# partly gone between them, with no black pixels. Renders each case from the front with the light's shadow off.
# Prints DISSOLVE {json}; exits 1 when a check fails.

const Hair := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")
const UNIFORM := "near_dissolve"
const CALL := "hair_near_dissolved(VERTEX, FRAGCOORD.xy)"

var report := {"checks": [], "problems": [], "shots": []}


func _initialize() -> void:
	RenderingServer.set_default_clear_color(Color(0.56, 0.5, 0.42, 1))
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	report["checks"].append({"ok": ok, "what": what})
	if not ok:
		report["problems"].append(what)


func finish() -> void:
	print("DISSOLVE " + JSON.stringify(report))
	quit(0 if report["problems"].is_empty() else 1)


func shot(out: String, name: String) -> Image:
	await process_frame
	await process_frame
	await RenderingServer.frame_post_draw
	var img := root.get_texture().get_image()
	var path := out.path_join(name + ".png")
	img.save_png(path)
	report["shots"].append(path)
	return img


func differ(a: Image, b: Image) -> int:
	var da := a.get_data()
	var db := b.get_data()
	var step := da.size() / (a.get_width() * a.get_height())
	var n := 0
	for i in range(0, da.size(), step):
		if absi(da[i] - db[i]) > 2 or absi(da[i + 1] - db[i + 1]) > 2 or absi(da[i + 2] - db[i + 2]) > 2:
			n += 1
	return n


func black(a: Image) -> int:
	var da := a.get_data()
	var step := da.size() / (a.get_width() * a.get_height())
	var n := 0
	for i in range(0, da.size(), step):
		if da[i] < 6 and da[i + 1] < 6 and da[i + 2] < 6:
			n += 1
	return n


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var out: String = args[1]
	var hair_name: String = args[2] if args.size() > 2 else "Hair"
	DirAccess.make_dir_recursive_absolute(out)
	var ext := Hair.new()
	GLTFDocument.register_gltf_document_extension(ext)
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var err := doc.append_from_file(args[0], state)
	var scene: Node3D = doc.generate_scene(state) if err == OK else null
	GLTFDocument.unregister_gltf_document_extension(ext)
	check(scene != null, "the dressed glb loads")
	if scene == null:
		finish()
		return
	root.add_child(scene)
	var hair: MeshInstance3D = null
	for m in scene.find_children("*", "MeshInstance3D", true, false):
		if m.name == hair_name:
			hair = m
	check(hair != null, "a MeshInstance3D named %s exists" % hair_name)
	if hair == null:
		finish()
		return
	var mat := hair.get_active_material(0) as ShaderMaterial
	check(mat != null and mat.has_meta(Hair.META), "the hair carries the GAZEFORGE_hair material")
	if mat == null:
		finish()
		return
	check(mat.shader.code.contains(CALL), "the core pass has the near dissolve")
	check(mat.next_pass is ShaderMaterial and (mat.next_pass as ShaderMaterial).shader.code.contains(CALL), "the edge pass has the near dissolve")

	root.size = Vector2i(800, 800)
	root.msaa_3d = Viewport.MSAA_2X
	var key := DirectionalLight3D.new()
	key.rotation_degrees = Vector3(-40, 30, 0)
	key.light_energy = 2.2
	key.shadow_enabled = false
	root.add_child(key)
	var env := WorldEnvironment.new()
	env.environment = Environment.new()
	env.environment.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
	env.environment.ambient_light_color = Color(0.6, 0.58, 0.55)
	env.environment.tonemap_mode = Environment.TONE_MAPPER_FILMIC
	root.add_child(env)
	var aabb := hair.get_aabb()
	var aim := hair.global_transform * aabb.get_center()
	var reach := aabb.size.length() * 0.5
	var distance := 0.75
	var cam := Camera3D.new()
	root.add_child(cam)
	cam.make_current()
	cam.fov = 30.0
	cam.look_at_from_position(aim + Vector3(0.25, 0.1, 1.0).normalized() * distance, aim)
	var nearest := distance - reach
	var farthest := distance + reach
	report["hair_distance_m"] = {"nearest_at_least": nearest, "farthest_at_most": farthest}

	var off := await shot(out, "off")
	hair.visible = false
	var none := await shot(out, "no_hair")
	hair.visible = true
	var hair_px := differ(off, none)
	report["hair_pixels"] = hair_px
	check(hair_px > 2000, "the hair covers more than 2000 pixels of the picture (%d)" % hair_px)

	hair.set_instance_shader_parameter(UNIFORM, Vector2(nearest * 0.25, nearest * 0.5))
	var whole := await shot(out, "whole")
	var d_whole := differ(whole, off)
	report["whole_differs_from_off"] = d_whole
	check(d_whole == 0, "farther than the second value the hair is whole (%d pixels differ from off)" % d_whole)

	hair.set_instance_shader_parameter(UNIFORM, Vector2(farthest * 2.0, farthest * 4.0))
	var gone := await shot(out, "gone")
	var d_gone := differ(gone, none)
	report["gone_differs_from_no_hair"] = d_gone
	check(d_gone == 0, "nearer than the first value the hair is gone (%d pixels differ from no hair)" % d_gone)

	hair.set_instance_shader_parameter(UNIFORM, Vector2(nearest, farthest))
	var part := await shot(out, "part")
	var part_px := differ(part, none)
	report["part"] = {"hair_pixels": part_px, "share_of_off": float(part_px) / maxf(1.0, hair_px), "black_pixels": black(part), "black_pixels_off": black(off)}
	check(part_px > hair_px / 20 and part_px < hair_px * 19 / 20, "between the two values part of the hair is gone (%d of %d pixels left)" % [part_px, hair_px])
	check(black(part) <= black(off) + 4, "the partly gone hair has no black pixels (%d, off %d)" % [black(part), black(off)])

	hair.set_instance_shader_parameter(UNIFORM, Vector2.ZERO)
	var back := await shot(out, "off_again")
	check(differ(back, off) == 0, "the value (0, 0) turns the dissolve off again")
	finish()

extends SceneTree

# usage: godot --path ADDON_PROJECT --script res://tests/hair_sway_render.gd -- DRESSED.glb OUT_DIR [HAIR_NODE] [gpu WIDTH HEIGHT]
# Loads a character dressed by `gazeforge dress` with the GAZEFORGE_hair extension and checks the hair tip sway:
# the strand attribute carries root distances, a GazeForgeHairSway node with no input settles to zero, and a braking
# and a left-turn apparent acceleration move the hair tips the expected way. Renders rest, brake and turn from the side.
# With "gpu WIDTH HEIGHT" it also measures the viewport GPU time at that size for the hair with the sway, the same
# hair with the sway line removed from both passes, and no hair, in alternating rounds.
# Prints SWAY {json}; exits 1 when a check fails.

const Hair := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")
const Sway := preload("res://addons/gazeforge_skin/gazeforge_hair_sway.gd")
const SWAY_LINE := "\tVERTEX += hair_sway_offset(CUSTOM3.w);\n"

var report := {"checks": [], "problems": [], "shots": []}


func _initialize() -> void:
	RenderingServer.set_default_clear_color(Color(0.56, 0.5, 0.42, 1))
	run.call_deferred()


func check(ok: bool, what: String) -> void:
	report["checks"].append({"ok": ok, "what": what})
	if not ok:
		report["problems"].append(what)


func finish() -> void:
	print("SWAY " + JSON.stringify(report))
	quit(0 if report["problems"].is_empty() else 1)


func physics(n: int) -> void:
	for k in n:
		await physics_frame


func shot(out: String, name: String) -> void:
	await process_frame
	await process_frame
	await RenderingServer.frame_post_draw
	var path := out.path_join(name + ".png")
	root.get_texture().get_image().save_png(path)
	report["shots"].append(path)


func without_sway(shader: Shader) -> Shader:
	var s := Shader.new()
	s.code = shader.code.replace(SWAY_LINE, "")
	return s


func gpu_ms(frames: int) -> float:
	var rid := root.get_viewport_rid()
	var sum := 0.0
	for k in frames:
		await RenderingServer.frame_post_draw
		if k >= 10:
			sum += RenderingServer.viewport_get_measured_render_time_gpu(rid)
	return sum / float(frames - 10)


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
	var sk := hair.get_node_or_null(hair.skeleton) as Skeleton3D
	check(sk != null, "the hair is skinned to a Skeleton3D")
	var mat := hair.get_active_material(0) as ShaderMaterial
	check(mat != null and mat.has_meta(Hair.META), "the hair carries the GAZEFORGE_hair material")
	if sk == null or mat == null:
		finish()
		return
	var arrays := (hair.mesh as ArrayMesh).surface_get_arrays(0)
	var c3 = arrays[Mesh.ARRAY_CUSTOM3]
	check(c3 is PackedFloat32Array and (c3 as PackedFloat32Array).size() == (arrays[Mesh.ARRAY_VERTEX] as PackedVector3Array).size() * 4, "the hair has a float CUSTOM3 per vertex")
	if not c3 is PackedFloat32Array:
		finish()
		return
	var with_strand := 0
	var r_max := 0.0
	var r_sum := 0.0
	for v in (c3 as PackedFloat32Array).size() / 4:
		var w: float = c3[v * 4 + 3]
		if w >= 1.0:
			with_strand += 1
			r_max = maxf(r_max, w - 1.0)
			r_sum += w - 1.0
	report["root_distance"] = {"vertices_with_strand": with_strand, "max_m": r_max, "mean_m": r_sum / maxf(1.0, with_strand)}
	check(with_strand > 0 and r_max > 0.005 and r_max < 0.5, "the strand attribute carries root distances between 5 mm and 0.5 m")
	check(not without_sway(mat.shader).code.contains("hair_sway_offset(CUSTOM3.w)") and mat.shader.code.contains(SWAY_LINE), "the core pass applies the sway, and the no-sway copy removes it")
	check(mat.next_pass is ShaderMaterial and (mat.next_pass as ShaderMaterial).shader.code.contains(SWAY_LINE), "the edge pass applies the sway")

	var node: Node = Sway.new()
	node.hair = hair
	node.skeleton = sk
	node.head_bone = "head"
	scene.add_child(node)
	await physics(120)
	var rest: Vector3 = node.sway_value()
	var hi := sk.find_bone("head")
	var head := sk.get_bone_global_pose(hi)
	var head_world := (sk.global_transform.basis * head.basis).orthonormalized()
	var expected: Vector3 = node.head_basis_in_hair() * ((head_world.inverse() * Vector3(0, -9.81, 0) - sk.get_bone_global_rest(hi).basis.orthonormalized().inverse() * Vector3(0, -9.81, 0)) * node.gain)
	report["no_input"] = {"sway": rest, "expected": expected, "head_tilt_from_rest_deg": rad_to_deg(head.basis.orthonormalized().get_rotation_quaternion().angle_to(sk.get_bone_global_rest(hi).basis.orthonormalized().get_rotation_quaternion()))}
	check(rest.distance_to(expected) < 1e-3, "with no input the sway settles to the gravity change between the rest head and the posed head")
	var facing := (sk.global_transform.basis * sk.get_bone_global_pose(0).basis).orthonormalized()
	var forward := Basis(Vector3.UP, atan2(facing.z.x, facing.z.z)) * Vector3(0, 0, 1)
	var left := Vector3.UP.cross(forward).normalized()
	var g := Vector3(0, -9.81, 0)
	var hair_basis := hair.global_transform.basis.orthonormalized()
	var aim := hair.global_transform * hair.get_aabb().get_center()
	root.size = Vector2i(800, 800)
	root.msaa_3d = Viewport.MSAA_2X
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
	cam.fov = 30.0
	cam.look_at_from_position(aim - left * 0.75 + Vector3(0, 0.05, 0), aim)
	await shot(out, "side_rest")
	cam.look_at_from_position(aim + forward * 0.75 + Vector3(0, 0.05, 0), aim)
	await shot(out, "front_rest")

	var cases := {"brake_6": -6.0 * forward, "left_turn_5": 5.0 * left}
	var tips := {}
	for name in cases:
		var a_car: Vector3 = cases[name]
		node.set_apparent_acceleration(head_world.inverse() * (g - a_car))
		await physics(180)
		var value: Vector3 = node.sway_value()
		var world_dir := hair_basis * value
		var expect := -a_car.normalized()
		tips[name] = {"value": value, "tip_offset_mm": value.length() * r_max * r_max * 1000.0, "cos_to_expected": world_dir.normalized().dot(expect)}
		check(world_dir.normalized().dot(expect) > 0.9, "%s: the hair moves against the car's acceleration (cos %.3f)" % [name, world_dir.normalized().dot(expect)])
		cam.look_at_from_position(aim - left * 0.75 + Vector3(0, 0.05, 0), aim)
		await shot(out, "side_" + name)
		cam.look_at_from_position(aim + forward * 0.75 + Vector3(0, 0.05, 0), aim)
		await shot(out, "front_" + name)
	report["cases"] = tips
	node.clear_apparent_acceleration()
	var peaks := []
	for k in 240:
		await physics_frame
		peaks.append(node.sway_value().length())
	report["release_sway_at_1s_2s_4s"] = [peaks[59], peaks[119], peaks[239]]
	check(peaks[239] < 0.05 * float(tips["left_turn_5"]["value"].length()), "after the input stops the sway decays below 5 % in 4 s")

	if args.size() > 5 and args[3] == "gpu":
		DisplayServer.window_set_vsync_mode(DisplayServer.VSYNC_DISABLED)
		root.size = Vector2i(int(args[4]), int(args[5]))
		RenderingServer.viewport_set_measure_render_time(root.get_viewport_rid(), true)
		cam.look_at_from_position(aim + forward * 0.9 - left * 0.4 + Vector3(0, 0.1, 0), aim)
		node.set_apparent_acceleration(head_world.inverse() * (g + 6.0 * forward))
		var edge := mat.next_pass as ShaderMaterial
		var with := [mat.shader, edge.shader]
		var plain := [without_sway(mat.shader), without_sway(edge.shader)]
		var sums := {"sway": [], "no_sway": [], "no_hair": []}
		for round in 4:
			for mode in ["sway", "no_sway", "no_hair"]:
				hair.visible = mode != "no_hair"
				var pick: Array = plain if mode == "no_sway" else with
				mat.shader = pick[0]
				edge.shader = pick[1]
				sums[mode].append(await gpu_ms(130))
		mat.shader = with[0]
		edge.shader = with[1]
		hair.visible = true
		var mean := {}
		for mode in sums:
			var a: Array = sums[mode]
			mean[mode] = a.reduce(func(s, x): return s + x, 0.0) / a.size()
		report["gpu"] = {"size": [root.size.x, root.size.y], "rounds_ms": sums, "mean_ms": mean,
			"sway_cost_ms": mean["sway"] - mean["no_sway"], "hair_cost_ms": mean["sway"] - mean["no_hair"], "adapter": RenderingServer.get_video_adapter_name()}
	finish()

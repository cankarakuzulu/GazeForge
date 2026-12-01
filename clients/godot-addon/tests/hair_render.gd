extends SceneTree

# usage: godot --path ADDON_PROJECT --script res://tests/hair_render.gd -- CHARACTER.glb OUT_DIR
# Loads the glb at run time with the GAZEFORGE_hair extension, checks what the import attached, renders the head with
# the baked hair shadow on and off, and again with the head turned. Prints HAIR {json}; exits 1 when a check fails.

const Hair := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")
const SkinExt := preload("res://addons/gazeforge_skin/gazeforge_skin_extension.gd")

var report := {"checks": [], "problems": [], "shots": []}


func _initialize() -> void:
	RenderingServer.set_default_clear_color(Color(0.11, 0.11, 0.12, 1))
	run.call_deferred()


func frames(n: int) -> void:
	for k in n:
		await process_frame


func shot(path: String) -> void:
	await RenderingServer.frame_post_draw
	root.get_texture().get_image().save_png(path)
	report["shots"].append(path)


func check(ok: bool, what: String) -> void:
	report["checks"].append({"ok": ok, "what": what})
	if not ok:
		report["problems"].append(what)


func hair_meshes(scene: Node) -> Array:
	var out := []
	for m in scene.find_children("*", "MeshInstance3D", true, false):
		var mi := m as MeshInstance3D
		for s in mi.mesh.get_surface_count():
			var mat := mi.get_active_material(s)
			if mat != null and mat.has_meta(Hair.META):
				out.append(mi)
				break
	return out


func run() -> void:
	var args := OS.get_cmdline_user_args()
	var out: String = args[1]
	DirAccess.make_dir_recursive_absolute(out)
	var exts := [SkinExt.new(), Hair.new()]
	for e in exts:
		GLTFDocument.register_gltf_document_extension(e)
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var err := doc.append_from_file(args[0], state)
	if err != OK:
		report["problems"].append("load failed %d" % err)
		print("HAIR " + JSON.stringify(report))
		quit(1)
		return
	var scene: Node3D = doc.generate_scene(state)
	for e in exts:
		GLTFDocument.unregister_gltf_document_extension(e)
	root.add_child(scene)
	var hair := hair_meshes(scene)
	check(not hair.is_empty(), "a mesh carries the hair material")
	var custom_ok := 0
	var custom_checked := 0
	for mi in hair:
		var mesh: Mesh = (mi as MeshInstance3D).mesh
		for s in mesh.get_surface_count():
			var mat := (mi as MeshInstance3D).get_active_material(s)
			if mat == null or not mat.has_meta(Hair.META):
				continue
			custom_checked += 1
			var fmt: int = (mesh as ArrayMesh).surface_get_format(s)
			var all_float := true
			for shift in [Mesh.ARRAY_FORMAT_CUSTOM0_SHIFT, Mesh.ARRAY_FORMAT_CUSTOM1_SHIFT, Mesh.ARRAY_FORMAT_CUSTOM2_SHIFT, Mesh.ARRAY_FORMAT_CUSTOM3_SHIFT]:
				all_float = all_float and ((fmt >> shift) & Mesh.ARRAY_FORMAT_CUSTOM_MASK) == Mesh.ARRAY_CUSTOM_RGBA_FLOAT
			var arrays := mesh.surface_get_arrays(s)
			var c0: PackedFloat32Array = arrays[Mesh.ARRAY_CUSTOM0] if arrays[Mesh.ARRAY_CUSTOM0] != null else PackedFloat32Array()
			var c2: PackedFloat32Array = arrays[Mesh.ARRAY_CUSTOM2] if arrays[Mesh.ARRAY_CUSTOM2] != null else PackedFloat32Array()
			var n: int = (arrays[Mesh.ARRAY_VERTEX] as PackedVector3Array).size()
			var sane := c0.size() == n * 4 and c2.size() == n * 4
			if sane:
				for v in range(0, n, maxi(1, n / 50)):
					var mean := c0[v * 4] * 0.282095
					var nrm := Vector3(c2[v * 4 + 1], c2[v * 4 + 2], c2[v * 4 + 3])
					sane = sane and mean > -0.05 and mean < 1.1 and absf(nrm.length() - 1.0) < 0.02
			if all_float and sane:
				custom_ok += 1
	check(custom_checked > 0 and custom_ok == custom_checked, "every hair surface has float CUSTOM0..3 with a mean transmittance in [0, 1] and a unit bind normal (%d of %d)" % [custom_ok, custom_checked])
	report["hair_meshes"] = hair.map(func(m): return String(m.name))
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
	await frames(6)
	var sk := scene.find_children("*", "Skeleton3D", true, false)
	var skel: Skeleton3D = sk[0] if not sk.is_empty() else null
	check(skel != null, "the character has a skeleton")
	if skel == null:
		print("HAIR " + JSON.stringify(report))
		quit(1)
		return
	var head_bone := -1
	for name in ["Head", "head", "DEF-head"]:
		head_bone = skel.find_bone(name)
		if head_bone >= 0:
			break
	check(head_bone >= 0, "the skeleton has a head bone")
	var head: Vector3 = skel.global_transform * skel.get_bone_global_pose(maxi(head_bone, 0)).origin
	var aim := head + Vector3(0, 0.07, 0)
	var views := {"q": Vector3(0.57, 0.12, 0.82), "side": Vector3(1, 0.1, 0), "back": Vector3(-0.35, 0.25, -1)}
	for variant in ["baked", "plain", "turned"]:
		for mi in hair:
			for s in (mi as MeshInstance3D).mesh.get_surface_count():
				var mat := (mi as MeshInstance3D).get_active_material(s) as ShaderMaterial
				if mat != null and mat.has_meta(Hair.META):
					for m in [mat, mat.next_pass]:
						(m as ShaderMaterial).set_shader_parameter("use_baked_shadow", variant != "plain")
		if variant == "turned" and head_bone >= 0:
			skel.set_bone_pose_rotation(head_bone, skel.get_bone_pose_rotation(head_bone) * Quaternion(Vector3.UP, deg_to_rad(50)))
		for v in views:
			cam.look_at_from_position(aim + (views[v] as Vector3).normalized() * 0.95, aim)
			await frames(4)
			await shot(out.path_join("%s_%s.png" % [variant, v]))
	print("HAIR " + JSON.stringify(report))
	quit(0 if report["problems"].is_empty() else 1)

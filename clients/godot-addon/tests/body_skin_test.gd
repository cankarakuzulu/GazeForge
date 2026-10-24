extends SceneTree

const Extension := preload("res://addons/gazeforge_skin/gazeforge_skin_extension.gd")
const ErrorLog := preload("res://tests/error_log.gd")


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() < 1:
		print("usage: -- CHARACTER.glb [REPORT.json]")
		quit(2)
		return
	var log := ErrorLog.new()
	OS.add_logger(log)
	var ext := Extension.new()
	GLTFDocument.register_gltf_document_extension(ext)
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var err := doc.append_from_file(args[0], state)
	var root: Node = doc.generate_scene(state) if err == OK else null
	var report := {"glb": args[0], "errors": log.take(), "meshes": {}}
	var problems := PackedStringArray()
	if root == null:
		problems.append("append_from_file failed %d" % err)
	else:
		var bodies := 0
		for mi in root.find_children("*", "MeshInstance3D", true, false):
			var name: String = mi.name
			if not (name.begins_with("Body_LOD") or name.begins_with("Genitals_LOD") or name.begins_with("Head_LOD")):
				continue
			var m: Material = mi.get_active_material(0)
			var row := {"material": m.resource_name if m != null else "<none>", "class": m.get_class() if m != null else "<none>"}
			if m is BaseMaterial3D:
				var bm: BaseMaterial3D = m
				row["albedo_texture"] = _size(bm.albedo_texture)
				row["normal_texture"] = _size(bm.normal_texture) if bm.normal_enabled else null
				row["roughness_texture"] = _size(bm.roughness_texture)
				row["albedo_mean_srgb"] = _mean(bm.albedo_texture)
			elif m is ShaderMaterial:
				var sm: ShaderMaterial = m
				row["albedo_texture"] = _size(sm.get_shader_parameter("gf_base_color"))
				row["normal_texture"] = _size(sm.get_shader_parameter("gf_normal"))
				row["roughness_texture"] = _size(sm.get_shader_parameter("gf_metallic_roughness"))
			report["meshes"][name] = row
			if name.begins_with("Body_LOD") or name.begins_with("Genitals_LOD"):
				bodies += 1
				if str(row["material"]) != "body_skin":
					problems.append("%s: material %s, not body_skin" % [name, row["material"]])
				for key in ["albedo_texture", "normal_texture", "roughness_texture"]:
					if row.get(key) == null:
						problems.append("%s: no %s bound (material %s)" % [name, key, row["material"]])
		if bodies == 0:
			problems.append("no Body_LOD mesh in the scene")
		report["body_meshes"] = bodies
		root.free()
	GLTFDocument.unregister_gltf_document_extension(ext)
	OS.remove_logger(log)
	report["problems"] = problems
	if args.size() > 1:
		var f := FileAccess.open(args[1], FileAccess.WRITE)
		f.store_string(JSON.stringify(report, " "))
		f.close()
	print("BODY SKIN %s: %s" % ["PASS" if problems.is_empty() else "FAIL", "; ".join(problems)])
	quit(0 if problems.is_empty() else 1)


func _size(t) -> Variant:
	if t is Texture2D:
		return [t.get_width(), t.get_height()]
	return null


func _mean(t) -> Variant:
	if not t is Texture2D:
		return null
	var img: Image = t.get_image()
	if img == null:
		return null
	img = img.duplicate()
	if img.is_compressed():
		img.decompress()
	img.resize(64, 64, Image.INTERPOLATE_BILINEAR)
	var s := Color(0, 0, 0, 0)
	var n := 0
	for y in 64:
		for x in 64:
			var c := img.get_pixel(x, y)
			if absf(c.r - c.g) < 0.002 and absf(c.g - c.b) < 0.002:
				continue
			s += c
			n += 1
	return [s.r / max(n, 1), s.g / max(n, 1), s.b / max(n, 1)]

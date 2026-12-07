extends SceneTree

# usage: godot --headless --path PROJECT --script res://tests/hair_import_parity.gd -- res://IMPORTED.glb ABSOLUTE.glb [HAIR_NODE]
# The same dressed glb twice: through the editor import (res:// path) and through GLTFDocument at run time with the
# GAZEFORGE_hair extension. For every vertex of the imported hair surface, the run-time vertex with the same position
# and UV and normal (the cards are two-sided: a front and a back vertex share position and UV) must carry the same CUSTOM0..CUSTOM3 (the baked shadow and the strand frame). Catches an import step that
# reorders vertices after the extension moved the attributes. Prints PARITY {json}; exits 1 on a mismatch.

const Hair := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")


func hair_arrays(scene: Node, name: String) -> Array:
	for m in scene.find_children("*", "MeshInstance3D", true, false):
		if m.name == name:
			return (m as MeshInstance3D).mesh.surface_get_arrays(0)
	return []


func key(p: Vector3, uv: Vector2, n: Vector3) -> String:
	return "%.4f,%.4f,%.4f|%.3f,%.3f|%.1f,%.1f,%.1f" % [p.x, p.y, p.z, uv.x, uv.y, n.x, n.y, n.z]


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var name: String = args[2] if args.size() > 2 else "Hair"
	var report := {"problems": []}
	var imported := (load(args[0]) as PackedScene).instantiate()
	var ext := Hair.new()
	GLTFDocument.register_gltf_document_extension(ext)
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	doc.append_from_file(args[1], state)
	var runtime := doc.generate_scene(state)
	GLTFDocument.unregister_gltf_document_extension(ext)
	var a := hair_arrays(imported, name)
	var b := hair_arrays(runtime, name)
	if a.is_empty() or b.is_empty():
		report["problems"].append("no hair surface on one side")
	else:
		var index := {}
		var bp: PackedVector3Array = b[Mesh.ARRAY_VERTEX]
		var buv: PackedVector2Array = b[Mesh.ARRAY_TEX_UV]
		var bn: PackedVector3Array = b[Mesh.ARRAY_NORMAL]
		var duplicate_keys := 0
		var ambiguous := {}
		for i in bp.size():
			var kb := key(bp[i], buv[i], bn[i])
			if index.has(kb):
				duplicate_keys += 1
				ambiguous[kb] = true
			index[kb] = i
		report["duplicate_keys"] = duplicate_keys
		var over := [0, 0, 0, 0]
		var over_components := {}
		var ap: PackedVector3Array = a[Mesh.ARRAY_VERTEX]
		var auv: PackedVector2Array = a[Mesh.ARRAY_TEX_UV]
		var an: PackedVector3Array = a[Mesh.ARRAY_NORMAL]
		var unmatched := 0
		var worst := 0.0
		var compared := 0
		for i in ap.size():
			var k := key(ap[i], auv[i], an[i])
			if not index.has(k):
				unmatched += 1
				continue
			if ambiguous.has(k):
				continue
			var j: int = index[k]
			var cs := [Mesh.ARRAY_CUSTOM0, Mesh.ARRAY_CUSTOM1, Mesh.ARRAY_CUSTOM2, Mesh.ARRAY_CUSTOM3]
			for ci in 4:
				var x: PackedFloat32Array = a[cs[ci]]
				var y: PackedFloat32Array = b[cs[ci]]
				var bad := false
				for q in 4:
					var d := absf(x[4 * i + q] - y[4 * j + q])
					worst = maxf(worst, d)
					if d > 1e-3:
						bad = true
						var ck := "c%d.%d" % [ci, q]
						over_components[ck] = int(over_components.get(ck, 0)) + 1
				if bad:
					over[ci] += 1
			compared += 1
		report["vertices"] = [ap.size(), bp.size()]
		report["compared"] = compared
		report["unmatched_by_position_uv"] = unmatched
		report["worst_custom_difference"] = worst
		report["vertices_over_1e-3_per_custom"] = over
		report["components_over_1e-3"] = over_components
		if worst > 1e-3:
			report["problems"].append("a vertex carries another vertex's baked data (worst %f)" % worst)
		report["skipped_ambiguous_keys"] = ambiguous.size()
		if compared < ap.size() * 0.85:
			report["problems"].append("only %d of %d vertices matched by position and UV" % [compared, ap.size()])
	print("PARITY " + JSON.stringify(report))
	quit(0 if report["problems"].is_empty() else 1)

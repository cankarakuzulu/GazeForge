extends SceneTree

# usage: godot --headless --path clients/godot-addon --script res://tests/subsurface_test.gd [-- unregistered]
# Imports an in-memory glTF with three materials and checks GAZEFORGE_subsurface: "skin" (strength 0.7), "clamped"
# (strength 2, skin false) and "plain" (no extension). With "unregistered" the extension is not registered and the
# test must FAIL (proof that it checks the extension, not a default).

const Subsurface := preload("res://addons/gazeforge_skin/gazeforge_subsurface_extension.gd")


func gltf() -> PackedByteArray:
	var pos := PackedFloat32Array([0, 0, 0, 1, 0, 0, 0, 1, 0])
	var buf := pos.to_byte_array()
	var mats := [
		{"name": "skin", "extensions": {"GAZEFORGE_subsurface": {"version": 1, "strength": 0.7}}},
		{"name": "clamped", "extensions": {"GAZEFORGE_subsurface": {"version": 1, "strength": 2.0, "skin": false}}},
		{"name": "plain"},
	]
	var prims := []
	for i in mats.size():
		prims.append({"attributes": {"POSITION": 0}, "material": i})
	var doc := {
		"asset": {"version": "2.0"},
		"extensionsUsed": ["GAZEFORGE_subsurface"],
		"buffers": [{"byteLength": buf.size(), "uri": "data:application/octet-stream;base64," + Marshalls.raw_to_base64(buf)}],
		"bufferViews": [{"buffer": 0, "byteLength": buf.size()}],
		"accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]}],
		"materials": mats,
		"meshes": [{"name": "m", "primitives": prims}],
		"nodes": [{"mesh": 0, "name": "n"}],
		"scenes": [{"nodes": [0]}],
		"scene": 0,
	}
	return JSON.stringify(doc).to_utf8_buffer()


func _initialize() -> void:
	var register := not OS.get_cmdline_user_args().has("unregistered")
	var ext := Subsurface.new()
	if register:
		GLTFDocument.register_gltf_document_extension(ext)
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var problems := PackedStringArray()
	var err := doc.append_from_buffer(gltf(), "", state)
	if err != OK:
		problems.append("append_from_buffer failed %d" % err)
	else:
		var root := doc.generate_scene(state)
		var by_name := {}
		for mi in root.find_children("*", "MeshInstance3D", true, false):
			var mesh := (mi as MeshInstance3D).mesh
			for s in mesh.get_surface_count():
				var m := mesh.surface_get_material(s) as BaseMaterial3D
				by_name[m.resource_name] = m
		var want := {"skin": [true, 0.7, true], "clamped": [true, 1.0, false], "plain": [false, 0.0, true]}
		for n in want:
			if not by_name.has(n):
				problems.append("no material '%s'" % n)
				continue
			var m: BaseMaterial3D = by_name[n]
			var w: Array = want[n]
			if m.subsurf_scatter_enabled != w[0]:
				problems.append("%s: enabled %s, want %s" % [n, m.subsurf_scatter_enabled, w[0]])
			if w[0] and absf(m.subsurf_scatter_strength - float(w[1])) > 1e-6:
				problems.append("%s: strength %s, want %s" % [n, m.subsurf_scatter_strength, w[1]])
			if w[0] and m.subsurf_scatter_skin_mode != w[2]:
				problems.append("%s: skin mode %s, want %s" % [n, m.subsurf_scatter_skin_mode, w[2]])
		root.free()
	if register:
		GLTFDocument.unregister_gltf_document_extension(ext)
	print("%s subsurface %s" % ["PASS" if problems.is_empty() else "FAIL", "; ".join(problems)])
	quit(0 if problems.is_empty() else 1)

@tool
class_name GazeForgeHairExtension
extends GLTFDocumentExtension

const EXTENSION := "GAZEFORGE_hair"
const META := "gazeforge_hair"
const SCALP := "GAZEFORGE_scalp"
const CORE := preload("res://addons/gazeforge_skin/gazeforge_hair_core.gdshader")
const EDGE := preload("res://addons/gazeforge_skin/gazeforge_hair_edge.gdshader")
const ROLES := ["sh0_3", "sh4_7", "sh8_normal", "strand"]
const DEFAULTS := {"roughness": 0.4, "shift": 0.05, "specular": 1.0, "scatter": 0.35}
const MATCH_TOLERANCE := 1e-5


func _get_supported_extensions() -> PackedStringArray:
	return PackedStringArray([EXTENSION, SCALP])


func _import_post_parse(state: GLTFState) -> Error:
	var json: Dictionary = state.json
	var materials_json: Array = json.get("materials", [])
	var materials := state.get_materials()
	for i in mini(materials_json.size(), materials.size()):
		var entry = materials_json[i]
		if entry is Dictionary and entry.get("extensions") is Dictionary and entry["extensions"].has(SCALP) and materials[i] is BaseMaterial3D:
			materials[i].vertex_color_use_as_albedo = true
			materials[i].vertex_color_is_srgb = false
	var swap := {}
	var attributes := {}
	for i in mini(materials_json.size(), materials.size()):
		var entry = materials_json[i]
		if not entry is Dictionary or not entry.get("extensions") is Dictionary:
			continue
		var ext = entry["extensions"].get(EXTENSION)
		if ext == null or materials[i] == null or materials[i].has_meta(META):
			continue
		var built := build_material(ext, materials[i])
		if built.has("error"):
			push_error("%s: material %d '%s' %s; keeping the core material" % [EXTENSION, i, str(entry.get("name", "")), built["error"]])
			continue
		swap[materials[i]] = built["material"]
		materials[i] = built["material"]
		attributes[i] = built["attributes"]
	if swap.is_empty():
		return OK
	state.set_materials(materials)
	var meshes := state.get_meshes()
	var meshes_json: Array = json.get("meshes", [])
	for m in mini(meshes.size(), meshes_json.size()):
		var gltf_mesh: GLTFMesh = meshes[m]
		var result := attach_attributes(state, meshes_json[m], gltf_mesh, attributes)
		if result.has("error"):
			push_error("%s: mesh %d '%s' %s; the hair draws without its baked shadow" % [EXTENSION, m, str(meshes_json[m].get("name", "")), result["error"]])
		var mesh: ImporterMesh = gltf_mesh.mesh
		if mesh != null:
			for s in mesh.get_surface_count():
				var mat := mesh.get_surface_material(s)
				if swap.has(mat):
					mesh.set_surface_material(s, swap[mat])
		var instance := gltf_mesh.get_instance_materials()
		for s in instance.size():
			if swap.has(instance[s]):
				instance[s] = swap[instance[s]]
		gltf_mesh.set_instance_materials(instance)
	return OK


static func build_material(ext, core: Material) -> Dictionary:
	if not ext is Dictionary or int(ext.get("version", 0)) != 1:
		return {"error": "has a %s that is not version 1" % EXTENSION}
	var attrs = ext.get("attributes")
	if not attrs is Dictionary:
		return {"error": "names no attributes"}
	var names := PackedStringArray()
	for role in ROLES:
		if not attrs.get(role) is String or not str(attrs[role]).begins_with("_"):
			return {"error": "attribute role '%s' is missing or does not start with _" % role}
		names.append(str(attrs[role]))
	if not core is BaseMaterial3D:
		return {"error": "has no core BaseMaterial3D to build on"}
	var base: BaseMaterial3D = core
	var defaults: Dictionary = ext.get("defaults", {}) if ext.get("defaults") is Dictionary else {}
	var edge := ShaderMaterial.new()
	edge.shader = EDGE
	edge.render_priority = 1
	var material := ShaderMaterial.new()
	material.shader = CORE
	material.resource_name = core.resource_name
	material.next_pass = edge
	for m in [material, edge]:
		m.set_shader_parameter("hair_albedo", base.albedo_texture)
		m.set_shader_parameter("tint", base.albedo_color)
		m.set_shader_parameter("alpha_cut", base.alpha_scissor_threshold)
		for key in DEFAULTS:
			var value = defaults.get(key, DEFAULTS[key])
			m.set_shader_parameter(key, float(value) if (value is float or value is int) else DEFAULTS[key])
	material.set_meta(META, {"version": 1, "attributes": names})
	return {"material": material, "attributes": names}


static func attach_attributes(state: GLTFState, mesh_json: Dictionary, gltf_mesh: GLTFMesh, by_material: Dictionary) -> Dictionary:
	var mesh: ImporterMesh = gltf_mesh.mesh
	var prims: Array = mesh_json.get("primitives", [])
	if mesh == null or prims.is_empty():
		return {}
	var wanted := []
	for p in prims:
		var mat := int(p.get("material", -1)) if p is Dictionary else -1
		wanted.append(by_material.get(mat, PackedStringArray()))
	if wanted.all(func(w): return w.is_empty()):
		return {}
	if prims.size() != mesh.get_surface_count():
		return {"error": "has %d primitives and %d imported surfaces" % [prims.size(), mesh.get_surface_count()]}
	var rebuilt := ImporterMesh.new()
	rebuilt.set_name(mesh.get_name())
	rebuilt.resource_name = mesh.resource_name
	rebuilt.set_blend_shape_mode(mesh.get_blend_shape_mode())
	for b in mesh.get_blend_shape_count():
		rebuilt.add_blend_shape(mesh.get_blend_shape_name(b))
	var attached := 0
	for s in mesh.get_surface_count():
		var arrays := mesh.get_surface_arrays(s)
		var flags := mesh.get_surface_format(s) & Mesh.ARRAY_FLAG_USE_8_BONE_WEIGHTS
		var names: PackedStringArray = wanted[s]
		if not names.is_empty():
			var data := read_custom(state, prims[s], names, arrays[Mesh.ARRAY_VERTEX])
			if data.has("error"):
				return data
			var slots := [Mesh.ARRAY_CUSTOM0, Mesh.ARRAY_CUSTOM1, Mesh.ARRAY_CUSTOM2, Mesh.ARRAY_CUSTOM3]
			var shifts := [Mesh.ARRAY_FORMAT_CUSTOM0_SHIFT, Mesh.ARRAY_FORMAT_CUSTOM1_SHIFT, Mesh.ARRAY_FORMAT_CUSTOM2_SHIFT, Mesh.ARRAY_FORMAT_CUSTOM3_SHIFT]
			for k in 4:
				arrays[slots[k]] = data["values"][k]
				flags |= Mesh.ARRAY_CUSTOM_RGBA_FLOAT << shifts[k]
			attached += 1
		var blends := []
		for b in mesh.get_blend_shape_count():
			blends.append(mesh.get_surface_blend_shape_arrays(s, b))
		var lods := {}
		for l in mesh.get_surface_lod_count(s):
			lods[mesh.get_surface_lod_size(s, l)] = mesh.get_surface_lod_indices(s, l)
		rebuilt.add_surface(mesh.get_surface_primitive_type(s), arrays, blends, lods, mesh.get_surface_material(s), mesh.get_surface_name(s), flags)
	gltf_mesh.mesh = rebuilt
	return {"attached": attached}


static func read_custom(state: GLTFState, prim: Dictionary, names: PackedStringArray, verts: PackedVector3Array) -> Dictionary:
	var attrs: Dictionary = prim.get("attributes", {})
	var position = read_floats(state, attrs.get("POSITION"), 3)
	if position is String:
		return {"error": "POSITION: " + position}
	var n := verts.size()
	if (position as PackedFloat32Array).size() != n * 3:
		return {"error": "imported %d vertices from %d glTF vertices; the baked hair data cannot be matched" % [n, (position as PackedFloat32Array).size() / 3]}
	var step := maxi(1, n / 64)
	for v in range(0, n, step):
		var p := Vector3(position[v * 3], position[v * 3 + 1], position[v * 3 + 2])
		if not p.is_equal_approx(verts[v]) and p.distance_to(verts[v]) > MATCH_TOLERANCE:
			return {"error": "vertex %d moved on import (%s against %s); the baked hair data cannot be matched" % [v, verts[v], p]}
	var values := []
	for name in names:
		var data = read_floats(state, attrs.get(name), 4)
		if data is String:
			return {"error": "%s: %s" % [name, data]}
		if (data as PackedFloat32Array).size() != n * 4:
			return {"error": "%s has %d values for %d vertices" % [name, (data as PackedFloat32Array).size(), n]}
		values.append(data)
	return {"values": values}


static func read_floats(state: GLTFState, accessor_index, width: int):
	if not (accessor_index is float or accessor_index is int):
		return "missing"
	var json: Dictionary = state.json
	var accessors: Array = json.get("accessors", [])
	var i := int(accessor_index)
	if i < 0 or i >= accessors.size():
		return "accessor %d does not exist" % i
	var acc: Dictionary = accessors[i]
	if int(acc.get("componentType", 0)) != 5126 or not acc.has("bufferView"):
		return "accessor %d is not plain float data" % i
	var views: Array = json.get("bufferViews", [])
	var view: Dictionary = views[int(acc["bufferView"])]
	var buf: PackedByteArray = state.buffers[int(view.get("buffer", 0))]
	var base := int(view.get("byteOffset", 0)) + int(acc.get("byteOffset", 0))
	var stride := int(view.get("byteStride", width * 4))
	var count := int(acc["count"])
	if base + (count - 1) * stride + width * 4 > buf.size():
		return "accessor %d runs past its buffer" % i
	var out := PackedFloat32Array()
	out.resize(count * width)
	for v in count:
		for k in width:
			out[v * width + k] = buf.decode_float(base + v * stride + k * 4)
	return out

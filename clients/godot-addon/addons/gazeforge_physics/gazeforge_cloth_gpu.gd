class_name GazeForgeClothGPU
extends Node

const KERNEL := "res://addons/gazeforge_physics/gazeforge_cloth_gpu.glsl"
const EMBED := "res://addons/gazeforge_physics/gazeforge_cloth_embed.glsl"
const RECORD := 160
const ACCEL_OFFSET := 96

const SURFACE := """shader_type spatial;
render_mode blend_mix, depth_draw_opaque, CULL, diffuse_burley, specular_schlick_ggx;

uniform vec4 albedo : source_color = vec4(1.0);
uniform sampler2D texture_albedo : source_color, filter_linear_mipmap, repeat_enable;
uniform float roughness = 1.0;
uniform sampler2D texture_roughness : hint_roughness_g, filter_linear_mipmap, repeat_enable;
uniform vec4 roughness_texture_channel = vec4(0.0, 1.0, 0.0, 0.0);
uniform float metallic = 0.0;
uniform sampler2D texture_metallic : hint_default_white, filter_linear_mipmap, repeat_enable;
uniform vec4 metallic_texture_channel = vec4(0.0, 0.0, 1.0, 0.0);
uniform float specular = 0.5;
uniform bool use_normal_map = false;
uniform sampler2D texture_normal : hint_roughness_normal, filter_linear_mipmap, repeat_enable;
uniform float normal_scale = 1.0;
uniform vec3 uv1_scale = vec3(1.0);
uniform vec3 uv1_offset = vec3(0.0);

uniform bool gf_cloth_on = false;
uniform sampler2D gf_cloth_pos : filter_nearest;
uniform sampler2D gf_cloth_nrm : filter_nearest;
uniform int gf_tex_w = 256;
uniform mat4 gf_model_from_sim = mat4(1.0);

void vertex() {
	UV = UV * uv1_scale.xy + uv1_offset.xy;
	if (gf_cloth_on) {
		ivec2 t = ivec2(VERTEX_ID % gf_tex_w, VERTEX_ID / gf_tex_w);
		vec4 p = texelFetch(gf_cloth_pos, t, 0);
		if (p.w > 0.5) {
			float s = sign(dot(cross(NORMAL, TANGENT), BINORMAL));
			vec3 n = normalize(mat3(gf_model_from_sim) * texelFetch(gf_cloth_nrm, t, 0).xyz);
			VERTEX = (gf_model_from_sim * vec4(p.xyz, 1.0)).xyz;
			TANGENT = normalize(TANGENT - n * dot(n, TANGENT));
			BINORMAL = (s == 0.0 ? 1.0 : s) * cross(n, TANGENT);
			NORMAL = n;
		}
	}
}

void fragment() {
	vec4 a = texture(texture_albedo, UV);
	ALBEDO = albedo.rgb * a.rgb;
	METALLIC = dot(texture(texture_metallic, UV), metallic_texture_channel) * metallic;
	ROUGHNESS = dot(texture(texture_roughness, UV), roughness_texture_channel) * roughness;
	SPECULAR = specular;
	if (use_normal_map) {
		NORMAL_MAP = texture(texture_normal, UV).rgb;
		NORMAL_MAP_DEPTH = normal_scale;
	}
}
"""

@export var mesh_instance: MeshInstance3D
@export var skeleton: Skeleton3D
@export_dir var data_dir := ""
@export var cloth_on := true:
	set = set_cloth_on
@export var world_gravity := Vector3(0.0, -9.81, 0.0)
@export var kernel_path := KERNEL
@export var embed_path := EMBED

var report := {"problems": []}
var _ready_ok := false
var _node := {}
var _man := {}
var _rd: RenderingDevice
var _bufs := {}
var _initial := {}
var _shaders := []
var _cloth_pipe := RID()
var _embed_pipe := RID()
var _cloth_set := RID()
var _embed_set := RID()
var _pos_tex := RID()
var _nrm_tex := RID()
var _nv := 0
var _groups := 0
var _binds := []
var _pelvis_bind := -1
var _pelvis_bone := -1
var _Dp := Transform3D()
var _Dp_inv := Transform3D()
var _Dm: Array[Transform3D] = []
var _g0 := Vector3.ZERO
var _input := Vector3.ZERO
var _has_input := false
var _sim_override := Vector3.ZERO
var _has_sim_override := false
var _material: ShaderMaterial
var _t0 := 0
var _frames := 0
var _reset := false
var _last_acc := Vector3.ZERO


func _ready() -> void:
	_t0 = Time.get_ticks_usec()
	if mesh_instance == null or skeleton == null or data_dir == "":
		_fail("set mesh_instance, skeleton and data_dir")
		return
	_node = JSON.parse_string(FileAccess.get_file_as_string(data_dir.path_join("node.json")))
	_man = JSON.parse_string(FileAccess.get_file_as_string(data_dir.path_join("manifest.json")))
	if not (_node is Dictionary and _man is Dictionary):
		_fail("cannot read node.json or manifest.json in " + data_dir)
		return
	var hz := Engine.physics_ticks_per_second
	if hz != int(_node["physics_hz"]):
		report["problems"].append("the cloth is tuned for %d Hz physics; this project runs %d Hz" % [int(_node["physics_hz"]), hz])
	if not _map_bones() or not _check_rest():
		return
	var order := _vertex_order()
	if order.is_empty():
		return
	var embed := _reorder_embed(order)
	_make_material()
	report["cpu_setup_ms"] = (Time.get_ticks_usec() - _t0) / 1000.0
	RenderingServer.call_on_render_thread(_gpu_init.bind(embed))


func set_cloth_on(v: bool) -> void:
	if v and not cloth_on:
		_reset = true
	cloth_on = v
	if _material:
		_material.set_shader_parameter("gf_cloth_on", v and _ready_ok)


func set_apparent_acceleration(pelvis_frame: Vector3) -> void:
	_input = pelvis_frame
	_has_input = true


func clear_apparent_acceleration() -> void:
	_has_input = false


func set_sim_acceleration_for_test(sim_frame: Vector3) -> void:
	_sim_override = sim_frame
	_has_sim_override = true


func _fail(what: String) -> void:
	report["problems"].append(what)
	push_error("GazeForgeClothGPU: " + what + "; the cloth stays skinned")
	set_physics_process(false)


func _m4(rows: Array) -> Transform3D:
	return Transform3D(Basis(Vector3(rows[0][0], rows[1][0], rows[2][0]), Vector3(rows[0][1], rows[1][1], rows[2][1]),
		Vector3(rows[0][2], rows[1][2], rows[2][2])), Vector3(rows[0][3], rows[1][3], rows[2][3]))


func _map_bones() -> bool:
	var skin := mesh_instance.skin
	if skin == null:
		_fail("the mesh has no skin")
		return false
	var by_name := {}
	for j in skin.get_bind_count():
		var nm := String(skin.get_bind_name(j))
		var b := skin.get_bind_bone(j)
		if nm == "" and b >= 0:
			nm = skeleton.get_bone_name(b)
		if b < 0:
			b = skeleton.find_bone(nm)
		by_name[nm] = [j, b]
	for nm in _node["bones"]:
		if not by_name.has(nm) or by_name[nm][1] < 0:
			_fail("the cloth's bone '%s' is not in the mesh's skin" % nm)
			return false
		_binds.append(by_name[nm])
	var pi: int = (_node["bones"] as Array).find(_node["pelvis"])
	_pelvis_bind = pi
	_pelvis_bone = _binds[pi][1]
	_Dp = _m4(_node["Dp"])
	_Dp_inv = _Dp.affine_inverse()
	for m in _node["Dm"]:
		_Dm.append(_m4(m))
	var g: Array = _node["g0_sim"]
	_g0 = Vector3(g[0], g[1], g[2])
	return true


func _skin_matrix(k: int, rest: bool) -> Transform3D:
	var j: int = _binds[k][0]
	var b: int = _binds[k][1]
	var gp := skeleton.get_bone_global_rest(b) if rest else skeleton.get_bone_global_pose(b)
	return gp * mesh_instance.skin.get_bind_pose(j)


func _check_rest() -> bool:
	var ref := _skin_matrix(_pelvis_bind, true)
	var spread := 0.0
	for k in _binds.size():
		var m := _skin_matrix(k, true)
		spread = maxf(spread, (m.basis.x - ref.basis.x).length() + (m.basis.y - ref.basis.y).length() + (m.basis.z - ref.basis.z).length())
		spread = maxf(spread, (m.origin - ref.origin).length())
	report["rest_skin_spread"] = spread
	if spread > 2e-3:
		_fail("the mesh is not drawn in its rest pose by one transform (spread %.4f); the cloth was baked on that pose" % spread)
		return false
	return true


func _vertex_order() -> PackedInt32Array:
	var arrays := mesh_instance.mesh.surface_get_arrays(0)
	var gv: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
	var gn: PackedVector3Array = arrays[Mesh.ARRAY_NORMAL]
	var cp := FileAccess.get_file_as_bytes(data_dir.path_join("check_pos.bin")).to_float32_array()
	var cnr := FileAccess.get_file_as_bytes(data_dir.path_join("check_nrm.bin")).to_float32_array()
	var nv := int(_node["vertices"])
	if cp.size() != nv * 3 or cnr.size() != nv * 3:
		_fail("check_pos.bin or check_nrm.bin does not hold %d vertices" % nv)
		return PackedInt32Array()
	var cells := {}
	for v in nv:
		var key := Vector3i(roundi(cp[3 * v] * 1e5), roundi(cp[3 * v + 1] * 1e5), roundi(cp[3 * v + 2] * 1e5))
		if not cells.has(key):
			cells[key] = []
		cells[key].append(v)
	var order := PackedInt32Array()
	order.resize(gv.size())
	var worst_dot := 1.0
	var worst_mm := 0.0
	var missing := 0
	for i in gv.size():
		var p := gv[i]
		var best := -1
		var best_d := -2.0
		var base := Vector3i(roundi(p.x * 1e5), roundi(p.y * 1e5), roundi(p.z * 1e5))
		for dx in [-1, 0, 1]:
			for dy in [-1, 0, 1]:
				for dz in [-1, 0, 1]:
					var key: Vector3i = base + Vector3i(dx, dy, dz)
					if not cells.has(key):
						continue
					for v in cells[key]:
						var d := gn[i].dot(Vector3(cnr[3 * v], cnr[3 * v + 1], cnr[3 * v + 2]))
						if d > best_d:
							best_d = d
							best = v
		order[i] = best
		if best < 0:
			missing += 1
			continue
		worst_dot = minf(worst_dot, best_d)
		worst_mm = maxf(worst_mm, (p - Vector3(cp[3 * best], cp[3 * best + 1], cp[3 * best + 2])).length() * 1000.0)
	report["godot_vertices"] = gv.size()
	report["glb_vertices"] = nv
	report["order_missing"] = missing
	report["order_worst_normal_dot"] = worst_dot
	report["order_worst_mm"] = worst_mm
	if missing > 0 or worst_dot < 0.9:
		_fail("%d mesh vertices have no cloth vertex (worst normal agreement %.3f)" % [missing, worst_dot])
		return PackedInt32Array()
	return order


func _reorder_embed(order: PackedInt32Array) -> PackedByteArray:
	var src := FileAccess.get_file_as_bytes(data_dir.path_join("embed.bin"))
	var out := PackedByteArray()
	out.resize(order.size() * RECORD)
	for i in order.size():
		var o := order[i] * RECORD
		for b in RECORD:
			out[i * RECORD + b] = src[o + b]
	_nv = order.size()
	return out


func _make_material() -> void:
	var base := mesh_instance.get_active_material(0) as BaseMaterial3D
	var sh := Shader.new()
	var cull := "cull_back"
	if base and base.cull_mode == BaseMaterial3D.CULL_DISABLED:
		cull = "cull_disabled"
	elif base and base.cull_mode == BaseMaterial3D.CULL_FRONT:
		cull = "cull_front"
	sh.code = SURFACE.replace("CULL", cull)
	_material = ShaderMaterial.new()
	_material.shader = sh
	if base:
		_material.set_shader_parameter("albedo", base.albedo_color)
		_material.set_shader_parameter("texture_albedo", base.albedo_texture)
		_material.set_shader_parameter("roughness", base.roughness)
		_material.set_shader_parameter("texture_roughness", base.roughness_texture)
		_material.set_shader_parameter("roughness_texture_channel", _channel(base.roughness_texture_channel))
		_material.set_shader_parameter("metallic", base.metallic)
		_material.set_shader_parameter("texture_metallic", base.metallic_texture)
		_material.set_shader_parameter("metallic_texture_channel", _channel(base.metallic_texture_channel))
		_material.set_shader_parameter("specular", base.metallic_specular)
		_material.set_shader_parameter("use_normal_map", base.normal_enabled and base.normal_texture != null)
		_material.set_shader_parameter("texture_normal", base.normal_texture)
		_material.set_shader_parameter("normal_scale", base.normal_scale)
		_material.set_shader_parameter("uv1_scale", base.uv1_scale)
		_material.set_shader_parameter("uv1_offset", base.uv1_offset)
		if base.roughness_texture == null:
			_material.set_shader_parameter("roughness_texture_channel", Vector4(0, 0, 0, 0))
			_material.set_shader_parameter("roughness", base.roughness)
		report["material_copied_from"] = base.resource_name
	_material.set_shader_parameter("gf_tex_w", int(_node["tex_w"]))
	mesh_instance.set_surface_override_material(0, _material)


func _channel(c: int) -> Vector4:
	var v := Vector4.ZERO
	v[clampi(c, 0, 3)] = 1.0
	return v


func _spirv(path: String) -> RDShaderSPIRV:
	if ResourceLoader.exists(path):
		var f := load(path) as RDShaderFile
		if f:
			report["shaders"] = "imported"
			return f.get_spirv()
	var s := RDShaderSource.new()
	s.language = RenderingDevice.SHADER_LANGUAGE_GLSL
	s.source_compute = FileAccess.get_file_as_string(path).replace("#[compute]", "")
	report["shaders"] = "compiled at run time"
	return _rd.shader_compile_spirv_from_source(s)


func _storage(binding: int, data: PackedByteArray) -> RDUniform:
	var buf := _rd.storage_buffer_create(data.size(), data)
	_bufs[binding] = buf
	var u := RDUniform.new()
	u.uniform_type = RenderingDevice.UNIFORM_TYPE_STORAGE_BUFFER
	u.binding = binding
	u.add_id(buf)
	return u


func _uniform(binding: int, rid: RID, kind: int) -> RDUniform:
	var u := RDUniform.new()
	u.uniform_type = kind
	u.binding = binding
	u.add_id(rid)
	return u


func _gpu_init(embed: PackedByteArray) -> void:
	_rd = RenderingServer.get_rendering_device()
	if _rd == null:
		_fail.call_deferred("no RenderingDevice (the compatibility renderer has none)")
		return
	var pipes := []
	for path in [kernel_path, embed_path]:
		var sp := _spirv(path)
		if sp == null or sp.compile_error_compute != "":
			_fail.call_deferred("the compute shader %s does not compile: %s" % [path, sp.compile_error_compute if sp else "no SPIR-V"])
			return
		var shader := _rd.shader_create_from_spirv(sp)
		_shaders.append(shader)
		pipes.append(_rd.compute_pipeline_create(shader))
	_cloth_pipe = pipes[0]
	_embed_pipe = pipes[1]
	var us: Array[RDUniform] = []
	for b in _man["buffers"]:
		var data := FileAccess.get_file_as_bytes(data_dir.path_join(b["file"]))
		var binding := int(b["binding"])
		if binding in [1, 2, 10]:
			_initial[binding] = data
		us.append(_storage(binding, data))
	_cloth_set = _rd.uniform_set_create(us, _shaders[0], 0)
	var fmt := RDTextureFormat.new()
	fmt.width = int(_node["tex_w"])
	fmt.height = int(ceil(float(_nv) / float(_node["tex_w"])))
	fmt.format = RenderingDevice.DATA_FORMAT_R32G32B32A32_SFLOAT
	fmt.usage_bits = RenderingDevice.TEXTURE_USAGE_SAMPLING_BIT | RenderingDevice.TEXTURE_USAGE_STORAGE_BIT | RenderingDevice.TEXTURE_USAGE_CAN_UPDATE_BIT
	var zero := PackedByteArray()
	zero.resize(fmt.width * fmt.height * 16)
	_pos_tex = _rd.texture_create(fmt, RDTextureView.new(), [zero])
	_nrm_tex = _rd.texture_create(fmt, RDTextureView.new(), [zero])
	var ep := PackedInt32Array([_nv, int(_node["tex_w"]), 0, 0]).to_byte_array()
	var cl_of := FileAccess.get_file_as_bytes(data_dir.path_join("clus_of.bin"))
	var eus: Array[RDUniform] = []
	eus.append(_storage(100, ep))
	eus[0].binding = 0
	eus.append(_uniform(1, _bufs[int(_man.get("out_binding", 23))], RenderingDevice.UNIFORM_TYPE_STORAGE_BUFFER))
	eus.append(_uniform(2, _bufs[10], RenderingDevice.UNIFORM_TYPE_STORAGE_BUFFER))
	eus.append(_storage(101, embed))
	eus[3].binding = 3
	eus.append(_storage(102, cl_of))
	eus[4].binding = 4
	eus.append(_uniform(5, _pos_tex, RenderingDevice.UNIFORM_TYPE_IMAGE))
	eus.append(_uniform(6, _nrm_tex, RenderingDevice.UNIFORM_TYPE_IMAGE))
	_embed_set = _rd.uniform_set_create(eus, _shaders[1], 0)
	_groups = int(ceil(_nv / 64.0))
	if not (_cloth_set.is_valid() and _embed_set.is_valid() and _pos_tex.is_valid() and _nrm_tex.is_valid()):
		_fail.call_deferred("could not create the GPU resources")
		return
	_gpu_ready.call_deferred()


func _gpu_ready() -> void:
	var pt := Texture2DRD.new()
	pt.texture_rd_rid = _pos_tex
	var nt := Texture2DRD.new()
	nt.texture_rd_rid = _nrm_tex
	_material.set_shader_parameter("gf_cloth_pos", pt)
	_material.set_shader_parameter("gf_cloth_nrm", nt)
	_ready_ok = true
	report["gpu_ready_ms"] = (Time.get_ticks_usec() - _t0) / 1000.0
	set_cloth_on(cloth_on)


func _physics_process(_delta: float) -> void:
	if not _ready_ok or not cloth_on:
		return
	var kp := _skin_matrix(_pelvis_bind, false)
	var kp_inv := kp.affine_inverse()
	var bones := PackedFloat32Array()
	bones.resize(_binds.size() * 16)
	for k in _binds.size():
		var m := _Dp_inv * kp_inv * _skin_matrix(k, false) * _Dm[k]
		var o := k * 16
		var cols := [m.basis.x, m.basis.y, m.basis.z]
		for c in 3:
			bones[o + 4 * c] = cols[c].x
			bones[o + 4 * c + 1] = cols[c].y
			bones[o + 4 * c + 2] = cols[c].z
		bones[o + 12] = m.origin.x
		bones[o + 13] = m.origin.y
		bones[o + 14] = m.origin.z
		bones[o + 15] = 1.0
	var frame := kp * _Dp
	var a_sim: Vector3
	if _has_sim_override:
		a_sim = _sim_override
	else:
		var a_skel: Vector3
		if _has_input:
			a_skel = skeleton.get_bone_global_pose(_pelvis_bone).basis.orthonormalized() * _input
		else:
			a_skel = skeleton.global_transform.basis.orthonormalized().inverse() * world_gravity
		a_sim = frame.basis.orthonormalized().inverse() * a_skel
	var acc := a_sim - _g0
	_last_acc = acc
	var to_model := mesh_instance.global_transform.affine_inverse() * skeleton.global_transform * frame
	_material.set_shader_parameter("gf_model_from_sim", Projection(to_model))
	var reset := _reset
	_reset = false
	RenderingServer.call_on_render_thread(_gpu_step.bind(bones.to_byte_array(), PackedFloat32Array([acc.x, acc.y, acc.z, 0.0]).to_byte_array(), reset))
	if _frames == 0:
		report["first_dispatch_ms"] = (Time.get_ticks_usec() - _t0) / 1000.0
	_frames += 1


func _gpu_step(bones: PackedByteArray, accel: PackedByteArray, reset: bool) -> void:
	if reset:
		for b in _initial:
			_rd.buffer_update(_bufs[b], 0, _initial[b].size(), _initial[b])
	_rd.buffer_update(_bufs[21], 0, bones.size(), bones)
	_rd.buffer_update(_bufs[0], ACCEL_OFFSET, accel.size(), accel)
	var cl := _rd.compute_list_begin()
	_rd.compute_list_bind_compute_pipeline(cl, _cloth_pipe)
	_rd.compute_list_bind_uniform_set(cl, _cloth_set, 0)
	_rd.compute_list_dispatch(cl, 1, 1, 1)
	_rd.compute_list_add_barrier(cl)
	_rd.compute_list_bind_compute_pipeline(cl, _embed_pipe)
	_rd.compute_list_bind_uniform_set(cl, _embed_set, 0)
	_rd.compute_list_dispatch(cl, _groups, 1, 1)
	_rd.compute_list_end()


func _exit_tree() -> void:
	if _rd == null:
		return
	if _material:
		_material.set_shader_parameter("gf_cloth_on", false)
		_material.set_shader_parameter("gf_cloth_pos", null)
		_material.set_shader_parameter("gf_cloth_nrm", null)
		if is_instance_valid(mesh_instance) and mesh_instance.get_surface_override_material(0) == _material:
			mesh_instance.set_surface_override_material(0, null)
	var rids := [_cloth_set, _embed_set, _pos_tex, _nrm_tex, _cloth_pipe, _embed_pipe]
	rids.append_array(_bufs.values())
	rids.append_array(_shaders)
	RenderingServer.call_on_render_thread(_free_rids.bind(rids))


func _free_rids(rids: Array) -> void:
	for r in rids:
		if r is RID and (r as RID).is_valid():
			_rd.free_rid(r)

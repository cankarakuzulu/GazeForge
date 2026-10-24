class_name GazeForgeCloth
extends SoftBody3D

@export var cloth_mesh: Mesh
@export var mesh_transform: Transform3D
@export var skeleton_path: NodePath
@export var skin_source: Skin
@export var pinned: PackedInt32Array
@export var colliders: Array
@export var range_source: NodePath

var _skeleton: Skeleton3D
var _source: GeometryInstance3D
var _influences: Array = []
var _bodies: Array = []


func _ready() -> void:
	if Engine.is_editor_hint():
		return
	_skeleton = get_node_or_null(skeleton_path) as Skeleton3D
	if _skeleton == null or skin_source == null or cloth_mesh == null:
		push_error("GazeForgeCloth %s: no skeleton, skin or mesh; the cloth is not driven" % name)
		return
	_source = get_node_or_null(range_source) as GeometryInstance3D
	var bind_bone := PackedInt32Array()
	for j in skin_source.get_bind_count():
		var b := skin_source.get_bind_bone(j)
		bind_bone.append(b if b >= 0 else _skeleton.find_bone(skin_source.get_bind_name(j)))
		if bind_bone[j] < 0:
			push_error("GazeForgeCloth %s: the skin binds '%s', which the skeleton does not have; the cloth is not driven" % [name, skin_source.get_bind_name(j)])
			return
	var surfaces := []
	for s in cloth_mesh.get_surface_count():
		surfaces.append(influences(cloth_mesh.surface_get_arrays(s), bind_bone))
	if mesh == null:
		mesh = world_mesh(surfaces)
		linear_stiffness = 1.0
		simulation_precision = 10
		for s in cloth_mesh.get_surface_count():
			var m := cloth_mesh.surface_get_material(s)
			if m is BaseMaterial3D and (m as BaseMaterial3D).cull_mode != BaseMaterial3D.CULL_DISABLED:
				var both := (m as BaseMaterial3D).duplicate() as BaseMaterial3D
				both.cull_mode = BaseMaterial3D.CULL_DISABLED
				set_surface_override_material(s, both)
		_reenter.call_deferred()
	for i in pinned:
		set_point_pinned(i, true)
		_influences.append(surfaces[0][i])
	var count := _skeleton.get_bone_count()
	for c in colliders:
		var bone := int(c.get("bone", -1))
		if bone < 0 or bone >= count or not c.has("head"):
			push_error("GazeForgeCloth %s: collider %s has no bone in the skeleton (index %d of %d); the cloth runs without it" % [name, c.get("bone_name", "?"), bone, count])
			continue
		var body := AnimatableBody3D.new()
		body.top_level = true
		var shape := CollisionShape3D.new()
		var capsule := CapsuleShape3D.new()
		var scale := (_skeleton.global_transform.basis * _skeleton.get_bone_global_pose(bone).basis).get_scale().x
		capsule.radius = float(c["radius"]) * scale
		capsule.height = (c["head"] as Vector3).distance_to(c["tail"]) * scale + 2.0 * capsule.radius
		shape.shape = capsule
		body.add_child(shape)
		add_child(body)
		_bodies.append([body, bone, c["head"], c["tail"]])
	_place_bodies()
	_follow_range()


# A soft body builds its points from its mesh and global transform only when it enters the world: a mesh assigned
# while it is outside the tree logs an error per vertex, and one assigned once it is inside leaves it with no points
# (measured on Godot 4.7.2). So the importer leaves the mesh unset, and the node takes it in _ready and enters again.
# The soft body also resets its own transform to keep its points in world space.
func _reenter() -> void:
	var parent := get_parent()
	var at := get_index()
	parent.remove_child(self)
	top_level = true
	transform = Transform3D.IDENTITY
	parent.add_child(self)
	parent.move_child(self, at)


# A soft body ignores the scale in its transform, so its mesh is the skinned cloth baked into world space at the
# character's place, size and pose, and the body itself sits at the identity. Skinning through the bind poses (not the
# raw vertices) keeps it right after Godot's rest fixer has re-posed the rest.
func influences(arrays: Array, bind_bone: PackedInt32Array) -> Array:
	var verts: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
	var bones: PackedInt32Array = arrays[Mesh.ARRAY_BONES]
	var weights: PackedFloat32Array = arrays[Mesh.ARRAY_WEIGHTS]
	var per := bones.size() / maxi(verts.size(), 1)
	var out := []
	for i in verts.size():
		var one := []
		for k in per:
			var w := weights[i * per + k]
			if w > 0.0:
				var j := bones[i * per + k]
				one.append([bind_bone[j], w, skin_source.get_bind_pose(j) * verts[i], j])
		out.append(one)
	return out


func world_mesh(surfaces: Array) -> ArrayMesh:
	var out := ArrayMesh.new()
	for s in cloth_mesh.get_surface_count():
		var arrays := cloth_mesh.surface_get_arrays(s)
		var verts: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
		var normals = arrays[Mesh.ARRAY_NORMAL]
		for i in verts.size():
			var turn := Basis()
			var heaviest := 0.0
			var p := Vector3.ZERO
			for inf in surfaces[s][i]:
				var pose := _skeleton.global_transform * _skeleton.get_bone_global_pose(inf[0])
				p += (pose * inf[2]) * inf[1]
				if inf[1] > heaviest:
					heaviest = inf[1]
					turn = (pose.basis * skin_source.get_bind_pose(inf[3]).basis).orthonormalized()
			verts[i] = p
			if normals != null:
				normals[i] = (turn * normals[i]).normalized()
		arrays[Mesh.ARRAY_VERTEX] = verts
		if normals != null:
			arrays[Mesh.ARRAY_NORMAL] = normals
		arrays[Mesh.ARRAY_TANGENT] = null
		arrays[Mesh.ARRAY_BONES] = null
		arrays[Mesh.ARRAY_WEIGHTS] = null
		out.add_surface_from_arrays(Mesh.PRIMITIVE_TRIANGLES, arrays)
		out.surface_set_material(s, cloth_mesh.surface_get_material(s))
	return out


func _physics_process(_delta: float) -> void:
	if _skeleton == null or _influences.is_empty():
		return
	var rid := get_physics_rid()
	for n in pinned.size():
		PhysicsServer3D.soft_body_move_point(rid, pinned[n], skinned_target(n))
	_place_bodies()
	_follow_range()


func skinned_target(n: int) -> Vector3:
	var p := Vector3.ZERO
	for inf in _influences[n]:
		p += (_skeleton.get_bone_global_pose(inf[0]) * inf[2]) * inf[1]
	return _skeleton.global_transform * p


func _place_bodies() -> void:
	for entry in _bodies:
		var bone_world := _skeleton.global_transform * _skeleton.get_bone_global_pose(entry[1])
		var head: Vector3 = bone_world * entry[2]
		var tail: Vector3 = bone_world * entry[3]
		var up := (tail - head).normalized() if head.distance_to(tail) > 1e-6 else Vector3.UP
		entry[0].global_transform = Transform3D(Basis(Quaternion(Vector3.UP, up)), (head + tail) * 0.5)


func _follow_range() -> void:
	if _source == null or not _source.is_inside_tree():
		return
	visibility_range_begin = _source.visibility_range_begin
	visibility_range_end = _source.visibility_range_end
	visibility_range_begin_margin = _source.visibility_range_begin_margin
	visibility_range_end_margin = _source.visibility_range_end_margin
	visibility_range_fade_mode = _source.visibility_range_fade_mode
	if _source.custom_aabb.has_volume():
		custom_aabb = global_transform.affine_inverse() * (_source.global_transform * _source.custom_aabb)

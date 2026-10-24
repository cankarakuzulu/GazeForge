@tool
class_name GazeForgeRestFixer
extends RefCounted

const Rename := preload("res://addons/gazeforge/gazeforge_rename.gd")
const ORIGIN_META := "gazeforge_origin"

# A port of Godot 4.7's PostImportPluginSkeletonRestFixer with the options the GazeForge import sets (apply node
# transforms, normalize position tracks, overwrite axis, keep the global rest of leftover bones, fix silhouette), for
# characters loaded at run time, where that editor code does not exist: libraries imported with a BoneMap carry
# rotations relative to the profile's reference rests, so only a skeleton rewritten the same way plays them. The bones
# must already carry the profile names (is_renamed). Kept step for step in Godot's order, so the result can be compared
# with Godot's own (tests/rest_parity_test.gd).


static func apply(root: Node, skeleton: Skeleton3D, profile: SkeletonProfile, silhouette := true, threshold_deg := 15.0) -> Dictionary:
	var count := skeleton.get_bone_count()
	var prof := Skeleton3D.new()
	for i in profile.bone_size:
		prof.add_bone(profile.get_bone_name(i))
		prof.set_bone_rest(i, profile.get_reference_pose(i))
	for i in profile.bone_size:
		var parent := profile.find_bone(profile.get_bone_parent(i))
		if parent >= 0:
			prof.set_bone_parent(i, parent)
	var global := Transform3D.IDENTITY
	var at: Node = skeleton
	while at != null:
		if at is Node3D:
			global = (at as Node3D).transform * global
			(at as Node3D).transform = Transform3D.IDENTITY
		if at == root:
			break
		at = at.get_parent()
	global.origin = Vector3.ZERO
	var scl := global.basis.get_scale()
	var turn := global.orthonormalized()
	var queue := Array(skeleton.get_parentless_bones())
	for b in queue:
		skeleton.set_bone_rest(b, turn * skeleton.get_bone_rest(b))
	while not queue.is_empty():
		var b: int = queue.pop_front()
		queue.append_array(Array(skeleton.get_bone_children(b)))
		var rest := skeleton.get_bone_rest(b)
		skeleton.set_bone_rest(b, Transform3D(rest.basis, rest.origin * scl))
	var top := {}
	for b in skeleton.get_parentless_bones():
		top[b] = true
	var global_q := global.basis.get_rotation_quaternion()
	for track in tracks_on(root, skeleton):
		var anim: Animation = track[0]
		var i: int = track[1]
		var b := skeleton.find_bone(String(anim.track_get_path(i).get_subname(0)))
		for k in anim.track_get_key_count(i):
			var v = anim.track_get_key_value(i, k)
			match anim.track_get_type(i):
				Animation.TYPE_POSITION_3D:
					anim.track_set_key_value(i, k, global.basis * v + global.origin if top.has(b) else v * scl)
				Animation.TYPE_ROTATION_3D:
					if top.has(b):
						anim.track_set_key_value(i, k, global_q * v)
				Animation.TYPE_SCALE_3D:
					if top.has(b):
						anim.track_set_key_value(i, k, (turn.basis * Basis.from_scale(v)).get_scale())
	complement_rotations(root, skeleton, profile)
	var pre: Array[Transform3D] = []
	for i in count:
		pre.append(skeleton.get_bone_global_rest(i))
	var turned := PackedStringArray()
	if silhouette:
		var todo := Array(prof.get_parentless_bones())
		while not todo.is_empty():
			var p: int = todo.pop_front()
			todo.append_array(Array(prof.get_bone_children(p)))
			var s := skeleton.find_bone(prof.get_bone_name(p))
			if s < 0 or profile.get_tail_direction(p) == SkeletonProfile.TAIL_DIRECTION_END:
				continue
			var prof_tail := Vector3.ZERO
			var src_tail := Vector3.ZERO
			if profile.get_tail_direction(p) == SkeletonProfile.TAIL_DIRECTION_AVERAGE_CHILDREN:
				var children := prof.get_bone_children(p)
				if children.is_empty():
					continue
				var all := true
				for c in children:
					var sc := skeleton.find_bone(prof.get_bone_name(c))
					if sc < 0:
						all = false
						break
					prof_tail += prof.get_bone_global_rest(c).origin
					src_tail += skeleton.get_bone_global_rest(sc).origin
				if not all:
					continue
				prof_tail /= children.size()
				src_tail /= children.size()
			if profile.get_tail_direction(p) == SkeletonProfile.TAIL_DIRECTION_SPECIFIC_CHILD:
				var pt := prof.find_bone(profile.get_bone_tail(p))
				if pt < 0:
					continue
				var st := skeleton.find_bone(prof.get_bone_name(pt))
				if st < 0:
					continue
				prof_tail = prof.get_bone_global_rest(pt).origin
				src_tail = skeleton.get_bone_global_rest(st).origin
			var prof_dir := prof_tail - prof.get_bone_global_rest(p).origin
			var src_dir := src_tail - skeleton.get_bone_global_rest(s).origin
			if is_zero_approx(prof_dir.length_squared()) or is_zero_approx(src_dir.length_squared()):
				continue
			prof_dir = prof_dir.normalized()
			src_dir = src_dir.normalized()
			if absf(rad_to_deg(src_dir.angle_to(prof_dir))) > threshold_deg:
				var diff := Basis(Quaternion(src_dir, prof_dir))
				var pg := Basis()
				if skeleton.get_bone_parent(s) >= 0:
					pg = skeleton.get_bone_global_rest(skeleton.get_bone_parent(s)).basis
				var rest := skeleton.get_bone_rest(s)
				skeleton.set_bone_rest(s, Transform3D(pg.inverse() * diff * pg * rest.basis, rest.origin))
				turned.append(prof.get_bone_name(p))
	var silhouette_diff: Array[Transform3D] = []
	for i in count:
		silhouette_diff.append(pre[i] * skeleton.get_bone_global_rest(i).affine_inverse())
	var hips := skeleton.find_bone(profile.scale_base_bone)
	if hips >= 0 and absf(skeleton.get_bone_global_rest(hips).origin.y) > 0.0:
		skeleton.motion_scale = absf(skeleton.get_bone_global_rest(hips).origin.y)
	var old_global: Array[Transform3D] = []
	var old_rest: Array[Transform3D] = []
	for i in count:
		old_global.append(skeleton.get_bone_global_rest(i))
		old_rest.append(skeleton.get_bone_rest(i))
	var keep := {}
	queue = Array(skeleton.get_parentless_bones())
	while not queue.is_empty():
		var b: int = queue.pop_front()
		queue.append_array(Array(skeleton.get_bone_children(b)))
		if profile.find_bone(skeleton.get_bone_name(b)) >= 0:
			continue
		var mapped_below := false
		var below := Array(skeleton.get_bone_children(b))
		while not below.is_empty() and not mapped_below:
			var d: int = below.pop_front()
			below.append_array(Array(skeleton.get_bone_children(d)))
			mapped_below = profile.find_bone(skeleton.get_bone_name(d)) >= 0
		if not mapped_below:
			keep[b] = true
	var diffs: Array[Basis] = []
	diffs.resize(count)
	queue = Array(skeleton.get_parentless_bones())
	while not queue.is_empty():
		var b: int = queue.pop_front()
		queue.append_array(Array(skeleton.get_bone_children(b)))
		var parent := skeleton.get_bone_parent(b)
		var pg := Basis()
		if parent >= 0:
			pg = skeleton.get_bone_global_rest(parent).basis
		var tgt := Basis()
		var p := profile.find_bone(skeleton.get_bone_name(b))
		if p >= 0:
			tgt = pg.inverse() * prof.get_bone_global_rest(p).basis
		elif keep.has(b):
			tgt = pg.inverse() * old_global[b].basis
		var rest := skeleton.get_bone_rest(b)
		diffs[b] = tgt.inverse() * (diffs[parent] if parent >= 0 else Basis()) * rest.basis
		var diff := diffs[parent] if parent >= 0 else Basis()
		skeleton.set_bone_rest(b, Transform3D(tgt, diff * rest.origin))
	prof.free()
	var mlt := 1.0 / skeleton.motion_scale
	for track in tracks_on(root, skeleton):
		var anim: Animation = track[0]
		var i: int = track[1]
		var b := skeleton.find_bone(String(anim.track_get_path(i).get_subname(0)))
		var parent := skeleton.get_bone_parent(b)
		var old_pg := old_global[parent] if parent >= 0 else Transform3D.IDENTITY
		var new_pg := skeleton.get_bone_global_rest(parent) if parent >= 0 else Transform3D.IDENTITY
		var new_rest := skeleton.get_bone_rest(b)
		for k in anim.track_get_key_count(i):
			var v = anim.track_get_key_value(i, k)
			match anim.track_get_type(i):
				Animation.TYPE_ROTATION_3D:
					var old_pg_q := old_pg.basis.get_rotation_quaternion()
					var new_pg_q := new_pg.basis.get_rotation_quaternion()
					anim.track_set_key_value(i, k, new_pg_q.inverse() * old_pg_q * v * old_rest[b].basis.get_rotation_quaternion().inverse() * old_pg_q.inverse() * new_pg_q * new_rest.basis.get_rotation_quaternion())
				Animation.TYPE_SCALE_3D:
					anim.track_set_key_value(i, k, (new_pg.basis.inverse() * old_pg.basis * Basis.from_scale(v) * old_rest[b].basis.inverse() * old_pg.basis.inverse() * new_pg.basis * new_rest.basis).get_scale())
				Animation.TYPE_POSITION_3D:
					anim.track_set_key_value(i, k, (new_pg.basis.transposed() * (old_pg.basis * (v - old_rest[b].origin)) + new_rest.origin) * mlt)
	var adjust := func(b: int) -> Transform3D:
		return (skeleton.get_bone_global_rest(b).affine_inverse() * silhouette_diff[b].affine_inverse() * pre[b]).scaled(scl)
	var skins := {}
	for mi in root.find_children("*", "", true, false):
		var path: NodePath
		if mi is MeshInstance3D:
			path = (mi as MeshInstance3D).skeleton
		elif mi is ImporterMeshInstance3D:
			path = (mi as ImporterMeshInstance3D).skeleton_path
		else:
			continue
		var skin: Skin = mi.skin
		if skin == null or skins.has(skin) or path.is_empty() or mi.get_node_or_null(path) != skeleton:
			continue
		skins[skin] = true
		for j in skin.get_bind_count():
			var b := skin.get_bind_bone(j)
			if b < 0:
				b = skeleton.find_bone(skin.get_bind_name(j))
			if b >= 0:
				skin.set_bind_pose(j, adjust.call(b) * skin.get_bind_pose(j))
	for a in skeleton.get_children():
		if not a is BoneAttachment3D:
			continue
		var b: int = (a as BoneAttachment3D).bone_idx
		if b < 0:
			b = skeleton.find_bone((a as BoneAttachment3D).bone_name)
		if b < 0 or b >= count:
			continue
		var t: Transform3D = adjust.call(b)
		for child in a.get_children():
			if child is Node3D:
				(child as Node3D).transform = t * (child as Node3D).transform
	skeleton.reset_bone_poses()
	# A pose set while the skeleton is outside the tree does not reach its global poses (measured on 4.7.2: the bones
	# kept drawing the old pose after entering the tree until a pose was set again inside it).
	if not skeleton.is_inside_tree():
		skeleton.tree_entered.connect(skeleton.reset_bone_poses, CONNECT_ONE_SHOT)
	return {"skins": skins.size(), "turned": turned, "motion_scale": skeleton.motion_scale}


static func record_origin(root: Node, skeleton: Skeleton3D) -> void:
	var tops := skeleton.get_parentless_bones()
	if not tops.is_empty():
		skeleton.set_meta(ORIGIN_META, node_to(root, skeleton) * skeleton.get_bone_global_rest(tops[0]).origin)


# Godot's rest fixer (and the port above) drops the translation of the nodes above the skeleton. The shift is measured
# against record_origin's place on every run, so the editor's second finish() moves nothing.
static func restore_origin(root: Node) -> Dictionary:
	var out := {"moved_m": 0.0}
	for skeleton: Skeleton3D in root.find_children("*", "Skeleton3D", true, false):
		var tops := skeleton.get_parentless_bones()
		if not skeleton.has_meta(ORIGIN_META) or tops.is_empty():
			continue
		var to_root := node_to(root, skeleton)
		var shift: Vector3 = skeleton.get_meta(ORIGIN_META) - to_root * skeleton.get_bone_global_rest(tops[0]).origin
		if shift.length() < 1e-7:
			continue
		var local := to_root.basis.inverse() * shift
		for b in tops:
			var rest := skeleton.get_bone_rest(b)
			skeleton.set_bone_rest(b, Transform3D(rest.basis, rest.origin + local))
			skeleton.set_bone_pose_position(b, skeleton.get_bone_pose_position(b) + local)
		var old_scale := skeleton.motion_scale
		var hips := skeleton.find_bone(SkeletonProfileHumanoid.new().scale_base_bone)
		if hips >= 0 and absf(skeleton.get_bone_global_rest(hips).origin.y) > 0.0:
			skeleton.motion_scale = absf(skeleton.get_bone_global_rest(hips).origin.y)
		var top := {}
		for b in tops:
			top[b] = true
		for track in tracks_on(root, skeleton):
			var anim: Animation = track[0]
			var i: int = track[1]
			if anim.track_get_type(i) != Animation.TYPE_POSITION_3D:
				continue
			var b := skeleton.find_bone(String(anim.track_get_path(i).get_subname(0)))
			for k in anim.track_get_key_count(i):
				var v: Vector3 = anim.track_get_key_value(i, k) * old_scale
				anim.track_set_key_value(i, k, ((v + local) if top.has(b) else v) / skeleton.motion_scale)
		out["moved_m"] = shift.length()
		out["shift"] = shift
	return out


static func node_to(root: Node, node: Node) -> Transform3D:
	var t := Transform3D.IDENTITY
	var at := node
	while at != null and at != root:
		if at is Node3D:
			t = (at as Node3D).transform * t
		at = at.get_parent()
	return t


static func tracks_on(root: Node, skeleton: Skeleton3D) -> Array:
	var out := []
	for player in root.find_children("*", "AnimationPlayer", true, false):
		out.append_array(Rename.bone_tracks(player, skeleton))
	return out


static func complement_rotations(root: Node, skeleton: Skeleton3D, profile: SkeletonProfile) -> void:
	for player in root.find_children("*", "AnimationPlayer", true, false):
		var seen := {}
		for track in Rename.bone_tracks(player, skeleton):
			var anim: Animation = track[0]
			if seen.has(anim):
				continue
			seen[anim] = true
			var path := String(anim.track_get_path(track[1]).get_concatenated_names())
			for i in profile.bone_size:
				var bone := String(profile.get_bone_name(i))
				var b := skeleton.find_bone(bone)
				if b < 0 or anim.find_track(NodePath("%s:%s" % [path, bone]), Animation.TYPE_ROTATION_3D) >= 0:
					continue
				var t := anim.add_track(Animation.TYPE_ROTATION_3D)
				anim.track_set_path(t, NodePath("%s:%s" % [path, bone]))
				anim.track_set_imported(t, true)
				anim.rotation_track_insert_key(t, 0.0, skeleton.get_bone_rest(b).basis.get_rotation_quaternion())

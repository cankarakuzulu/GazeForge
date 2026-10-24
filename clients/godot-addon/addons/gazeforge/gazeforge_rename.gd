@tool
class_name GazeForgeRename
extends RefCounted

const SKELETON_NAME := "GeneralSkeleton"
const BONE_MAP_META := "gazeforge_bone_map"


# Mirrors Godot 4.7's PostImportPluginSkeletonRenamer (what it touches, its conflict renaming, the unique node), which
# exists only in the editor.
static func apply(root: Node, skeleton: Skeleton3D, map: BoneMap, make_unique := true) -> Dictionary:
	var main := {}
	var profile := map.profile
	for i in profile.bone_size:
		var target := profile.get_bone_name(i)
		var bone := String(map.get_skeleton_bone_name(target))
		if bone != "" and skeleton.find_bone(bone) >= 0:
			main[bone] = String(target)
	var aside := {}
	var taken := PackedStringArray()
	for bone in main:
		var target: String = main[bone]
		if bone == target or skeleton.find_bone(target) < 0:
			continue
		var solved := target
		var k := 2
		while skeleton.find_bone(solved) >= 0 or profile.find_bone(solved) >= 0 or solved in taken:
			solved = "%s%d" % [target, k]
			k += 1
		taken.append(solved)
		aside[target] = solved
	var report := {"aside": aside.size()}
	if not aside.is_empty():
		rename(root, skeleton, aside)
		for old in aside:
			if main.has(old):
				main[aside[old]] = main[old]
				main.erase(old)
	report.merge(rename(root, skeleton, main))
	if make_unique:
		report["tracks_made_unique"] = unique(root, skeleton)
	var renamed := BoneMap.new()
	renamed.profile = profile
	for i in profile.bone_size:
		var target := profile.get_bone_name(i)
		if skeleton.find_bone(target) >= 0:
			renamed.set_skeleton_bone_name(target, target)
	skeleton.set_meta(BONE_MAP_META, renamed)
	report["bones"] = main.size()
	return report


static func rename(root: Node, skeleton: Skeleton3D, names: Dictionary) -> Dictionary:
	var bones := 0
	for i in skeleton.get_bone_count():
		var now := skeleton.get_bone_name(i)
		if names.has(now):
			skeleton.set_bone_name(i, names[now])
			bones += 1
	var binds := 0
	var seen := {}
	for mi in root.find_children("*", "", true, false):
		var path: NodePath
		if mi is MeshInstance3D:
			path = (mi as MeshInstance3D).skeleton
		elif mi is ImporterMeshInstance3D:
			path = (mi as ImporterMeshInstance3D).skeleton_path
		else:
			continue
		var skin: Skin = mi.skin
		if skin == null or seen.has(skin) or path.is_empty() or mi.get_node_or_null(path) != skeleton:
			continue
		seen[skin] = true
		for j in skin.get_bind_count():
			var now := String(skin.get_bind_name(j))
			if names.has(now):
				skin.set_bind_name(j, names[now])
				binds += 1
	var tracks := 0
	for player in root.find_children("*", "AnimationPlayer", true, false):
		for track in bone_tracks(player, skeleton):
			var anim: Animation = track[0]
			var i: int = track[1]
			var path := anim.track_get_path(i)
			var now := String(path.get_subname(0))
			if names.has(now):
				anim.track_set_path(i, NodePath("%s:%s" % [path.get_concatenated_names(), names[now]]))
				tracks += 1
	var attachments := 0
	for a in root.find_children("*", "BoneAttachment3D", true, false):
		if names.has(String(a.bone_name)):
			a.bone_name = names[String(a.bone_name)]
			attachments += 1
	return {"bones_renamed": bones, "binds_renamed": binds, "tracks_renamed": tracks, "attachments_renamed": attachments}


static func bone_tracks(player: AnimationPlayer, skeleton: Skeleton3D) -> Array:
	var out := []
	var base := player.get_node_or_null(player.root_node)
	if base == null:
		return out
	for anim_name in player.get_animation_list():
		var anim := player.get_animation(anim_name)
		for i in anim.get_track_count():
			var path := anim.track_get_path(i)
			if path.get_subname_count() != 1 or not anim.track_get_type(i) in [Animation.TYPE_POSITION_3D, Animation.TYPE_ROTATION_3D, Animation.TYPE_SCALE_3D]:
				continue
			if base.get_node_or_null(NodePath(path.get_concatenated_names())) == skeleton:
				out.append([anim, i])
	return out


static func unique(root: Node, skeleton: Skeleton3D) -> int:
	var tracks := 0
	for player in root.find_children("*", "AnimationPlayer", true, false):
		for track in bone_tracks(player, skeleton):
			var anim: Animation = track[0]
			anim.track_set_path(track[1], NodePath("%%%s:%s" % [SKELETON_NAME, anim.track_get_path(track[1]).get_concatenated_subnames()]))
			tracks += 1
	skeleton.name = SKELETON_NAME
	skeleton.unique_name_in_owner = true
	return tracks

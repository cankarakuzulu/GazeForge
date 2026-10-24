extends SceneTree

# usage: godot --headless --path PROJECT --script res://tests/retarget_setup.gd -- res://anim/LIBRARY.glb res://anim/LIBRARY_mapped.glb [THRESHOLD_DEG]
# Writes the import settings for the second copy of a humanoid animation library made on Quaternius' Universal
# Animation Library rig (CC0; its Godot glb, "DEF-" bone names): a BoneMap to Godot's humanoid profile, saved beside it
# as LIBRARY_bone_map.tres, with the same rest fixer settings the GazeForge plugin gives a character (overwrite axis and
# fix silhouette). The first copy keeps Godot's defaults, so the clips play on their own rig as authored. Run
# godot --headless --import afterwards.

const Settings := preload("res://addons/gazeforge/gazeforge_import_settings.gd")
const UAL := {
	"Root": "root", "Hips": "DEF-hips", "Spine": "DEF-spine.001", "Chest": "DEF-spine.002", "UpperChest": "DEF-spine.003",
	"Neck": "DEF-neck", "Head": "DEF-head",
	"LeftShoulder": "DEF-shoulder.L", "LeftUpperArm": "DEF-upper_arm.L", "LeftLowerArm": "DEF-forearm.L", "LeftHand": "DEF-hand.L",
	"LeftThumbMetacarpal": "DEF-thumb.01.L", "LeftThumbProximal": "DEF-thumb.02.L", "LeftThumbDistal": "DEF-thumb.03.L",
	"LeftIndexProximal": "DEF-f_index.01.L", "LeftIndexIntermediate": "DEF-f_index.02.L", "LeftIndexDistal": "DEF-f_index.03.L",
	"LeftMiddleProximal": "DEF-f_middle.01.L", "LeftMiddleIntermediate": "DEF-f_middle.02.L", "LeftMiddleDistal": "DEF-f_middle.03.L",
	"LeftRingProximal": "DEF-f_ring.01.L", "LeftRingIntermediate": "DEF-f_ring.02.L", "LeftRingDistal": "DEF-f_ring.03.L",
	"LeftLittleProximal": "DEF-f_pinky.01.L", "LeftLittleIntermediate": "DEF-f_pinky.02.L", "LeftLittleDistal": "DEF-f_pinky.03.L",
	"LeftUpperLeg": "DEF-thigh.L", "LeftLowerLeg": "DEF-shin.L", "LeftFoot": "DEF-foot.L", "LeftToes": "DEF-toe.L",
}


func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var raw: String = args[0]
	var mapped: String = args[1]
	var threshold := float(args[2]) if args.size() > 2 else 15.0
	var map := BoneMap.new()
	map.profile = SkeletonProfileHumanoid.new()
	for side in ["Left", "Right"]:
		for p in UAL:
			if p.begins_with("Left"):
				var name: String = UAL[p]
				map.set_skeleton_bone_name(p.replace("Left", side), name if side == "Left" else name.trim_suffix(".L") + ".R")
			elif side == "Left":
				map.set_skeleton_bone_name(p, UAL[p])
	var map_path := mapped.get_basename() + "_bone_map.tres"
	ResourceSaver.save(map, map_path)
	if not FileAccess.file_exists(mapped):
		DirAccess.copy_absolute(ProjectSettings.globalize_path(raw), ProjectSettings.globalize_path(mapped))
	var json := Settings.read_json(mapped)
	var node := Settings.skeleton_path(json)
	var cf := ConfigFile.new()
	cf.set_value("params", "gltf/texture_map_mode", GLTFDocument.TEXTURE_MAP_MODE_REMAP_TO_STANDARD_MATERIAL)
	cf.set_value("params", "_subresources", {"nodes": {node: {
		"retarget/bone_map": load(map_path),
		"retarget/rest_fixer/fix_silhouette/enable": true,
		"retarget/rest_fixer/fix_silhouette/threshold": threshold,
	}}})
	cf.save(mapped + ".import")
	print("RETARGET SETUP %s -> %s, skeleton %s, map %s, threshold %.1f" % [raw, mapped, node, map_path, threshold])
	quit(0)

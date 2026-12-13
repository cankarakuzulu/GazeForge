@tool
class_name GazeForgeAnimExtension
extends GLTFDocumentExtension

const EXTRAS := "gazeforge_anim"
const META := "gazeforge_anim"


func _import_post(state: GLTFState, root: Node) -> Error:
	var report := build(state, root)
	for e in report.get("errors", []):
		push_error("GazeForge: %s" % e)
	return OK


static func frame_times(fps: float, length: float) -> PackedFloat32Array:
	var n := int(floor(length * fps + 1e-6))
	var times := PackedFloat32Array()
	for i in n + 1:
		times.append(i / fps)
	if length - times[n] > 1e-6:
		times.append(length)
	else:
		times[n] = length
	return times


static func build(state: GLTFState, root: Node) -> Dictionary:
	var errors := PackedStringArray()
	var done := PackedStringArray()
	var json_anims: Array = state.json.get("animations", [])
	var gltf_anims := state.get_animations()
	var players := root.find_children("*", "AnimationPlayer", true, false)
	for i in json_anims.size():
		var extras = json_anims[i].get("extras", {})
		if not (extras is Dictionary and extras.get(EXTRAS) is Dictionary):
			continue
		var src: Dictionary = extras[EXTRAS]
		var wanted: String = gltf_anims[i].resource_name if i < gltf_anims.size() else str(json_anims[i].get("name", ""))
		var anim: Animation = null
		for p in players:
			var player := p as AnimationPlayer
			if player.has_animation(wanted):
				anim = player.get_animation(wanted)
				break
		if anim == null:
			errors.append("animation %s has %s extras but no imported animation of that name" % [wanted, EXTRAS])
			continue
		var fps := float(src.get("fps", 0.0))
		var clip = src.get("clip", {})
		var length := float(clip.get("length", 0.0)) if clip is Dictionary else 0.0
		if fps <= 0.0 or length < 0.0:
			errors.append("animation %s: %s has no fps or length" % [wanted, EXTRAS])
			continue
		var times := frame_times(fps, length)
		var values := {}
		for name in src.get("values", {}):
			var v := PackedFloat32Array(src["values"][name])
			if v.size() != times.size():
				errors.append("animation %s: value %s has %d samples for %d frames" % [wanted, name, v.size(), times.size()])
				continue
			values[name] = v
		var events := []
		for e in src.get("events", []):
			events.append({"t": float(e["t"]), "name": str(e["name"])})
		events.sort_custom(func(a, b): return a["t"] < b["t"])
		anim.set_meta(META, {"fps": fps, "length": length, "times": times, "values": values, "events": events})
		done.append(wanted)
	return {"errors": errors, "animations": done}

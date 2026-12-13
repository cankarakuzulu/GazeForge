extends SceneTree

# usage: godot --headless --path clients/godot-addon --script res://tests/anim_reader_test.gd -- BAKED.glb
# BAKED.glb: a character baked (gazeforge anim-bake) with the clip out of make: 30 fps, length 1 s, value track "stow"
# from 0 at t 0 to 2 at t 1 (linear), events start 0, step_l 0.25, step_r 0.75. Prints PASS or FAIL lines.

const Anim := preload("res://addons/gazeforge/gazeforge_anim_extension.gd")
const Reader := preload("res://addons/gazeforge/gazeforge_anim_reader.gd")


func _initialize() -> void:
	var path: String = OS.get_cmdline_user_args()[0]
	var problems := PackedStringArray()
	var ext := Anim.new()
	GLTFDocument.register_gltf_document_extension(ext)
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var err := doc.append_from_file(path, state)
	var scene: Node = doc.generate_scene(state) if err == OK else null
	GLTFDocument.unregister_gltf_document_extension(ext)
	if scene == null:
		print("FAIL anim_reader: cannot load %s (%d)" % [path, err])
		quit(1)
		return
	root.add_child(scene)
	var players := scene.find_children("*", "AnimationPlayer", true, false)
	var player: AnimationPlayer = players[0] if not players.is_empty() else null
	var anim: Animation = player.get_animation(player.get_animation_list()[0]) if player != null else null
	var d: Dictionary = Reader.data(anim)
	if d.is_empty():
		problems.append("the animation has no %s meta" % Anim.META)
	else:
		var times: PackedFloat32Array = d["times"]
		var stow: PackedFloat32Array = d["values"].get("stow", PackedFloat32Array())
		if times.size() != 31 or stow.size() != 31:
			problems.append("times %d and stow %d samples, want 31" % [times.size(), stow.size()])
		for k in min(times.size(), stow.size()):
			if absf(stow[k] - 2.0 * k / 30.0) > 1e-5:
				problems.append("stow frame %d is %f, want %f" % [k, stow[k], 2.0 * k / 30.0])
				break
		for t in [0.0, 1.0 / 60.0, 0.5, 0.99, 1.0]:
			var v := Reader.sample(d, "stow", t)
			if absf(v - 2.0 * t) > 1e-5:
				problems.append("sample stow at %f is %f, want %f" % [t, v, 2.0 * t])
		if not is_nan(Reader.sample(d, "nothing", 0.5)):
			problems.append("an unknown value is not NAN")
		var back := Reader.crossed(d, 0.8, 0.2, false, false)
		if back != PackedStringArray(["step_r", "step_l"]):
			problems.append("backward crossing gave %s" % [back])
		anim.loop_mode = Animation.LOOP_LINEAR
		var reader: Node = Reader.new()
		reader.player = player
		var heard := PackedStringArray()
		reader.event.connect(func(n, _a): heard.append(n))
		player.play(player.get_animation_list()[0])
		player.advance(0.0)
		reader.poll()
		for i in 75:
			player.advance(1.0 / 30.0)
			reader.poll()
		var want := PackedStringArray(["start", "step_l", "step_r", "start", "step_l", "step_r", "start", "step_l"])
		if heard != want:
			problems.append("2.5 looped seconds gave events %s, want %s" % [heard, want])
		if absf(reader.value("stow") - 1.0) > 1e-3:
			problems.append("value(stow) at 0.5 s into the third loop is %f, want 1" % reader.value("stow"))
		reader.free()
	print("%s anim_reader %s" % ["PASS" if problems.is_empty() else "FAIL", "; ".join(problems)])
	quit(0 if problems.is_empty() else 1)

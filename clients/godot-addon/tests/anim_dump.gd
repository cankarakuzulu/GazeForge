extends SceneTree

# usage: godot --headless --path clients/godot-addon --script res://tests/anim_dump.gd -- CHARACTER.glb ANIMATION T1,T2,... OUT.json
# Loads the glb at run time (GLTFDocument, no editor import), plays ANIMATION in its AnimationPlayer and, at each time,
# writes the scene matrix of every skeleton bone (row-major 3x4, metres) and the value of every blend shape of every
# MeshInstance3D. The animation's times are read as given: seek(t, true) then advance(0).


func _initialize() -> void:
	run.call_deferred()


func find_all(node: Node, type: String, out: Array) -> void:
	if node.is_class(type):
		out.append(node)
	for child in node.get_children():
		find_all(child, type, out)


func rows(t: Transform3D) -> Array:
	var b := t.basis
	return [b.x.x, b.y.x, b.z.x, t.origin.x, b.x.y, b.y.y, b.z.y, t.origin.y, b.x.z, b.y.z, b.z.z, t.origin.z]


func run() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() != 4:
		print("usage: -- CHARACTER.glb ANIMATION T1,T2,... OUT.json")
		quit(2)
		return
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	if doc.append_from_file(args[0], state) != OK:
		print("FAIL the glb does not load")
		quit(1)
		return
	var scene := doc.generate_scene(state)
	get_root().add_child(scene)
	var players := []
	find_all(scene, "AnimationPlayer", players)
	var skeletons := []
	find_all(scene, "Skeleton3D", skeletons)
	if players.is_empty() or skeletons.is_empty() or not (players[0] as AnimationPlayer).has_animation(args[1]):
		print("FAIL no animation player, no skeleton, or no animation %s" % args[1])
		quit(1)
		return
	var player := players[0] as AnimationPlayer
	var meshes := []
	find_all(scene, "MeshInstance3D", meshes)
	var frames := []
	player.play(args[1])
	for text in args[2].split(","):
		var t := float(text)
		player.seek(t, true)
		player.advance(0)
		var bones := {}
		for s in skeletons:
			var sk := s as Skeleton3D
			for b in sk.get_bone_count():
				bones[sk.get_bone_name(b)] = rows(sk.global_transform * sk.get_bone_global_pose(b))
		var shapes := {}
		for m in meshes:
			var mi := m as MeshInstance3D
			if mi.mesh == null or mi.mesh.get_blend_shape_count() == 0:
				continue
			var w := {}
			for k in mi.mesh.get_blend_shape_count():
				w[String(mi.mesh.get_blend_shape_name(k))] = mi.get_blend_shape_value(k)
			shapes[String(mi.name)] = w
		frames.append({"t": t, "bones": bones, "shapes": shapes})
	var f := FileAccess.open(args[3], FileAccess.WRITE)
	f.store_string(JSON.stringify({"animation": args[1], "length": player.get_animation(args[1]).length, "frames": frames}))
	f.close()
	print("ANIM DUMP %d frames, %d meshes with blend shapes" % [frames.size(), frames[0]["shapes"].size()])
	quit(0)

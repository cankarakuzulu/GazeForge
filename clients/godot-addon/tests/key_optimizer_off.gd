extends SceneTree

# usage: godot --headless --path PROJECT --script res://tests/key_optimizer_off.gd -- res://CHARACTER.glb
# Writes the GazeForge import settings for a character that is not imported yet, plus its AnimationPlayer's
# optimizer/enabled off, so the editor import keeps every animation key the run-time import keeps (rest_parity_test.gd).

const Settings := preload("res://addons/gazeforge/gazeforge_import_settings.gd")


func _initialize() -> void:
	var path: String = OS.get_cmdline_user_args()[0]
	print(Settings.prepare(path))
	var cf := ConfigFile.new()
	cf.load(path + ".import")
	var sub: Dictionary = cf.get_value("params", "_subresources", {})
	var nodes: Dictionary = sub.get("nodes", {})
	nodes["PATH:AnimationPlayer"] = {"optimizer/enabled": false}
	sub["nodes"] = nodes
	cf.set_value("params", "_subresources", sub)
	cf.save(path + ".import")
	quit(0)

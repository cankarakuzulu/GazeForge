@tool
extends EditorScenePostImportPlugin

const Character := preload("res://addons/gazeforge/gazeforge_character_extension.gd")
const Settings := preload("res://addons/gazeforge/gazeforge_import_settings.gd")


func _get_import_options(_path: String) -> void:
	add_import_option(Settings.MARK, false)


# Godot's import applies the node import options (visibility ranges among them) and the rest fixer after the glTF
# extensions ran, so the physics placement and the distance ranges are set again here, on the finished scene.
func _post_process(scene: Node) -> void:
	if not scene.has_meta(Character.META):
		return
	var report := Character.finish(scene)
	for e in report["errors"]:
		push_error("GazeForge: %s" % e)

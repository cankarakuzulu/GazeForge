@tool
extends EditorPlugin

const SkinExtension := preload("res://addons/gazeforge_skin/gazeforge_skin_extension.gd")
const HairExtension := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")
const Character := preload("res://addons/gazeforge/gazeforge_character_extension.gd")
const Anim := preload("res://addons/gazeforge/gazeforge_anim_extension.gd")
const PostImport := preload("res://addons/gazeforge/gazeforge_post_import.gd")
const Settings := preload("res://addons/gazeforge/gazeforge_import_settings.gd")
const AUTOLOAD := "GazeForge"
const AUTOLOAD_PATH := "res://addons/gazeforge/gazeforge_runtime.gd"
const PARTS := ["gazeforge_humanoid", "gazeforge_physics", "gazeforge_skin"]

var extensions: Array = []
var post_import: EditorScenePostImportPlugin


func _enter_tree() -> void:
	Settings.register_settings()
	for part in PARTS:
		if EditorInterface.is_plugin_enabled(part):
			push_warning("GazeForge: the %s plugin is enabled too; the GazeForge plugin already does its work, disable %s" % [part, part])
	for e in [SkinExtension.new(), HairExtension.new(), Character.new(), Anim.new()]:
		GLTFDocument.register_gltf_document_extension(e)
		extensions.append(e)
	post_import = PostImport.new()
	add_scene_post_import_plugin(post_import)
	var fs := EditorInterface.get_resource_filesystem()
	if not fs.resources_reimporting.is_connected(_on_reimporting):
		fs.resources_reimporting.connect(_on_reimporting)


func _exit_tree() -> void:
	var fs := EditorInterface.get_resource_filesystem()
	if fs.resources_reimporting.is_connected(_on_reimporting):
		fs.resources_reimporting.disconnect(_on_reimporting)
	if post_import != null:
		remove_scene_post_import_plugin(post_import)
		post_import = null
	for e in extensions:
		GLTFDocument.unregister_gltf_document_extension(e)
	extensions.clear()


func _enable_plugin() -> void:
	add_autoload_singleton(AUTOLOAD, AUTOLOAD_PATH)


func _disable_plugin() -> void:
	remove_autoload_singleton(AUTOLOAD)


func _on_reimporting(paths: PackedStringArray) -> void:
	for path in paths:
		var done := Settings.prepare(path)
		if done.has("error"):
			push_error("GazeForge: %s" % done["error"])
		elif done.has("bone_map") or done.has("generate_lods"):
			print("GazeForge: import settings for %s: %s" % [path, done])

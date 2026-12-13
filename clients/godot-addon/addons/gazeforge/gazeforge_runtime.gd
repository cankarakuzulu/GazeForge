extends Node

const SkinExtension := preload("res://addons/gazeforge_skin/gazeforge_skin_extension.gd")
const HairExtension := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")
const Character := preload("res://addons/gazeforge/gazeforge_character_extension.gd")
const Anim := preload("res://addons/gazeforge/gazeforge_anim_extension.gd")

var _extensions: Array = []


func _enter_tree() -> void:
	register()


func _exit_tree() -> void:
	unregister()


func register() -> void:
	if not _extensions.is_empty():
		return
	for e in [SkinExtension.new(), HairExtension.new(), Character.new(), Anim.new()]:
		GLTFDocument.register_gltf_document_extension(e)
		_extensions.append(e)


func unregister() -> void:
	for e in _extensions:
		GLTFDocument.unregister_gltf_document_extension(e)
	_extensions.clear()


func load_character(path: String) -> Node:
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var err := doc.append_from_file(path, state)
	if err != OK:
		push_error("GazeForge: cannot read %s (%s)" % [path, error_string(err)])
		return null
	return doc.generate_scene(state)


func load_character_from_buffer(bytes: PackedByteArray, base_path := "") -> Node:
	var doc := GLTFDocument.new()
	var state := GLTFState.new()
	var err := doc.append_from_buffer(bytes, base_path, state)
	if err != OK:
		push_error("GazeForge: cannot read the character (%s)" % error_string(err))
		return null
	return doc.generate_scene(state)

@tool
extends EditorPlugin

const Extension := preload("res://addons/gazeforge_skin/gazeforge_skin_extension.gd")
const HairExtension := preload("res://addons/gazeforge_skin/gazeforge_hair_extension.gd")
const SubsurfaceExtension := preload("res://addons/gazeforge_skin/gazeforge_subsurface_extension.gd")

var extensions: Array = []


func _enter_tree() -> void:
	for e in [Extension.new(), HairExtension.new(), SubsurfaceExtension.new()]:
		GLTFDocument.register_gltf_document_extension(e)
		extensions.append(e)


func _exit_tree() -> void:
	for e in extensions:
		GLTFDocument.unregister_gltf_document_extension(e)
	extensions.clear()

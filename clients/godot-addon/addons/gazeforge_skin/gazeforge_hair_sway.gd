class_name GazeForgeHairSway
extends Node

const UNIFORM := "hair_sway"

@export var hair: GeometryInstance3D
@export var skeleton: Skeleton3D
@export var head_bone := "head"
@export var gain := 0.35
@export var frequency_hz := 2.5
@export var damping_ratio := 0.35
@export var world_gravity := Vector3(0.0, -9.81, 0.0)

var _head := -1
var _rest_gravity := Vector3.ZERO
var _input := Vector3.ZERO
var _has_input := false
var _x := Vector3.ZERO
var _v := Vector3.ZERO
var _value := Vector3.ZERO


func _ready() -> void:
	if hair == null or skeleton == null:
		push_error("GazeForgeHairSway: set hair and skeleton")
		set_physics_process(false)
		return
	_head = skeleton.find_bone(head_bone)
	if _head < 0:
		push_error("GazeForgeHairSway: the skeleton has no bone '%s'" % head_bone)
		set_physics_process(false)
		return
	_rest_gravity = skeleton.get_bone_global_rest(_head).basis.orthonormalized().inverse() * world_gravity


func set_apparent_acceleration(head_frame: Vector3) -> void:
	_input = head_frame
	_has_input = true


func clear_apparent_acceleration() -> void:
	_has_input = false


func sway_value() -> Vector3:
	return _value


func head_basis_in_hair() -> Basis:
	var head := skeleton.global_transform.basis.orthonormalized() * skeleton.get_bone_global_pose(_head).basis.orthonormalized()
	return hair.global_transform.basis.orthonormalized().inverse() * head


func _physics_process(delta: float) -> void:
	var head_world := skeleton.global_transform.basis.orthonormalized() * skeleton.get_bone_global_pose(_head).basis.orthonormalized()
	var a := _input if _has_input else head_world.inverse() * world_gravity
	var target := a - _rest_gravity
	var w := TAU * frequency_hz
	var acc := w * w * (target - _x) - 2.0 * damping_ratio * w * _v
	_v += acc * delta
	_x += _v * delta
	_value = head_basis_in_hair() * (_x * gain)
	hair.set_instance_shader_parameter(UNIFORM, _value)

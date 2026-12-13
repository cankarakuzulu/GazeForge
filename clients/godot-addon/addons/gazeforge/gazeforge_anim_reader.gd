class_name GazeForgeAnimReader
extends Node

signal event(name: String, animation: StringName)

const META := "gazeforge_anim"

@export var player_path: NodePath

var player: AnimationPlayer
var _anim := StringName()
var _pos := -1.0


func _ready() -> void:
	player = get_node_or_null(player_path) as AnimationPlayer
	if player == null and get_parent() != null:
		var found := get_parent().find_children("*", "AnimationPlayer", true, false)
		player = found[0] if not found.is_empty() else null
	if player == null:
		push_warning("GazeForge: GazeForgeAnimReader found no AnimationPlayer; set player_path")


func _process(_delta: float) -> void:
	poll()


static func data(anim: Animation) -> Dictionary:
	return anim.get_meta(META, {}) if anim != null else {}


static func sample(d: Dictionary, name: String, t: float) -> float:
	var times: PackedFloat32Array = d.get("times", PackedFloat32Array())
	var values: Dictionary = d.get("values", {})
	if not values.has(name) or times.is_empty():
		return NAN
	var v: PackedFloat32Array = values[name]
	if t <= times[0]:
		return v[0]
	var last := times.size() - 1
	if t >= times[last]:
		return v[last]
	var k := times.bsearch(t, true) - 1
	var span := times[k + 1] - times[k]
	var u := (t - times[k]) / span if span > 0.0 else 0.0
	return lerpf(v[k], v[k + 1], u)


static func crossed(d: Dictionary, before: float, now: float, forward: bool, wrapped: bool) -> PackedStringArray:
	var out := PackedStringArray()
	var events: Array = d.get("events", [])
	var length := float(d.get("length", 0.0))
	if forward and not wrapped:
		for e in events:
			if e["t"] > before and e["t"] <= now:
				out.append(e["name"])
	elif forward:
		for e in events:
			if e["t"] > before and e["t"] <= length:
				out.append(e["name"])
		for e in events:
			if e["t"] >= 0.0 and e["t"] <= now:
				out.append(e["name"])
	elif not wrapped:
		for i in range(events.size() - 1, -1, -1):
			if events[i]["t"] < before and events[i]["t"] >= now:
				out.append(events[i]["name"])
	else:
		for i in range(events.size() - 1, -1, -1):
			if events[i]["t"] < before and events[i]["t"] >= 0.0:
				out.append(events[i]["name"])
		for i in range(events.size() - 1, -1, -1):
			if events[i]["t"] <= length and events[i]["t"] >= now:
				out.append(events[i]["name"])
	return out


func value(name: String) -> float:
	if player == null or player.current_animation == &"":
		return NAN
	return sample(data(player.get_animation(player.current_animation)), name, player.current_animation_position)


func poll() -> void:
	if player == null:
		return
	var anim := StringName(player.current_animation)
	if anim == &"":
		_anim = anim
		return
	var now := player.current_animation_position
	if anim != _anim:
		_anim = anim
		_pos = -1.0
	var forward := player.get_playing_speed() >= 0.0
	var wrapped := (now < _pos) if forward else (now > _pos and _pos >= 0.0)
	for n in crossed(data(player.get_animation(anim)), _pos, now, forward, wrapped):
		event.emit(n, anim)
	_pos = now

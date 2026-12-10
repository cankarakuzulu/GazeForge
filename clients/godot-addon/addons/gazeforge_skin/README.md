# gazeforge_skin (Godot 4 addon)

Reads the `GAZEFORGE_skin` glTF material extension: layered character skin whose layers (grime, blood, paint, ...) a game
drives at run time. Format: [GAZEFORGE_skin](../../../../extensions/GAZEFORGE_skin/README.md).

For every glTF material that carries the extension, the addon builds a `ShaderMaterial` and puts it on every mesh surface
that used that material. The shader is generated per material: each live layer becomes a `float` uniform named by the
layer's `parameter` (and one for its variant's `parameter`), starting at the layer's `default`. The layer math is the
format's "Masks are reach orders" and "Shading" sections, layers in array order. The core material (base colour,
metallic-roughness, normal, occlusion, emissive, their factors, normal scale, occlusion strength, double-sided, alpha
mode) is carried into the same shader; with every layer parameter at 0 no layer covers anything.

Masks are decoded straight from the PNG bytes in the file, so their 8-bit values arrive exactly as stored: no sRGB
decoding, no compression, no alpha-border fix.

Tested with Godot 4.7.2 (Forward+).

## Install

1. Copy `addons/gazeforge_skin` into your project's `addons/` folder.
2. Project > Project Settings > Plugins: enable "GazeForge skin".
3. Import (or reimport) your `.glb` files. Materials with `GAZEFORGE_skin` become `ShaderMaterial`s in the imported scene.

## Driving a layer

```gdscript
var character := preload("res://characters/hero.glb").instantiate()
add_child(character)

GazeForgeSkin.make_unique(character)          # this character gets its own copies of the skin materials
GazeForgeSkin.set_parameter(character, "blood", 0.6)
GazeForgeSkin.set_parameter(character, "blood_dry", 0.3)
GazeForgeSkin.set_parameter(character, "mud", 1.0)
```

| function | does |
|---|---|
| `GazeForgeSkin.set_parameter(root, parameter, value)` | sets `parameter` (clamped to 0..1) on every skin material under `root` that has it; returns how many it set |
| `GazeForgeSkin.make_unique(root)` | gives the meshes under `root` their own copies of the skin materials, in surface materials and in `material_override`; returns how many surfaces now draw with a copy |
| `GazeForgeSkin.materials(root)` | every skin `ShaderMaterial` under `root` |
| `GazeForgeSkin.parameters(material)` | the parameter names of one skin material, layers in order, each variant after its layer |

An imported scene shares its materials between all of its instances. Without `make_unique`, setting a parameter on one
instance changes every instance of that scene.

A tween works as well as a plain call, since the parameter is an ordinary shader uniform:

```gdscript
for m in GazeForgeSkin.materials(character):
    create_tween().tween_property(m, "shader_parameter/blood", 1.0, 2.0)
```

## Loading a glb at run time

The editor plugin only acts on editor imports. To load a `.glb` with `GLTFDocument` in a running game, register the
extension yourself:

```gdscript
var extension := GazeForgeSkinExtension.new()
GLTFDocument.register_gltf_document_extension(extension)

var doc := GLTFDocument.new()
var state := GLTFState.new()
if doc.append_from_file("user://hero.glb", state) == OK:
    add_child(doc.generate_scene(state))
```

## Inspecting the layers

`GazeForgeSkinExtension.debug_mode` set to `"albedo"` or `"roughness"` before loading generates unshaded shaders that
output the layered base colour, or the layered roughness as grey, so a render can be compared with the format's math.
Leave it at `""` for the real material.

## Invalid materials

A material whose extension breaks the format is refused: the addon reports a `push_error` naming the material and the
reason, and the surface keeps the core `StandardMaterial3D`. Refused: a `version` other than 1, a missing `live` array,
a missing or duplicate `name`, a `parameter` (layer or variant) that is malformed or not unique within the material, a
mask `channel` outside 0..3, a mask `index` that is not a texture with a readable PNG image, `spread` outside (0, 1],
`default`, `opacity`, `roughness` or a `colour` component outside [0, 1], and more than four distinct mask textures in
one material. The other materials of the file are still built.

## Limits

- At most four mask textures per material (each holds four layers; layers may also share a channel).
- A `parameter` must also be usable as a Godot shader uniform name: shading-language keywords and built-ins (`float`,
  `ALBEDO`, ...) and the addon's own `gf_`-prefixed names are refused.
- Masks are kept uncompressed (RGBA8 with mipmaps) so they stay exact: a 2048 x 2048 mask texture costs about 21 MiB of
  video memory, a 4096 x 4096 one about 85 MiB.
- The editor import still extracts every embedded image, the masks included, as separate texture files beside the
  `.glb` (Godot's default image handling). The skin materials do not use those copies.
- The core textures are the ones Godot imported for the core material, with Godot's import settings.
- All textures are sampled with linear mipmapped filtering and repeat wrapping; glTF samplers and
  `KHR_texture_transform` are not applied.
- `GLTFDocument` imports with a copy of each registered extension, so a subclass that adds settings must `@export` them
  for them to reach the import.
- Godot 4.7.2 logs four `Parameter "material" is null` errors when a mesh instance that has surface override materials on
  an imported mesh is freed - which `make_unique` sets up. The same happens with any surface override material on an
  imported mesh, a plain `StandardMaterial3D` included; it is logged by the engine, nothing leaks or breaks.
- Tested on Forward+ only; Mobile and Compatibility are untested.

## Hair cards (GAZEFORGE_hair)

A material with `GAZEFORGE_hair` imports as a two-pass hair material: an alpha-tested core with alpha to coverage,
then a blended pass for the soft edges. Light follows the Karis 2016 hair model (a white highlight, a coloured
highlight, light through the strand, and a scatter term). Each light is scaled by a volume shadow that was baked
into the cards' vertices before export (`gazeforge export-glb`, or `gazeforge hair-shade` for any card mesh). The
importer moves the four `_GF_HAIR_V*` attributes into `CUSTOM0` to `CUSTOM3`; it first checks that the vertex order
of the imported mesh is the order of the glTF file, and refuses the attributes with an error when it is not.

- Turn on TAA (Project Settings, Rendering, Anti Aliasing) for hair. The strands are thinner than a pixel; without
  TAA they break into dots along the edges. On a test head, TAA cut the isolated dots from 424 to 124 in a close view
  and from 23 to 6 in a far view. MSAA alone does not remove them.
- The shadow is the one of the bind pose. It turns with the head (each light is rotated into the bind pose by the
  vertex's normal and strand direction), but a card that moves against its neighbours keeps its rest shadow.
- Parameters on the material: `roughness`, `shift`, `specular`, `scatter`, `tint`, `use_baked_shadow`,
  `sway_max_angle`.

### Hair tip sway

The hair moves its tips with the head's acceleration, with no per-strand simulation. `gazeforge dress` and
`gazeforge hair-shade` write each vertex's distance from its card's root (the card end nearer the head mesh) into
the fourth value of the strand attribute (`CUSTOM3.w` = 1 + distance in metres). Both hair passes move each vertex
by `hair_sway * distance²`, limited to `tan(sway_max_angle) * distance`. `hair_sway` is an instance uniform (a
`vec3` in the hair mesh's model space), so each character has its own.

`GazeForgeHairSway` (a `Node`) drives it. Set `hair` (the hair `MeshInstance3D`) and `skeleton`; `head_bone` is
`head` by default. Each physics step it runs a damped spring (`frequency_hz`, `damping_ratio`) toward the
apparent acceleration in the head bone's frame minus gravity in that frame at the rest pose, multiplies it by
`gain`, and writes the result to the uniform. Call `set_apparent_acceleration(a)` each physics step with
`a = R⁻¹ (g − a_body)`: R is the head's world rotation, g is gravity and a_body is the acceleration of the body
that carries the character. Without that call the node uses gravity alone, so the hair follows the head's tilt.

- On a test head (22,479 vertices, the longest card 62 mm), braking at 6 m/s² moved the longest tips 8.0 mm and a
  5 m/s² turn moved them 6.6 mm, with the default gain 0.35. The sway added about 0.03 ms of GPU time at 5120x1369
  on an RTX 4090 (the whole hair: about 0.25 ms), in a close view of the head.
- A card that starts away from the scalp moves from its own root, not from the scalp, so cards layered on top of
  others move a little less than a real strand would.

### Near dissolve

A camera that comes close to a head, or goes into it, can make the hair disappear with a dither. Both hair passes
have the instance uniform `near_dissolve` (a `vec2`, metres from the camera): a fragment nearer than `x` is gone, a
fragment farther than `y` is whole, and between them a share of the pixels is discarded. `y <= 0` turns it off, and
that is the default.

```gdscript
hair.set_instance_shader_parameter("near_dissolve", Vector2(0.18, 0.40))
```

- The pattern is a screen-space integer hash, so the depth pass and the colour pass discard the same pixels.
- The uniform is per mesh instance. Brow and lash cards that use the hair shaders need their own call.
- A shadow pass runs the same test with the distance from the light's shadow camera, not from the view camera. Give
  a mesh that only casts the shadow the default value, or its shadow dissolves with the wrong distance.
- `tests/hair_dissolve_render.gd` checks the four cases (off, whole, gone, partly gone) on a dressed character.

## Scalp tint (GAZEFORGE_scalp)

`gazeforge dress --scalp HEAD_NODE` writes a `COLOR_0` on the named mesh that darkens its skin toward the hair colour
where hair covers it, and gives that mesh its own copy of the skin material, marked with `GAZEFORGE_scalp`. Godot's
glTF importer does not use `COLOR_0` for the base colour by itself; the importer of this addon turns on
`vertex_color_use_as_albedo` (linear) for a marked material only. Other materials, such as a body that shares the
original skin material, are not changed.

## Subsurface scattering (GAZEFORGE_subsurface)

A material that carries `GAZEFORGE_subsurface` gets Godot's screen-space subsurface scattering:

```json
"extensions": {"GAZEFORGE_subsurface": {"version": 1, "strength": 0.5, "skin": true}}
```

`strength` (0 to 1, default 0.5) becomes `subsurf_scatter_strength`; `skin` (default true) becomes
`subsurf_scatter_skin_mode`. The material must import as a `BaseMaterial3D`; on a material another extension turned
into a `ShaderMaterial` the addon reports an error and changes nothing. The scattering is a screen pass: it costs GPU
time in every frame that shows such a material, and it needs the Forward+ renderer. For a glb loaded at run time,
register `GazeForgeSubsurfaceExtension` as above.

## Tests

`tests/` runs against the fixtures in `tests/assets`:

```
godot --headless --path clients/godot-addon --script res://tests/runtime_test.gd
godot --headless --path clients/godot-addon --import
godot --headless --path clients/godot-addon --script res://tests/import_test.gd
```

The first loads every fixture at run time, the third checks the editor-imported scenes; each prints one PASS or FAIL
line per file and exits non-zero on a failure.

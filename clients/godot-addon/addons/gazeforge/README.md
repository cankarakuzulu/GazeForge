# gazeforge (Godot 4 addon)

Drop a GazeForge character `.glb` into a Godot project and it imports ready to play: one level of detail drawn at a
time, switched by distance; bones named after Godot's humanoid profile with the rest pose fixed for retargeting, so
humanoid animation libraries play on it; spring-bone hair and cloth on the renamed bones; layered skin. The same
happens to a character a game loads at run time.

Tested with Godot 4.7.2 (Forward+), through the editor import and through `GLTFDocument` at run time, on a dressed
character (head, body, genitals, eyes, a suit, a cloth cape, spring-bone long hair, the `game_engine` rig, six levels).

## Install

1. Copy the four folders `addons/gazeforge`, `addons/gazeforge_humanoid`, `addons/gazeforge_physics` and
   `addons/gazeforge_skin` into your project's `addons/` folder.
2. Project > Project Settings > Plugins: enable **GazeForge** only. It does the work of the other three plugins
   (they stay usable on their own, but enabled together with GazeForge they would process a file twice; GazeForge
   warns when one of them is enabled). Enabling it also adds the autoload `GazeForge` for run-time loading.
3. Drop the `.glb` (and its textures, if any were written beside it) into the project.

## What the import does

Before Godot imports a GazeForge file for the first time, the addon writes its import settings (the `.glb.import`
file), once per file:

- `meshes/generate_lods` off: the file has its own levels, and Godot's generated ones would decimate them again.
- For a rigged character (`GAZEFORGE_humanoid`): the shipped bone map of the file's rig preset
  (`addons/gazeforge_humanoid/bone_maps/<preset>.tres`) as the skeleton's `retarget/bone_map`, with Godot's rest
  fixer: overwrite axis (Godot's default) and fix silhouette (threshold 15 degrees). GazeForge characters stand in an
  A-pose and humanoid libraries are made on a T-pose; fix silhouette re-poses the rest to the profile's T-pose, so the
  arms of a clip land where the clip puts them. Godot also folds the `Character` node's transform into the skeleton:
  its scale goes into the bones and its translation is dropped (on the test character the figure would stand 1.3 cm
  up and 11.5 cm forward). The addon puts the translation back on the skeleton's top bones after the rest fixer, on
  both paths, so the hips stand where the file stands them (0.00 mm) and the motion scale is their height above the
  file's origin; the character's own position tracks are rescaled with it. With fix silhouette off every bone stands
  where the file stands it (0.00 mm); with it on, the legs are re-posed like the arms (the ankles move 8.6 cm in and
  7.9 cm back at the same height, within 0.2 mm).

The file is marked `gazeforge/configured`; settings you change in the import dock afterwards are kept. To have the
addon write them again, set that option off and reimport. A file imported before the addon was installed is set up at
its next reimport.

Then, during the import:

- **Bones** take the humanoid profile names (`Hips`, `LeftUpperArm`, ...; bones the profile has no place for keep
  theirs) and the skeleton becomes the unique node `%GeneralSkeleton`, as Godot's retargeter names it.
- **Physics** (`GAZEFORGE_physics`): the spring-bone chains and cloth of
  [gazeforge_physics](../gazeforge_physics/README.md), on the renamed bones. Colliders are placed through the skin's
  bind poses after the rest fixer ran; a collider whose bone is missing is an error, never skipped.
- **Levels of detail** (`GAZEFORGE_lod`, see [the contract](../../../../extensions/GAZEFORGE_lod/README.md)): every
  level of the head, body, genitals and every worn item gets its distance band (`visibility_range_begin` / `end`, a 5
  percent margin each side), all measured from one shared centre, so each part draws exactly one level and the parts
  switch together. The eyes have no levels and always draw. A cloth item draws its simulated `SoftBody3D` over the
  finest level's band, and its coarser levels skinned. For the default ladder of a full-body character (screen sizes
  0.25, 0.1, 0.04, 0.016, 0.0064 at a 75 degree field of view) the switches fall at 5.8, 14.5, 36.3, 90.6 and 226.6 m.
- **Skin** (`GAZEFORGE_skin`): the layered skin shader of [gazeforge_skin](../gazeforge_skin/README.md).

## Playing humanoid animation

Import the animation library with a bone map to Godot's humanoid profile and the same rest fixer settings (Retarget >
Bone Map, Fix Silhouette on), then give its clips to an `AnimationPlayer` under the character:

```gdscript
var character := preload("res://characters/hero.glb").instantiate()
add_child(character)
var source := preload("res://anim/library.glb").instantiate()
var library := (source.find_children("*", "AnimationPlayer")[0] as AnimationPlayer).get_animation_library("")
var player := AnimationPlayer.new()
character.add_child(player)
player.root_node = player.get_path_to(character)
player.add_animation_library("", library)
player.play("Walk")
```

Measured on Quaternius' Universal Animation Library (CC0; 46 clips on a T-pose rig): played on its own rig and on a
GazeForge character, at 24 times per clip, the direction from shoulder to hand and from hip to foot differs by 1.6
degrees on average, 3.9 at the 95th percentile and 7.1 at worst (the same limb on the other side, mirrored, differs by
30 degrees on average). Without fix silhouette (the A-pose rest kept) the mean is 36 degrees. Hands and feet land up
to 21 cm from the library's places measured against the hips, because the two figures have different proportions;
the poses are the same.

## Clip events and value tracks

A clip baked by `gazeforge anim-bake` keeps its events and value tracks in the animation's glTF extras
(`gazeforge_anim`). Godot's own import drops them; this addon puts them on the `Animation` resource as the meta
`gazeforge_anim` (`fps`, `length`, `times`, `values` sampled per frame, `events` sorted by time). The extension is registered for the editor import
and for run-time loads; `tests/anim_reader_test.gd` checks the run-time load.

To use them, add a `GazeForgeAnimReader` node beside the character and set `player_path` to its `AnimationPlayer`
(without it, the reader takes the first `AnimationPlayer` under its parent):

```gdscript
@onready var reader: GazeForgeAnimReader = $GazeForgeAnimReader

func _ready() -> void:
	reader.event.connect(func(name: String, anim: StringName): print(anim, ": ", name))

func _process(_delta: float) -> void:
	var stow := reader.value("stow")
```

- `event(name, animation)` is sent once for every event the play position passes in a frame, in play order, also
  across a loop and when the animation plays backwards. An event at time 0 is sent when an animation starts.
- `value(name)` is the value track at the play position, linear between frames; `NAN` for an unknown name.
- The reader polls in `_process`. An `AnimationTree` or a manual `advance` is read the same way if you call `poll()`
  after it.

## Loading at run time

With the plugin enabled, the autoload `GazeForge` registers the glTF extensions in the game:

```gdscript
var character := GazeForge.load_character("user://downloads/hero.glb")
add_child(character)
```

`load_character(path)` and `load_character_from_buffer(bytes)` read the file with `GLTFDocument`; a game that drives
`GLTFDocument` itself gets the same result while the autoload is in the tree. The run-time import does what the editor
import does, with the addon's own port of Godot's rest fixer (Godot's lives in the editor), the character's own
animation tracks included: measured on the test character, every bone rest, bind pose, eye and drawn vertex equals the
editor import's to 0.00 mm, a baked sway clip puts every bone within 0.0003 mm of the editor import's (with the
editor's key optimizer off; with it on, Godot's thinning alone moves a hair tip 4.7 mm), and the library above plays
to the same 1.6 degrees. Without the autoload, register the extensions yourself:

```gdscript
GLTFDocument.register_gltf_document_extension(GazeForgeSkinExtension.new())
GLTFDocument.register_gltf_document_extension(GazeForgeCharacterExtension.new())
```

## Settings

Project Settings, under `gazeforge/`:

| setting | default | |
|---|---|---|
| `import/auto_setup` | true | write the import settings before a file's first import |
| `humanoid/rename_bones` | true | rename the bones to the humanoid profile; off, no bone map is written and the rest is not fixed: the bones keep the file's names and its A-pose rest, and humanoid libraries do not retarget onto it |
| `humanoid/fix_silhouette` | true | re-pose the rest to the profile's T-pose |
| `humanoid/fix_silhouette_threshold_deg` | 15 | bones closer than this to the profile's direction are left as they are |
| `humanoid/runtime_rest_fix` | true | run the rest fixer on characters loaded at run time |
| `lod/fov_y_deg` | 75 | the vertical field of view the switch distances are computed for (Godot's camera default) |
| `lod/margin` | 0.05 | margin on each side of a switch, as a fraction of its distance |
| `lod/fade_mode` | Disabled | `Self` cross-fades the levels over the margin (both draw, blended, there) |
| `lod/bounds_reach` | 1.25 | the shared box (Godot's culling box too) reaches this many character heights each way from the character's centre |

The import settings are read when a file is imported; reimport after changing them (for `rename_bones`, set the file's
`gazeforge/configured` off too, so the addon writes its import options again).

## Things to know (measured on Godot 4.7.2)

- The editor finds a node's import options by its path (`PATH:Character/Skeleton3D`) after the glTF extensions ran,
  so an extension that renames the skeleton node hides the bone map from the importer; the addon renames the node only
  at run time and leaves it to Godot's renamer in the editor.
- The editor import applies each mesh node's import options (visibility ranges among them, at their defaults) and the
  rest fixer after the glTF extensions ran, so the addon sets the ranges and places the colliders again in a scene
  post-import step.
- An existing `.import` file without `gltf/texture_map_mode` makes Godot map the textures the way glTF files imported
  before 4.6 were; a new file's settings are written with the new-import default.
- A bone pose set while the skeleton is outside the scene tree does not reach the global poses once it enters: the
  run-time rest fixer resets the poses again when the skeleton enters the tree.
- The editor import reorders a mesh's vertices; the cloth keeps the file's order for its soft body (soft-body point
  *i* is glTF vertex *i*), so compare cloth points with the drawn item by position, not by index.
- Every level node of a character carries the same `custom_aabb`, which Godot also uses for frustum culling instead of
  the skinned box. So it is a cube reaching `lod/bounds_reach` (1.25) character heights each way from the character's
  centre, 4.48 m wide for the 1.79 m test character (90 cubic metres, against 11 for the grown bounding box before). Over the
  46 clips of the Universal Animation Library no bone and no vertex of the coarsest levels leaves it; the furthest
  reach is 0.98 heights (`Death01`, lying down behind the origin).
  A clip that keeps its root motion on the `Root` bone (the library's `*_RM` clips, up to 5.1 m) carries the character
  out of any fixed box: set the `AnimationMixer`'s `root_motion_track` to `%GeneralSkeleton:Root` and move the node.
  The cost is in culling only: a character is drawn (skinned, with its shadow) while its cube touches the view, so
  while its centre is up to 2.24 m outside it; the switch distances measure from the cube's centre, the character's,
  and do not change.
- The cloth keeps simulating while a coarser level is drawn.

## Tests

From `clients/godot-addon` (characters are made by the exporter, not shipped; a `res://` path is checked as the
editor imported it, after `godot --headless --import`; any other path is loaded at run time):

```
godot --headless --path . --script res://tests/lod_test.gd -- CHARACTER.glb [REPORT.json]
godot --headless --fixed-fps 60 --path . --script res://tests/character_test.gd -- CHARACTER.glb [REPORT.json]
godot --headless --path . --script res://tests/rest_parity_test.gd -- res://CHARACTER.glb CHARACTER.glb [REPORT.json]
godot --headless --path . --script res://tests/retarget_setup.gd -- res://anim/LIBRARY.glb res://anim/LIBRARY_mapped.glb
godot --headless --path . --script res://tests/retarget_test.gd -- res://anim/LIBRARY.glb res://anim/LIBRARY_mapped.glb CHARACTER.glb [REPORT.json] [CLIP...]
godot --headless --path . --script res://tests/bounds_test.gd -- res://anim/LIBRARY_mapped.glb CHARACTER.glb [REPORT.json]
godot --headless --path . --script res://tests/anim_reader_test.gd -- BAKED.glb
sh tests/run_gates.sh GODOT WORK LIBRARY.glb CHARACTER.glb [CHARACTER.glb ...]
```

`tests/run_gates.sh` copies the project into `WORK`, imports the characters and the library, and runs every test that
applies to each character on the editor import and at run time (`physics_test.gd` and `cloth_test.gd` also through
`gazeforge_physics` alone); its last line says `GATES ALL PASS` only when every run passed. Give it the characters by
absolute path.

- `lod_test.gd`: the headless renderer draws nothing, so it walks a camera out to 1.3 times the last switch and back
  and applies Godot's own visibility-range rule (`RendererSceneCull::_visibility_range_check`) to every node with its
  state carried between steps. It passes when each part draws exactly one level at every step (none beyond its last
  level), the switches land at the file's distances (plus the margin walking out, minus it walking back, within one
  2 cm step), all levels measure from one centre, the eyes always draw, and no mesh has Godot-generated LODs.
- `character_test.gd`: the bones carry the profile names; every collider became a capsule on the renamed bone with
  the file's radius, at the distances from its bone's head and its children's heads the file gives (within 1 mm), and
  from the 12 nearest vertices weighted wholly to its bone; the hips stand where the file stands them (1 mm); every
  spring chain is a setting of real bones whose tip
  lags when the head turns, and the hair goes into the capsules less than half as far as without them; the cloth pins
  the file's vertices, its pins sit where the item's own skin draws them (1 mm), and bending the spine 35 degrees its
  free cloth goes at most 1 mm into the body. Measured on both paths: capsules within 0.085 mm, pins 0.00 mm, hair 0
  mm into the body (66 mm without the capsules), cloth 0 mm (84 mm without). With the collider lookup made to go by
  the original bone names, as before the rename, it fails on every capsule.
- `rest_parity_test.gd`: the run-time rest fixer against Godot's editor import of the same file (above).
- `retarget_test.gd`: the library comparison above; it fails with a left/right swapped bone map (mean 43 degrees) and
  without fix silhouette.
- `bounds_test.gd`: every clip of the library at 24 times, every bone and every vertex of each part's coarsest level
  inside the shared box, measured from the root (the `Root` bone's offset from its rest taken off, as a root motion
  track would). With `lod/bounds_reach` at 0.9 it fails on `Death01` (0.14 m out).

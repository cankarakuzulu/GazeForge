# GAZEFORGE_lod

A glTF 2.0 extension that says which mesh nodes of a character are levels of detail of the same part and at what
distance each level takes over, so an engine can draw exactly one level of every part at a time, all parts switching
together. A reader that does not know the extension sees every level as an ordinary node (and draws them all at once).

Status: version 1. Written by GazeForge's `export-glb` whenever a part has two levels or more (every export with a
game base that has coarser levels; not the `.vrm`, which carries the finest level only). Readers: the Godot 4 addon
`clients/godot-addon/addons/gazeforge`.

## Placement

At the root of the document, under `extensions.GAZEFORGE_lod`; listed in `extensionsUsed`, never in
`extensionsRequired`.

```json
{
  "extensions": {
    "GAZEFORGE_lod": {
      "version": 1,
      "screen_sizes": [1.0, 0.25, 0.1, 0.04, 0.016, 0.0064],
      "bounds": {"min": [-0.574, -0.023, -0.231], "max": [0.574, 1.768, 0.423], "centre": [0.0, 0.872, 0.096], "radius": 1.113},
      "reference": {"fov_y_deg": 75.0, "switch_m": [5.80, 14.50, 36.25, 90.63, 226.59]},
      "parts": [
        {"name": "Head", "nodes": [0, 1, 2, 3, 4, 5]},
        {"name": "Body", "nodes": [6, 11, 16, 21, 26, 30]},
        {"name": "Genitals", "nodes": [7, 12, 17, 22]},
        {"name": "cape", "nodes": [8, 13, 18, 23, 27, 31]}
      ]
    }
  }
}
```

- `parts` - every group of mesh nodes named `<part>_LOD<k>`; `nodes[k]` is the node index of level k. A part has no
  gap in its levels. A worn item's part is its name (characters other than ASCII letters and digits become `_`); two
  items worn under the same name (one sword on each hand) are two parts, the second and later named `<name>_2`,
  `<name>_3`, ... (the first suffix no other item has), and so are their nodes, so node names stay unique. An item
  named like the head, body or genitals parts takes a suffix the same way. A part with fewer levels than the ladder (MakeHuman's genitals stop where the body gets too
  coarse) has no mesh beyond its last level: it is drawn up to the next level's distance and not after. Mesh nodes
  without levels (the eyes) are not listed and are always drawn.
- `screen_sizes` - one per level of the ladder, level 0 first (always 1.0, never used as a switch): the screen size at
  which level k takes over from level k - 1, as the diameter of the `bounds` sphere over the screen height (Unity's
  LODGroup "screen relative height" of this sphere). The same ladder for every part: the head and the body switch
  together, so their shared neck seam stays closed.
- `bounds` - the axis-aligned box of every finest-level mesh and every mesh without levels, in the scene frame (metres,
  +Y up, after node transforms, at rest), its centre and the radius of the sphere around the box (half its diagonal).
- `reference.switch_m` - the camera distance at which level k + 1 takes over from level k, measured from
  `bounds.centre`, for a camera with the vertical field of view `fov_y_deg`:
  `switch_m[k] = radius / (screen_sizes[k + 1] * tan(fov_y / 2))`. An engine with another field of view computes the
  same formula with its own. Level 0 is drawn from 0 to `switch_m[0]`, level k from `switch_m[k - 1]` to `switch_m[k]`,
  and the coarsest level of the ladder from its switch distance on, without end.

With `--lod-screen measured`, the sidecar's screen sizes are measured against the head's own sphere; the extension
rescales them to the character's sphere, so the switch distances stay the measured ones.

## Godot

The addon `clients/godot-addon/addons/gazeforge` turns the extension into `visibility_range_begin` / `end` on every
level node, with a margin of 5 percent of each switch distance on both sides (`gazeforge/lod/margin`; with the fade
off, Godot's default, the margin is hysteresis: walking out, a level switches at `switch_m * 1.05`, walking back at
`switch_m * 0.95`, and never two at once). Godot measures a node's distance from the centre of its AABB, which differs
by millimetres between levels, so every level node gets the same `custom_aabb`, centred on `bounds.centre`. Godot also
culls by that box, so it reaches 1.25 times the character's height (`bounds`' y extent) each way on every axis
(`gazeforge/lod/bounds_reach`): any pose a clip reaches from the character's root stays inside it. It also turns off Godot's own generated mesh LODs for the file (import option
`meshes/generate_lods`), which would decimate the levels again.

# GazeForge

A character system in Rust in the spirit of MakeHuman: one shared dense base mesh, linear targets on it, characters as
data, and a game-resolution mesh built once from the dense base. Meant to be driven by people and by AI agents alike.

**Status: 0.2.0.** Every milestone below has working code, and 0.2.0 adds facial animation as an experimental feature; the
gates that are still open are listed, with their last measurements, in [CHANGELOG.md](CHANGELOG.md). Interfaces may
change before 1.0.

## How it works

- **One dense base.** The MakeHuman head, subdivided to 1,151,889 vertices. Its vertex order is the identity of every
  vertex: targets, sculpts and characters are arrays over that order, never matched by position.
- **Linear targets.** MakeHuman's targets, re-expressed on the dense topology as sparse per-vertex offsets. A character
  is a set of target weights plus a sculpt residual.
- **The game base is a vertex subset of the dense base.** It is built by half-edge collapse only, so every kept vertex
  is an original dense vertex. Every target and every sculpt therefore maps to game resolution exactly, by index. The
  collapse cost is summed over several shapes (the base plus extreme targets), so one game mesh serves the whole shape
  range rather than one face.
- **Quality guards** during the collapse: minimum and maximum triangle angles, no normal flips, UV seams and the open
  boundary kept.

## Build

```
cargo build --release
```

The binary is `target/release/gazeforge`.

The workspace is layered, and every edge points down: `gf-geom` (pure maths: no IO, no threads, no clocks; builds for
`wasm32-unknown-unknown`; parallel loops only behind its native-only `parallel` feature) <- `gf-core` (domain: placements,
catalog, character spec, evaluation, residual codec, macros, measurements; no IO) <- `gf-io` (formats and the store) <-
`gf-api` (the command registry, error model, jobs, and the argv commands' implementations) <- `gf-cli` (the argv parser and
the CLI, HTTP and MCP front doors).
`gf-wasm` (the designer's preview kernel) depends on `gf-geom` only. `gf-studio` (the native studio,
binary `gazeforge-studio`) is another front door: it links `gf-api` in-process and nothing depends on it.
`python tools/dep_gate/dep_gate.py [edges|clippy|wasm|front-doors|all] --cargo PATH` checks it: the dependency edges
against an allow-list, clippy bans on file, thread, process, network and clock calls in `gf-geom` and `gf-core` with
`-D warnings`, the wasm32 build, and a build of `gf-core`, `gf-io` and `gf-api` in a copy of the workspace without its
front doors.

## Usage

Every command prints one JSON object on stdout and exits non-zero on failure.

Build a game base from a dense base, optionally with a per-vertex importance weight and nested LODs from the same
collapse run:

```
gazeforge build-base --dense DIR --out DIR [--target 20000] [--shapes all|none|a,b] [--extra A.npy,B.npy]
                     [--weights W.npy] [--lods 8000,3000] [--min-angle 4] [--max-angle 170] ...
```

Export a shape (the base, a target, or any positions over the dense order) at game resolution:

```
gazeforge export-obj --dense DIR --base DIR --positions base|shape:NAME|FILE.npy --out FILE.obj
                     [--placement f5|f6|subset|optimal|fit|f2|f3|f4|NAME/VERSION] [--eyes EYES.json] [--tip-vertex N] ...
```

Each placement is versioned (`subset/1`, `optimal/1`, `fit/1`, `f2/1`, `f3/1`, `f4/1`, `f5/1`, `f6/1`) and never changes once
released; a bare name means its latest version. `f5/1` is the default wherever no placement is named: a new character
spec (and so `export-glb`, which places with the spec's placement), `export-obj` (whose default was `optimal` before),
the designer, the image-to-character pipeline and `gates path`. A named placement runs exactly as released. With
`--eyes`, `f3`, `f5` and `f6` keep the placed eyelids outside the eyeballs. The output names the version it ran
(`placement_version`).

`f5` is the continuous placement: a small change to the dense shape makes a proportionally small change to the game mesh.
Each dense vertex is tied to a fixed game triangle and barycentric weights found in texture space (they do not depend on
the shape), and the game mesh is one linear least-squares solve: distance to the dense surface along normals taken from
the game-resolution subset, a weak pull toward the fixed correspondence, edge vectors kept close to the subset's, and a
tangential membrane that keeps triangles open. Seam vertices move along those normals only; the eyelid lift uses smooth
fades instead of cut-offs. There are no accept/reject steps, nearest-surface searches or data-dependent iteration counts
in the positions (the linear solver stops at a relative residual of 1e-13).

`f6` is `f5` with weaker edge and membrane terms (0.05 each) followed by a sliver nudge: wherever a triangle's height over
one of its edges is below sin(6 deg) times that edge, its vertices are pushed apart along that height, 32 damped rounds.
Each push grows continuously from zero at the threshold, so the output stays continuous in the input; boundary vertices
never move, seam vertices move at a quarter of the rate and keep their texture coordinates, and the push fades out near
the eyeballs when `--eyes` is given. The triangulation is unchanged. `f6` is opt-in (`--placement f6`); the default stays
`f5/1`.

Push a character's eyelid skin out of its eyeballs at dense resolution:

```
gazeforge collide-lids --dense DIR --positions base|shape:NAME|FILE.npy --eyes EYES.json --out FILE.npy [--clearance 0]
                       [--store DIR --rig sha256:...]
```

Without a rig only skin whose normal points away from an eye is pushed. With a seated eye rig (below) the rig's socket
and inner lids are left alone and every other vertex in front of an eye is pushed, whichever way it faces, so the walls
of a deep upper-lid fold are caught too.

An option a command does not read is refused, and numbers and input positions must be finite. Run `gazeforge` without
arguments for the full option list of the argv commands; `gazeforge commands` lists the registry commands (below).

#### Store

A content-addressed store (sha256) holds dense packs, target catalogs and game bases. Each is a manifest whose id is
the sha256 of its canonical JSON bytes; arrays and target files are blobs under `blobs/`, verified on every read.
Identical files are stored once.

```
gazeforge store import-pack --store DIR --dense DIR [--macro-base SLIDERS_JSON|@FILE] [--pin-top Z_METRES]
gazeforge store import-catalog --store DIR --targets DIR --pack sha256:...
gazeforge store import-game --store DIR --base DIR --pack sha256:...
gazeforge store import-eyerig --store DIR --catalog sha256:... --makehuman MAKEHUMAN_DATA_DIR [--macro MACRO_JSON]
                              [--seat-gap-mm 0.6] [--seat-radius-mm 12] [--seat-central-mm 7]
gazeforge store seat-eyerig --store DIR --rig sha256:...|--catalog sha256:... [--seat-gap-mm 0.6]
                            [--seat-left-mm OUT,UP,FORWARD --seat-right-mm OUT,UP,FORWARD]
```

`import-catalog` reads `catalog.json` and its sparse targets (`.npz` with `indices` u32 and `deltas` f32 x 3, on the
dense order) as baked. `import-game` also imports `lod_<N>` subdirectories. `import-eyerig` builds a catalog's eye rig
(`gazeforge.eyerig/3`, seated as below) from a MakeHuman data directory (CC0 assets): the helper eyeballs of `3dobjs/base.obj`
(`helper-l-eye`, `helper-r-eye`, 72 vertices each) and, for every catalog target, how its MakeHuman file
(`targets/<id>.target.gz`) moves them; a target whose file is missing is listed under `missing`. The helpers are stored
where they sit on the dense base: MakeHuman's base is put in the pack's `macro_base` state (`--macro`, the macro
definition, is required for a pack with one) and its skin is registered to the dense base by translation; the rig
records the shift and the registration error (`registration`), and the import refuses a registration whose median skin
distance exceeds 2 mm. An eye rig of an older format is refused with a request to import it again.
**Seated eye rigs (`gazeforge.eyerig/3`).** MakeHuman's helper eyeball sits a few millimetres deeper than the base's
lids want a 12 mm eye (on the base we ship, its lid rims stood 7 to 9 mm in front of a 12 mm eye centred on the helper,
where MakeHuman's own lids rest about 1 mm off its own helper), so an eye on the helper looks sunk and half closed.
`import-eyerig` now also seats the eyes, and `seat-eyerig` seats an existing rig (any format) into a new one: each eye
model's centre is moved from the helper's (the `seat`, out / up / forward in mm in the eye's frame) until the central
part of its lid rim, seen from the front, stands `--seat-gap-mm` (0.6) off a model of `--seat-radius-mm` (12): the rim is
the edge of the deep lid opening in a 0.25 mm front depth map, its central part the rim within `--seat-central-mm` (7)
of the eye's vertical line, fitted by Gauss-Newton; a model of another radius is refitted to the same rim. The seat can
also be given (`--seat-left-mm` with `--seat-right-mm`), for a base whose lids were already shaped around a seat. The
rig also records the eye's **interior**: the socket and the inner lids (the lining the eyeball sits in, behind the lids),
flooded from the back of the socket over vertices whose normal faces the helper's centre (within 0.2 of facing away,
25 mm out at most; a flood that reaches the limit is refused), stored as a blob of dense indices per side. The lid tests
skip the interior and test every other vertex in front of an eye whatever way it faces: on our base a seated eye has
some 8,000 lining vertices inside it per side (behind the lids, by design) and the old rule's only guard against them
was their normal, which is also what let the walls of an upper-lid fold escape. Seat and fitting settings, the rim
points and the central gap (median, 10th and 90th percentile) are recorded in the rig. A store keeps its older rigs;
the store's rig for a catalog is its seated one when it has one (two seated rigs for one catalog must be named), and
characters keep the rig they name. `eyerig/2` rigs are still read: no seat, no interior, the old placement and lid rule.
`--macro-base` records the pack's own macro
slider values and `--pin-top` the height up to which head-only macros are pinned to the neck seam; both are needed for
characters with macros.

#### Characters

A character spec (`gazeforge.character/1`) is canonical JSON: the pack, catalog, optional game base and placement
version; target weights (each in [0, 1], rounded to 1e-6); optional macros; an optional residual. Its revision id is
the sha256 of those bytes, which is also the sha256 of the file `character create` writes.

```
gazeforge character create --store DIR --pack sha256:... --catalog sha256:... --out FILE.gfchar.json
                           [--game sha256:...] [--placement NAME/VERSION] [--name NAME] [--weights JSON|@FILE]
                           [--macro MACRO_JSON --sliders JSON|@FILE --macro-mode gf|mpfb --head-scale 1]
                           [--residual-from FACE.npy [--quantum-mm 0.005]]
gazeforge character validate --store DIR --spec FILE [--macro MACRO_JSON]
gazeforge character evaluate --store DIR --spec FILE --out DENSE.npy [--macro MACRO_JSON] [--precision f32|f64]
```

`evaluate` computes `base + sum(w * T) + head-only macros + residual` on the dense order; its output is a positions
file that `export-obj --positions` reads. `--residual-from` stores `FACE - (base + sum(w * T) + macros)` as an i16,
planar, delta-coded, zlib-compressed blob (`i16-planar-delta-zlib/1`); the default quantum of 0.005 mm keeps every
vertex within 0.0044 mm of the face.

**Eyeballs.** An optional `eyeballs` field makes the eyes of an eyes file follow the character:

```json
"eyeballs": {"follow": "makehuman-helper/1", "rig": "sha256:...",
             "left": {"offset_mm": [0, 0, 0], "rotation_deg": [0, 0, 0], "scale": 1},
             "right": {"offset_mm": [0, 0, 0], "rotation_deg": [0, 0, 0], "scale": 1}}
```

With `follow: makehuman-helper/1` each eye moves the way MakeHuman moves its helper eyeball: the rig's helper, where it
sits on the dense base, takes the weighted sum of every target's helper motion, macros through the same head-only
strip and pin as the skin, and the similarity (rotation, uniform scale, translation) fitted from the helper's rest to
its moved shape is applied to the eye as if the eye were rigidly attached to the helper: its mesh, its centre and
radius, and the surface table the eyelid clearance reads.
So the eye translation targets move the eye, while the targets that reshape the lids leave it where it is, as in
MakeHuman. `follow: none` keeps the eyes where the file puts them. The per-eye adjustments are applied before the
follow, about the eye's centre and in its own frame (offset along out from the midline, up and forward in mm; pitch up,
yaw outward, and roll turning the eye's up toward its out side, in degrees; a uniform scale), so they ride on the socket
and mirror between the sides; they are limited to 15 mm, 45 degrees and [0.5, 1.5], checked and applied after the
spec's rounding. A spec without the field places and exports exactly as before. The residual does not move the eyes.
With a seated eye rig the eye models sit where the rig seated them (`"seat": false` puts them back on the helper's centre;
the adjustments ride on top either way), and every place that builds the character (the designer's settle, `rig.face`
and each state `export-glb` writes, the neutral and every morph at weight 1) first pushes its outer skin out of the
eyes to `"lid_clearance_mm"` (0.3 by default, 0 to 2) along each eye's radius, the interior left alone and the push
spread over the neighbours, before the placement; the placements' own eyelid lift then tests game vertices the same way
(through the game base's dense indices). Morphs that an engine adds together can reach into an eye that neither reaches
alone (two cheek-raising shapes, for one), so `export-glb` also clears common groups, `--eye-pairs default` (on each
side: eyeSquint + cheekSquint, cheekSquint + mouthSmile, eyeSquint + mouthSmile, all three of them, eyeLookIn + eyeLookUp;
`none`, or a list of `NAME+NAME[+NAME]`): the shapes are cleared alone, summed on the neutral and the sum cleared, and an
equal share of that correction is folded into each shape (the largest where several groups correct a vertex, up to four
rounds), so each shape and the group stay out of the eyes; the report lists each group's vertices inside before and
after. Other combinations are not cleared, and neither are the weights between 0 and 1: an engine blends a shape
linearly from the neutral to its cleared full weight, and a lid that sweeps over the cornea's bulge (a blink) can cut
through it on the way. Both clients show *Seat in the lids* and *Lid clearance* in the Eyes panel when
the character's rig is seated, with undo. Specs that keep both defaults write neither field.
`character validate` and `project.load` check that a following character's rig is in the store and belongs to its
catalog. Limits: the eyelid clearance of the placements lifts skin only within its clearance band (0.3 to 0.6 mm by
default), so where a target puts the skin deeper into an eye (static or moved) the skin stays inside it unless the
export runs with `--lids auto`; and MakeHuman moves its helper eyeball differently from the lids for some targets
(`head-scale-vert`, `head-angle`, the eye translation targets, `head-scale-horiz-decr`, old age), so a following eye can
sit up to about 5 mm deep in its lids there (measured with the eyes file used for testing, which was fitted to another
face; the per-eye adjustments correct a character).
`eyes.generate` writes an eyes file for a catalog's base head: a procedural eyeball (a sclera sphere, a cornea cap
meeting it at the limbus, a recessed iris and a pupil, as separate parts with UVs, from human proportions: a 12 mm
radius by default, the cornea's radius of curvature 0.65 of it, the limbus 0.96 of it across) centred on each of
MakeHuman's helper eyeballs where the eye rig puts them on the dense base; `helper_radius: true` uses MakeHuman's
helper radius instead, and `shape` sets the proportions. The eyelid clearance reads only the outer parts (sclera and
cornea) of an eyes file that names its parts, and only triangles facing forward, which gives the same surface table.
**Eye models.** `eyes.inventory` lists premade eye models (25 today, in families brown, hazel, amber, green, grey, blue
and special: heterochromia, a pale eye, dilated and constricted pupils), each with its proportions and its iris, sclera
and cornea looks. A character takes one through `eyeballs.model` (`{"id": "...", "radius_mm": 12}`, the radius in
[5, 20] mm; the model needs `eyeballs.rig`): the settle, `rig.face` and `export-glb` then build that model's eyes at the
eye rig's places instead of reading an eyes file (a model wins over `--eyes`), so the character carries its eyes.
`eyes.generate` takes `model` for the proportions too. `eyes.textures` writes each model's procedural textures as PNG:
the iris (1024 x 256: inner and outer colour fields meeting at a wavy collarette, radial fibres, crypts, a pupillary
ruff, a limbal ring, and the sector of a sectoral heterochromia) and the sclera (512 x 256: tint and veins, strongest at
the limbus), laid out on the UVs of the eyeball's iris and sclera parts. They are seeded per model, so they are the same
on every run. `export-glb` of a character with an eye model writes each eye as one mesh with four primitives and four
materials: the sclera and the iris textured (the PNGs embedded in the glb), a near-black pupil, and the cornea with
`KHR_materials_transmission` and `KHR_materials_ior` (the model's index of refraction, 1.376) and alpha blending at a low
base alpha, so a viewer without transmission still shows the iris through it. Without a rig the eyes are nodes
`Eye_L` / `Eye_R`; with `--rig head` they are children of the eye joints. Eyes from an eyes file export as before.
`eyes.look` returns one model's shading part by part (base colour, roughness, transmission and index of refraction,
blending, and the iris and sclera textures as RGBA pixels), the same values the glb writes. `designer.scene` and
`designer.eyes` (only the eyes, for a client that changes the model) take the spec's `eyeballs`: with a model they return
its eyes at their rest place with UVs and parts instead of an eyes file's.
**Procedural skin (in progress).** `skin.models` lists skin presets (12 today, fair to deep, young to elder, with and
without stubble); `skin.generate` writes one for a game base as three PNGs on its UVs: albedo, a tangent-space normal map
and an occlusion-roughness-metallic map (glTF's packing: roughness in green, metallic in blue). A look is data: tone from
two pigments (`melanin`, `haemoglobin`) and an `undertone`, regional `redness` (cheeks, nose, ears, chin), `lip_tint`,
`under_eye`, `freckles` and `freckle_size_mm`, `moles`, `pores`, `age` (spots, forehead and under-eye lines), `stubble`
with its `hair` colour, and T-zone `oil`; `skin` overrides any field of the preset. Every texel is evaluated at its point
on the neutral base's surface, in millimetres, so the skin has no UV seams and the same detail size everywhere, and it
follows every character built on that base. Detail finer than about two texels fades out instead of aliasing, so a
1024 texture is smooth and a 4096 one shows pores. The regions (lips, inner mouth, nose, cheeks, forehead, chin, upper
lip, beard zone, under-eyes, eyelids, ears, scalp, neck, T-zone) come from the base's landmark table (`landmarks`:
MediaPipe landmark to dense vertex) and the ears from how far the surface stands out of a smoothed head; `regions: true`
also writes a picture of them.
`skin.project` makes a skin from the photos of a photos-path run (`views.json`, the fitted cameras in `fit_photos.json`,
`fitted_dense.npy`): each texel's point on the fitted head goes through every photo's camera, counts where the fitted
mesh's z-buffer shows it, and is weighted by how squarely it faces the camera and how far it lies from the head's outline
in the photo. The eyes and brows (`brows: keep` keeps the brows) are masked by the front photo's landmarks, the scalp and
the inside of the mouth by their regions, and hair by the photo itself (pixels much darker or greyer than the plain skin,
with a soft margin; the beard zone is exempt, so a beard stays in the texture), as are bluish pixels (clothing). Each view
is delit by a spherical-harmonics shading fit on plain skin (forehead, cheeks, nose; first order when a view sees little
of it) and gain-matched to the front on their overlap. A view whose camera does not register the mesh (more than 4 % of
the head falls on the photo's background) is not used, and the report says so. What no photo sees takes the mirrored side,
then the procedural skin of `look` with its tone fitted to the photos and its colour pulled to theirs by a gain field
spread over the mesh. It writes the albedo, the look's normal and roughness maps, the procedural skin alone in the photos'
colour (`generated`), and a confidence map. The albedo is as photographed: its brightness is the photo's at the shading of
the median plain-skin texel. Limits: cast shadows (under the chin), ambient occlusion and specular light are not modelled
(highlights are down-weighted where another view sees the texel, kept where none does), and the seam between projected and
filled skin can show at the hairline.
`to_store: true` also puts the projected albedo, its confidence map and the landmark table into the store and returns
`photo` (what a spec's `skin.photo` takes: the albedo, the confidence map and the game base) and `skin` (a whole spec skin:
the look with its tone fitted to the photos, the landmarks, the size and `photo`); `blend: false` leaves the confidence map
out of `photo`. Putting `skin` in a character spec is what carries the projected face into the glb:

```
gazeforge call skin.project --input '{"run": "RUN", "store": "STORE", "game": "GAME", "look": "fair-elder",
  "out": "RUN/skin/projected", "to_store": true}'
```

**Photo base.** A spec's `skin.photo` names images in the store laid out on the game base's UVs: `albedo` (required) and
optionally `normal`, `orm` and `confidence`, plus the `game` base they were made on. When present it replaces the look's
base albedo (and its normal and ORM maps when given) under the layers, so `export-glb` writes the photo albedo as the
head's base colour, with baked layers painted over it and live layers in the extension as before; the look still gives
what the photo base does not (the normal and roughness maps unless they are named). `skin.project` has already weighed
the photos against the look by its confidence and filled what no photo sees, so the albedo is never blended with the look
again; a `confidence` image tells the skin no photo saw from the photo, so that it can follow the face (see "The whole
skin follows the face" below), and without one the albedo is used as it is. The images must be in the store and square; one whose size differs from the
skin's `size` is resampled (averaged in linear light when it is larger, bilinear when smaller) and the export report
says so under `skin.photo`. A `game` whose UVs differ from the base being textured is refused. `skin.preview`, the
studio's Skin panel and the browser's Skin panel draw the same photo base, and both panels show a line saying the skin
has one; edits and undo keep it. Measured on one finished photos run (its front view only: `skin.project` refused the
profile's camera): the glb's base colour image equals the projected albedo pixel for pixel
(2048 x 2048, no differing value), and `skin.preview` at 1024 matches a linear-light 2:1 reduction of it within one level
on 96.9 % of the texels, the rest at the edges of the UV islands, where the preview pads its own map.
**Skin in the glb, and live layers.** A character spec can carry `skin`: a `look` (a preset with any fields changed), the
base's landmark table as a store reference (`skin.landmarks` checks a table and puts it in the store), a texture `size`
(default 2048) and `layers`. A layer has a `name`, a `kind` and `style` - grime (`dust`, `sand`, `dirt`, `mud`), blood
(`drips`, `splatter`), paint (`eye-band`, `cheek-stripes`, `chin`) - an `amount`, a second state `variant` (wet dirt and
mud, dried blood), a `seed` and an optional linear `colour`; `live: false` paints it into the textures, otherwise a
renderer drives it. `skin.layers` lists the kinds and styles with their colours and roughness. Each layer's mask is
evaluated on the neutral base in millimetres, like the skin: grime gathers in creases, on upward-facing skin and on the
lower face; blood runs down the surface from wound sites; paint is placed by the landmarks. With `skin` in the spec,
`export-glb` gives every head level of detail one textured material: the baked skin in the core glTF material, so any
viewer shows it, and the live layers in the [`GAZEFORGE_skin`](extensions/GAZEFORGE_skin/README.md) material extension -
a mask per layer (four per RGBA texture) whose value orders where the layer reaches first, so one parameter both places it
and grows it from 0 to 1. A layer baked at an amount equals the same layer drawn live at that amount (measured: no 8-bit
difference). [`clients/godot-addon`](clients/godot-addon/addons/gazeforge_skin/README.md) is a Godot 4 addon that turns
such materials into shader materials whose uniforms are the layers' parameters, so a game sets `blood` or `mud_wet` by
name. Limits: layers change colour and roughness, not relief; masks are procedural (no painting or stamps yet); layers
are drawn on the head only.
**The body's skin.** With `skin` in the spec and a body (the spec's own or `--body`), `export-glb` gives every `Body_LODn`
and `Genitals_LODn` one more material, `body_skin`: albedo, normal and ORM maps at the skin's `size` on the body's own
UVs (one texture set for every level of detail; the genitals sit in their own corner of the same atlas). The body is
painted from the same look as the head - tone, mottling, freckles (on the shoulders, upper chest and arms, thinning
toward the neck), moles, pores where the texel is fine enough, age spots - evaluated on the neutral body in millimetres,
with body regions of its own: palms and soles lighter, knuckles, elbows and knees a little darker and redder, the genitals
a little darker (the regions come from the body's joint helpers; `skin.body` with `regions: true` writes a picture of
them). The head's lips, under-eyes, stubble and T-zone have no body counterpart. Then the body is fitted to the head: the
head's albedo (before layers) within 5 mm of the neck seam and the body's within 5 mm of its neck ring are compared as
mean CIELAB colours, the body's colour is multiplied by one fitted gain and, per sixteenth of the ring, by a local gain
that fades out over 60 mm below the seam; its roughness is shifted to the head's mean roughness in the same bands. The
fit reads the head's final albedo; with a photo base the body also takes the face's tone and texture ("The whole skin
follows the face", below). The export's
sidecar reports both sides' means and the CIEDE2000 difference before and after under `skin.body.seam`. Measured on a
body with three looks (fair-young, medium-warm with genitals, deep-young, 2048 textures), with an independent check
that reads the glb's own meshes and textures (the seam is where `Head_LOD0`'s boundary meets `Body_LOD0`, samples
area-weighted within 5 mm on each side): the difference across the seam is 0.021, 0.012 and 0.013 (CIEDE2000; worst
sixteenth of the ring 0.17 to 0.30) and the roughness means are equal; a head albedo projected from photos and the
look's own body differ by 12.8 at the seam, the fitted body by 0.010. Making the body textures takes 5 to 9 s. Godot
4.7.2 imports every body and genital mesh with its albedo, normal and roughness textures bound. Without `skin` the head
and the body share one plain material, as before.
`skin.body` writes the body textures (`body.albedo.png`, `body.normal.png`, `body.orm.png`) for a body pack and a look,
fitted to the look's own head or to any head albedo on the game base's UVs (`head_albedo`, with `head_orm` to match the
roughness too), for example the albedo `skin.project` made from photos; its report is the export's. With
`follow_face: true` (and `landmarks`, plus `head_confidence` when there is one) it follows the face as below. Limits: no body
hair; layers and painted marks stay on the head; at 2048 a body texel is about 1 mm, so the body's pores are too fine to
draw and its normal map carries only gentle relief, creases on the palms and wrinkles at the joints; the fit matches the
mean colour along the seam, not each texel, so a head albedo with a sharp detail at the seam (a photo's shadow) keeps it.
**The whole skin follows the face.** When the skin has a photo base, the face's photo skin sets the tone and the texture of
everything else, in `export-glb`, `skin.preview` and both clients alike, with nothing to set. The face is its cheek and
forehead texels (no brows, eyes, lips, beard, ears or scalp), where the confidence image is at least 0.9 when there is one.
*The head.* With a `confidence` image, the skin no photo saw (confidence under 0.05: the neck, ears, scalp and the face's
margins, which `skin.project` filled with the look pulled toward the photo's edge) turns from its colour at the photo's edge
to the face's tone over 30 mm of surface (at once where that edge colour is not skin-coloured itself, such as a shadow or
a collar pulled in): the look times the median ratio of the face's photo to the look, so the look's own regional colour
(redder ears, a darker beard zone) stays. Only the generated share of a texel is turned; where the confidence fades out,
the photo's share is kept. It also takes procedural detail evaluated on the neutral base in
millimetres (a fine grain and sparse spots that grow with `age`, and soft blotches), in the amount that brings its own texture
to half the face's fine band and a quarter of its mid band: the standard deviations of ln(luminance) between Gaussian
blurs of 0.5 and 2.5 mm, and of 2.5 and 10 mm. Photo outside the face (neck, ears, scalp) whose hue lies more than 15
degrees from the face's, or which is much greyer, is taken for something that is not skin (a collar, hair the projection
let through) and replaced by that generated skin. Where the photo is skin it is left as it was (measured below: 100 % and
99.6 % of the confidence-1 texels of two heads kept their bytes; the rest is photo outside the face judged partly not skin). *The
body.* Its plain skin (palms, soles, knuckles, elbows, knees and genitals left out) takes the face's median colour as one
gain; per sixteenth of the neck ring a second gain makes it meet the head's colour at the seam and fades out over 60 mm
below it, so the seam stays shut whatever the head shows there. It takes the same procedural detail, from the head's level
at the seam to the face's share 60 mm below it. The export reports the head's part under `skin.follow` and the body's under
`skin.body.face`; `skin.preview` returns them as `follow` and `body.face`. Without a confidence image the head's albedo is
used as it is and only the body follows the face. A head without a photo base exports the same bytes as before.
Measured on three heads projected from photos (an elderly woman, a middle-aged woman, a bearded man whose shirt collar the
projection had put on his neck) and one generated head, with an independent check on the exported albedo
textures (each region's median colour in linear light against the face's photo skin by CIEDE2000; the same two bands):
chest, upper arm, forearm and hand moved from 1.7-1.9, 3.9-4.4 and 10.7-11.1 to 0.4-1.2, 0.6-1.0 and 0.2-0.9; the head's
generated skin from 2.0, 6.9 and 8.8 to 0.9, 1.0 and 1.1, its neck from 1.8, 4.9 and 10.6 to 1.0, 2.6 and 1.1 (the
middle one's neck is mostly her photographed neck, left as it was); the chest's fine band from 0.009-0.012 to 0.033-0.060
against the face's 0.058-0.100 at the body's texel size. Across the seam (the glb check above) CIEDE2000 is 0.004, 0.023
and 0.074 before and 0.089, 0.044 and 0.022 after, the worst sixteenth 1.00 (0.20 before), 0.72 and 0.55; the generated
head exported the same glb bytes. Following adds roughly 3 to 10 s to the head's textures and 3 to 6 s to the body's at 2048
(timed beside other jobs, so loosely). Limits:
the added detail is procedural, not the photo's wrinkles; the bands are matched as numbers, which is not the same as
looking alike; the not-skin test reads colour only, so a skin-coloured collar stays and very sunburnt or very pale neck skin
could be replaced; photographed ears are left as they are; a projection made before this release names no confidence
image in its `photo`, so only its body follows the face until the projection's `confidence.png` is added to it.
`designer.sliders` returns the catalog's eye rig as `eyerig` and gives a new character `follow: makehuman-helper/1`;
`designer.settle` (and `export-glb` with `--eyes`) then report each eye's placement under `eyes`.

#### Macros

The macro definition (`macro.json`) is never shipped with GazeForge: every macro command reads it from the user's own
MakeHuman / MPFB install (`--macro PATH`), and a spec records its sha256 so a different file is refused.

```
gazeforge macro weights --macro MACRO_JSON --sliders JSON|@FILE [--targets TARGETS_ROOT] [--mode gf|mpfb] [--floor 0.01|none]
gazeforge macro labels --macro MACRO_JSON --slider NAME --values VALUES.npy --out TABLE.npy [--mode gf|mpfb]
```

`--sliders` is one object or a list of objects with all eleven sliders (`gender age muscle weight proportions height
cupsize firmness african asian caucasian`, each in [0, 1]). `gf` (the default) is continuous along every slider; `mpfb`
reproduces MPFB's values, including its 4-decimal rounding and, unless `--floor none`, its 0.01 key floor.

On a character, macros are head-only: the change against the pack's own sliders is summed over the catalog's macro
targets, its best linear similarity (translation, uniform scale, small rotation) over the whole head is removed, and the
rest is pinned to the neck seam by a smoothstep from the seam's top to `--pin-top`. Head size is its own control,
`--head-scale` in [0.9, 1.1], a scale about the seam centroid under the same pin.

#### glTF export

```
gazeforge export-glb --store DIR --spec FILE --out FILE.glb [--macro MACRO_JSON] [--morphs ID,ID|@FILE.json]
                     [--sparse auto|always|never] [--lod-screen 0.25,0.1] [the options of the spec's placement]
```

Writes one binary glTF 2.0 file of the character at game resolution: one node and mesh per LOD (`Head_LOD0` for the
full game base, `Head_LOD1`... for each nested coarser LOD of the spec's game base), positions in metres with +Y up and
the face looking along +Z, normals, one UV layer, 16-bit indices when a LOD has at most 65,535 vertices. Each catalog target named in `--morphs` becomes a morph
target on every LOD, `F(c + e) - F(c)`: the placed game positions of the character with the target at weight 1, minus
those without it. Morph targets are written as sparse accessors when that is smaller (`auto`), always, or never.
`extras.gazeforge` names the spec revision, pack, game base, placement version and tool. A sidecar `FILE.gazeforge.json`
lists the morph names and targets (with how many game vertices each moves), each LOD's node, vertex count and screen
size, the spec hash and the sha256 of the `.glb`. The levels themselves are in the glb as the root extension
[`GAZEFORGE_lod`](extensions/GAZEFORGE_lod/README.md): every part's nodes by level (head, body, genitals, each worn
item), one ladder of screen sizes for all of them, the character's bounding box and sphere, and the switch distances
at a 75 degree field of view (`switch = radius / (screen_size * tan(fov / 2))`; the sidecar repeats them as
`lod_ranges`), so an engine can draw one level of every part at a time and switch them together.

Game-ready options (each is opt-in; without them the output is unchanged):

```
                     [--morph-dir DIR] [--morph-floor MM] [--facing keep|repair|repair-states] [--lod-screen measured
                     [--lod-pixels 1] [--lod-height 1080]] [--rig none|head|face --rig-jaw TARGET --eyes EYES.json [--rig-rounds 2]]
                     [--lids off|auto --eyes EYES.json [--lids-step-mm 0.05] [--lids-max-mm 1] [--lids-front-deg 75]
                     [--lids-tolerance-mm 0] [--lids-smooth 4]] [--lod0-out STEM]
```

- `--morph-dir DIR` resolves a morph id `ID` as `DIR/ID.npz` (sparse `indices` + `deltas` on the dense topology) before
  the catalog, so an expression set such as the ARKit-52 face units can be exported without being in the catalog. The
  morph name is the id's last path part.
- `--morph-floor MM` zeroes morph position deltas shorter than `MM` (and normal deltas under 1e-3), which lets sparse
  accessors pay where the placement moves far vertices by a negligible amount.
- `--facing repair` flips edges of triangles that face against their own vertex normals (folds a coarse LOD triangle
  picks up from the character's shape). A flip is taken only off UV seams, only when both new triangles face with their
  vertex normals in the neutral state, never adds a back-facing triangle in any morph state, and never makes a sliver
  thinner than the pair it replaces (or 5 degrees). Triangles the flips cannot fix are untangled: their vertices step
  toward their one-ring centroids in every LOD (at most 2 mm), and every morph state moves by the same amount, so morph
  deltas are unchanged. The LODs stay nested. The sidecar records the counts before and after per LOD.
- `--facing repair-states` does the same, then untangles each morph state at weight 1 that still has triangles facing
  against its own vertex normals, on its own (at most 4 mm). The neutral is not moved further, so at the moved vertices
  that morph's delta is no longer exactly `F(c + e) - F(c)`; the sidecar lists each state, its counts and its largest move.
- `--lids auto` keeps the eyelids outside the eyeballs of `--eyes`. After the placement, the finest LOD and every coarser
  LOD are checked: a vertex fails when it lies within 0.5 to 1.3 eye radii of an eye centre and within `--lids-front-deg`
  of its gaze, its normal points away from the centre, and it is closer to the centre than the larger of the eye radius
  and the eye mesh's outermost surface along that direction (by more than `--lids-tolerance-mm`). A state that passes is
  left untouched. A state that fails is collided at dense level (as `collide-lids`, with the failing vertices pushed even
  where the dense normal faces the eye) with clearance 0, then one `--lids-step-mm` more each time up to `--lids-max-mm`,
  re-placed each time, and the first clearance that passes is kept. Morph states are evaluated from the neutral's dense
  shape as exported, so the delta is `F(collided(c + e)) - F(c)`. After a facing repair, a vertex still inside an eye is
  moved along the eye's radius to its surface, alternating with the untangle (whose steps are kept outside the eyes) for
  up to 4 rounds. The sidecar's `lids` section records every search and the final check per LOD and state.
- `--lod0-out STEM` also writes the finest LOD as exported (neutral positions, its own triangulation and UVs) to
  `STEM.obj` and the neutral dense shape it was placed from to `STEM.dense.npy`, for `gates game --triangles obj`.
- `--lod-screen measured` chooses each LOD's screen size from the largest distance between the finest LOD's vertices
  and that LOD's surface: switch when that error projects to `--lod-pixels` on a screen `--lod-height` pixels tall,
  `s = 2 * pixels * radius / (error * height)`, with `s` the bounding sphere's diameter as a fraction of the screen
  height. The sidecar carries the errors, the radius and the formula, so an engine converts `s` to a distance for its
  own field of view: `d = radius / (s * tan(vfov / 2))`.
- `--rig head` adds a glTF skin with joints `neck` (root), `head`, `jaw`, `eye_L`, `eye_R`, translation-only, with
  inverse bind matrices that invert each joint chain exactly. Skin weights are computed per game vertex from the dense
  base: the jaw weight is the jaw target's displacement (`--rig-jaw`, e.g. a jaw-open unit) projected on the rotation
  about the hinge fitted to that same target; the neck weight is 1 on the neck seam (so a body's neck joint drives the
  seam exactly) and falls to 0 at half the chin-to-seam distance; the head takes the rest. Joint positions follow the
  character (the seam centroid, the fitted hinge moved with the face, the eye centres from `--eyes`), and two eyeballs
  `Eye_L` / `Eye_R` are children of the eye joints: spheres of the eyes file's radii, or, for a spec with `eyeballs`, the
  eyes file's own meshes as placed for the character. Without a rig, a spec with `eyeballs` exported with `--eyes` gets
  the placed eye meshes as two more nodes `Eye_L` / `Eye_R`; a spec without the field exports as before.

##### Face rig

`--rig face` (with `--morphs`, `--morph-dir`, `--rig-jaw` and `--eyes`, optionally `--rig-rounds N`, default 2) adds 24
facial joints to the head rig: `brow_inner/mid/outer_L/R`, `lid_upper/lower_L/R`, `cheek_L/R`, `nose`, `nostril_L/R`,
`lip_corner_L/R`, `lip_upper_L/C/R` (children of `head`) and `lip_lower_L/C/R`, `chin` (children of `jaw`). The head cage
has no tongue geometry, so there is no tongue joint; a worn tongue (a face part, under Wearables) rides the jaw.

- **Placement by index.** Each facial joint has a seed vertex on the dense base and sits at the mean of the character's
  dense positions over the base vertices within 2 mm of it; the lid joints sit at the eye centres and turn about them.
  Joint positions are rounded to 1/2^20 m so that the f32 joint chain and the inverse bind matrices cancel exactly.
- **Weights on the base.** Computed once from the base and the shapes, at the game vertices' dense indices, and carried
  to every LOD by index: distance falloffs around each joint (upper-lip joints share the head weight, lower-lip and chin
  joints the jaw weight, lids split at the lid line), then rounds of fit-the-poses / re-solve each vertex's weights
  (non-negative, summing to 1 - neck) / smooth over the mesh; the 4 largest are kept and quantised so the f32 weights sum
  to exactly 1. The same for every character.
- **Poses per shape.** For every morph, each posed joint (jaw and the facial joints) gets a bounded rotation about its
  rest position and a translation, solved by Gauss-Newton so that linear blend skinning reproduces F(c + e) - F(c) on the
  game LOD0 (vertices near the eyes count more). The sidecar's `rig.face.fit` lists, per shape, the error (mean / p95 /
  max mm) and the fraction of its squared displacement the joints explain; shapes below 0.8 or above 1 mm p95 are listed
  as poorly expressed.
- **Animations.** One glTF animation per morph, named as the morph, with LINEAR keys at t = 0 (rest) and t = 1 (the
  pose), so seeking to t gives roughly weight t. The blend shapes stay in the file: an engine uses either.

`gazeforge gates rig --glb X.glb [--eyes EYES.json]` checks a rigged glb: the rest pose lands exactly on the exported
positions, every vertex's f32 weights sum to exactly 1, and per animation and LOD the joint pose has no more folded
triangles (against normals recomputed on the posed mesh) than the blend shape of the same name, and with `--eyes` no
more vertices inside an eye (the `gates lids` rule).

The registry command `rig.face` returns the same rig for a designer character (settled positions, joints, weights,
fitted poses, errors, and the shapes' blend deltas), and the designer panel `web/panels/rig.js` drives it: expression
sliders and presets as blend shapes or through the joints, per-joint pose controls, a joint overlay, undo for every
change. Open the designer with `&face_morphs=<dir of the shapes' .npz>` (and `&face_prefix=` if their ids differ).

`--rig face2` is an opt-in second version of the face rig; `--rig face` is unchanged. It replaces the four lid joints
with twelve (`lid_upper/lower_in/mid/out_L/R`, three along each lid, all turning about the eye centre), starts their
weights from the eye geometry (the canthus landmarks and the lid seed vertices) instead of distance alone, gives the
mouth corners more translation reach, keeps up to 8 influences per vertex (`JOINTS_1` / `WEIGHTS_1` beside `JOINTS_0` /
`WEIGHTS_0`), and adds a barrier term to the pose fit that keeps vertices outside the eye surface. With
`--rig-correctives on` every shape also gets a corrective morph target (`<shape>.corrective`) that each animation drives
from 0 to 1 through a glTF `weights` channel, so the joint pose plus its corrective reproduces the blend shape exactly,
at the cost of one more morph target per shape on every LOD. `gates rig` reads both influence sets and applies
animated morph weights before skinning.

Morphs carry no UVs in glTF, so every LOD keeps the neutral character's UVs; the sidecar records, per morph, how far the
placement's own re-derived UVs at weight 1 sit from the neutral ones (`uv_slip_lod0`).

#### Bodies

A head joins a body at its neck seam. `body.import` builds a body pack (positions, triangles, UVs, the neck ring with a
seam parameter per ring vertex, and its levels of detail with the neck band kept fine: in makehuman mode the body is
refined by Catmull-Clark, `subdivide` 2 by default, and `fine_lods` gives one vertex count per head level, finest first,
800 the recommended floor; without refinement, two coarser LODs whose collar keeps every ring vertex):

```
gazeforge call body.import --input '{"mode":"makehuman","obj":"base.obj","dense":"data/dense","out":"bodies/makehuman",
  "targets":"<makehuman targets>","macro":"<macro.json>","sliders":{...}}'
gazeforge call body.import --input '{"mode":"mesh","obj":"body.obj","dense":"data/dense","out":"bodies/other",
  "up":"y","unit_m":1.0,"cut_z_m":1.31}'
```

- **makehuman**: the MakeHuman base mesh (its `body` group). The dense head is the subdivided MakeHuman head, so the
  correspondence is found by topology: the dense base's subdivision patches give the head cage, and the cage embeds in
  the body's quads in exactly one orientation-preserving way. The neck ring is the cage boundary, vertex by vertex; no
  position matching. Optional macro sliders shape the body with the MakeHuman macro targets.
- **mesh**: any body. Its topmost open boundary loop is the neck (or `cut_z_m` removes every face above a plane and the
  cut becomes the loop); `align` is `translate` (default), `similarity` or `none`; ring parameters come from arc length
  with the best start offset, then each ring vertex's closest seam point nearby.

`character.stitch` (LOD0, unplaced head, for previews and the designer's Body mesh and neck seam panel) and `export-glb --body PACK` (every
LOD, placed head) join them: the body's ring vertices are replaced by copies of the head's seam vertices, and every body
triangle on the ring becomes a fan over the seam points between its two ring corners, so the seam has no cracks or
T-junctions by construction. The body is then bent onto the head over a band. Controls: `blend_mm` (band width, default
60), `neck_offset_mm`, `head_scale` (about the seam centre), `body_scale` (about the ring centre), `smooth` (Laplacian
passes over the band) and `tangent` (0..1, how far the first body row turns to continue the head surface; default 0.5);
on export they are `--body-blend-mm`, `--body-neck-offset-mm`, `--head-scale`, `--body-scale`, `--body-smooth`,
`--body-tangent`. `character.stitch` takes a spec file, a spec object or the designer's character; with `return_mesh` it
also returns the head positions it stitched to (`head_scale` applied, finest-level order).

**A body shaped by the macros.** A character spec can carry `body`: a body pack and its targets in the store, regional
weights and the stitch controls. Put a makehuman-mode pack into the store with `body.import` (`store`); it records each
vertex's `base.obj` index and the macro sliders it was shaped at. `body.targets` then imports MakeHuman targets onto it
(the macro and breast families by default). With `body` in the spec, the macro sliders (gender, age, muscle, weight,
height, proportions, ethnicity, cup size, firmness) shape the body live, in the designer, the studio and `export-glb`,
with the same target weights as the head. The head follows the body: it is built in its canonical frame (the macros'
similarity stripped, its neck shape kept down to the seam) and the whole character is mapped to the world by that
similarity, as one root node (`Character`) in the glb - so height, age and gender change the head's size as MakeHuman
does, and the figure stands on the floor: the whole character is shifted so the body's lowest point stays where the base
body's is, whatever the macros, regional targets and compounds do to the feet. Measured: a body shaped live equals a fresh
MakeHuman import at the same sliders to 0.0002 mm (before that shift); heights match MakeHuman's own figure within 0.4 % (1.612 / 0.991 / 2.425 m against 1.613 / 0.993 /
2.433 m for a base, a child and a tall muscular man); a spec without a body exports exactly as before.

Beyond the macros, `body.weights` sets MakeHuman's regional targets (arms, legs, torso, hips, stomach, buttocks, pelvis,
hands, feet: `body.sliders` lists them as decrease / increase pairs) and `body.compounds` sets compound parameters, each a
fixed linear mix of regional targets from -1 to +1: leg and arm length, shoulder and hip width, torso length, waist,
chest, athletic, curvy, belly, hand and foot size, arm and leg muscle. A target the head's catalog also has drives both
sides, whichever slider sets it, so the neck stays matched.

**A rig on the body.** `export-glb --body-rig game_engine` takes one of MakeHuman's standard rigs with its weights,
bundled in the binary (CC0, see THIRD_PARTY.md): `game_engine`, `game_engine_with_breast`, `default`, `mixamo`, `mixamo_unity`,
`cmu_mb` or `openpose`; a rig file of the same format works too, with its weights file as `--body-weights`. It skins
the whole character: the joints are evaluated on this body as MakeHuman places them (the mean of a helper cube, a vertex or a
mean of vertices of the base mesh), so they follow the macros, regional sliders and compounds; the body takes
MakeHuman's weights per vertex, the head the bilinear mix of the weights of the head cage's corners around each vertex,
and the seam vertices of both meshes share theirs, so the neck stays closed in any pose; the eyes ride the head bone.
Each vertex keeps up to 8 joints (`JOINTS_1` / `WEIGHTS_1` carry the second four; Godot 4.7 imports all 8);
`--body-influences 4` writes one set for engines that read only four, at a cost: MakeHuman's `default` weights name
more than four bones on 926 shoulder vertices (up to 33 percent of a vertex's weight), and with four its shoulders tear
when the arms go over the head.
`body.joints` returns the joints alone. Bodies need their helper vertices: import them (`body.import`, `body.targets`)
with this version. Measured: every joint equals an independent evaluation of MakeHuman's rule to 0.001 mm on all
eight standard rigs; in Godot 4.7 the rest pose reproduces to 0.07 mm and the seam stays shut (gap 0) with the spine,
neck and head rotated. **Humanoid maps:** every preset but `openpose` (a joint set) comes with a humanoid map, written
into the glb as `GAZEFORGE_humanoid` ([contract](extensions/GAZEFORGE_humanoid/README.md)): Godot's humanoid profile
names and Unity's to the preset's bones. The Godot addon `clients/godot-addon/addons/gazeforge_humanoid` attaches the
map to the skeleton on import and ships a ready retarget bone map per preset; through Godot's own retargeter the bones
take the humanoid names and an animation made on them plays (tested on `mixamo` and `default`: turning `LeftUpperArm`
moves the left hand 36 cm and the right hand not at all); the `gazeforge` addon (Wearables, below) sets that bone map
on import by itself and plays whole animation clips through it. **Head joints follow the head:** the joints under the head
bone (jaw, eyes, the `default` preset's face bones) move with the head's own sliders, head scale and sculpt on export -
each by the displacement of the head surface around it, from the head the body targets would give to the head as
exported. Measured with `--body-rig default` on a character whose eyes were moved by head sliders and whose head was
scaled 1.1: the eye joints sat 27 mm from the eyeball centres before and 5.3-5.6 mm after (3 mm is MakeHuman's own
offset on an unchanged head); the neck seam stays shut under a pose; `body.joints` reports the same joints. When the rig has eye bones (`default`, `mixamo_unity`) and the character has eyeballs, each eye joint sits at its eyeball's centre and carries it, so turning the eye bone turns the eye (0.5 mm from the eye mesh's box centre; on rigs without eye bones the eyes ride the head).
**Face rig on the body:** `--rig head|face|face2` together with `--body-rig` writes one skeleton: the body's bones
first, then the face joints under the body's head bone; the preset's own jaw and eyes become the face rig's (where it
has them), and its other face bones (the `default` preset's tongue, lips and so on) are left out, their weights folded
into their nearest kept ancestor. Each head vertex's share on the head, jaw and eye bones is re-split by the face rig's
weights; its neck and spine shares stay the body's, so the neck seam stays shut under any body pose and any face
animation (measured gap 0 on `default` and `game_engine` with four face shapes and a spine, neck and head pose). Against
a head-only face rig of the same character the face moves within 0.03 mm (brow), 0.2 mm (smile, blink) and 4.4 mm
(jaw open: under the chin, where MakeHuman gives the neck a quarter of the weight, the skin follows the jaw that much
less). In Godot 4.7 every face animation track lands on a bone of the one skeleton, the jaw opens 23.7 degrees and a
neck turn carries it; the humanoid maps still apply.

**Genitals.** Bodies are exported naked. `body.genitals: "male"` adds MakeHuman's genital patch as its own mesh per LOD
(`Genitals_LODn`), shaped by the macros and the genital sliders (penis length and girth, testicle size), its rim set
just inside the body surface, and skinned with the body when a rig is asked. There is no female option yet: MakeHuman
ships no female genital geometry (only a texture mask of the region), so one would have to be authored; the field takes
a kind, so a contributed asset can be added as `"female"` without changing existing specs.

In the glb the body is its own mesh per LOD (`Body_LODn` beside `Head_LODn`): the head carries the morphs and its own UV
layout, the body has none of the morphs and the body's UVs, so they need separate materials anyway. The seam vertices
of both meshes share position, normal (the two sides' average) and skin weights (1.0 on the neck joint), so they stay
closed in every pose. Gates, per LOD, fail the export: seam gap (< 1e-5 m for makehuman packs, < 1e-4 m for mesh packs),
open, non-manifold or mis-oriented seam edges, the angle between the head and body triangles on each seam edge (<= 40
deg), flipped or folded triangles in the band, and head or body vertices behind the other surface near the neck. The
`plant` input of `character.stitch` (`gap`, `crack`, `crease`, `flip`, `penetrate`) puts a defect in on purpose; each
makes the gates fail.

#### Wearables

Clothes, shoes, hats, hair, beards and rigid items live in the store as wearables, and a spec wears them:

```
gazeforge wearable import --store DIR --mhclo A.mhclo,B.mhclo
gazeforge wearable bind   --store DIR --spec FILE --obj GARMENT.obj|.glb --base BASE_OBJ [--name N] [--diffuse PNG]
gazeforge wearable attach --store DIR --spec FILE --obj SOLID.obj|.glb --bone NAME [--rig game_engine] [--scale none|bone]
gazeforge wearable make   --store DIR --spec FILE --base BASE_OBJ --kind headscarf|shawl|apron|strap [--name N] [--colour #rrggbb]
```

```json
"body": {"wearables": [{"asset": "sha256:...", "hide_body": true, "layer": 2}, {"asset": "sha256:...", "physics": "springbone"}]}
```

- **MakeHuman clothes** (`wearable import`, the "Import a garment" task): a `.mhclo` file with its mesh, material and
  textures, content-addressed. Its binding (each vertex as a point on three base-mesh vertices plus an offset) fits it
  to any shaped character, head items on the head and the rest on the body, through every macro, slider and compound.
- **Any garment** (`wearable bind`, the "Fit a garment made on a character" task): an OBJ or glb modelled over one of
  your exported characters; each vertex is bound to the nearest point of that character's body and head, and the body
  it covers is listed, so from then on it behaves like MakeHuman clothes.
- **Rigid items** (`wearable attach`, the "Attach a solid to a bone" task): a sword or a helmet kept in one bone's
  frame, placed on any character at its modelled size (or scaled with the bone), weighted wholly to that bone.
- **Garments made on the character** (`wearable make`, registry `wearable.make`): garments the libraries lack, shaped
  from the character's own body, head, face landmarks and rig joints, then stored and bound like `wearable bind`, so
  any body can wear them. The body may be a child's, a thin adult's or a heavy elder's: every placement follows that
  body, not fixed sizes.
  - `--kind headscarf`: a cap over the skull from the hairline (`--front-mm 10` lowers the front edge onto the
    forehead) to the nape, over the ears or behind them (`--ears over|behind`). It is tied under the chin (`--tie chin`:
    straps along the jaw to a knot, two short ends, and the point hanging down the back) or at the nape (`--tie nape`:
    a knot and two tails). `--tail 1` hangs the point or the tails down to half way between the rig's `neck_01` and
    `spine_03` joints, about the shoulder blades. The default ease is 8 mm, room for a hair cap. The scarf moves with
    the head: the cap and a nape knot follow the head bone, the straps run from the head at the jaw to a chin knot
    shared by head and neck, and the point, tails and hanging ends hand over to the body towards their tips, so
    turning the head keeps the pieces together.
  - `--kind shawl`: a triangle folded round the neck, over the shoulders and upper arms, with the back point at
    mid-back (`--back 1`). Its front ends are knotted at the chest with two ends hanging towards the waist
    (`--knot knot`, `--front 1`) or crossed over each other (`--knot cross`). Knitted, 10 mm ease. Wear it over other
    clothes with a higher `layer` (it carries `z_depth` 70; MakeHuman's suits are 50), and it is pushed out over them.
  - `--kind apron`: a panel hung from the natural waist to the knee (`--length 1`), hip to hip (`--width 1`),
    widening towards the hem (`--flare-deg 6`). The panel is laid round the body, so the flare wraps the hips and legs
    and the hem stands off them like a cone. A band runs round the waist and is knotted at the back with two ties, and
    `--bib on` adds a bib held by a neck strap.
  - `--kind strap`: a bag strap or a belt, `--width-mm 30` wide (10-80). `--route left` runs over the left shoulder,
    across the chest to the right hip and up the back; `right` mirrors it; `both` crosses the two over the chest, the
    second one layer above the first; `belt` goes round the waist half way between the rig's `pelvis` and `spine_01`.
    `--hip` sets where a shoulder strap meets the far hip, as a share of the way from `spine_01` down to `pelvis`
    (default 1, 0.5-1.6). The band is pulled taut over the body through its key points (the shoulder 75 % of the way
    from the clavicle to the upper arm, the chest and back half way down, the hip), 5 mm off it; twill, `z_depth` 80, so
    it is worn over the other clothes. The report lists the key points it placed. Crossed straps on a child's body
    (age 0.17, weight 0.25): 870 vertices, all quads, texel density 1.00-1.01 of the intended over the middle 90 % of
    the area.
  - Common options: `--ease-mm` (distance from the body), `--spacing-mm` (edge length, which sets the vertex count),
    `--colour`, `--tile-mm` (the cloth one texture repeat covers) and `--out-obj` (the mesh as made).

  In both clients, **Make a garment…** in the Body shape, clothes and hair panel's wearables section takes the kind and
  its main options, runs the command as a job with its progress, and wears the result: one undo step (the garment
  stays in the store). The task list has the same command as "Make a garment on the character".

  The cloth is quads only, at a game density. Its UVs are in metres divided by the tile size, so the generated fabric
  texture (a printed cotton, a knit or a twill, with a normal map) tiles at the same scale everywhere. The glb, the
  `wearable.texture` look and both clients' previews sample it with repeat wrapping; a fabric laid on a made garment
  with a material override is baked a whole number of times per tile (the nearest to the asked repeats), so it
  still tiles. The wearable's manifest records `fabric` (tile size, UV units per metre, the spread of texel density
  and the parameters) and the headscarf's `follow` shares. Every face is drawn on both sides. The body under the
  cloth is hidden where the cloth lies within 3-4 cm of it.

  How the cloth is placed: the headscarf's cap is a quad disk, cast from the head's centre onto the head and smoothed
  at its ease; its edge runs through anchors found by rays from outside the head, retried a few millimetres up and
  down and mirrored from the other side when one misses or lands far from its mirror. The shawl hangs like a string in
  vertical planes over the shoulders, then straight down; the apron hangs the same way in planes through the waist's
  centre. The bib and straps lie taut, and the knots are small quad ellipsoids. After smoothing, every vertex is kept at
  its ease, faces that dip into the body are lifted, and any vertex nearer the body than 2 mm is pushed out. A garment
  with a vertex more than 1 mm inside the body at rest (by the nearest surface and by ray parity) is refused, not
  stored. This is a rule-based drape, not a simulation, so the only folds are the ones the knots and ends make.

  Measured on four bodies (a child, age 0.2; a thin woman, weight 0.05; a heavy man, weight 1; a heavy elder woman,
  age 0.85, weight 0.8, height 0.3): eleven garments, two aprons flared 25 degrees, and the elder's headscarf worn by
  the other three through its binding.
  - Cloth: all quads; 2,101-2,506 vertices per headscarf, 1,421-1,682 per shawl, 720-1,249 per apron. Triangles per
    level of detail (LOD0-5): the elder's headscarf 4,158 / 1,988 / 930 / 414 / 179 / 84, her shawl 3,144 / 1,548 /
    720 / 317 / 138 / 64, the heavy man's apron with a bib 2,060 / 910 / 391 / 165 / 72 / 34.
  - Inside the body, in the exported, skinned glb (a vertex more than 1 mm inside by the nearest surface and by ray
    parity): 0 on every level, at rest, with the head turned 40 degrees, with both arms 30 degrees down and with both.
  - Texel density: the middle 90 % of the area lies within 0.70-1.18 of the intended density on a headscarf, 0.47-1.29
    on a shawl (the cloth that bridges an A-pose arm and the chest stretches) and 0.95-1.05 on an apron.
  - Time: a garment takes 5-17 s, mostly loading the character and binding.

  Not done yet:
  - Skinned cloth does not collide. Counting the body vertices that come out through the cloth in twelve test poses
    (within 3 cm of it, on its outside): with the arms raised, which in this rig swings them down and in front of the
    body, 136-258 on the aprons and 18-65 on two of the four shawls, up to 30 mm; a 25-degree apron also takes 88 when
    the legs spread. Part of the apron count is the hands in front of the cloth, which the count cannot tell from skin
    through it.
  - Headscarves: at rest, 24 head vertices on the heavy man's scarf and, through the binding, 99 on the child and 18
    on the thin woman wearing the elder's, up to 30 mm; with the neck bent forward, 3 head vertices under the thin
    woman's scarf. The heavy man's are on the forehead 2-3 cm above the cap's front edge, the child's 2-3 cm above the
    chin knot and the thin woman's just under the front edge; whether they are skin through the cloth or a misreading
    of the count is not proven (the at-rest counts were the same before the scarf followed the head: 24, and 72 and 17
    on the earlier make of the elder's scarf). A head nodded with the head bone alone can bring the cap's back edge to
    the nape; not measured.

When worn, each item is pushed out of the body (opaque items), layered over the items under it (by its `layer`, or
MakeHuman's `z_depth` when it has none: lower is closer to the skin; on equal depths the item listed later in the spec
is outer), and the body it covers is left out unless
`hide_body` is false. Near its open edges (`opening_m`, default 6 cm, 0 off) an opaque item fitted to the body takes
on the skin weights of the body beyond them, so a cuff follows a bent hand and a collar a turned head. `export-glb` writes every item textured (colour,
normal, occlusion packed into the metallic-roughness texture; alpha cards as a mask) on every level of detail, decimated
to the body's ratio (hair and beard cards kept whole, and thinned more gently on LOD1-3: `coarse_power`; at LOD4-5 the
head gets the hair's colour painted where it covers the scalp: `scalp_cap`), and skinned with the body rig. The Body shape, clothes and hair panel (studio and
browser) wears, hides, takes off, orders and sets the openings, coarse detail, far-level paint and physics of each item,
with undo; the stitch preview draws them with their textures in the lit modes (hair cards cut out by their alpha).

**Inflate: an item larger or smaller than the body it fits.** A binding makes an item follow its body exactly, so a
wider head makes a helmet exactly that much wider and no more. `inflate_mm` on a worn item (-20 to 40, default 0) moves
it away from the body (negative: toward it) before the push-out and the layering:

```json
"body": {"wearables": [{"asset": "sha256:...", "inflate_mm": 12}]}
```

- Each vertex moves along the skin's outward normal at its nearest skin vertex, averaged over the item's vertices
  within twice the amount (at least 15 mm), so the move varies smoothly in space: the two sides of a brim, a strap or a
  fold move together and keep their thickness, and a closed shell such as a helmet moves out as a whole. Moving each
  vertex along the item's own normal instead would thicken a brim by twice the amount and turn it inside out at a
  negative amount (the unit test counts the faces it flips).
- It composes with the rest of the fitting: an opaque item pulled into the body is pushed back out of it like any
  other, and the layering still pushes the items over it out over it. Eyebrows and eyelashes lift off the skin (or
  sink into it) on every level of detail and in every face shape; teeth and the tongue take none. Cloth pins,
  spring-bone roots, strand roots and the far-level scalp paint are found as if the item were not inflated.
- `export-glb` reports each inflated item's move (`body.wearables.items[].inflated`: the amount, the smoothing radius,
  how far each vertex's distance from the skin changed and the faces the move flipped). The stitch preview and
  `wearable fit --inflate MM[,MM...]` apply it the same way, and both clients' worn-item rows have an Inflate (mm) box,
  with undo. A spec without `inflate_mm` exports the same bytes as before.
- MEASURED_PLACEHOLDER

**Face parts: eyebrows, eyelashes, teeth and a tongue.** Four wearable categories (`eyebrows`, `eyelashes`, `teeth`,
`tongue`) are worn as parts of the face rather than as clothes. MakeHuman's CC0 system assets carry all four (12 card
eyebrows, 4 card eyelash sets, `teeth_base` and `tongue01`), and community packs add strand-built ones (for example
Mindfront's CC0 eyebrows and eyelashes); import them like any MakeHuman clothes and wear them in `body.wearables`. An
item takes its part from its category (`wearable.list` reports it as `face_part`), or from its MakeHuman folder and name
when a store kept the generic `facial_hair` or `other` for it before these categories existed.

- **On the skin, not pushed out of it.** A face part skips the push-out and the layering that clothes go through: on a
  strand item those tore every hair apart (each vertex pushed 2 mm along the nearest skin normal, half of a hair's
  ring skipped as facing inward). Eyebrows are moved by the gap between their bound point on the MakeHuman cage and the
  exported head surface (the dense detail the cage does not carry), then kept clear of it: a card 0.2 mm above the
  skin, a strand item whole hairs at a time with each root at most 0.5 mm under the skin. Eyelashes stay on the lid
  vertices they are bound to. An item bound to MakeHuman's helper geometry (the system eyelashes are pinned to the
  helper lash strips) is first bound again to the nearest head cage triangle, on the head shaped like the body, so it
  follows this character's own lids, a rebuilt eye region and the face shapes. With a seated eye rig the eyelashes also
  ride the lid skin's own clearing (each lash vertex moves as the nearest outer-skin vertices moved when the lids were
  pushed off the eyes, the eyes' interior left out, so the part of a card tucked into the lid follows the lid margin),
  and a vertex still inside an eye goes out along the eye's radius: halfway between the eye and the skin where a lid
  covers it on that ray (closed or lowered lids), else to half the lid clearance. In every exported state; the export
  reports it per lash item as `on_lids`.
- **Coloured from the character.** An eyebrow's or eyelash's `material.tint` is its colour: it replaces the texture's
  colour and keeps its alpha (the system cards are near black, so a multiply would do nothing). Without a tint the
  colour is the character's hair: the groom's colour, else the worn hair cards' (their alpha-weighted mean), else the
  skin look's hair colour, else dark brown; eyelashes take 0.45 of it. In both clients the item's Colour section shows
  the colour in use and From the hair returns to it; each change is one undo step.
- **Following the face.** With `--morphs`, every head morph target is written on the face parts under the same name:
  eyebrows and eyelashes by their binding evaluated on the head moved by that shape (eyebrows set on that shape's head
  surface again), the lower teeth and the tongue by the jaw joint's pose that the face rig fits for that shape
  (`--rig face` or `face2`; without a face rig the mouth gets zero targets). Deltas under 0.05 mm are dropped. Skinned,
  eyebrows and eyelashes take the head's own weights at their bound points (the face rig's lid and brow joints), the
  upper teeth the head bone and the lower teeth and the tongue the jaw.
- **Teeth and a tongue in the mouth.** They sit on MakeHuman's helper geometry, shaped like the body, then each rigid
  group (upper teeth; lower teeth with the tongue) takes the rigid motion that best follows how this character's head
  moved away from that shape around it (the head fit the rig's joints follow). The head base has a mouth cavity; a
  group that still lies in its wall (a child's mouth is smaller than MakeHuman's teeth) is shrunk toward its front
  teeth, 1 % at a time down to 80 %, until at most 0.5 % of its vertices are more than 0.5 mm inside the tissue.
- **Levels of detail.** Cards are thinned whole, as hair cards are. A strand item (many small parts) keeps whole hairs
  on its coarser levels, never a decimated hair.
- **Painted brows.** Photo projection removes the photos' brows by default (`skin.project` `brows: remove`). When a
  character wears eyebrows over a skin that still has its own, `export-glb` reports it under `skin.worn_eyebrows`: the
  skin's luminance under the worn eyebrows against the forehead above them, `painted_brows_doubled` when under 0.75.

Cards or strands for a game: a strand hair is a three-sided tube about 0.05 mm across (the median across-hair edge of
Mindfront's eyebrows 03 is 0.047 mm, of its eyelashes 03 0.059 mm), under a quarter of a pixel even with the face
filling a 1080p screen, so strands alias to speckle at every game distance, while an alpha card is mip-mapped. Per level
of detail (LOD0-5) the system card eyebrows keep 124 / 88 / 62 / 44 / 32 / 32 vertices and the card eyelashes 250 / 177 /
125 / 88 / 32 / 32; the strand eyebrows 14,544 / 10,284 / 7,272 / 5,136 / 900 / 480 and the strand eyelashes 12,528 /
8,856 / 6,264 / 4,428 / 780 / 408. So the cards are the game path, and the strand items are for close renders.

**Colours and fabrics.** Everyone wearing one garment need not wear the same print: a worn item takes a material
override.

```
gazeforge fabric make --store DIR --kind denim --colour 0.03,0.06,0.16 [--colour2 R,G,B] [--pattern none|stripes|checks|plaid|camo]
                      [--pattern-mm 10] [--patches 0|2-12] [--wear 0-1] [--dirt 0-1] [--seed 1] [--size 512] [--tile-mm 100]
                      [--thread-mm MM] [--name N] [--out DIR]
```

```json
"wearables": [{"asset": "sha256:...", "material": {"tint": [0.55, 0.3, 0.15], "roughness": 0.4,
               "fabric": {"asset": "sha256:...", "scale": 12.5, "mode": "multiply"}}}]
```

- **Fabrics** are made in code (no image model, so they can ship with your game): plain weave, twill, denim (a 3/1
  twill whose weft is the second colour), knit (stockinette), felt (coarse wool), linen (with slubs), canvas (basket
  weave) and leather (pebbled grain); stripes along the warp, gingham checks, a plaid sett or camouflage (blotches of the
  colour, the second colour, a darker second colour and dark flecks, about 44 / 28 / 20 / 8 % of the cloth whatever the
  seed, printed across the weave; `--pattern-mm` is the blotch size); a patchwork of a few
  related tones joined by stitched seams; wear (fading, pale thread tops) and dirt. Each is a seamless tile with a
  tangent-space normal map and a real size (`--tile-mm`, default 100 mm: 10 repeats per metre); threads, bands and
  patches round to whole repeats per tile, and the same parameters and seed give the same fabric. It is stored
  content-addressed and returned as a reference; `fabric.list` lists a store's fabrics. Colours are linear RGB.
- **The override**: `tint` multiplies the item's colour (linear RGB, 0 to 4); `fabric` lays a fabric on it, either
  `replace` (the default: the fabric takes the place of the item's colour texture, keeping its alpha) or `multiply`
  (laid over it, keeping the texture's shading and print); `scale` sets repeats per metre (default the fabric's own);
  `roughness` 0 to 1 (default 0.85).
- **Real size.** Each wearable's UV density (UV units per metre on the modelled garment: MakeHuman clothes in
  decimetres, bound garments in metres, rigid items by their bone length) is kept in its manifest (measured on load
  for wearables imported before), and the fabric repeats `scale / density` times per UV unit, per UV island, so a
  thread keeps its size across islands. The fabric is sized on the modelled garment and stretches with it when the
  garment is fitted to a larger or smaller body, like the garment's own print.
- **Export** bakes the override into the item's base colour texture (the fabric sampled from its mip chain at each
  texel's footprint, so threads finer than a texel average into their colour rather than shimmer) and joins the
  fabric's normal to the item's own (whiteout blend); `--wear-texture-max` (default 2048) caps the size. One texture
  serves every level of detail: they share the UV layout and engines mip-map it. glTF has one base colour texture
  per material, and multiplying a tiled fabric over a garment texture needs a second texture and a shader, so the
  result is baked rather than left to `KHR_texture_transform`. The export report gives per item the islands, the
  repeats per UV unit and `texels_per_thread` (under 2: the threads are finer than the texture holds). A garment
  without UVs takes one colour: the fabric's (or its texture's) mean times the tint.
- **In the clients**, each worn item in the Body shape, clothes and hair panel has a Colour and fabric section: tint,
  fabric (from the store), fabric mode, repeats per metre and roughness, and Make a fabric… (a small form with the
  fabric parameters that makes one, puts it in the store and lays it on the item). Every change is an undo step;
  making a fabric writes to the store, which undo does not take back; choosing another fabric keeps the mode and
  repeats. Both clients draw the item with `wearable.texture`, the export's bake at a preview size (1024), from the
  designer's store (where the panel makes and lists fabrics); a look that cannot be made, such as a fabric that is not
  in the store, is named on the item's row and under the stitch status, and is tried again when the character changes.
- **Hair**: a hair item's tint or fabric also colours its far-level scalp paint and the strands traced from its cards
  (the `--strands` file and the stitch preview's ribbons).

Measured on a character wearing MakeHuman's casual suit (denim, replace), shoes (tint and roughness) and fedora (felt,
multiply, tint): the clients' textures are the export's (0 levels apart at 2048; 2.2 levels on average at the 1024
preview), and a Blender render of the glb shows the same weave, seams and fading as the clients; the 10 mm repeat of
5 mm stripes (a dark and a light band) measures 10.8 mm on the suit and 10.4 mm on the hat as fitted to that
character; the three overrides added about 2.8 s (bake and PNG encoding) and 15 MB (mostly the fabric normal maps) to a 13.6 s, 21 MB export. Limits: one density per
UV island (a stretched layout stretches the fabric with it, about 1.2 times on these garments); the fabric's grain
follows each island's UV axes; fine weaves (1 mm threads) are not resolved on a body-sized garment at 2048 and show
as their mean colour.

**Physics** (`physics`, needs `--body-rig`): `cloth` writes a `_PIN` weight per vertex (1 where the item lies on the
body, 0 where it hangs free); `springbone` builds chains of extra joints from the item's own mesh, rooted where it rests
on its anchor bone (the head for hair), and skins the item along them. Both come with capsule colliders measured on the
character, under the root glTF extension `GAZEFORGE_physics` ([contract](extensions/GAZEFORGE_physics/README.md)), for
an engine's own solver. Measured: MakeHuman's ponytail becomes one chain that bends as one piece, its long hair five
strands that bend as a sheet. **Godot:** the addon `clients/godot-addon/addons/gazeforge_physics` reads both, on editor
import and at run time: the chains become a `SpringBoneSimulator3D` with the colliders as capsules, and a cloth item a
`SoftBody3D` whose pinned vertices follow the skin and whose free cloth collides with the body's capsules. Measured in
Godot 4.7.2: turning the head 60 degrees, the long hair swings up to 47 cm and stays out of the body (0 mm into it with
the capsules, up to 69 mm without); a test cape's pinned collar stays on the skin to 0.05 mm and, with the spine bent 35
degrees either way, its free cloth stays out of the body (0 mm, up to 78 mm without the capsules). In a `.vrm` the
chains are written as `VRMC_springBone` (below).

**A whole character in Godot.** The addon [`clients/godot-addon/addons/gazeforge`](clients/godot-addon/addons/gazeforge/README.md)
(with the humanoid, physics and skin folders beside it; enable only "GazeForge") makes "drop the glb in" work for a
complete character: before the first import it sets the file's import options (Godot's generated mesh LODs off; the
rig preset's bone map with Godot's rest fixer, fix silhouette on, so the A-pose rest becomes the T-pose humanoid
libraries are made on); on import the bones take Godot's humanoid names, spring bones and cloth are built on the
renamed bones, and every level of every part gets its distance band, so exactly one draws. An autoload does the same
for characters a game loads at run time, with the addon's port of Godot's rest fixer. Measured in Godot 4.7.2 on a
dressed character (suit, cloth cape, spring-bone hair, `game_engine` rig, six levels), on the editor import and at run
time alike: one level per part at every camera distance, switching at 5.8, 14.5, 36.3, 90.6 and 226.6 m; every capsule
on its renamed bone within 0.085 mm; the hair and the cape 0 mm into the body (66 and 84 mm without the capsules); the
run-time rest equal to the editor's to 0.00 mm; and Quaternius' Universal Animation Library (46 clips, T-pose rig)
played through Godot's retargeting puts hands and feet in the clip's directions within 1.6 degrees on average (7.1 at
worst; 36 without the rest fix).

**Strand hair.** `export-glb --strands HAIR.usda` also writes the hair the character wears as strands: a USD text file
of `BasisCurves` in the same frame as the glb, for Blender and other tools that take curves (no game engine reads
strands from glTF, so the glb keeps the cards). The strands are traced from the hair cards themselves: on each card,
columns of its colour texture are followed along the card wherever the texture is opaque, so the strands lie where the
hair is painted, coloured like it, and rooted at the end that reaches the scalp over the card. `--strands-count`
(20000), `--strands-points` (16 per strand), `--strands-seed`. Checked with Blender 5.2's own USD importer: every
strand and point it reads is the one written, every point lies on the glb's cards (worst 0.37 mm), and renders beside
the cards match them in shape and colour. Limits: they are the cards' strands, layered like the cards (a layer's edge
can show as a ledge where the card would fade out); where cards fan out wide over the crown, 20000 strands cover it
more thinly than the painted cards (about 100000 come close); widths are fixed (0.08 mm at the root to 0.02 mm).
In both Body shape, clothes and hair panels a hair item has a **Strands** switch (undoable like every edit): the stitch preview then draws it as 4000 strands (ribbons 1.2 mm wide, in its average hair colour) in place of its cards, and `--strands` traces the items it is on (every hair when it is on for none). Hair can also be grown from scratch: `--groom GROOM.json` (format
`gazeforge.groom/1`: strands, length, part left / right / centre / none, droop, curl, clumps, frizz, colour, seed) grows
strands on the scalp of the character exported - roots sampled over the head's scalp region, so the same groom fits
every head - combed away from the part, kept outside the head and body and off the face, and writes them into the
`--strands` file. A groom can also have shorter sides with a fade (`sides_m`, `fade_m`), a top combed back, forward
or up into a quiff (`direction`, `lift`), a ponytail (`tie` low or high), a straight or curtain fringe (`fringe`,
`fringe_m`), face-framing layers (`frame_m`), a hairline set by the face's proportions (`forehead`), and ombre and
highlights (`tip_colour`, `highlights`, `highlight_colour`); fourteen ready styles (short, bob, long, wavy, curly,
ponytail, buzz cut, crop, undercut, quiff, slick back, bob with bangs, curtain bangs, long layers) set the cut in
one step. A character can keep its groom (`body.groom` in the spec): both Body shape, clothes and hair panels have a **Grown
hair** section to turn it on and set it, the stitch preview draws it, and an export with `--strands` grows it.
A groom becomes game hair with `groom cards --store DIR --spec FILE --base BASE_OBJ [--groom GROOM.json]
[--cards 600] [--atlas 1024]` (or the "Make game hair cards from a groom" task): its strands are grouped by shape,
each group becomes a card along its mean strand, a strand texture is painted in the groom's colours (root to tip,
with highlight columns for highlighted locks), and the cards are
stored as a double-sided hair wearable bound to the character like any garment - wear it like MakeHuman hair, on
every level of detail (the far levels get fewer, wider cards made from the same strands), with spring-bone
physics if you like.

**Baked physics.** For engines with no spring solver, `export-glb --bake sway` (or `wearable bake --glb IN --out OUT
--bake CLIP` on a file already exported, or the "Bake hair and cloth physics into a glb" task) simulates the spring chains offline
and writes an animation `CLIP_baked`: `--bake-format bones` (the default) as rotation keys for the chain joints beside
the clip's own channels, `--bake-format vertex` as one morph target per frame over a skin without the chain joints.
`sway` is built in (four seconds of head turns, a torso lean and a sideways sway with a bob, on the bones the chains hang
from); any animation already in the file can drive it instead. `--bake-fps` sets the key rate (30). The solver is VRM's
spring bone against the body's capsules, and every export now fits each chain's capsules to its modelled rest (a
capsule the chain starts inside is shrunk for that chain only), so the hair keeps its shape until something moves it.
Measured: Godot's own `SpringBoneSimulator3D` given the same file settles every chain tip exactly where the bake does
with the capsules off, and with them on within 0.03 mm on MakeHuman's ponytail and 0.4-1.6 mm on its long hair (where
the hair rests on the back); three.js plays the bones bake and the vertex bake to the same vertex positions within 0.0001 mm at
every key (10,148 vertices, the hair moving up to 15 cm); the vertex form adds about 30 MB for 121 frames on six levels.

**VRM.** `export-glb --format vrm --vrm-author NAME` (with `--body-rig` and a preset that has a humanoid map) writes a
VRM 1.0 avatar: the finest level of every mesh, re-posed to a T-pose (upper arms, forearms and hands level along X in
the world; the rest of the body as exported) through its own skinning, the joints moved with it so the rest stays the
bind; `VRMC_vrm` carries the meta (`--vrm-name`, `--vrm-license`, default the VRM Public License 1.0; the usage
permissions stay VRM's restrictive defaults), the humanoid bones from the preset's humanoid map, and expression presets
(`blink`, `blinkLeft`, `blinkRight`, `aa`, `happy`, `sad`, `angry`, `surprised`) bound to the face morphs it finds.
Checked with a reader that is not ours (three.js with `@pixiv/three-vrm` in a browser): both test avatars load as
VRM 1.0 with every required bone, the arms lie level within 0.00001 degrees after the scene's own transforms, and
setting `aa` opens the mouth. Spring-bone hair is written as `VRMC_springBone`: the body's capsules moved into the
T-pose with the arms, each chain's capsules fitted to its rest, one spring per chain with the file's spring defaults.
The `.vrm` has scale 1 everywhere (the character's size is folded into the meshes, joints, morphs and animation keys),
because VRM readers disagree on whether collider radii follow node scale (three-vrm's do not). three-vrm runs the
springs: with nothing to touch its hair tips settle where GazeForge's own solver puts them to 0.001 mm, with the
capsules within 0.2 mm, and turning the head 60 degrees the capsules keep the hair to under a quarter of the depth it
reaches without them; the folded avatar is the same in the world to 0.0001 mm, morphs included. Not carried: the
coarser levels, cloth. three.js reads four joints per vertex; with `--body-influences 8` it renormalises the first four.

#### Body pose

A pose file (`gazeforge-pose/1`) names bones and gives each one its glTF local rotation, and the root bone also its
local translation:

```json
{"format": "gazeforge-pose/1", "bones": {"lowerarm_l": {"q_local": [0.34, 0.0, 0.0, 0.94]}, "pelvis": {"q_local": [0, 0, 0, 1], "t_local": [0, 0.92, 0.05]}}}
```

A bone the file does not name keeps its rest rotation. `character` (with `glb_sha256`) is optional and records the
glb the pose was made on.

```
gazeforge pose-apply --character CHARACTER.glb --pose POSE.json --out POSED.glb
gazeforge pose-world --character CHARACTER.glb --pose POSE.json
```

`pose-apply` bakes the pose into the character: it skins the positions, normals and tangents with the pose, sets the
posed node rotations, and writes new inverse bind matrices, so the posed shape is the file's new bind pose. It refuses a
glb whose skinned accessors are shared with another primitive or whose bones store a matrix instead of rotation and
translation. The report counts the posed bones and moved vertices and names the primitives that carry morph targets
(their targets are not re-skinned). `pose-world` prints the posed world matrix of every named node (4x4, row-major, translation in the last column, metres).
`dress --pose POSE.json` bakes the pose into the character before the items are fitted (the dropped-joint check runs on
the character as read).

#### Body animation

A clip file (`gazeforge-anim/1`) holds keyed tracks for a skinned character. One evaluator in Rust samples it for the
CLI, the browser designer (through the wasm) and the native studio, so all three show the same pose at the same time.

```json
{"format": "gazeforge-anim/1", "name": "wave", "fps": 30, "length": 2.0,
 "tracks": [
  {"kind": "bone", "bone": "lowerarm_l", "keys": [{"t": 0, "q_local": [0, 0, 0, 1]}, {"t": 1, "q_local": [0.34, 0, 0, 0.94], "ease": "sin_in_out"}]},
  {"kind": "move", "bone": "pelvis", "keys": [{"t": 0, "t_local": [0, 0.92, 0.05]}]},
  {"kind": "reach", "chain_end": "hand_r", "keys": [{"t": 0, "target": {"bone": "head", "offset": [0, 0.08, 0.06]}, "swivel": 10}]},
  {"kind": "reach", "chain_end": "foot_l", "keep_end": true, "keys": [{"t": 0, "target": {"lock": true}}, {"t": 1.5, "target": {"lock": true}, "weight": 0}]},
  {"kind": "weight", "mesh": "Head", "target": "jawOpen", "keys": [{"t": 0, "v": 0}, {"t": 1, "v": 1}]},
  {"kind": "value", "name": "visor", "keys": [{"t": 0, "v": 0}, {"t": 2, "v": 1}]}],
 "events": [{"t": 1.0, "name": "step"}]}
```

- **Tracks.** `bone` keys a local rotation, `move` a local translation, `weight` a morph target weight of a glTF mesh
  (by mesh name), `value` a named number for the game (it goes into the export's extras). `reach` moves the two bones
  above `chain_end` so that the end reaches its target: a scene point (`{"point": [x, y, z]}`), a point on a bone
  (`{"bone": NAME, "offset": [x, y, z]}` in that bone's frame) or a lock (`{"lock": true}`: the end holds the place it
  had where the locked range started). `swivel` turns the elbow or knee about the reach line, `weight` blends the reach
  in and out, `keep_end` keeps the end bone's world rotation. A `face` track places a facial take (`gazeforge.clip/1`,
  from the facial animation commands) on the timeline at `start` seconds. `events` are named times.
- **Keys and eases.** A key's `ease` shapes the span from that key to the next: `step`, `linear` (the default),
  `sin_*`, `exp_*`, `bounce_*`, `elastic_*` (each `_in`, `_out`, `_in_out`) and `cubic` with `handles: [x1, y1, x2, y2]`.
  Rotations interpolate as quaternions.
- **Morph weights** come from a weight track first, then from the face track, then from the mesh's default.

```
gazeforge anim-sample --clip CLIP.json --t SECONDS [--out POSE.json] [--character CHARACTER.glb]
gazeforge anim-edit [--clip CLIP.json] --ops OPS.json --out CLIP.json
gazeforge anim-bake --clip CLIP.json --character CHARACTER.glb --out OUT.glb [--name NAME]
gazeforge anim-import --character CHARACTER.glb --animation NAME --out CLIP.json [--fps F] [--frames on|off]
gazeforge anim-retarget --clip CLIP.json --from CHARACTER.glb --to CHARACTER.glb --out CLIP.json
```

`anim-sample` gives the pose (a `gazeforge-pose/1` document), morph weights, face weights and values at one time; a
clip with reach tracks needs `--character` (its rig). `anim-edit` applies the same key edits the clients make (new,
key, remove, move, paste, ease, length, name, face, face_remove, event). `anim-bake` samples the clip at its fps into the character as one glTF
animation (LINEAR channels; reach and face tracks are baked into bone rotations and morph weights), with the values,
the events and the clip itself in the animation's `extras.gazeforge_anim`. `anim-import` reads a glTF animation back
into a clip: the clip a bake stored, or one key per frame. In Godot the baked animation plays in an `AnimationPlayer`
equal to the designer (joints within 0.01 mm, weights within 1e-4, measured). Godot's import drops the values and
the events; the `gazeforge` addon keeps them on the animation and its `GazeForgeAnimReader` node sends each event and
gives each value at the play position ([the addon's README](clients/godot-addon/addons/gazeforge/README.md#clip-events-and-value-tracks)).

`anim-retarget` moves a clip made on one character to another. Each bone keeps its world rotation change from its rest
pose, so two skeletons with different rest rolls give the same motion. Bones match through a humanoid map when the
skeletons have one (the rig presets' maps: `game_engine`, `mixamo`, `default`, `cmu_mb` and their variants), otherwise
by equal name. Pelvis
moves, reach offsets and scene points scale by the ratio of the leg lengths; a scene point keeps its place relative to
the space the hips move in. Tracks on bones or morph targets the other character does not have are dropped and listed
under `skipped`. A clip that records its character (`character.glb_sha256`) is refused with another `--from` file.

```
gazeforge anim-capture-solve --take TAKE.json|FILE.bvh --character CHARACTER.glb --out CLIP.json [--name NAME] [--min-vis 0.5] [--smooth 2]
                             [--ground on|off] [--reduce on|off] [--reduce-deg 0.5] [--reduce-mm 2] [--up y|z]
gazeforge anim-reduce --clip CLIP.json --out CLIP.json [--deg 0.5] [--mm 2] [--glb CHARACTER.glb]
gazeforge anim-bvh-take --bvh FILE.bvh --out TAKE.json [--up y|z]
gazeforge anim-compare --a CLIP.json --b CLIP.json [--character CHARACTER.glb] [--bones A,B] [--out REPORT.json]
```

`anim-capture-solve` turns a capture take into a clip (body capture from video, in work). A take
(`gazeforge-take/1`) holds, per frame, named body points (`nose`, `eye_l`, `ear_l`, `shoulder_l`, `elbow_l`,
`wrist_l`, `hip_l`, `knee_l`, `ankle_l`, `toe_l` (the big-toe tip) and their `_r` sides, each on the person's own
side; optionally `heel_l` and `small_toe_l` (the small-toe tip) with their `_r` sides, and optionally 20
points per hand, `thumb1_l` to `thumb4_l`, `index1_l`, `middle1_l`, `ring1_l`, `little1_l` and so on, 1 the base joint
and 4 the tip) as `p3: [x, y, z, visibility]`, in `world` space (y up, the person faces +Z) or `camera_cv` space (x right, y down, z away from the
camera) with an optional camera basis. The hips and the chest follow the hip and shoulder lines and the spine bones
share the turn between them; the head follows the ears (or the eyes) and the nose; an upper arm or thigh follows its
joint points with its twist set by the elbow or knee bend plane, and the forearm or shin turns about that hinge. With
hand points, the hand follows the wrist-to-middle-knuckle line and the index-to-little knuckle line, and each finger
is solved like a limb: its base bone takes its twist from the bend plane of its first three points, and the bones
below turn about a hinge that lies in the palm plane. Without a heel point the foot and the toes turn as one part
toward the toe point. With heel points the foot follows the heel-to-ankle line, turned by the take's own flat-foot
angle (the median angle between that line and the heel-to-toe-tips line), and the toe bone bends from the ball toward
the big-toe tip, so the heel lifts and the toes bend in a step. The solve makes one rotation key per frame; `--reduce` (on by
default, below) then removes keys. Before the solve the points are smoothed over frames with a centred line fit
(`--smooth`, Gaussian weights, sigma 2 frames by default; a straight path stays exact). With `--ground on` (the
default) a foot is in contact where its lowest point (ankle or toe) is near the lowest foot point of the frame and
it moves slowly against the hips (both measured relative to the body, so a tracker that shakes the whole body does
not break a contact). A contact becomes a reach track on the foot (`keep_end`) that holds it on the floor at the
contact's median place, blended in and out over 3 frames. The hips get a move track: the highest contact foot of the
solved legs is put on the floor (the lowest foot when no foot is in contact), and the hips never go higher than a
contact foot can reach. A foot's height is its lowest skinned vertex: the vertices of the feet and shoes that follow
the foot and toe bones and lie within 3 cm of the sole in the rest pose, measured against the rest pose's lowest one,
so a shoe's heel or toe cap does not go through the floor when the foot pitches. The clip stays in place: the hips go up and down but do not travel. The report lists the
contact frames. `anim-compare` also reports `step`,
how much the error changes from one frame to the next (jitter). Limits: no hips travel; a finger's
turn about its own axis is set by the hinge rule, not seen in the points; a jump is not seen (the lowest foot is on the floor in every frame); the forearm and shin twist stays at rest; a frame without both hips and both shoulders is skipped.

`anim-reduce` removes keys from a clip: on each bone and move track whose keys are all linear, a key is kept only
where leaving it out would move the track more than the tolerance (0.5 degrees, 2 mm by default) at one of its key
times. The solve reduces its result the same way unless `--reduce off`; the report gives the keys before and after
per track. Without a character the tolerance is per track in local space, and down a chain of bones the world error
can add up. With `--glb CHARACTER.glb` (the solve always has its character) the tolerance also holds at the limb
ends in world space: at every key time, each end of an animated chain (a hand, a foot, the head) is compared with
the clip before reduction, and where an end is off by more than the tolerance, the tracks of its chain get a key back
at the worst time, round after round, until every end is within it. The report gives `space` (`limb_ends` or
`local`) and, for limb ends, the ends, the largest angle and distance left, the rounds, the keys added and the
ends still unresolved.

`anim-bvh-take` reads a BVH motion file (from a motion capture library or another tool) and writes its joints as a
take, so `anim-capture-solve` puts the motion on any humanoid rig. The joint names must fit one humanoid map: game
engine, Mixamo (with or without the `mixamorig:` prefix), MakeHuman default or CMU. Units do not matter (the solve
measures against the take's own leg length); `--up z` is for files written Z up, as Blender writes them. The ears
and nose come from the head joint's turn. Finger joints, where the file has all three of a finger, become the hand
points; the tip continues the last finger joint's rest offset past it. `anim-capture-solve --take FILE.bvh` reads
the file the same way (`--up` as here) and solves it in one step.

`anim-compare` measures two clips against each other: the angle between their bone rotations at every frame of the
first, as median, 95th percentile and maximum per bone and overall (local, and world with `--character`).

In both clients the Body pose panel has an Animation section: a timeline with play, scrub, loop and speed; Key bone
and Key all (and an auto-key switch); a key sheet where keys are picked, moved, copied and pasted, deleted and given an
ease, with a curve view; reach, weight, value, event and face-take rows; save, load, import from the character, export a glb with
the clip; a Retarget row; and a Capture row, which solves a capture take or a BVH file on the loaded character
with the defaults above ("Z is up" for a Z-up BVH). Every edit is one undo step. The tracking itself (video to take)
runs outside the clients.

#### Gates

```
gazeforge gates shell --dense DIR --before base|shape:NAME|FILE.npy --after base|shape:NAME|FILE.npy [limits]
gazeforge gates game --dense DIR --base DIR --face base|shape:NAME|FILE.npy --obj GAME.obj [--gates triq,uv,census,seams]
gazeforge gates path --dense DIR --base DIR --start FILE.npy --delta FILE.npy [--steps 20] [--pop-limit 10]
                     [--placement f3 and its options] [--plant STEP,GAME_VERTEX,MM]
gazeforge gates facing --glb FILE.glb [--states neutral|all]
gazeforge gates lids --glb FILE.glb --eyes EYES.json [--states all|neutral] [--front-deg 75] [--tolerance-mm 0]
gazeforge gates rig  --glb FILE.glb [--eyes EYES.json] [--front-deg 75] [--tolerance-mm 0]
```

`facing` reads a `.glb` and counts, per mesh, triangles whose winding faces against the mean of their three exported
vertex normals (a back-facing triangle a renderer culls); with `--states all` it also counts every morph target at
weight 1 and fails on those too. `lids` applies the eyelid check of `export-glb --lids auto` to every head mesh of a
`.glb` (vertices sharing a position counted once), in the neutral and, with `--states all` (the default), every morph
target at weight 1.

`game --triangles obj` reads a game mesh whose triangulation differs from the game base's (for example the finest LOD
after `--facing repair`); the vertices must still be the base's. The `census` uses rule a-2: a visible triangle (outside
the eye and nostril box) more than 60 degrees from the mean of its corners' dense normals fails, unless a dense triangle
the decimation collapsed into it (all three of its owners among the triangle's corners) is itself more than 60 degrees
from the mean of its own vertex normals, i.e. the fold is already in the dense shape. `front_over60_raw` keeps the count
without that exception and `front_over60_dense_folded` the triangles it excused.

`shell` compares two dense shapes: quad folds that appear, inner surfaces that come to face the front, and move
roughness (vertices that move unlike their neighbours). `game` measures an exported game mesh against its dense face:
sliver and needle triangles outside the eye and nostril box (`triq`), flipped and zero-area UV triangles (`uv`), game
triangles facing away from the face's own dense normals (`census`), and seam vertices that disagree between UV charts
(`seams`). `path` places every step of a straight dense path and counts game vertices that jump while the dense surface
under them barely moves; `--plant` adds a forward jump to one vertex at one step to prove the gate fires. `shell` and
`game` assert the world frame first (-Y forward, +Z up); `path` measures distances only. A gate that fails prints its
report with `"ok": false` and exits non-zero.

#### Topology

```
gazeforge topology improve --store DIR --game sha256:... [--catalog sha256:...] [--shape-targets all|head|none]
                           [--samples 32] [--seed 1] [--dense DIR] [--below 30] [--min-gain 0.5] [--max-fold 20]
                           [--max-spread 40] [--rounds 32] [--levels all|finest] [--out DIR]
gazeforge topology inspect --store DIR --game sha256:...
gazeforge export-obj ... --quads on
```

`improve` (registry `topology.improve`, a job) re-cuts a game base's triangles by edge flips and stores the result as a
new game base; the old manifest is untouched. Only the triangulation changes: `kept` and `owner` stay byte-identical, so
every vertex is still an original dense vertex and every target, sculpt and residual maps exactly as before. Characters
name their game base by sha256, so they are unchanged until a spec names the new one.

A flip is scored over the shape range the base serves: the rest shape, every catalog target alone at weight 1
(identical target files once), `--samples` seeded combinations (per head slider of the designer's categories a random
side with probability 0.3 at a uniform weight, and with probability 0.5 one or two expression units), and with `--dense`
the dense pack's own manifest shapes. Each triangle's score is its smallest angle over all those shapes; a flip is made
only when it raises the smaller score of its two triangles by `--min-gain` degrees, and only on edges of triangles
scoring under `--below`. It is refused across a UV seam or the open boundary; where, in any scored shape, a new
triangle's normal leaves the old pair's normal by more than `--max-fold` degrees, more triangles would be turned over
(against their own rest orientation) than before, or a texture triangle would flip; and where the four corners' rest
surface normals (the dense base's, angle-weighted) differ by more than `--max-spread` degrees, a crease the game mesh
cannot follow. Rounds evaluate every candidate edge (in parallel when built with it) and apply the accepted flips in a
fixed order, so the result is the same on every run. With `--levels all` the levels of detail are improved the same way
and the new base names the new levels. The result reports, per level, the rest and whole-range statistics before and
after (smallest-angle percentiles, counts under 5, 10 and 20 degrees, largest angles, turned triangles) and a row per
scored shape; the manifest's `build.topology` keeps the summary and each triangle's worst angle before and after.
`--out` also writes the new base as a directory for `export-obj --base`.

`inspect` (registry `topology.inspect`) returns a base's rest-shape triangle quality, its triangles and the record of the
improve that made it. `export-obj --quads on` writes clean triangle pairs as quads: pairs are chosen on the base's rest
shape and texture (planar within 10 degrees, convex in 3D and in texture space, corners between 45 and 135 degrees, not
across a seam), so the characters of one base share them, and a pair that is not clean on the written mesh is written as
its two triangles. glTF has no quads: `export-glb` stays triangles, and `--quads` is off by default. `gates game` reads
triangle OBJs only, so gate the triangle export of the same mesh.

### One registry, three front doors

The commands an agent uses live in one registry (`gf-api`). Each has a name, a kind (query, mutation or job), an input
JSON schema, an output shape, its limits, and one handler. The CLI, the HTTP API and the MCP server all call that
handler and return the same envelope, byte for byte (`crates/gf-cli/tests/conformance.rs` checks this):

```
{"ok":true,"command":"character.measure","result":{...}}
{"ok":false,"command":"character.create","error":{"code":"invalid_input","message":"...","retryable":false,"details":{...},"hint":"..."}}
```

| code | CLI exit | HTTP |
|---|---|---|
| internal | 1 | 500 |
| invalid_input | 2 | 400 |
| not_found | 3 | 404 |
| gate_failed | 4 | 422 |
| worker_failed | 5 | 502 |
| cancelled | 6 | 499 |
| conflict | 7 | 409 |

Commands: `commands.list`, `store.list`, `catalog.list`, `character.create`, `character.validate`, `character.evaluate`,
`character.measure`, `jobs.submit`, `jobs.status`, `jobs.cancel`, `jobs.list`, and `debug.slow` (a deliberately slow job
that exists to prove cancel), among others; `commands.list` returns every command with its schema; the argv commands above
are unchanged. `store.list` gives each pack, catalog, game base and eye rig with the time it was imported (an eye rig of
an older format is listed as not usable rather than failing the listing); `jobs.list` gives the jobs folder's jobs, newest
first, with their state, times and progress. The browser designer's Store and Jobs panels and the studio's Tasks window
(Jobs, Store) are built on them: what the store holds by date, never a pasted sha256, and every job with its progress and
a cancel button.

**The argv commands in the registry.** Every argv command has a registry twin: `store.import_pack`, `store.import_catalog`,
`store.import_game`, `store.import_eyerig`, `base.build`, `export.obj`, `export.glb`, `lids.collide`, `gates.shell`,
`gates.game`, `gates.path`, `gates.facing`, `gates.lids` and `gates.rig` are jobs; `macro.weights` and `macro.labels` are
queries. The fields are the argv options with `_` for `-` (`min_angle` for `--min-angle`); numbers are JSON numbers, lists
and pairs are the same text the argv option takes (`"8000,3000"`), and a JSON option (`sliders`, `macro_base`) may be a
JSON object. The result is the argv command's own JSON, and a failing gate is the error `gate_failed` with that report in
`details`. One implementation serves both, so the argv command and its twin give the same output files and JSON on the
same input.

```
gazeforge call jobs.submit --input '{"command": "export.obj", "input": {"dense": "DENSE", "base": "BASE",
  "positions": "FACE.npy", "placement": "f3", "eyes": "EYES.json", "out": "FACE.obj"}}'
```

Every front door and the job records parse JSON with a correctly rounded float parser, so a number reaches the command
with the bits it was written with, and a job's result reads back unchanged (input nesting up to 128 levels, as before).
A twin's JSON option (`sliders`, `macro_base`) is handed to the command as text and parsed the way the argv option is,
so a 17-digit number there can still move by one ulp, exactly as it does on the command line. A field the chosen
placement does not read (or `lids_*` without `lids: auto`, `body_*` without `body`) passes the schema and is refused when
the job runs.

`character.measure` evaluates a spec and reports straight-line distances in millimetres between landmark vertices of
the dense base, with the base's value and the difference: nose width at the alae, nose length (nasion to tip), nose
height (nasion to subnasale), face width at the cheekbones, and eye spacing (inner and outer corners). The landmarks are
dense vertex indices chosen once on the base by a stated rule; the rules are in the command's input schema. A target
that slides the widest point along the surface is still measured at the base's vertex. `pairs` measures other vertex
pairs instead.

**CLI:**

```
gazeforge commands
gazeforge call character.measure --input '{"store": "STORE", "spec": "FACE.gfchar.json"}'
gazeforge call character.create --input @create.json
```

**HTTP** (127.0.0.1 only; requests with a non-loopback Host or Origin are refused):

```
gazeforge serve [--port 7878]          # prints {"ok":true,"command":"serve","listening":"127.0.0.1:7878",...}
GET  /v1/commands                      # the commands.list envelope
POST /v1/<command>                     # JSON body = the command's input; status from the table above
GET  /v1/jobs/<id>                     # jobs.status
```

**MCP** over stdio (`gazeforge mcp`: `initialize`, `tools/list`, `tools/call`, `ping`). Each command is a tool whose name
has its dots turned into underscores (`character_measure`); the tool result is the same envelope as text, with `isError`
set when `ok` is false. A client configuration:

```json
{
  "mcpServers": {
    "gazeforge": {"type": "stdio", "command": "/path/to/gazeforge", "args": ["mcp"]}
  }
}
```

**Jobs.** `jobs.submit {"command": NAME, "input": {...}}` runs a command in a worker process and returns at once;
`jobs.status {"id", "wait_s"}` reads its record (`queued`, `running`, `done`, `failed`, `cancelled`, with the result
when done); while a job runs, `progress` holds the stage, done, total and message its command last reported (export
stages, path steps, photo-pipeline stages; at most one write every 200 ms within a stage), and a failed or cancelled
job keeps it to show where it stopped; `jobs.cancel {"id"}` kills the worker and every process it started. On Windows each worker runs inside a Job
Object that is killed as a whole and closed on exit; the record's `worker_processes_left` is the job object's own count
after the kill. Elsewhere the worker gets its own process group, which is killed, and that count is null. Jobs live in
`GAZEFORGE_JOBS`, else `<temp>/gazeforge-jobs`, so a job submitted through one front door can be read or cancelled
through another that uses the same directory.

**Wizards.** A wizard is a guided task whose every step is one registry command, defined as data in `gf-api`:
`wizards.list` and `wizards.get` (each step with its command, kind, input schema, the fields a form shows, common or
advanced, and bindings: `$run.NAME`, `$STEP.input.FIELD`, `$STEP.result.PATH`, `=TEXT`). A run is a folder
`ROOT/runs/PROJECT/WIZARD-N` (`steps/STEP` holds each step's record, the rest the files its steps write, bound as `$dir`): `wizards.start` makes it, `wizards.step` checks a step's input
against its command's schema and runs it (or submits it as a job) and marks later steps stale, and `wizards.state` reads
the run back, resolves each step's proposed input and collects finished jobs, so a run can be left and resumed;
`wizards.runs` lists a project's runs, newest first, and both clients offer them under "recent runs". A step's input is
checked before anything of the earlier attempt is removed (a step without a command against its fields), re-running a
running job step cancels that job first, and a job whose record is gone fails only its own step. An agent
can drive a wizard with the same calls. The wizards: `setup` (a store from a dense base folder, its targets, a game
base and the eye rig), `build_base` (a game base built and imported), `create` (a character from target weights,
validated), `photos`, `export`, `body` (a body pack), and, behind a "developer tasks" toggle, `check` (shell gates),
`lids` (eyelids out of the eyeballs) and `macros` (macro weights and label tables). `photos` takes a front and a profile photo (and optionally the other profile)
through `photo.check`, `photo.views` (whose worker now also writes each photo's overlay: landmarks green, outline red,
profile key points yellow), `fit.photos` and `character.create`, and opens the saved spec in the designer. `export` takes
a character spec through `export.glb` (with an optional obj of the finest level) and `gates.facing`. Each writes the same
files its commands write from the CLI. `fit.photos` reports where its base landmark table came from (`base_landmarks`:
given, already in the run, or detected, which a re-run keeps reporting while the run still holds the detected table); with no table it now detects one on a render of the base with its eyeballs in place
(placed by the store's eye rig, `eyerig` to name one); without a rig it detects one on the eyeless base, as
`fit.register` does, and warns that the lid landmarks land on the wrong vertices. Two
HTTP routes serve the browser's wizards, both loopback-only and confined to a run's folder: `POST /v1/upload?run=&name=`
(a file chosen in the browser, copied to the run's `uploads/`, up to 64 MB) and `GET /v1/wizard-file?run=&path=` (an
image a step wrote, such as an overlay). In the browser designer
the Tasks button (wand icon) lists the wizards and runs them: the current character is saved into the run, each step is
a form built from its command's schema (the named fields first, every other option under advanced), and a job step
shows its progress. The native studio has the same Tasks window (the wand in the toolbar), calling the registry
in-process; its job steps run through the `gazeforge` tool installed next to it, and the `--script` op `wizard` (`start`,
`set`, `run`, `next`, `back`, `wait`) drives it for checks.

### Designer

A browser page served by `gazeforge serve`: sliders for the 290 head targets (cheek, chin, ears, eyebrows, eyes,
forehead, head, mouth, neck, nose) with search, a category filter and reset (double-click resets one slider), the macro
sliders (head only: the similarity is stripped and the neck seam pinned) when a macro definition file is given, a 3D
viewer for topology inspection (below), undo / redo of every edit, extension panels, and saving the character as a spec
file.

```
gazeforge serve --port 7878 --web web       # --web: the folder holding index.html (default ./web, or GAZEFORGE_WEB)
http://127.0.0.1:7878/designer/?store=STORE[&spec=FACE.gfchar.json][&macro=MACRO_JSON][&eyes=EYES.json][&out=SAVE.gfchar.json][&fast=1]
```

While a slider is dragged the page shows a preview, labelled approximate: the last settled game mesh plus each changed
target's exact delta at the game vertices, computed in WebAssembly (`gf-wasm`, which also recomputes the vertex normals).
On release (150 ms debounce) the server settles the character (weights and macros -> dense -> the spec's placement ->
game mesh), and the settled mesh replaces the preview and becomes the base of the next one. Under the default placement
the settled mesh can differ from the preview, because the placement re-fits game vertices along the surface. Macro
sliders preview from samples: after each settle the page fetches, in the background, the settled game mesh at a few
values of the age and gender sliders (every part boundary of the slider plus a 0.25 grid, `designer.macro_delta` with
`sampled`), and a drag interpolates between them. Until a slider's samples exist its drag uses a one-sided slope, and the
status line says so.

Everything heavy stays on the server: the dense pack, the catalog and the placement never reach the browser. The page
downloads one preview pack per target set (game triangles plus each target's i16 delta at the game vertices and a scale,
a content-addressed store blob, cached by hash) and the settled positions. The commands, usable from every front door:
`designer.sliders`, `designer.pack`, `designer.settle`, `designer.macro_delta`, `designer.scene`, `designer.save`. The served process keeps
one pack, catalog and game base in memory between settles. `GET /v1/blob/<sha256>?store=STORE` serves a store blob.

With them it keeps, built on the first settle, everything the placement computes that does not depend on the character:
boundary and seam flags, rings, edges, the UV charts and each game vertex's UV search patch, the f5 footprint. Later
settles compute only what depends on the dense positions, and their results are byte-identical to a one-shot placement.
`designer.settle` places with the spec's placement, f5 by default. `&fast=1` asks for an opt-in draft when that
placement is f3/f4: 1 of its 4 fit rounds (input
`fast`, reply flagged `approximate`, labelled as a draft in the page). A draft is never saved or exported; after 3 s
without a change the page settles again with the full placement.

Building the page's kernel: `cargo build --release -p gf-wasm --target wasm32-unknown-unknown`, then copy
`target/wasm32-unknown-unknown/release/gf_wasm.wasm` to `web/gf_wasm.wasm` (`CARGO_PROFILE_RELEASE_DEBUG=0` keeps it
small). The page uses WebGL2 and no third-party scripts. On some Windows machines Chrome's default graphics backend gives
no WebGL context; `--use-angle=gl` does.

#### Viewer controls

The viewer draws the head by vertex pulling (positions, normals and indices live in textures), so every mode shares one
upload per frame. `designer.scene` returns the game base's coarser levels of detail as triangles over the finest level's
vertices, the base triangle UVs, and the eyes of an optional eyes file (centre, radius, side, gaze and mesh).

- **Camera:** orbit, pan and zoom with damping; double-click a surface point to orbit around it; perspective or
  orthographic with matched framing; named views; field of view (the framing at the pivot is kept).
- **Layouts:** single, side by side, quad (front, side and top orthographic plus perspective). Each viewport has its own
  camera; the active one is outlined and receives the camera controls. Render mode and level of detail are per viewport
  (linked by default).
- **Render modes:** clay, flat, Gouraud, Blinn-Phong, anisotropic (Kajiya-Kay along horizontal or vertical tangent rings),
  matcap, normals, hidden line, triangle quality (smallest angle), displacement from a reference in mm (the starting
  character, the neutral base or a snapshot; signed along the normal), mean curvature from the vertex normals, UV checker.
  Overlays on any mode: wireframe (constant pixel width, optionally faded where triangles are only a few pixels tall),
  hidden edges through the surface, vertex points, back-face
  highlight, UV seams and open boundaries. Levels of detail switch per viewport.
- **Lighting:** presets (studio three-point, flat, rim, top, single key), up to four lights with azimuth, elevation,
  intensity and colour temperature, a hemisphere ambient, exposure, lights fixed to the camera or to the world, a gizmo.
- **Clipping:** up to three planes (x, y, z or free), each optionally a slab of two parallel planes; the section cap is
  filled (stencil) and the back faces inside a cut are drawn in their own colour.
- **Hide:** show, hide or isolate the head, the eyes, extra meshes and overlays; hide regions (each vertex belongs to the
  category of the local target that moves it most relative to that target's largest move) or everything inside a box.
- **History:** sliders, macros, reset, visibility and panel actions undo and redo; camera moves are not recorded.
- **Screenshot:** a PNG of the active viewport or of the whole layout. View settings are remembered in the browser.

| key | action | key | action |
|---|---|---|---|
| Ctrl+Z, Ctrl+Y | undo, redo | F, Shift+F | frame the head, frame the selection |
| double-click | orbit pivot on the surface | drag, right / middle / Shift drag, wheel | orbit, pan, zoom |
| O or 5 | perspective / orthographic | 1, Shift+1 | front, back |
| 3, Shift+3 | left side, right side | 7, Shift+7, 9 | top, bottom, three-quarter |
| [ and ] | field of view | L, N | next layout, next viewport |
| M, Shift+M | next, previous render mode | `,` and `.` | coarser, finer level of detail |
| W, X, P | wireframe, hidden edges, points | B, E | back faces, seams and boundaries |
| C, Alt+wheel | clip plane 1, move it | G | light gizmo |
| H, Alt+H, I | hide the head, show everything, isolate the head | K, Shift+K | PNG of the view, of the layout |
| Ctrl+N, Ctrl+O | new project, open a project | Ctrl+S, Ctrl+Shift+S | save, save as |
| ? | shortcut help | Esc | close the help |

#### Panels

A panel is an ES module `web/panels/<id>.js` listed in `web/panels/index.json` (an array of ids; its order is the UI
order). The page imports every listed module at start; the module calls `window.GF.registerPanel({ id, title, order,
mount(rootEl, api) })`. The `api` given to `mount`:

```
call(command, input) -> Promise<result>     a registry command over HTTP (POST /v1/<command>)
character()                                 the current character as the page holds it (store, pack, catalog, game, weights, ...)
onCharacterChange(cb)                       cb(character, { kind: "settle" | "slider", positions?, measurements? })
setPose(id, positions | null)               temporary head positions (Float32Array, finest-level order); last non-null wins
setExtraMesh(id, { positions, indices, normals?, color? } | null)
poseExtraMesh(id, rotation3x3 | null, centre)   rigidly turns an extra mesh (e.g. "eyes") about centre; null restores it
setOverlay(id, { lines?, points?, color } | null)
pushUndo({ label, undo(), redo() })         a panel action joins the page's undo / redo history
requestRender()
```

Panels never reach the renderer directly. `web/panels/measurements.js` (the settled measurements, a bounding-box overlay
with undo, the level-of-detail sizes through `call`) is the example.

`mount` may return `{ getState(), setState(state) }` (or the definition may carry them; both optional): the page saves
`getState()` (plain JSON) with the project and calls `setState(state)` after mounting when a project is opened. A state
puts any file or folder path under `resources` (`{"body": "..."}`): the project keeps those as resources by identity and
hands `setState` the paths found on load; any other text that looks like a local path blocks a portable export. The Body mesh and neck seam
(`stitch.js`) and Face rig (`rig.js`) panels implement both. The Body mesh and neck seam panel runs `character.stitch` with its gates
enforced: a stitch that fails them is drawn in red with the failed gates listed, never as a usable body; a head scale
other than 1 shows the scaled head through `setPose`; while the character changes, the body is marked stale (or
re-stitched after the settle when "Re-stitch after every change" is on). The Face rig panel drops its pose while a slider
moves and refits after the settle.

The Topology panel (`topology.js`) shows the triangles whose smallest angle on the settled character is under a limit
(the toolbar's warning-triangle button toggles it), runs `topology.improve` as a job with its progress (an optional
"extra shapes" folder is passed as `dense`; the store does not keep a dense folder's shape keys, so a result scored
without them is a different base), shows the
numbers before and after, draws the improved base beside the head (settled on it), and reloads the page on the new base
(the `game` URL parameter, which `designer.sliders` takes as `game`). Its default base, when no spec names one, is the
store's largest base that is not a topology result.

`api.grid` (the face chart, below) gives a panel `ensure()`, `lastProbe()`, `onProbe(cb)`, `onPin(cb)`,
`describe(triangle, bary)`, `pointOf(triangle, bary)`, `normalOf(triangle)`, `goTo(address)`, `setMarkers(id, list | fn)`,
`character()` and `definition()`. The Pins panel (`web/panels/pins.js`) is built on it.

`api.eyes` gives `get()` and `set(eyeballs)` (the character's `eyeballs`, see Characters; `set` settles), `rig()` (the
catalog's eye rig), `seated(rig)` (whether that rig carries a seat), `placed()` (the last settle's eye report) and `hasEyes()`. The Eyes panel (`web/panels/eyes.js`) is
built on it: an eye model picker (the inventory by family, or the eyes file) with its radius, with a seated rig the seat
toggle and the lid clearance, follow the sockets, link
left and right (default), and per eye the out, up and forward offsets, pitch, yaw, roll and scale relative to the
socket; each change joins undo and redo. The page draws the eye model's eyes (or the eyes file's meshes) and places them
from each settle's eye report, so an eye moves when the settle lands (no live preview between settles in the browser; the
native studio previews it). In the lit render modes (clay, flat, Blinn-Phong, anisotropic) a model's eyes are shaded
from `eyes.look`: the textured sclera and iris, a near-black pupil, and a glossy cornea drawn over them with blending
(Fresnel reflection and a sharp highlight); the other modes draw them like any mesh.

`api.skin` gives `get()` and `set(skin)` (the character's `skin`, see Skin in the glb), `status()`, `onChange(cb)`,
`game()` and `shown()` / `show(on)`. The Skin panel (`web/panels/skin.js`) is built on it: create a skin from the base's
landmark table and a look, change the look and the export size, add layers by kind and style or from a preset, and set a
layer's live or baked, pattern on or off, amount, second state, colour and seed, move it up or down, remove it, or clear
the strokes and stamps painted on it in the studio; each change joins undo and redo. Painting itself is studio-only. The
page draws the head with the albedo `skin.preview` returns (the studio's own preview: the look and every layer's mask,
at 1024 pixels) in the lit render modes; the server keeps the last skin's work, so an edit repaints only what changed
(measured: adding a layer or changing an amount came back within 0.6 s; creating a skin, its landmark check and first
preview together, took 4 s).
With a body in the character, `skin.preview` (given `body`, the body pack) also returns the body's albedo, fitted to the
head at the seam as in the export, and both clients draw the stitched body with it when "Show the skin" is on (the
studio, and the page in the lit render modes). The body is repainted when the look changes, not for layer edits
(measured: a first preview with the body took 9.7 s, 4.7 s without it; repainting the body took 2.7 s at 1024).
The preview has no normal or roughness map.

The Body pose panel (`web/panels/pose.js`) poses any skinned glb in the page, on the CPU (`web/gltf.js` reads the
glb, `web/pose_core.js` does the forward kinematics and skinning). Load a character; the panel draws the finest level of
each `_LODn` group with its base colour texture, and the joints as an overlay. A character whose left-side joints are at
-X (one that faces -Z) is turned 180 degrees in the drawing only, so it faces the front view; a checkbox changes it.
"Show only the posed character" is a checkbox: while it is on, the view draws and picks only the posed character and its
overlays, also when other meshes arrive later; it changes only the view and adds no undo step. Click the character to pick the bone with the largest weight under the click (a twist bone picks its parent);
other meshes in front do not stop the click. Each bone has X, Y and Z sliders, in degrees, in its rest frame (the
rotation is rest * X * Y * Z), and rotate rings around the picked bone: a drag turns the bone about its own axis and
the sliders follow. "Reach (two-bone IK)": pick a hand or a foot, press "Pick a target point", and click any visible
surface (a prop, the body, the character itself); the bone and its parent and grandparent turn so that the end
reaches the point (or points at it when it is out of reach). "Swivel" turns the elbow or knee around the line to the
target, and "Keep the hand or foot rotation" holds the end bone's world rotation. Every edit joins undo and redo. Save
pose writes a `gazeforge-pose/1` file; Load pose reads one back into the sliders. Under the pose controls, the Animation
section keys and plays body clips (see Body animation under Usage); `window.gfAnimTest` and `window.gfPoseTest` are
the hooks its gates use.

### Grid and addresses

A way to say *where* on the face something is, the same way for a person looking at the designer and for a tool reading a
gate report.

**The face chart.** Every vertex of the dense base gets a chart coordinate once, computed from the **base** positions
(never from a character) and carried by vertex identity: because the dense vertex order is the identity and game vertices
are dense vertices, a cell names the same vertices on every character, at every level of detail. The chart is a cylinder
about a vertical (z) axis through a fixed centre: the midpoint of the x and y extent of the base vertices at or above the
nose tip (dense vertex 185894). `u` is the angle about that axis, 0 through the nose tip and positive towards +x (the
viewer's right in the front view), in (-180, 180]; `v` is millimetres below the highest base vertex.

**Cell names.** Columns are 15 degrees of `u`, lettered A to X, with **M** centred on the nose tip (`u` in [-7.5, 7.5))
and A at the back of the head; rows are 10 mm of `v`, numbered from 1 at the top of the head down. At the nose tip's
distance from the axis a cell is about 26 x 10 mm. A subcell `.1` to `.9` splits a cell 3 x 3 in numeric-keypad
layout as seen from outside the head: 7 8 9 the top third, 4 5 6 the middle, 1 2 3 the bottom. `M14.5` is the middle of
the cell holding the nose tip. Where the surface turns away from the axis (behind the ears, under the chin and jaw,
inside the lips, nostrils and eye openings) a cell covers two layers of surface; the vertex index of an address tells
them apart. `grid.chart` reports these folded triangles per cell.

**The seam and the axis.** The seam (`u` = +-180) runs through the middle of column A, so no cell boundary lies on it;
a triangle that crosses it is interpolated after unwrapping its corners' `u`. Close to the axis itself (the crown,
and inside the mouth and throat) the angle stops meaning anything: a triangle whose corners' unwrapped `u` spread over
45 degrees or more (`axis_span_deg` in the chart definition) is treated as lying on the axis. A point on such a
triangle takes the cell of its largest-barycentric corner. The cells touched by such triangles, or by a triangle that
crosses the seam, never get an in-cell label (the address of a point there is still exact).

**Addresses.** A probe (Q toggles probe mode, Alt+click probes in any mode, also through the address card and other
overlays) shows an address card with one line to copy:

```
GF@ M14.5 | region nose | game v1060 = dense 446284 | LOD0 t13322 b(1.000,0.000) | -1.7,-151.1,1473.9 mm | train_aged fe2b89a9e097
GF@ L8.2 (v in L8.3) | region eyebrows | game v4833 = dense 302901 | LOD0 t7537 b(0.040,0.559) | -18.2,-148.9,1516.9 mm | reference_face f738077f5812
```

The fields, in order: the cell and subcell of the surface point; when the named vertex lies in another subcell,
`(v in ...)` gives that vertex's cell, so the line never disagrees with itself; the region of the vertex; the vertex,
which is the corner of the hit triangle nearest to the point in space, as game vertex and dense vertex; the level of
detail, triangle and barycentrics of corners 1 and 2 in that level; the point in millimetres; and the character. The
card's go-to box (J) takes a whole line, a cell (`M14`), a subcell (`M14.5`), `dense N` or `game vN`, frames the spot in
the active view and flashes a marker; a pasted line whose parts disagree still goes to its surface point, with a warning
naming the disagreement. **T** draws the face grid on the surface (cell lines, subcell lines when close, the front
midline in red) in every shading mode, layout and level of detail, and labels it like an atlas: column letters along the
top and bottom of each viewport and row numbers along its sides. A top letter sits over its column where the column
crosses the upper half of the head; a bottom letter sits under the point where its column leaves the head at the bottom
(it is only placed when the column reaches the bottom outline), so following a strip down to the bottom edge reads its
letter; a row number sits level with its row. Hovering shows the cell under the cursor, and once a cell is large enough
on screen (zoomed in) it carries its own label. Labels are tested against the surface depth, so none shows through the
head. The **eyes** option sets what the eyes do while the grid is on: the grid drawn over them (from their own
positions in the chart frame), hidden, or plain. **R** draws a millimetre grid: in an axis-aligned orthographic view
(front, side, top) lines every 10 mm labelled at the edges, with 5, 2 or 1 mm lines as the view zooms in; in perspective
a 10 mm back plane behind the head. No label is drawn over a viewport caption, the toolbar or the address card.

**Pins.** The Pins panel keeps numbered markers placed from the address card. A pin is stored by the finest level's
triangle and barycentrics (plus its dense vertex), so it follows sliders, characters and levels of detail; each has a
note; pins join undo and redo and are saved with the project. A pin placed on a coarser level of detail goes to the
finest-level surface point closest to the clicked point (an exact closest-point search over the finest triangles); the
card and the pin record give that distance (`lod0_error_mm`), which is how far the coarser level's surface lies from the
finest one there. *Export pins* writes `gazeforge.pins/1` JSON: the character, the chart definition, and per pin its
address, cell, region, game and dense vertex, triangle, barycentrics, position and note.

**Commands.** `grid.chart` (per game vertex: chart coordinate, packed cell, region, dense index; one label anchor per
cell; the chart definition and its sanity figures), `grid.locate` (dense vertices, game vertices, triangles,
triangle + barycentrics points, or a whole gate report -> cell, region, chart coordinate) and `grid.resolve` (a cell,
subcell, `dense N`, `game vN` or an address line -> the game vertices, the dense count, the base centroid and the game
vertex nearest it). `grid.resolve` checks an address line against itself before answering: the game index must be the
game base's index of the dense vertex, the cell (or the `(v in ...)` cell) must be the vertex's cell, and for a LOD0
line the cell must be the cell of the stated triangle point and the vertex one of its corners. A line that fails any of
these is refused with the disagreements named; `accept_inconsistent: true` resolves it by its dense index anyway and
lists them under `warnings` (`consistent` is false, `checked` lists what was checked). A dense vertex the game base does
not keep comes back with `kept: false`. In `grid.locate`, a point's vertex is the corner nearest to it on the base,
reported with its own `vertex_cell`. The gates speak the grid when asked: `gates game ... --cells on` adds a `cell` beside every
reported triangle and vertex and a `*_cells` list beside `worst_visible`, `lost_vertices` and `added_vertices`;
`gates lids ... --cells on --dense DIR --base DIR` adds the cells of the vertices inside an eye (read for the finest
level, whose triangles follow the game base's order). Without `--cells` both commands print exactly what they did
before.

### Native client

`gazeforge-studio` is a native designer (Rust, wgpu and egui; Windows and macOS) that runs the core in the same process:
loading a store and settling a character call the registry's typed cores directly (`designer::scene_mesh`,
`designer::settle_mesh`), so no mesh crosses HTTP, JSON or base64. The browser designer stays as the other client.

```
cargo build --release -p gf-studio
gazeforge-studio --store DIR [--spec FILE] [--macro FILE] [--eyes FILE] [--keymap FILE] [--input sliders] [--godot-config FILE]
gazeforge-studio --script STEPS.json --out DIR
gazeforge-studio --write-keymap FILE
```

The viewport ports the browser viewer: the same twelve render modes (clay by default) and overlays (wireframe, hidden
edges, vertex points, back faces, seams and boundaries, clip planes with capped sections, a clip box, light gizmo),
the same orbit, pan, zoom, pivot, focus, perspective and orthographic cameras, named views, the single, side-by-side and
quad layouts and the LOD switch. Each viewport slot takes its pixels from a frame source: the built-in renderer, or an
external source that hands back RGBA frames for the slot's camera and size.

The side panel carries the browser's Face rig, Body and Timeline panels and its projects, ported command for command:
the face rig (`rig.face`; blend shapes or joints, presets, the 51 shapes, a manual joint pose, the joint overlay), the body
stitch (`character.stitch`; the body as an extra mesh, the seam as overlay lines, a head scale shown as a pose), the
facial animation timeline (clips, capture from video or images, CSV import, playback with the head rotation turning the
eyes too) and projects (open with relinking, save, save as, characters, notes, autosave and recovery, portable export).
The Body pose section and its Animation section are the browser's too: bone values, pose files, and clips with every
track kind, key editing, export and retarget, with the same pose controls: rotate rings, a click on the character to
pick a bone, the Reach target picker with swivel, and "Show only the posed character". The script ops `pose` and `anim`
drive the section,
and each sample equals the CLI's `anim-sample` on the same clip.
A project saved by either client opens in the other: the studio writes the face rig, body and timeline states in the
browser's formats and keeps the panel states and viewer state it does not use. `GAZEFORGE_FACE_MORPHS` and
`GAZEFORGE_FACE_PREFIX` play the role of the browser's `face_morphs` and `face_prefix`. The script ops `rig`, `stitch`,
`timeline` and `project` drive them headlessly; each port's pose, body and project equal the browser's on the same input.

The **Skin** panel authors the character's `skin`: create it from the base's landmark table and a look, add layers by kind
and style or from a preset, set each one's amount, second state, colour, seed, live or baked and pattern on or off, paint
its mask with a brush (radius, strength, hardness, erase) or place a PNG stamp, and see the result on the head in the lit
render modes. Strokes and stamps are stored in the spec on the neutral base, in the order they were made, so a save keeps
them and `export-glb` produces the same masks as the studio shows (measured byte for byte at the preview size).
Ctrl+Z and Ctrl+Y walk one history of every edit - sliders, macros, eyes, skin, face rig pose, body stitch settings,
timeline settings and project notes - in the order they were made; camera moves and timeline playback are not recorded.

`--eyes` takes the same eyes file as the browser designer: its eye meshes are drawn in the built-in renderer (the `eyes`
toggle hides them) and every settle gets it, so `f3`, `f5` and `f6` keep the eyelids outside the eyeballs. With the
character's `eyeballs` following (a new character starts that way when the catalog has an eye rig), each settle places
the eyes and the drawn meshes move with them. The **Eyes** tab turns following on and off and sets each eye's offset,
rotation and scale relative to its socket, linked between the sides by default; while a slider moves, the eye moves on
the last settled socket, and the settle that follows clears the lids against it. The tab also picks an eye model from
the inventory and its radius (needs the catalog's eye rig): the studio rebuilds the eyes at once and draws them in the
lit modes like the browser does (textured sclera and iris, near-black pupil, a blended glossy cornea); other modes draw
the plain geometry. Eye edits join undo and redo and are saved with the spec.

Shape input sits behind an input layer (`--input`, default `sliders`): an input turns what the user does into target
weights and macro values, as preview changes while a gesture runs and one commit when it ends. The slider panel is the
first input: a tab for the macro sliders (when a macro definition is given), one per target category and one with every
target; search across all targets; reset; right click for a slider's start value. Targets that are opposites of each
other (`decr`/`incr`, `down`/`up`, `in`/`out`, `backward`/`forward`, `concave`/`convex`, `compress`/`uncompress` on the
same name) share one slider from -1 (full first) through 0 to 1 (full second), which sets one of the two and clears the
other; a character that has both set shows the difference and names both in the slider's tooltip until the slider is
moved. Another input can replace it without touching the preview, the settle or the history.

While a slider moves, the preview is the last settled mesh plus the weight changes times each target's sparse deltas
on the game vertices (macro sliders interpolate settled samples taken in the background, or use the macro's local slope
until those exist, which the overlay reports), with normals recomputed and uploaded every frame. A
commit settles in-process on a worker thread with the spec's placement; the settled mesh replaces the preview. A settle
still queued when a newer one arrives is dropped before it starts; one already running stops at the placement's next
safe point (between solver iterations and fit rounds) when a newer commit arrives or a slider drag begins, and never
publishes a partial mesh. A settle stopped by a drag runs again once the drag ends, so the preview has the cores while a
slider moves and the settle has all of them otherwise; a settle that completes is identical to `designer.settle`. Every
shape change can be undone and redone, and the spec can be saved (`Ctrl+S`; a name or a relative path goes into the
`characters` folder beside the projects folder, screenshots into `screenshots`, and the status names the full path). A timings overlay (`Alt+H`) shows the
present rate, frame times, input-to-preview latency, settle latency, the macro slope and sample costs.
`GAZEFORGE_SETTLE_THREADS` (default: all cores) and `GAZEFORGE_PREVIEW_THREADS` (default 1) size the two.

The side panel's Topology section highlights the triangles whose smallest angle is under its limit (`Alt+Q`, or the
warning-triangle toolbar button), runs `topology.improve` as a gf-api job (the studio binary runs the job's supervisor
and worker itself) with a progress bar, shows the numbers before and after, switches the viewports between the loaded
base and the improved one with the character settled on each, and reloads the studio on the improved base (the Store
section's `game` field, an override of the spec's base). Scripts drive it with the `topology` step (`do`: `show`,
`improve`, `wait`, `after`, `before`, `summary`).

`--bench-window SECONDS` orbits and previews continuously and prints the frame rate; `--bench-idle SECONDS` waits for
the app to go idle and counts the frames it draws with nothing changing (none expected). When the operating system
reports the window hidden (a minimized window, or a desktop with no display attached), the windowing layer repaints at
most every 100 ms and the bench says so in `paced_by`. `GAZEFORGE_LOG=warn` (or `info`, `debug`) prints the GPU
driver's and the windowing layer's log to stderr; a window whose GPU setup fails exits with a JSON error naming the
backend.

The key map is a JSON file (`--write-keymap` writes the defaults; edit and pass it with `--keymap`, or place it at the
default location printed by `--help`): every action takes a list of bindings such as `"Alt+W"`, `"Ctrl+Shift+Z"` or
`"Ctrl+Alt+1"`, and an empty list unbinds it. No default is a bare letter or digit: view toggles use `Alt`, editing
uses `Ctrl` (`Ctrl+Z` undo, `Ctrl+Y` or `Ctrl+Shift+Z` redo, `Ctrl+S` save) and `F1` lists the keys.

`--script` runs a list of steps against an offscreen GPU target with no window and prints one JSON report (also
written to `DIR/report.json`): `load`, `layout`, `active`, `mode`, `lod`, `view`, `ortho`, `camera`, `orbit`, `pan`,
`zoom`, `fov`, `focus`, `action` (any key-map action, including `undo` and `redo`), `option` (viewer options by name,
such as `wire` or `clip.0.offset`), `weights` (target weights and macro values committed through the input layer, then
the settle awaited), `edit` (the same as a preview change, optionally committed without waiting), `drag` (a slider moved
over a number of rendered frames, then released: input-to-preview latency per frame, frame times during the drag and
during the settle, release-to-settled latency), `settle`, `wait`, `save`, `dump_settle` (the settled positions and the
exact settle input), `hud`, `source`, `screenshot` (PNG of the layout or the active viewport), `frames` (frame timings),
`dump_positions`, `keymap` and `summary`, plus the Godot render mode's steps below. A step that fails stops the run
with a non-zero exit code.

#### Godot render mode

Any viewport slot can be drawn by Godot's renderer instead of the built-in one (the toolbar's renderer choice, or the
`source` step with `"kind": "godot"`), so a character can be looked at under a game's own materials, environment and
lights without leaving the client. The frames are shown in the viewport like any other; the client's camera drives
Godot's. The mode is off until it is chosen.

How it works: choosing the mode starts Godot 4.7 as a child process on the render host project in `clients/godot-render`
(GDScript only). The host keeps its main window minimized with the render loop off and draws on request into one
offscreen viewport per slot. The two talk over one localhost TCP connection with a small binary protocol (protocol
version 2, little endian; every message has a 16-byte header: magic `GFRH`, version, type, payload length; a host that
speaks another version is refused with the reason):

| Message | Direction | Payload |
|---|---|---|
| `HELLO` / `HELLO_ACK` | app -> host -> app | protocol version; the host answers with its Godot version and GPU |
| `CONFIG` / `CONFIG_ACK` | app -> host -> app | JSON: material, environment, scene, background; the host answers what loaded and what did not |
| `MESH` / `MESH_ACK` | app -> host | once per topology: positions, normals, UVs (game vertices split at UV seams, one vertex set shared by every LOD) and each LOD's triangle indices |
| `POSITIONS` / `POSITIONS_ACK` | app -> host | every new head revision (each settle, and each preview frame while a slider moves, when the host is free): positions and normals |
| `RENDER` / `FRAME` | app -> host -> app | request number, slot, size, perspective field of view or orthographic height, near, far, camera transform, LOD; the host answers with the request number, RGBA8 pixels and its render and readback times, always in request order |
| `READBACK` / `VERTS` | app -> host -> app | the positions the host's mesh holds, the LOD it draws and that LOD's index count (for checks) |
| `ERROR`, `BYE` | either | a message, or the end of the session |

The host reads each frame back asynchronously (`RenderingDevice.texture_get_data_async`): the copy is queued behind
the frame's draw and delivered a couple of draws later, so the host can draw the next request while the previous frame
is still on its way. The client keeps at most two requests in flight and pairs every frame with the request number it
answers, so a frame is always shown with the camera, size, LOD and head revision it was drawn for. TCP and not shared
memory: GDScript has no shared-memory API (it would need a native extension), and loopback TCP is not the bottleneck
(a 1280x800 frame, 4 MB, arrives in about 2 to 3 ms). On an RTX 4090 with the client pacing 144 frames a second, a
full-size orbit shows about 106 to 114 Godot frames a second at 1280x800 and at 1920x1080, where the synchronous
readback this replaced reached 30 to 66. `--sync-readback` in `host_args` switches the host back to the synchronous
`get_image` path; both give byte-identical frames. While the camera moves the host renders at a reduced size
(`orbit_scale`, default 0.5; 1.0 keeps full size) and the client scales the frame up; once the camera has been still
for `still_ms` (default 120) the slot is rendered at full size. Only the newest camera of each slot is rendered, so a
slow host shows fewer frames but never a backlog. A frame that has not changed is not uploaded to the GPU again.

The client never waits for Godot: the connection runs on its own thread, and a slot without a current Godot frame is
drawn by the built-in renderer. A missing binary or project, a host that does not connect within `start_timeout_ms`,
does not answer a frame within `frame_timeout_ms`, exits or is killed, puts the mode into a failed state with the
reason shown in the slot's label, and the slot falls back to the built-in renderer until the mode is chosen again.

Settings live in a JSON file (`--godot-config FILE`, or `studio-godot.json` next to the key map; `--help` prints the
default path); `GAZEFORGE_GODOT` and `GAZEFORGE_GODOT_PROJECT` give the binary and project when the file does not:

```json
{
  "godot": "path/to/Godot_v4.7-stable_win64_console.exe",
  "project": "path/to/clients/godot-render",
  "script": "res://host.gd",
  "material": "res://materials/skin.tres",
  "environment": "res://environments/studio.tres",
  "scene": "res://lighting/key_fill_rim.tscn",
  "orbit_scale": 0.5,
  "still_ms": 120,
  "start_timeout_ms": 30000,
  "frame_timeout_ms": 3000,
  "visible": false
}
```

Without `material`, `environment` and `scene` the host uses a neutral studio clay that matches the client's own clay
mode with its default studio lights: a warm grey two-sided material with wrapped diffuse and no specular, the three
studio lights (key, fill, back) following the camera, a sky-to-ground hemisphere ambient and the viewport's background
colour (mean difference to the client's clay under 1 of 255 per channel on the head). To use your own look, point `project` at
your own Godot project, set `script` to the absolute path of `clients/godot-render/host.gd`, and name `res://` paths in
that project: `material` (any `Material`, applied to the character), `environment` (an `Environment`) and `scene` (a
`PackedScene`, instanced in place of the default lights; put your lights, probes or props in it). The project must have
been opened in the Godot editor once so its resources are imported. Paths that do not load are reported and the
defaults stay.

Limits: the character is the game mesh with its UVs at the slot's LOD; the slot's render mode and overlays (wireframe,
clip planes, points and the rest) do not apply to Godot frames, and the default look does not follow edits to the
client's lights; morph targets, skeletons and eyes are not sent; the host
renders one slot at a time, so in the quad layout the four slots share its frame rate. `visible: true` shows the host's
window, for debugging only.

Scripted steps for the mode: `source` with `"kind": "godot"` (optional `godot` settings object or `config` file,
`restart`), `godot_wait` (until every Godot slot shows a full-size frame of the current camera and head, or the mode
failed), `godot_status` (state, host info and the frame, latency and transfer timings; `reset` clears them),
`godot_readback` (writes the positions Godot holds, the client's positions and the vertex map), `godot_marker` (a marker
sphere at a vertex, with the vertex's projected pixel in every slot), `godot_track` (orbits and checks every new
Godot frame's marker against the camera that frame says it was drawn for), `godot_kill` and `godot_stop`.

### Projects

A project file `<name>.gfproj.json` keeps an ongoing piece of work: its characters (each a spec with a revision history;
a new revision is recorded when a save changes the spec), the panel states (body choice and stitch settings, expression
and joint settings), the viewer state (cameras per viewport, layout, render modes, overlays, lights, clip planes, the hide
box, regions and visibility), designer options and notes. The shared base (pack, catalog, game base) is referenced by
sha256 only, with a fingerprint of its blob sizes.

Everything outside the project file is a **resource**, kept as a role, an identity and a hint: `store` (identity: the
base fingerprint), `macro` and `eyes` (files: sha256 of the bytes), `face_morphs` (a folder: sha256 over every file's
relative name, size and content, whatever its size) and panel resources such as `panels.stitch.body` (a panel's
`getState()` puts its paths under `resources`). Files are hashed as they stream, on every save and load; nothing is
cached, so an edit is seen whatever it keeps of the size or the modification time. A folder's identity follows the
symbolic links and junctions inside it, as the loaders do, and covers what they lead to under the link's name (a folder
reached through a junction has the same identity as a copy of it); a link that leads back into the folder (a cycle)
cannot be identified and refuses the save, and a dangling link is recorded by name. The hint is relative to the projects folder when the resource lies inside
it, else absolute; it lives in the local project file only.

```
gazeforge call project.new    --input '{"name": "hero", "store": "STORE", "spec": "FACE.gfchar.json"}'
gazeforge call project.save   --input '{"name": "hero", "characters": [{"spec": {...}}], "notes": "..."}'
gazeforge call project.load   --input '{"name": "hero", "evaluate": true}'
gazeforge call project.list   --input '{}'
gazeforge call project.export --input '{"name": "hero", "out": "hero.gfproj.zip"}'
gazeforge call project.load   --input '{"zip": "hero.gfproj.zip", "store": "STORE", "eyes": "EYES.json", "body": "BODY_DIR"}'
gazeforge call project.discard --input '{"name": "hero"}'
```

- **Projects folder:** `root` in the input, else `serve --projects DIR`, else `GAZEFORGE_PROJECTS`, else
  `GazeForge/projects` under the user's data folder (the roaming application data folder on Windows, `~/Library/Application Support` on macOS,
  `$XDG_DATA_HOME` or `~/.local/share` elsewhere). Names are 1 to 64 letters, digits, spaces, `_`, `-`, `.`, so a project
  stays inside its folder.
- **Saving** writes a temporary file and renames it over the project, so a reader never sees a partial file and the
  last of several concurrent saves wins whole. `recovery: true` writes the autosave slot (`.recovery/<name>.gfproj.json`)
  instead; a normal save removes it. A save refuses a resource path that does not exist; the autosave keeps it as typed
  instead, reports it under `unresolved`, and loading that slot shows it again unresolved. With `evaluate: true` every
  character is evaluated before anything is written.
- **Loading** finds each resource, in order, from an explicit option (`store`, `macro`, `eyes`, `face_morphs`, `body`,
  or `resources: {"role": "path"}` for any role), then by its file name in the `search` folders, in
  `GAZEFORGE_RESOURCES` and in the projects folder, then from its hint; the first candidate whose identity matches wins.
  An explicit option is the only candidate for its role. Every role that stays unresolved is listed in one refusal
  (`not_found`, or `conflict` when a candidate exists with another identity); `skip: ["role"]` opens without it (never
  the store). Then the project is checked: base manifests by hash, the base blob sizes against the saved fingerprint
  (`verify: "full"` hashes every base blob), character blobs by hash, every character's revision, and the macro
  definition when a character uses macros. `evaluate: true` reports each character's evaluated dense sha256. Every blob
  that evaluation (or the designer's blob route) reads is checked against its hash on each read; the quick check only
  fingerprints sizes, so an unread same-size corruption is found by `verify: "full"` or by the first read.
- **Portable file:** `project.export` writes one `.gfproj.zip` with the project file, an index and the
  character-specific blobs (residuals), not the shared base. Its structured fields never carry paths: each resource is
  its role, identity and file name only, never a folder. Free text (notes, names, panel and viewer values, keys) gets a
  best-effort scan: the export is refused when any string or key, anywhere inside it, looks like a local path (drive,
  drive-relative, network, `//host/share`, `file:` URL, any other `scheme://host` URL except `http://` and `https://`,
  `~/`, an absolute path such as `/mnt/...`, `/Volumes/...` or `\data\...`, also right after punctuation such as `→` or
  `«`, an environment variable such as `%NAME%` or `$NAME/`), a user or home folder, the projects, temp or working
  folder, or holds the user name or the host name as a whole word (any case; `_` and digits separate words, so
  `backup_name_2026` counts). Each string is scanned as written and again normalised: percent-decoding repeated, Unicode
  NFKC, look-alike slashes, backslashes and colons made ASCII, every kind of space made a plain space, invisible
  characters removed. The scan reads one string at a time: a path split across two fields (the drive in one,
  the rest in another) is not seen. The refusal names each JSON pointer and the fragment (from the normalised text
  when only that matched). The notes are free text: `allow_paths_in_notes: true` exports them as they are; no other
  field has an opt-out.
  On another machine, `project.load` with `zip` takes the resources as options or finds them by file name in the
  `search` folders (never the projects folder, and the hints are not used), imports the project into a projects folder
  with hints for where they were found, and the blobs into the store; the receiving store must hold the same base.
  Each resource in the file must be a known role with a kind, a sha256 identity and a bare file name (no separators,
  `..`, drive, `:` or reserved device name); anything else refuses the file before a path is looked up. The loader
  always identifies folders by content, whatever the file says. Re-loading a zip into an existing project of the same
  name compares the whole project and refuses a different one unless `overwrite: true`. A load validates, resolves and
  (with `evaluate`) evaluates everything first and writes last: a refused load writes nothing.
- **Import limits:** an entry name that is absolute, holds `..`, a drive letter, `:` or a backslash, appears twice, or is
  a symbolic link or a folder refuses the whole file. Each entry is decompressed into a temporary folder that is removed
  afterwards, and its bytes are counted as they stream, never trusting the sizes in the headers: one entry may not pass
  `max_entry_bytes` (default 256 MiB) and all entries together `max_total_bytes` (default 2 GiB); the project entry is
  capped at `max_project_bytes` (default 16 MiB) before it is parsed, and parsing bounds nesting (64 levels) and the
  number of values. The project entry is read and parsed first; before any other entry is decompressed, the file is
  refused when it holds more entries than the project can reference (the project, its index and one blob per residual
  its characters name) or any entry the project does not name, so such entries cost no temporary space. A refused file
  writes nothing into the projects folder or the store. An import whose process was killed leaves its temporary folder behind; the next import
  removes such folders (named `gf-import-<process>-<n>` and older than an hour) and nothing else.

In the designer: New, Open, Recent, Save and Save As in the toolbar (Ctrl+N, Ctrl+O, Ctrl+S, Ctrl+Shift+S; some browsers
keep Ctrl+N for themselves, the button always works), the project name with an unsaved marker, a warning before the page
is closed with unsaved changes, and a Project tab (characters, notes, portable export). `?project=NAME` opens a project
(`&root=` for another folder). When a resource has moved, opening the project lists each unresolved role with a path
field (and "open without it" for the optional ones) and retries with them; the project stays unsaved until it is saved
with the new locations. Every settle and every 60 s the page autosaves into the recovery slot while there are unsaved
changes (a path that does not exist is kept as typed and shown in the Project tab); opening the project after a session
ended without saving offers to restore or discard it. The undo history belongs to the session and is not saved.

### Image to character

A front photo and a profile photo of one face, plus any number of extra views, become a character spec and a glb, as
registry commands (so the CLI, HTTP and MCP all have them); the long ones are jobs.

**Direct fit (the default, `"fit": "photos"`).** The targets are fitted to the photos themselves; no 3D mesh is generated.

| stage | command | what it does and measures |
|---|---|---|
| 0 | `photo.ingest` | the reference-photo gate and the facing check on the front and the profile (below) |
| 1 | `photo.views` | per photo: 478 landmarks, the subject's outline (plain background) with outward normals, the profile keys of a side view; a front photo whose eye line tilts is first rotated level (`level`, default true; the levelled image is what every later stage reads, the original stays in `source_path`); a profile's pitch is measured, not levelled; an extra view (`extras`: three-quarters, the other side, slightly up or down) gets the gate's quality checks (one face, size, sharpness, clipping, eyes open, mouth closed, plain background), never its pose limits |
| 4 | `fit.photos` | bounded least squares ([0, 1]) over the head targets to every photo at once (in `character.from_photos` a result that fails the shell gates is refused, `gate_failed`, and nothing is exported): landmark reprojection (`landmarks`: every landmark of the base table except the face oval and the irises, or the 30 stable ones; the table is detected on a render of the base with its eyeballs in place, below) and outline distance (each fitted outline point of the model, its rim through the photo's camera, to the nearest photo outline point along that point's normal) through one perspective camera per photo; the cameras start from landmarks (front, extras) or the profile keys and the declared side (profile) and are re-solved every round, the gated front and profile held near straight (`pose_prior_deg`, default 3), or held exactly straight with only their position solved (`pose: "zero"`); stay-at-base on the outline regions not fitted (`prior_weight` 0.1), left/right symmetry, a ridge and an L1 term (`sparsity` 0.0007), both relative to the mean diagonal of the whole normal matrix (`penalty_scale: "all"`, default) or of the photo terms alone (`"data"`, see below); per region (eyes, brows, nose, mouth, other, and the unfitted oval) the landmark rms in px every round; per photo the landmark rms in px and per mille of the face height and the outline rms / p95 in mm; the shell gates on the result; `leave_out` names a photo to fit without and then predict |
| 8a | `export-glb` | the spec (weights; the residual is the fitted dense shape and is near zero) and the glb |
| 8b | `review.views` | one row per photo: the photo, a clay render at its solved camera, and both at 50 % with both outlines |

`other_profile` adds a profile of the other side. The front and the profile gate strictly; an extra view or the other
profile that fails its checks (no face, quality, no profile keys, no outline) is dropped, named in the report's `dropped`
and `warnings`, and the job goes on with the rest.

`fit_options` passes `fit.photos` options through `character.from_photos`. The outline of the hair-covered skull and of the
neck (clothing) is not fitted by default (`outline_regions`); the focal length is assumed (70 mm full-frame equivalent)
unless `focal_px` is given; scale and placement are not observable from photos. `project_skin` (an object with
`skin.project`'s `look`, `skin`, `brows`, `size`, `blend` and `landmarks`, which defaults to `base_landmarks`, then
`<run>/base_landmarks.json`) runs `skin.project` after the fit (stage `6 skin.project`, outputs in `<run>/skin/projected`)
and gives the exported spec its `skin` with the projected albedo as the photo base, so the glb's head is textured with
the face from the photos; the report's `skin` carries the projection's figures (`fill.photo_share`, the views used).
Without it no texture is projected on this path. The mesh path refuses `project_skin`.

**Dense shell (optional, `"dense_shell": true`).** The front and profile also go to an image-to-mesh server (`server` +
`graph`, or `glb` to reuse a mesh, as on the mesh path); the mesh's outer shell (`mesh.multiview`; an untextured mesh is
rendered as shaded clay for its landmarks) becomes an extra term of `fit.photos` (`shell`: the directory holding
`shell_points.npy`, `shell_normals.npy`, `shell_landmarks.json`). The shell is placed by its landmarks, re-registered
(similarity, trimmed ICP plus landmarks) every round, and pulls every vertex of `shell_regions` (default all but eyes and
neck) that a photo sees (`shell_coverage`: `seen`, or `all` for a complete surface) and that has the shell within
`shell_radius_mm` (default 8), its normal within 60 degrees of the vertex's, along the shell's normal, however far it
is from the shell (`shell_trim` false: the old 3x-median trim dropped exactly the vertices that differ most), with a dead band (`shell_tolerance_mm`: a vertex closer than that is not pulled, one further away is
pulled to the band's edge; default the shell's own `tolerance_mm` in `shell_landmarks.json`, which `mesh.multiview` sets
to 2 for a generated surface, else 0) and `shell_weight` (default 3); the stay-at-base prior leaves `shell_regions` to
the shell. Any surface in the base's frame up to a similarity can be a shell (a scan, a photogrammetry cloud with
normals). The generator is whatever the graph
runs; a generator whose licence restricts territories or users can only be used as a bring-your-own graph, never as a
default. Limits: a generated surface is a few millimetres off the true one, so the term helps a face far from the base
and hurts one close to it; the shell's landmarks come from MediaPipe on a clay render of the mesh and can fail on a
noisy surface (the run then stops with `worker_failed`); results that fail the shell gates are refused as before.

**Mesh path (`"fit": "mesh"`).** A generated multi-view mesh is the fit target:

| stage | command | what it does and measures |
|---|---|---|
| 0 | `photo.ingest` | copies the photos into the run directory; facing check: the front looks at the camera (nose offset within 0.08 of the eye span), the profile shows the declared side (the nose bump of the silhouette). A failure is `gate_failed` and stops the run. The proportion measure (upper lip over lower face, front vs profile) is reported in `consistency` and refuses only when `max_ratio_gap` is given: renders of one face differ by 0.16-0.28 on it, as much as two different faces do. |
| 1 | `photo.landmarks` | 478 MediaPipe landmarks on the front photo (re-run agreement in px), the profile silhouette, its profile line and key points (nasion, nose tip, subnasale, lips, chin); an overlay image for each photo, to be looked at before any number is trusted |
| 2 | `mesh.multiview` | sends both photos to an external image-to-mesh server, then keeps the outer shell and lifts the landmarks onto it from a front render. `shell_mode`: `outer_triangles` (default: triangles front-most from 26 directions at a fine depth tolerance, normals oriented toward the directions that see them) or `visible_vertices` (vertices visible from those directions, normals as the file gives them) |
| 3 | `fit.register` | similarity transform of the shell onto the dense base from 30 stable landmarks, refined by trimmed ICP on the face; landmark residual in mm. `base_landmarks`: the base's landmark table (`{"vertices": {landmark index: dense vertex}}`), else the landmarks are detected on a render of the base |
| 4 | `fit.targets` | bounded least squares ([0, 1]) over the head targets, with terms for distance to the shell (face and neck), front-photo landmark reprojection through a perspective camera (`camera`: `perspective`, the default, or `orthographic`; `focal_px` fixes the focal length, else it is solved), the profile silhouette (`profile_weight`, default 0; `profile_upright`, `profile_align`), a stay-at-base prior where the photos see nothing (hair-covered skull, back), left/right symmetry and a ridge; the shell is rigidly re-aligned each round; per-region residual in mm |
| 5 | `fit.residual` | a residual toward the shell (trust radius, graph smoothing, holds at the eyes, the lip seam, existing folds and back-facing surfaces), backed off until the shell gates pass; otherwise refused, and nothing is written |
| 7 | `texture.project` | projects the photos onto the game UVs through the fitted cameras, blended by facing and visibility; camera rms in px |
| 8 | `review.sheet` | the photos beside textured and clay renders of the result at the fitted cameras |
| 0-8 | `character.from_photos` | runs everything (with `export-glb` for the spec and glb) and logs per-stage times in `<run>/stages.json` |

```
gazeforge call jobs.submit --input '{"command": "character.from_photos", "input": {"run": "RUN", "front": "FRONT.png",
  "profile": "PROFILE.png", "profile_side": "right", "store": "STORE", "pack": "PACK", "catalog": "CATALOG", "game": "GAME",
  "name": "NAME", "eyes": "EYES.json", "sheet": "SHEET.png"}}'
```

External tools, found through options or environment variables:
- `python` / `GAZEFORGE_PYTHON`: a Python with numpy, opencv-python and mediapipe; `workers` / `GAZEFORGE_WORKERS`: the
  `workers/` folder of this repository; `landmarker` / `GAZEFORGE_FACE_LANDMARKER`: MediaPipe's `face_landmarker.task`.
- `server` / `GAZEFORGE_MESH_SERVER`: an image-to-mesh server with a ComfyUI-compatible HTTP API, and `graph` /
  `GAZEFORGE_MESH_GRAPH`: its API-format graph template taking a front and a profile image (placeholders are listed in
  `workers/mesh_worker.py`). `glb` reuses an existing mesh instead. Check the licences of the models the server runs.

Limits: from 30 front landmarks the focal length is barely observable (the reprojection error changes by a fraction of a
pixel across a tenfold range of focal lengths), so pass `focal_px` when it is known; the profile silhouette term is off by
default because its alignment drifts with the fit; the photos carry no absolute size, so scale comes from the base's landmark spans; the
mesh's hair is not separated from the skull, which is why the skull is held to the base; the texture is not delit unless
albedo images are passed to `texture.project` (`front_albedo`, `profile_albedo`); eyes, teeth and hair are not built.

#### Reference photos

The fit assumes two photos taken like a passport pair: a straight front view and a true side view, with the head neither
turned (yaw), nodded (pitch) nor tilted toward a shoulder (roll). A photo that breaks this is rejected before any work
starts, because a turned or tilted head is read as a different face shape. What makes a photo acceptable:

- one person, face filling a good part of the frame, in focus, evenly lit (no blown highlights or crushed shadows);
- a neutral expression: eyes open, mouth closed;
- a plain background that the head stands out from;
- the front photo looks straight into the lens; the profile shows the declared side at 90 degrees, the camera at head height.

`photo.check` (a query, so the CLI, HTTP and MCP all have it) measures this and returns a report per photo: every check
with its measured value, its limit and, on failure, a plain reason. `photo.ingest` and `character.from_photos` run the same
checks first and stop with `gate_failed`, naming every failed check; `thresholds` overrides a limit by name and `allow`
records a named failure as allowed instead of stopping.

The report's `calibration` block holds the measured error of every estimator and the limit chosen from it; where an axis
cannot reach the 3 degree target (front pitch, profile yaw, profile roll), it says so there. The mouth check measures the gap
between the inner lips against the face height. Two estimators are built but switched off in `workers/photo_gate_model.json`
because they measured worse on the calibration renders: `fit_head` (fit this person's head to the front landmarks and the
profile's keys, then measure the front pose against it) and `profile_out_of_plane` (read the profile's turn and tilt from
that head's silhouette over a grid of yaw and roll).

```
gazeforge call photo.check --input '{"front": "FRONT.png", "profile": "PROFILE.png", "profile_side": "right"}'
```

| check | how it is measured | default limit |
|---|---|---|
| front yaw | MediaPipe's facial transformation matrix, referred to the base mesh rendered straight on | 3 deg |
| front roll | PnP of 30 stable landmarks against the base mesh's own landmark positions (a 70 mm full-frame-equivalent lens is assumed) | 3 deg |
| front pitch | the mean of the transformation matrix's pitch and that PnP's pitch | 5.5 deg |
| profile pitch | trimmed ICP similarity fit of the silhouette's front edge (forehead to chin) to the base's straight profile; a poor fit counts as unmeasured and fails | 3 deg |
| profile yaw | the landmarker finds no face in a true side view; a face it does find means the view is turned toward the camera, and its reading is mapped to degrees | 15 deg |
| one face | face count from the landmarker (front); no face outside the subject's head (profile) | exactly one |
| face size | forehead to chin (front), nasion to chin (profile), in pixels | 300 px, 170 px |
| sharpness | Laplacian variance on the face region scaled to 256 px height | 81.9 front, 31.3 profile |
| exposure | share of face pixels at or above 250 (highlights) and at or below 5 (shadows) | 2 % each |
| expression (front) | MediaPipe blendshapes: the larger eye-blink score; the jaw-open score | 0.162; 0.4 |
| background | 95th percentile colour distance (Lab) of the background from its median; face-to-background contrast | 20; 26.6 front, 22.7 profile |
| profile side | the nose bump of the silhouette is on the declared side (the facing check) | must match |

The limits come from renders of the base and four training faces at known rotations (0, 2, 4, 8 and 15 degrees on each
axis and in combinations, front and right profile, eyes in place); `workers/photo_gate_model.json` holds the calibration.
A pose limit is never tighter than its estimator's 95th-percentile error there plus 1 degree, with 3 degrees as the target.
What the method cannot do, measured on those renders:

- front pitch: face shape alone moves single-photo pitch estimates by up to about 5 degrees (95th-percentile error 4.2), so
  its limit is 5.5 degrees and a nod of 8 degrees can pass on some faces;
- profile yaw: a view turned away from the camera, or turned toward it by less than about 10 to 15 degrees, is not
  detected; the profile's silhouette barely changes with yaw;
- profile roll (a tilt toward the shoulder, seen from the side) is not observable and is not gated; the front photo's roll is;
- expression is measured on the front photo only; the jaw-open score also rises on a long chin with the mouth closed;
- the facing check (unchanged) can reject a straight profile of a narrow face.

### Facial animation

A video of a face, or a capture file, becomes a glTF animation of a character's expression blend shapes and head
joint. Two registry commands (so the CLI, HTTP and MCP all have them):

```
gazeforge call jobs.submit --input '{"command": "animation.from_video", "input": {"video": "TAKE.mp4", "out": "OUT/take",
  "glb": "CHARACTER.glb", "landmarker": "face_landmarker.task", "neutral": {"start_s": 0, "end_s": 1}}}'
gazeforge call animation.from_csv --input '{"csv": "TAKE.csv", "fps": 60, "out": "OUT/take", "glb": "CHARACTER.glb"}'
```

- **Inputs.** `animation.from_video` (a job) reads a video file (`video`, decoded with OpenCV) or a folder of images in
  name order (`frames` with `fps`). A worker runs MediaPipe's Face Landmarker in video mode on every frame: 52 blendshape
  scores, read by category name (`_neutral` is dropped; the other 51 are the ARKit names), the facial transformation
  matrix (head pose) and 478 landmarks. `take` reuses the frames of an earlier run without the landmarker.
- **Per-frame gate.** A frame is rejected when no face is found (under `min_confidence`, default 0.5), when more than one
  face is found (`max_faces`, default 2, is how many it looks for), when the head is turned past the pose limits against
  the camera (`gate.max_yaw_deg` 40, `max_pitch_deg` 30, `max_roll_deg` 30, each less `gate.margin_deg`, default 3, for
  the landmarker's own angle error; `gate.relative_to_neutral` measures them against the neutral pose instead), when the face is smaller than
  `gate.min_face_px` (60) or when fewer than `gate.min_in_frame` (98 %) of its landmarks are inside the image. Rejected
  frames are filled by linear interpolation between the nearest accepted frames (slerp for the head) and held at the
  ends; every rejected frame and its reasons is in the report. More than `gate.max_rejected_fraction` (50 %) rejected,
  or none accepted, is `gate_failed`.
- **Calibration.** The rest face of a person is not zero on every channel. A neutral segment (`neutral` in seconds, else
  the first `neutral_frames` accepted frames, default 10) gives each channel's rest value (the median), and each weight
  becomes `clamp((score - rest) / (1 - rest) * gain, 0, 1)`; `gains` sets a channel's gain, `calibrate: false` turns
  it off. The head rotation is taken relative to the mean rotation over the same segment (`head_reference`: `camera`,
  the default, removes it as q0^-1 q; `face` as q q0^-1).
- **Range-of-motion calibration (optional).** `rom` lists windows where the performer, head still, takes named channels
  to their extreme. Each named channel's gain becomes 1 / its peak there (clamped to [1 / `rom_gain_max`, `rom_gain_max`],
  default 16); the other channels' leak from it is fitted over the window and subtracted; and the head's expression-driven
  motion is fitted over the windows and removed (`head_bias`). The report's `calibration_profile` holds the result and can
  be passed back as `calibration_profile` for later takes of the same performer. A gain is linear: a landmarker whose
  response is not proportional (on rendered faces jawOpen read high at half opening and low at full) keeps that error.
- **Couplings.** `couplings.squint_smile` (default 0.6) removes that fraction of a side's mouthSmile from its eyeSquint (a
  smile's cheek raise lifts the lower lid); `couplings.look_lid` (`{lo, hi}`, off by default) fades eyeLook* as the lid
  of that side closes. Both are fixed rules, not fitted to the performer.
- **Lid guard (opt-in).** With `glb`, `eyes` (the character's eyes JSON) and `lid_guard.enabled: true`, every frame's
  evaluated mix is checked per level of detail: it may not put more lid vertices inside an eye or turn more triangles
  against their normals than the worst of the neutral and the single shapes at weight 1; a failing frame's weaker
  channels on the failing vertices are scaled down until it passes. It is off by default because a single blink shape at
  a weight between 0 and 1 already fails that rule on the characters measured (its straight-line path crosses the
  eyeball), so the guard cuts blinks.
- **Smoothing.** A One Euro filter (Casiez, Roussel and Vogel, CHI 2012) per weight channel and per component of the head
  rotation vector: `smoothing.min_cutoff` (Hz, default 1), `beta` (20), `d_cutoff` (1), `head_min_cutoff` (4),
  `head_beta` (8); `smoothing.enabled: false` turns it off. The defaults were chosen on rendered test faces.
- **Retarget.** By name: the channel order is the character's morph target order (`glb`: the mesh's
  `extras.targetNames`), else `morphs`, else the source's names. A character morph with no source channel stays at 0
  and is listed (`tongueOut` has none from the landmarker); a source channel the character lacks is listed as dropped.
  `sides: "swap"` exchanges every Left/Right pair; `mirror: true` is for a mirrored (selfie) video and also mirrors the
  head rotation. On unmirrored synthetic renders the landmarker's Left/Right were face-relative, like ARKit's.
- **Outputs.** `<out>.clip.json` (`gazeforge.clip/1`: fps, times, channel names, weights per frame, head rotation per
  frame as a quaternion in the character frame), `<out>.report.json` (the gate and every rejected frame, the calibration,
  the smoothing settings, per channel the rest value, raw and calibrated range, mean, p95 frame-to-frame change and the
  same on the neutral segment, the head's largest angles) and, with `glb`, `<out>.glb`: a copy of the character with
  one animation (`name`, default `capture`): a `weights` channel on every head mesh node (LINEAR keys at the source
  frame times) and, when the character has a rig, a rotation channel on the `head` joint (`neck_share` gives part of it
  to the joint above `head`, such as `neck` or `neck_01`). Head translation is not exported. `return_clip` also puts
  the clip in the result.
- **Joint tracks (approximate).** With a face-rigged character (`export-glb --rig face`), `joint_tracks: true` adds a
  second animation `<name>_joints` driving the facial joints instead of the blend shapes: per joint, the rest plus each
  shape's fitted pose difference times its weight (rotations summed as quaternion differences and normalised). This is an
  approximation of the blend shapes, not a solve; an engine plays one animation or the other, not both. On a character
  exported with `--rig face2 --rig-correctives on`, the joint animation does not drive the corrective morphs (they stay
  at 0), so it plays at the quality of the joints alone.
- **Live Link Face CSV (EXPERIMENTAL).** `animation.from_csv` reads a CSV whose header names ARKit blendshapes
  (PascalCase as the iOS app is believed to write them, or camelCase), with an optional `Timecode` column
  (`HH:MM:SS:FF`, frames at `fps`; otherwise row index / `fps`). The app's column list, timecode format and head rotation
  units are not documented by its maker and have not been checked against a real recording, so head rotation
  (`HeadYaw`, `HeadPitch`, `HeadRoll`) is ignored unless `head_units` (`rad` or `deg`) is given, with `head_signs` to flip
  axes; eye rotation columns and `TongueOut` are not used. The output carries an `experimental` note. Calibration,
  smoothing, retarget and outputs are the same as for video.
- **Designer.** The `Timeline` panel (`web/panels/timeline.js`) loads a clip from a file or runs either command, plays,
  pauses, scrubs, loops and changes speed, and shows the weights on the head (from the shapes' deltas, through `rig.face`;
  open the designer with `&face_morphs=`) and the head rotation (a rigid turn about the head joint in the preview, with
  the angles shown; the designer's eyes turn with it). It offers `getState()` / `setState(state)` for a host
  that saves panel state; the state includes the clip.
- **Limits.** The landmarker reads one face per frame and its scores are estimates relative to an average face, not
  measurements; channels it barely moves (brows lowering, eye look on a face whose eyeballs do not turn) come out weak
  however the gain is set. Head pose limits are against the camera. The model file is supplied by the user.

Licences: MediaPipe (the Tasks library and the Face Landmarker model cards) is Apache-2.0; the model file
`face_landmarker.task` is not part of this repository and is passed as `landmarker` (or `GAZEFORGE_FACE_LANDMARKER`).
The One Euro filter is written here from the paper.

### Data layout

A dense base directory holds `manifest.json`, `positions.npy`, `face_sizes.npy`, `corner_vertices.npy`,
`corner_uvs.npy`, and one `shape_<name>.npy` per shape listed in the manifest. A game base directory holds `kept.npy`
(the dense indices it keeps), `owner.npy`, `triangles.npy`, `triangle_uvs.npy` and `report.json`.

The dense base and the targets are not in this repository. `tools/blender/export_dense.py` and
`tools/blender/export_targets.py` produce them in Blender from MakeHuman's assets; a documented, self-contained data
recipe is on the roadmap.

### Head sources

A head source is a finished rigged head from another character tool (skin, teeth, eyeballs, lashes, with joints and
weights), kept on your machine with its texture maps and, when it has them, its brow cards. It is the start shape for
the sculpt mode (see the roadmap). One folder per source holds the files and a `source.json`
(`gazeforge.store.source/1`): `name`, `origin` (free text), `head`, `maps` and `cards`, each file with its
`file` name, `bytes` and `sha256`; the keys of `maps` and `cards` are free names (`base_color`, `normal`, ...).
An optional `parts` list says how the studio shows each primitive of the head: `primitive` (its number in file order),
`role` (a free name; the one with `skin` takes the brushes, primitive 0 when none says so), `map` (a key of `maps`
for its base colour), `hidden` (it starts hidden), `alpha_cut` (the map's alpha cuts the surface, for lashes),
`follow` and `eyeball`. `follow` makes a part move with a sculpt stroke on the skin: `"surface"` binds each vertex to
the nearest point of the skin (eye shells, lid edge meshes), `"pieces"` moves each connected piece as one rigid piece
with the skin under its nearest vertex (lash cards). `eyeball: true` marks an eyeball: no brush moves it, the eye tool
moves it whole.
An optional `card_parts` list names the card files that belong to the head's surface (brow cards): `cards` (a key of
`cards` whose file is a glb in the head's frame; its first primitive is used), `follow` (`"surface"` or `"pieces"`, as
above), `cover` (a key of `cards` or `maps`: an image whose red channel is the coverage of the cards, laid out on
their UVs) and `hidden`. The sculpt mode draws such cards, moves them with a stroke and writes them beside the
sculpted head. A reader older than this field refuses a manifest that has it.
The folder of sources is `--sources`, then the `GAZEFORGE_SOURCES` environment variable, then `data/sources`.

```
gazeforge sources list                  # every source: the head's primitives, vertex, triangle and joint counts
gazeforge sources show --name NAME      # the manifest and the state of every file (present, size)
gazeforge sources verify --name NAME    # reads every file; fails when a sha256 differs from the manifest
```

A sculpt layer (`NAME.gfsculpt.json` and `NAME.gfsculpt.bin`, `gazeforge.sculpt/1`) holds one offset in millimetres
per vertex of a source's head, for each of its primitives, and names the source and the sha256 of its head; it is
refused on any other head. A layer can also hold the offsets of the source's card parts (`cards` in the file, one
entry per key). With them the cards go exactly where the layer puts them; without them they follow the skin's offsets
by their binding. A layer without cards has the same bytes as before.

```
gazeforge sculpt from-head --source NAME --head RESHAPED.glb --out NAME.gfsculpt.json   # a head with the source's vertex order becomes a layer
        [--cards KEY=CARDS.glb]         # also keep where these cards are (the source's card part KEY, same vertex order); ';' between several
gazeforge sculpt apply --source NAME --sculpt NAME.gfsculpt.json --out HEAD.glb         # the source's head with the layer's offsets and turned normals
```

`apply` also writes each card part beside the head as `HEAD.KEY.glb` (the source's card file with moved positions and
turned normals; the unchanged bytes when nothing moved) and reports whether the positions came from the layer's own
offsets or from the skin's.

The native studio sculpts on a source: `gazeforge-studio --source NAME [--sources DIR] [--sculpt NAME.gfsculpt.json]`,
or the Sculpt panel. It draws the source's head with its base colour maps (no character has to be loaded). With
"Sculpt in the viewport" on, a left drag on the skin is one stroke and a drag beside the head turns the view. The
brushes are grab (the skin follows the pointer in the view plane), inflate (along the normal; Ctrl reverses it) and
smooth, each with a radius in millimetres and a strength. A brush reaches along the surface, so a stroke on the upper
lid does not move the lower lid. Mirror runs a second brush at the mirrored position; a face is not exactly symmetric,
so the mirror reflects the brush, not single vertices. One stroke is one step of the studio's undo history (Ctrl+Z),
and so are Load and Clear. Save writes the layer file, Write head the source's head glb with the layer applied (the
same bytes as `gazeforge sculpt apply`). Measured on one head (24,414 skin vertices, one machine): a brush step took
3.4 to 4.5 ms with a radius of 10 to 25 mm and 8.1 ms at most with a radius of 80 mm and the mirror on.
A part with `follow` keeps its place on the skin during a stroke, and its moves are in the same undo step. The eye
tool (the fourth brush) moves an eyeball with its lids as one piece: press near an eye and drag. The skin inside the
eyeball's radius plus 4 mm and within 3 mm of a follower's root (the lid edges) moves in full, the move fades over the
radius setting, and the middle of the face between the eyes stays (nothing inside 0.29 of the eye's distance from the
middle plane, full from 0.49). With the mirror on the other eye moves the mirrored way. After every brush step a guard
moves a touched skin vertex back out when it went more than 0.05 mm deeper into an eyeball than it was at rest.
Measured on the same head: an eye move of 5 mm moved both eyeballs, 1,061 lid vertices per eye, the eye shells and
the lid edge meshes by 5.002 mm and the lash cards by 5.002 to 5.016 mm; a lid pulled 5.4 mm down over the eye went
0.043 mm into the eyeball at most; an eye tool step took 13.9 ms at most.
The card parts of a source (brow cards) are drawn on the head, dark, cut by their cover image, and follow a stroke in
the same undo step. Save keeps their offsets in the layer; Write head writes them beside the head as `HEAD.KEY.glb`
(the same bytes as `gazeforge sculpt apply`, compared by sha256). Measured on the same head with 5,449 brow card
vertices: a brow pulled up 4.8 mm moved the cards by 4.5 mm at most, and their distance to the skin (median 1.0 mm)
changed by 0.17 mm at most; a layer made with `--cards` from cards that another tool had placed gave those cards back
within 0.001 mm.
Locks: "Lock the neck edge" (on at the start) holds the lowest open edge of the skin where it is and lets the skin
within 10 mm of it move less, so the head still fits its body. The mask brush (the fifth brush) paints a lock on the
skin: no brush moves locked skin, Ctrl removes the lock, "Clear mask" removes all of it; while the mask brush is
chosen the view shows locked skin in blue. A mask stroke and "Clear mask" are steps of the undo history.
"Stretch view" colours the skin by how far each triangle is stretched against the source (the larger of its two
stretch factors; red is stretched, blue is squeezed); the panel shows the largest and smallest factor and names a new
bake of the face map as a separate step when a factor passes 1.5. Measured on the same head: a grab of 8 mm with a
radius of 40 mm next to the neck edge left the 92 edge vertices where they were (they moved 4.1 mm with the lock off)
and changed nothing beyond the 10 mm band; under a full mask the skin stayed exactly in place while the same grab moved
it 6 mm without the mask; a brush step in the stretch view took 8.4 to 14.3 ms.
Save writes the painted mask into the layer (one value per skin vertex after the offsets; a layer without a mask
keeps the bytes it had), and Load brings the mask of a layer back in the same undo step as its offsets; `gazeforge
sculpt apply` reports `mask_vertices` and does not use the mask.
Limits of this version: Load and Clear replace
the sculpt and do not look at the locks; the eye tool still moves an eyeball whose lids are locked; the edge of a lock
can leave a steep step in the skin (the stretch view shows it); the stretch view takes the place of the face map while
it is on; a brow card follows the skin under each of its vertices, so a stroke that stretches the skin
makes the band of hairs taller; the studio draws the cards in one colour with a hard cut, not as hair, and draws the
source's own face map, so a brow painted for a reshaped head is not shown; no tool moves the
teeth; a lash card turns with the skin triangle under its root, so a steep stroke can swing it; the guard acts only on
vertices that a stroke touches; the layer is a file of its own and is not part of a studio project; scripted steps
(`{"op": "sculpt", "do": "open" | "brush" | "stroke" | "pick" | "load" | "save" | "export" | "clear" | "mask_clear" | "close"}`)
drive the same code without a window.

`sources.list` and `sources.show` are the same reads through the registry (`show` takes `verify: true`). `show`
without verify compares sizes only, so it does not see a changed byte that keeps the size. This repository holds the
reader and no source: you bring a head you have the right to use.

### Macros (Python reference)

`tools/macros/macro_weights.py` turns MakeHuman macro slider values (gender, age, muscle, weight, proportions, height,
...) into weights over MakeHuman's macro targets:

```
python macro_weights.py MACRO_JSON TARGETS_ROOT SLIDERS_JSON [--mode mpfb|gf]
```

`mpfb` reproduces the weights MakeHuman's Blender add-on produces; `gf` is a variant with no jumps along any slider.

## Roadmap

Each milestone ends on a measured gate, not a declaration.

| | What | Gate | State in 0.2.0 |
|---|---|---|---|
| M0 | Pilot: the Rust core reads the dense base and targets and builds the shared ~20k-vertex game base; a sculpt maps onto it by index | per-region error against the dense sculpt within budget; no sliver triangles outside the eye and nostril areas; no UV flips; a painted look-development render passes review | open: slivers, canthus folds and the clay difference on held-out faces; review pending |
| M1 | Core: the character spec (JSON: target weights, head-only macros, residual), evaluation and placement onto the game base, shape and game-mesh gates (folds, inner surfaces, move roughness, triangle quality, UV flips, orientation, seams, path continuity), glTF export with blend shapes and the nested LOD chain | a spec round-trips to glTF and into a game engine; every gate fires on a planted defect | met; the shell gate's fold rule is under review |
| M2 | Interfaces: CLI, local HTTP API and an MCP server, all over one core | an AI agent completes "make a character with a wide nose" through each of the three | met through all three front doors |
| M3 | Browser designer: sliders and a live 3D view, a WASM preview kernel over the pure maths crate, heavy jobs on the server | slider response under 16 ms on the 20k base | met (frame p95 under 10 ms); server settle under 300 ms with `f5` on an idle machine |
| M4 | Image to character: facial landmarks and a multi-view reconstruction, fitted to the linear targets, then a residual and a photo projection | a character rebuilt from photos in under an hour of compute | open: under half of the gap to the truth closed |
| M5 | Game-ready output: LODs, a rig, expression blend shapes (ARKit-52) | a GazeForge head running in a game | partly: imports and plays in Godot 4.7; the closed eyelid of the blink shapes is a known defect |
| 0.2.0 | Facial animation: a video or a face-capture take to an expression clip on the character (per-frame gate, calibration, smoothing, retarget to the blend shapes and the face rig) | jitter on a still segment, reprojection onto the source landmarks, eyelid and facing gates per frame | experimental in 0.2.0: works end to end; reprojection, eyelid and head-pitch gates open |
| Next | Wearables: MakeHuman clothes, any garment bound to a character, rigid items on bones, then physics (cloth and spring-bone data for any engine, Godot and VRM readers, baked animation) | every item fitted, layered and skinned on every LOD; a physics item moving in Godot | in progress: clothes, any garment, rigid items, the physics data and the Godot reader (spring bones and cloth) done; VRM done (T-pose, humanoid, expressions, spring bones); spring and cloth bakes done |
| Next | Body animation: keyed clips for any skinned character in both clients (bone, move, reach with locks, morph weight, value, face take and event tracks; eases with a curve view), export to glTF, retarget to another character | the frame shown equals the CLI sample (0.01 mm); Godot plays the export equal to the designer (joints 0.01 mm, weights 1e-4); a retargeted reach lands on the same bone-relative target within 2 mm | done in both clients; body capture from video is planned |
| Next | Native studio: a native client over the in-process core, with a scripted offscreen mode for every check | the viewport matches the browser viewer's pixels; settles equal the registry's byte for byte | in progress: viewport, render modes, layouts, in-process loading, the shape input layer, live preview, worker-thread settles, undo, save and a Godot render mode done |
| Next | Sculpt a face: a brush in the native studio on a head source (a finished rigged head kept on your machine), saved as a layer of offsets on the source's vertices | a stroke updates inside one frame; undo returns every offset exactly; the sculpted head goes through the game build | started: the local store of head sources, sculpt layers (`gazeforge sculpt from-head / apply`) and the studio mode (grab, inflate, smooth, mirror, undo; lashes and lid meshes follow a stroke; an eye tool moves an eyeball with its lids); brow cards do not follow yet |

## Development

The repository follows gitflow: `main` holds releases, each tagged `vX.Y.Z`; work happens on `develop`, through
`feature/*` and `bugfix/*` branches; releases go through `release/*` and urgent fixes to a release through `hotfix/*`.
Releases and the gates each one leaves open: [CHANGELOG.md](CHANGELOG.md).

**Interface text and translations.** Every string either client shows comes from one table per language,
`web/locales/<lang>.json` (flat keys, `{name}` placeholders, `en.json` complete, other languages any subset of its keys).
The browser picks the language from `?lang=` or the browser's own, falling back to English per key; the studio embeds
`en.json` and overlays the file named by `GAZEFORGE_LOCALE`. Labels, buttons, tabs and menu items are in sentence case.
What agents read stays English on purpose: command summaries, limits and errors, job stages, and the wizard
definitions, which both clients look up as `wizard.<id>...` keys with the server's text as the fallback, so a
translation can cover them without a second copy in English. `tools/i18n/check.py` (also the `ui-text` gate of
`tools/dep_gate/dep_gate.py`) refuses a literal UI string in either client, a key the table lacks, an unused key, a
value in lower case and a translation whose placeholders differ from English; its docstring lists what it cannot see.

## Licensing and provenance

GazeForge is released under the [MIT License](LICENSE).

MakeHuman's assets (the base mesh and the targets) are CC0. MakeHuman's Blender add-on, MPFB, is GPLv3; no MPFB code is
included or adapted here. The Blender scripts only call it at run time, and the macro system is a clean-room
implementation written from `macro.json`, the target file names and observed output.

## Authors

Can Karakuzulu, with Sol (an AI assistant) as co-author.

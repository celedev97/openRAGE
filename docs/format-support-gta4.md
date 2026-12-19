# GTA IV: what OpenRAGE can do with each format

Taken from the code, with file counts of the Complete Edition (its `.img` and
`.rpf` archives).

**Nothing written by OpenRAGE has been tried in the running game unless the
last column says so.** "Measured" means: every file of the game was written
again and read back, and the result compared with the original.

- **Read**: OpenRAGE understands the contents, not only the bytes.
- **Edit**: values of an existing file can be changed.
- **Import**: contents come from a common format (PNG, DDS, OBJ, text).
- **Create**: a file can be made without one of the game as a template.

Whatever the format, any file can be taken out, replaced, renamed, added and
removed: in the window, or with `openrage put`, `rm`, `mv`. Changes go to the
update folder, or to the game's files with the originals kept; both can be
undone.

## Archives

| Format | Read | Edit | Create | Where | Measured |
|---|---|---|---|---|---|
| `.img` (IMG3) | ✅ | ✅ | – | window, `put`, `rm`, `mv` | all 254 tables rebuilt as the game has them (46,654 resources: type, flags, padding and the resource bit) |
| `.rpf` (RPF2, RPF3) | ✅ | ✅ | – | window, `put`, `rm`, `mv` | all 49 tables rebuilt byte for byte |

## Contents

| Format | Files | Read | Edit | Import | Create | Where | Measured |
|---|---|---|---|---|---|---|---|
| `.wdr` drawables | 22,603 | ✅ | ✅ meshes, textures inside | ✅ OBJ, PNG, DDS | – | look: window, `model`; textures: window; meshes: `replace-model` | all models: 47,046 drawables read back the same, none refused, 83 not compared (see below) |
| `.wdd` drawable dictionaries | 2,280 | ✅ | ✅ meshes of every drawable | ✅ OBJ | – | look: window, `model`; meshes: `replace-model` | see `.wdr` |
| `.wft` fragments (vehicles, breakable objects) | 1,828 | ✅ | ✅ meshes of the body, of its pieces and of the damaged ones | ✅ OBJ | – | look: window, `model`; meshes: `replace-model` | see `.wdr` |
| `.wtd` texture dictionaries | 6,400 | ✅ | ✅ replace, add, remove | ✅ PNG, DDS | – | window, `textures` | 16,220 dictionaries with 136,125 textures (also those inside models) read back the same |
| `.wpl` placements | 1,151 | ✅ | ✅ as text | ✅ text | – | window, `text --import` | all 1,151 files (458,048 records) go to text and back byte for byte |
| `.gxt` texts | 19 | ✅ | ✅ as text | ✅ text | ✅ in code only | window, `text --import` | all 5,498 tables (671,627 texts) go to text and back unchanged |
| `.ide`, `.ipl`, `.dat`, `.cut` and other plain text | | ✅ | ✅ | ✅ | ✅ | window | plain text, nothing is converted |
| `.wbn` collisions of map areas | 732 | ✅ | ✅ | ✅ OBJ | – | look: window, `model`; new: `replace-model` | with the fixed things in `.wbd`: 3,184 collisions (25,939,767 triangles) written with their own triangles read back the same; 2 refused (`boat_house_nj.wbd`, too many triangles) |
| `.wbd` collision dictionaries | 347 | ✅ | ✅ but not round shapes alone | ✅ OBJ | – | look: window, `model`; new: `replace-model --drawable` | fixed things: see `.wbn`; things that move: see `.wft` |
| collisions inside `.wft` | 1,828 | ✅ | ◐ all parts but wheels | ◐ OBJ, named parts | – | look: window, `model`; new: `replace-model --collision` | with the things that move in `.wbd`: 14,251 vehicle parts and things (243,355 triangles) written with their own triangles read back the same; 13,056 not compared (wheels, round shapes) |
| `.wad` animations | 1,772 | ✅ | ✅ as text | ✅ text | – | look: window, `clips`; text: `text`, `text --import` | all 1,772 dictionaries (22,866 animations, 1,085,235 tracks, 1.8 billion values) written anew read back the same |
| `.wpfl` effect lists | 5 | ◐ 3 of 5 | ✅ values and curves, as text | ✅ text | – | `particles`, cutscenes; text: `text`, `text --import` | 2,722 effects and rules with 274,756 values and 41,190 curves written anew read back the same |
| `.sco` scripts | 941 | ✅ disassembly | ❌ | ❌ | ❌ | window, `script` | |
| sounds (`audio/*.rpf`) | 3,286 | ✅ | ✅ replace | ✅ WAV | – | `audio`, `audio --replace`; heard in cutscenes | 1,869 banks (140,254 sounds) and 1,360 of 1,417 streams written anew byte for byte; 57 streams (PCM, or channels that differ) are refused |
| `.wnv` navigation meshes | 10,839 | ✅ as text | ◐ vertices, flags, neighbours, links | ✅ text | – | window, `text --import` | all 10,839 meshes (5,650,934 polygons, 9,383,402 vertices) go to text and back unchanged; their boxes, centres and search trees are worked out as the game has them |
| `.nod` path nodes | 192 | ✅ as text | ✅ as text | ✅ text | – | window, `text --import` | all 192 files (95,137 nodes) written anew byte for byte |
| `.wbs`, `.rrr`, `.rbs`, `.whm` | 5,956 | ❌ | ❌ | ❌ | ❌ | – | |

## Replacing a model

```
openrage replace-model pc/models/cdimages/vehicles.img/turismo.wft car.obj --mods
```

- The model keeps its shaders. OBJ materials go to them in order (`--shader`
  puts all on one); a material with a texture of its own gets a copy of its
  shader that shows it.
- What an OBJ file has no place for (vertex colours, bone weights, further
  texture coordinates) comes from the nearest vertex of the original.
- Parts named after a bone move with it, as in GTA V. In a `.wdd`, parts named
  after a drawable replace it.
- Textures of a `.wdr` are put into it. No `.wdd` or `.wft` of the game has
  textures inside; theirs go into the texture dictionary the model uses.
  Where several models share that dictionary, they all see the change.
- Every detail level gets the mesh; `--lod` gives further ones their own.

Measured (`openrage verify --models --rebuild`): every one of the 26,711 files
written anew with its own meshes. 47,046 drawables with 181,067 meshes read
back the same, none was refused, 83 were not compared because the game's own
normals or texture coordinates are not numbers, 0 errors. With the vertices in
another order, as an import has them, 3.1 % of 81.6 million get another
colour, tangent or further texture coordinate than the original: several
vertices at one place cannot always be told apart.

Refused with a message, because it cannot be written yet:

- more detail levels than the model has,
- vertex components of an unknown kind.

Models of several rigid pieces (a scaffold's planks, gulls over a dock) keep
each piece on its bone: parts are named after the bones, others go to the
first piece. Pieces that are not given are gone. What a thing looks like once
damaged is a model of its own, `<bone>_damaged` (in the window under Parts,
hidden at first).

Not changed: skeletons, collisions (unless given, see below) and how a
fragment breaks.

## Replacing a collision

```
openrage replace-model pc/data/maps/east/bronx_e.img/bronx_e_1.wbn area.obj --mods
openrage replace-model pc/data/maps/props/roadside/rubbish.img/rubbish.wbd box.obj --drawable NAME --mods
```

- The OBJ becomes the whole collision of the `.wbn`, or the one of the `.wbd`
  that `--drawable` names (model name, `0x` hash or index).
- OBJ materials named like one of `common/data/materials/materials.dat` get
  it. The others get the material of the original's nearest surface.
- Map areas are written in pieces of up to 8,000 triangles, as the game does.
- Things that move (the game has them in `.wbd` without a hierarchy): every
  OBJ object becomes a shape of its own, of up to 1,088 triangles. The game's
  own are closed and nearly convex; model them like that.
- Four-sided polygons become two triangles.

A vehicle or another fragment gets its collision together with its model:

```
openrage replace-model pc/models/cdimages/vehicles.img/turismo.wft car.obj --collision car_col.obj --mods
```

- The objects of the collision are named after the original's parts
  (`chassis`, `door_dside_f`, `bonnet`; the second part on a bone is
  `name#2`). A wrong name is refused with the list of the right ones. Parts
  that are not given stay.
- A part keeps its mass, its centre of gravity and its inertia.

Refused, because it cannot be written yet: wheels, and dictionaries that have
nothing but spheres and capsules.

## Changing animations, effects, paths and navigation meshes

These have a text form that is taken out, edited and put back:

```
openrage text pc/anim/anim.img/gun@ak47.wad --out ak47.txt
openrage text pc/anim/anim.img/gun@ak47.wad --import ak47.txt
```

With `--out FILE` next to `--import`, the new file goes there and the game
stays as it is. A text that changes nothing writes nothing. The window's text
editor opens `.nod` and `.wnv` the same way; the texts of the other two are
too long for it. Every text starts
with a short description of its lines.

- `.wad`: the values of every track and frame. Animations can be changed,
  removed and added; a new one needs the tracks of one that is there. Changed
  tracks are stored without loss, so the file grows.
- `.wpfl`: numbers, colours and curves of effects, emitters and particles.
  What is left out of the text stays. `gta_entity.wpfl` and `gta_script.wpfl`
  have another layout (resource type 27 instead of 36) and are not read.
- `.nod`: nodes and links can be changed and added. Other areas name nodes by
  number, so the numbers of existing nodes have to stay. Most flags have no
  known meaning and are shown as hexadecimal digits.
- `.wnv`: moving vertices (the boxes, centres and search tree follow), flags
  and neighbours of polygons, and links such as ladders. Polygons cannot be
  added or removed: neighbouring meshes name them by number, so several files
  would have to change together. Cover points are kept but not shown. Where
  two meshes meet, their vertices have to be moved in both.

## Replacing sounds

```
openrage audio pc/audio/sfx/resident.rpf/resident/weapons --export sounds
openrage audio pc/audio/sfx/resident.rpf/resident/weapons --replace 1a2b3c4d.wav
```

- A WAV file is named after the sound it replaces, by name or hash; the sounds
  of a bank are mono. A stream (music, speech) gets one WAV with one channel or
  as many as it has.
- Refused: streams that are not ADPCM, and those whose channels differ.
- New audio is IMA ADPCM like the game's, up to 48 kHz.
- The game loads banks into memory of a fixed size (`waveslots.xml`); a note
  is printed when a bank grows.

## What is missing, in order of value

1. Polygons of navigation meshes: adding and removing them, and a view in 3D.
2. The two effect lists of the other kind.
3. Scripts (`.sco`): only worth it with an assembler whose output matches the
   game's files byte for byte.

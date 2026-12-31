# Quirks

Engine behaviour that forced tether's design into a particular shape. Each entry says what Studio does, what tether does about it, and where. Read an entry before changing the code it names: the obvious simpler version is usually the one the quirk rules out.

How each was established:

- **Seen**: observed in Studio through the experiments harness (`experiments/`), on the test place or on AnimeExpeditions.
- **Read**: taken from the code or the reflection database, not observed.

## Watching Studio

### One `ItemChanged` instead of a connection per instance

**Seen.** `game.ItemChanged` fires for the same property changes as each instance's `Changed`, for every instance in the place, so capture (`plugin/Capture.luau`) holds one connection however big the place is.

Per-instance connections were measured as the alternative (Rojo's `InstanceMap` connects `Changed`, `AttributeChanged` and `ChildAdded` on every instance). On 50,000 instances, `Changed` and `AttributeChanged` took 43 ms to connect, 13.7 MB of Lua heap and 75 MB of process memory; AnimeExpeditions has about 300,000. A handler on `ItemChanged` costs about 0.22 µs per event. Moving the camera raises about 7 events a frame and an idle window about 20 every 2 s, which capture drops.

### Studio changes some properties on its own after a load

**Seen** on AnimeExpeditions. For seconds after a sync, `ItemChanged` reports properties no edit touched: `Sound.IsLoaded` and `TimeLength` as about 400 sounds load, `InputAction.PreferredBinding`, and every GUI's `AbsolutePosition` and `AbsoluteSize` as it lays out. Each marked its instance dirty, so capture serialized it and the CLI compared it, to find nothing changed. Studio never saves these properties and only the engine can set them, so capture skips their changes (`Ignored.change`, plugin/Ignored.luau, from the CLI's `reflection::changes_to_ignore`).

Being unsaved is not enough by itself. `harness run drive` set every writable unsaved property of the reflection database in Studio: for 24 of them the saved bytes changed while `ItemChanged` reported only that property, among them `Model.WorldPivot` (moving a pivot), `HumanoidDescription`'s body parts and colours, `TrussPart.Style`, `GuiObject.InputSink` and `IntConstrainedValue.Value`. Skipping those would lose real edits, so a property a plugin can set is never skipped. A read-only property cannot be set, so it could only miss a change Studio made to the saved place on its own while reporting nothing saved, which has not been seen.

### What `ItemChanged` does not report

**Seen.**

1. **An instance outside the place.** `ItemChanged` fires only for instances in the `DataModel`. An instance leaving (`Parent = nil`, `Destroy`) raises no `Parent` event, so leaving is taken from `DescendantRemoving`.
2. **Moves inside the place.** A move raises no `DescendantAdded` or `DescendantRemoving` on `game`, because the instance never leaves it. Only `ItemChanged`'s `Parent` reports it, so `Capture.reparented` treats a bound instance's new parent as a leave plus an arrival, and an unbound one as fresh, whose walk reaches its descendants.
3. **Attributes and tags.** Neither `Changed` nor `ItemChanged` reports them. An attribute or tag changed on an instance that nothing else touches is not captured. Open: per-instance `AttributeChanged` is the chosen direction for attributes; for tags, `CollectionService.TagAdded` plus each tag's `GetInstanceAddedSignal` and `GetInstanceRemovedSignal`.
4. **`Model.Scale`.** `ScaleTo` changes the parts' `Size` and `CFrame` but raises nothing for the model, and `GetPropertyChangedSignal("Scale")` errors with "not a scriptable property". There is no signal to listen to. Open: on flush, compare `GetScale()` of the models above changed parts with the last value.
5. **Terrain voxels.** Not reported by any signal.
6. **Parts that follow a joint.** Moving a part moves every part jointed to it, but `ItemChanged` reports only the part that was set. Seen on AnimeExpeditions' GodGoku rig: setting the `HumanoidRootPart`'s Position in the Properties panel, or undoing a drag of the whole model, reported only the root part, and the 15 parts held to it by `Motor6D`s kept their old positions in the files. A drag itself sets every part, so it was captured whole. Capture reads every part of a moved part's assembly (`GetConnectedParts(true)`) at the next flush (`Assemblies.spread`, plugin/Assemblies.luau), once per assembly; the CLI writes only the parts that differ.

### Tags: the first instance with a new tag name

**Seen.** `CollectionService.TagAdded` fires when a tag name first appears in the place, and the instance that introduced it raises no `GetInstanceAddedSignal(tag)` event, since that signal had no listener yet. A tag watcher has to call `GetTagged(tag)` when it connects a new tag's signals. The per-tag signals also fire when a tagged instance leaves or re-enters the place, which capture's move handling already absorbs.

## Reading and writing places

### References survive only within one serialization call

**Seen.** `SerializationService:SerializeInstancesAsync` keeps a reference only when its target is serialized in the same call. What the plugin sends is still serialized in [segments](how-tether-works.md#segments) of at most 8,000 instances, one call each, because one call for AnimeExpeditions's place held a frame for 621 ms. `Segments.pack` lists each reference a segment does not hold in the [delivery](how-tether-works.md#delivery)'s `refs` by the target's position when it is sent with it; Capture adds, by id, one whose target tether already knows (a pasted weld to a part that was there before). In a join nothing has an id yet, so a reference to an instance that was walked but not sent goes by the target's place in the walk (`outward`, pointed at the tree instance matched there). The CLI's patches list theirs the same way.

### Studio serializes and deserializes on the main thread only

**Seen** on AnimeExpeditions's place, 300,554 instances (40.8 MB), with Studio focused. `SerializeInstancesAsync` called in a `task.spawn` took 0.61 s, during which one frame ran; `DeserializeInstancesAsync` of its bytes took 0.76 s with none. The engine does the work on the main thread in the frame the call is made, after the caller has yielded, and resumes the caller a frame later however little there was to do. So spawning calls does not spread them over frames: a loop that started calls until 4 ms had passed started all 152 segments of a 1.15 million instance drop in one frame, which then held for 765 ms. `Segments.serialize` paces by count instead: on those segments, one call of 8,000 a frame took 2.5 s, four a frame 0.7 to 0.9 s with a longest frame of 20 to 25 ms, and six a frame put 24 frames over 33 ms, so it starts calls holding up to 32,000 instances a frame (measured at 60 frames a second; not at 120). In a script under an `Actor`, after `task.desynchronize()`, both calls fail with `Function SerializationService.SerializeInstancesAsync is not safe to call in parallel` (and the same for `DeserializeInstancesAsync`). Bounding each call's size ([segments](how-tether-works.md#segments)) is the only way to keep a frame short.

### A joint is left out when what it joins is not serialized with it

**Seen.** `SerializeInstancesAsync` leaves out a `Weld`, a `Motor6D`, a `RigidConstraint`, a `RopeConstraint` or a `HingeConstraint` entirely, children and all, when a part or attachment it joins is not in the same call. A `WeldConstraint`, a `NoCollisionConstraint`, a `Beam` and an `ObjectValue` are kept with the reference cleared, and a joint whose parts are both unset is kept. A childless `Instance.fromExisting` copy of a joint is always kept, with the reference when its target is in the call and cleared when not.

So `Segments.pack` treats every `JointInstance` and `Constraint` one of two ways. When everything it joins is sent whole with it, it never cuts those instances away from their subtrees, and packs the joint's piece and theirs into one segment. Otherwise (a target that is not sent, or one sent as a copy) the joint goes as a copy in a piece of its own, its children as further pieces, and its references are listed apart. A weld pasted with one part, joined to a part that was already synced, keeps both: seen in a live session with a `Weld`, a `WeldConstraint` and an `ObjectValue`. The CLI checks that the pieces fill every position the plugin walked, so an instance Studio left out for a reason not known here refuses the delivery instead of losing it silently.

The CLI's segments need no such care: it writes a reference that crosses segments as unset, which Studio deserializes, and sets it afterwards.

### A service cannot be serialized

**Seen.** `SerializeInstancesAsync` fails with `Provided instances can't be serialized` when a service is among the instances. Studio creates some services only when first used: `Teams` appeared under `game` during a live session, as a new instance whose parent (the place's root) is bound. Capture's `takesRoot` therefore never takes a service (`NeverSynced.isService`); a service enters the files only as an anchor the project names.

### A property with no default is given a value of rbx_binary's own

**Seen** on AnimeExpeditions. rbx_binary writes all the instances of a class in one `INST` chunk, and a `PROP` chunk holds a value for each of them. An instance missing the property gets the reflection database's default, or, when the database has none, rbx_binary's own value for the type: `Enum` 4294967295, `Int64` 0, empty text. The database predates `Decal.ResampleMode`, so the 233 Decals AnimeExpeditions saved without it were built with 4294967295, and unpacking that build wrote it into 62 model files. A file may list one class in several `INST` chunks, each with its own properties (main's Rojo+ place splits `Decal` over 60, and Studio loads it). `binary::split` (`cli/src/binary/split.rs`) writes each set of such properties a class's instances hold as its own group, under a stand-in class the database knows as a copy of the real one, then renames the chunk back, so an instance missing the property is saved without it and Studio gives it its real default.

### Only references Studio saves are synced

**Read.** `AssemblyRootPart`, `Humanoid.RootPart` and `Workspace.Terrain` are reference properties the engine derives, and Studio does not save them. Syncing them made churn on every physics step. `reflection::reference_properties` keeps only canonical properties that serialize.

### A service's folder keeps the class its name gives it

**Read.** A project node like `"Lighting": { "$path": "lighting" }` gets its class from its name and its parent's class. Reading that folder again after a change looked it up without the parent, so it became a `Folder`. `rooted_under` (`cli/src/files/read.rs`) carries each parent's class down the search.

### Studio reports some values in another form than the files store

**Seen** on AnimeExpeditions, where a reconnect with nothing changed found 8,295 differing properties, 7,154 of them `Model.WorldPivotData`. `values` (cli/src/core/values.rs) is the one place that knows these, so nothing else compares values on its own:

- Studio writes some properties for its own bookkeeping (`ScriptGuid`, `SerializedOverrides`, `UniqueId`, `HistoryId`, `ExplorerIconContent`). They are never compared. The reflection database does not tell bookkeeping from content (`SmoothGrid` and `PhysicsData` are tagged like `ScriptGuid`), so the list is kept by hand.
- Studio fills `Model.WorldPivotData` at load, so a side that leaves it out agrees with any value, and a pivot never set (`OptionalCFrame(None)`) is the same as the identity Studio reports for it.
- Studio reports an empty URI `Content` (`TextureContent`, `Sky.SunTextureContent`) as no content.
- Studio reports a property newer than the file at its type's zero (`Atmosphere.StartDistance`, `Actor.SlimNormalizationData`, `Texture.TexturePackContent`), and the reflection database knows no default for it, so an absent value agrees with the zero.

Four other kinds of difference Studio makes are taken as real and written once by a Studio-wins join; a place built from what it wrote loaded with none of them, and a second Studio-wins join on it wrote nothing (checked again 2026-12-07, after about 2,000 files were written the first time): `Model.WorldPivotData`, which Studio moves at load for about half the models, by thousandths of a stud or by hundreds, while the built place holds the files' value (`harness chunks` and `dump` on the cached place); `Decal.ResampleMode` stored as `-1`, which Studio reports as `0`; rotations Studio orthonormalizes (`MeshPart.PivotOffset` with a left-handed rotation, `Attachment` and `Bone` CFrames a little over `1e-6` apart); and a `Model.PrimaryPart` pointing at a part the engine refuses, which Studio reports as nil.

### Only Studio makes a material's texture pack

**Seen** on AnimeExpeditions. A live game loads a `MaterialVariant`'s maps from `TexturePackContent`, an asset Studio uploads and points at with a new id whenever it remakes it. Studio itself draws the maps without one. tether once took the property for bookkeeping and left it out of the files, so places built from them and published through Open Cloud logged `Failed to load MaterialService.<name>. PBR textures may not be visible in game`. It is now saved, under the rule in `core/texture_pack.rs`.

**Not known.** Whether `ItemChanged` fires when Studio sets a pack, and whether Studio clears the old one as soon as a map changes. Without the event, a new pack reaches the files at the next edit of that material, first sync that compares contents, or `unpack`.

### Duplicate siblings are numbered `.__N`, never `~N`

**Read.** NTFS gives a file or folder whose name does not fit the 8.3 format a short alias such as `FLOWER~2`, on the system drive by default, and Windows matches a path against those aliases as well as long names. A folder `Model~2` could resolve to a sibling whose alias is `MODEL~2`, and its instance's files would land in that sibling. Every alias contains `~`, so `names::among` numbers with `.__2`, `.__3`, the form Rojo+ moved to for the same reason; AnimeExpeditions' Rojo+ files already use it. `names::stem` turns a real name ending in `.__` and digits into `___` and digits, so numbering is never misread.

### Some properties only a new instance can take

**Seen.** A plugin cannot set properties such as `MeshPart.MeshId`; only Studio's loader can, when it makes an instance. A change to one is sent with `replace`: the CLI builds a copy holding every property from the files, Studio deserializes it, and `Apply` moves the children onto it and swaps it in. The instance is then a different object. The CLI re-points every reference in the synced tree at the copy (`Tree::referrers`, which the tree keeps so that finding them needs no walk). A reference from an instance tether does not sync, Studio's selection, and another plugin's connections still see the old one. Copies left out of the place are not destroyed (see the terrain below) and are collected with the patch.

### The reflection database is wrong about some properties

**Seen.** The database marks some properties as unwritable by scripts that a plugin can set, `Terrain.Decoration` among them. Trusting it sent them by `replace`, which for a terrain lost them. `WRITABLE_FROM_A_PLUGIN` (`cli/src/reflection.rs`) lists the 33 that `harness run writable` found writable in Studio 0.749. Rerun it after a Studio update and copy the result in.

### There is only one terrain

**Seen.** Studio cannot make, re-parent or destroy a `Terrain`, even a deserialized one outside the place ("Cannot change Parent of type Terrain", "Cannot Destroy() Terrain"). So a terrain from the files is pasted into the live one (`Terrain.load`: `CopyRegion`, `Clear`, `PasteRegion`, material colours) instead of swapped in, and a `Terrain.rbxm` that appears beside a `Workspace` becomes the terrain it already holds (`Files::provided_in_its_place`), never a second one. Voxel edits raise no signal, so the plugin compares the terrain's serialized bytes about once a second, and after a paste it sends the terrain back once.

## Joining

### Matching a built place by shape

A window joining a place tether built holds the same instances in the same order, so the plugin sends only shapes: each instance's number of children, in pre-order. `shape::matched` binds by position. Where an instance's children number differently, the instance stays matched and only what lies below it is fetched. Names cannot be used to match, because siblings may share a name.

This holds only for a place tether built. When the journal has entries since the build, or the window is not the one `--open` launched, the tree no longer has the built shape and everything is fetched (`shape::unmatched`). When the files change while Studio is sending, the positions no longer refer to the current tree, so the join starts again (`Client::fetched`).

### The launch key is removed once read

**Seen.** `serve --open` passes the launch key in a `TetherLaunch` attribute on `ServerStorage`, the only channel into a place Studio opens. Left in place, the next files-win join replaced `ServerStorage`'s attributes with the files', removing it, and that removal was the join's only visible change. `Session.start` removes the attribute right after reading it.

### Studio changes the place while loading it

**Seen.** On AnimeExpeditions, opening the built place:

- adds `RBX_OriginalTechnologyOnFileLoad` and `RBX_LightingTechnologyUnifiedMigration` to `Lighting` and turns `LightingStyle` from `Realistic` to `Soft`;
- makes a `Weld` in `Rukia_Bankai.Torso` and drops it about 3 s later;
- recolours the `IchigoDripSkin` arms and moves `Rukia_Bankai.HumanoidRootPart` a few seconds after a join that set them back to the files' values.

A files-win join puts the files' values back. The first two land in the join's undo step; the last are captured as edits and written to the files. Open: whether tether should keep what the engine imposes at load.

## Undo

### The join is one step, and undoing it disconnects

**Seen.** Cmd+Z on "Sync with Tether" undoes everything the join changed and leaves, so the undone changes never reach the files (`plugin/History.luau`). The pieces each answer a quirk of `ChangeHistoryService`:

1. **A recording cannot nest.** `TryBeginRecording` returns nil while another is open. The join opens its recording at `bind` and commits it at `joined`, and `History.recorded` applies patches inside it without recording them separately. A live patch's own recording is committed even when applying it errors, so one failed patch cannot leave a recording open and block every later one.
2. **Unrecorded changes fold into the next recording.** What Studio and other plugins change while a place loads would otherwise become part of the join's step. `History.beginJoin` first commits an empty recording, which takes them as a step of its own ("Before syncing with Tether"). An empty recording with nothing pending makes no step.
3. **`Destroy` cannot be undone.** Every removal tether makes (`bind`'s destroy, a patch's removals, `replace`) sets `Parent = nil` instead.
4. **Script sources are not in the undo history.** Neither a `Source` write nor `UpdateSourceAsync` makes an undo step. `Apply.patch` reports each source it overwrote with its value before; undoing the join writes back each one whose source is still what the join wrote.
5. **`OnUndo` fires after the undone changes and before capture's next flush.** The session leaves there and clears `reconnectTo`, so the undone changes are dropped with the binding and the sweep does not join again.

Undoing a files-win join does not touch the files; a studio-wins join changed the files, and undoing it in Studio does not change them back.

### Writes that change nothing are skipped

**Seen.** `Apply`'s `set` reads the property first and writes only when the value differs. A write of an equal value still enters the open recording and raises `ItemChanged`. Skipping it keeps the join's undo step to what actually changed and spares capture an echo.

### Undoing a live patch undoes it in the files

**Seen.** Each live patch from the files is one "Tether" step. Undoing a removal puts the instance back, capture sends it as an addition, and the file is written again, byte for byte the same on both the test place and AnimeExpeditions. That is intended: an undo in Studio is an edit in Studio.

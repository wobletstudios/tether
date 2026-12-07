# Terrain

Terrain is not synced yet. The walk skips `Workspace.Terrain`, so it is neither written to files nor touched in Studio, and a place tether builds has empty terrain. Support is being added, along the design below.

What experiment 15 found, one run on Studio 0.749, 2026-12-05 (`harness run terrain` in `spikes/`):

- An empty terrain serializes to 3,527 bytes with `SerializeInstancesAsync`. `rbx_binary` reads it as one `Terrain`, with `SmoothGrid`, `PhysicsGrid` and `MaterialColors` among its properties.
- After a 16-stud cube is filled, it serializes to 3,669 bytes, so the bytes follow the voxels.
- A voxel edit raises neither `Terrain.Changed` nor `game.ItemChanged`.
- `DeserializeInstancesAsync` returns a `Terrain`, and parenting it fails: "Cannot change Parent of type Terrain".

What the `voxels` experiment found, one run on Studio 0.749, 2026-12-06 (`harness run voxels` in `spikes/`, on a generated terrain 512 studs wide, 308,436 cells):

- Serializing it gives 9,659 bytes, the same bytes on each of five runs, in 26.6 ms on average and 57.9 ms at most. Comparing two serializations takes under 0.1 ms.
- Setting `WaterColor` raises `Changed(WaterColor)` and `ItemChanged(WaterColor)`. `SetMaterialColor` raises no signal. Both change the serialized bytes.
- A route that loads it exactly: `DeserializeInstancesAsync` on the bytes, `CopyRegion(copy.MaxExtents)` on the copy (2 ms), `Clear` on the live terrain, `PasteRegion(region, copy.MaxExtents.Min, true)` (2 ms), then `WaterColor` and each material colour copied from the copy. The live terrain then serializes to the same bytes it was loaded from.
- `rbx_binary` warns that `Terrain.VoxelGridAssetContentMap` has unknown type `0x23` and reads the rest. The bytes it writes back load by the same route to the same terrain, byte for byte.
- `ReadVoxels` on the copy was not measured: the experiment iterated its result wrongly.

The design:

- **Where it lives:** a `Terrain` node with `$path` under `Workspace` in the project file, so the terrain is pinned like anything else the project names. The node must be called `Terrain` and its file must hold a `Terrain`. Without such a node, terrain stays left alone.
- **Stored as:** Studio's serialized bytes, unchanged, in that one model file.
- **Detected:** the plugin serializes the terrain and compares the hash, every second, waiting longer after a slow serialize: the interval is the larger of 1 s and 20 times the last serialize, so detection takes at most about 5% of the time. A changed hash sends the bytes as the terrain's copy, which the CLI compares like any other copy.
- **Loaded:** a patch that changes the terrain's voxels replaces it by the route above, since a script cannot write those properties.
- **Conflicts:** per property, like any instance. There is no merge of voxels.

Not known:

- What serializing AnimeExpeditions's terrain costs. Measure it on its `tether` branch.
- Whether `VoxelGridAssetContentMap` is ever filled in. It is recorded as lost, so a model file keeps it (written by in-place patch), but `tether build` drops it, warns on each build, and fails under `--strict`. If it matters, `build` has to write Studio's bytes for the terrain instead of going through rbx-dom.
- Whether properties other than `WaterColor` and the material colours, such as `WaterReflectance` or `Decoration`, raise signals. The load copies them from the copy regardless.

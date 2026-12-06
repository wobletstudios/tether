# Terrain (not now)

Terrain is not synced. The walk skips `Workspace.Terrain`, so it is neither written to files nor touched in Studio, and a place tether builds has empty terrain.

Not now: base functionality comes first, and neither half of a terrain sync has a known route.

What experiment 15 found, one run on Studio 0.749, 2026-12-05 (`harness run terrain` in `spikes/`):

- An empty terrain serializes to 3,527 bytes with `SerializeInstancesAsync`. `rbx_binary` reads it as one `Terrain`, with `SmoothGrid`, `PhysicsGrid` and `MaterialColors` among its properties.
- After a 16-stud cube is filled, it serializes to 3,669 bytes, so the bytes follow the voxels.
- A voxel edit raises neither `Terrain.Changed` nor `game.ItemChanged`.
- `DeserializeInstancesAsync` returns a `Terrain`, and parenting it fails: "Cannot change Parent of type Terrain".

A route to try:

1. Detect: serialize the terrain on a timer, hash the bytes, and export when the hash changes. Once a second is the starting idea.
2. Store: Studio's bytes in one model file, like any other model.
3. Load: unsolved. Untried candidates are `CopyRegion` on the deserialized copy with `PasteRegion` on the live terrain, and `ReadVoxels` with `WriteVoxels`.

Not known:

- What serializing a real terrain costs. A serialize call takes at least one frame.
- Whether any API moves voxels out of a deserialized `Terrain`.
- Whether Terrain's ordinary properties, such as `WaterColor`, raise change signals. Only a voxel edit was tried.
- Whether `tether build` can carry terrain. Roblox's [fully managed Rojo guide](https://create.roblox.com/docs/projects/rojo/fully-managed) says syncback in Rojo 7.7.1 cannot decode `Terrain.VoxelGridAssetContentMap` and drops it, and tether reads with the same library.

Revisit when a project that uses terrain moves to tether.

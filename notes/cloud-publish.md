# Publishing through Open Cloud (not now)

An exact release with no Studio: the engine loads every model file, so nothing depends on how current rbx-dom is.

1. Build the place without models, so rbx-dom writes only scripts, folders and services.
2. Upload it, and upload the model files as one binary input.
3. A Luau execution task deserializes each model, parents it, and saves the place.

Not now: `tether build` through rbx-dom covers releases from day one, and this sends every model's bytes to the task on each release.

What the [Luau execution page](https://create.roblox.com/docs/cloud/reference/features/luau-execution.md) says, read 2026-12-05:

- A binary input is at most 100 MiB and is valid for 15 minutes.
- A task can "use SerializationService to deserialize RBXM content" and "save changes using SavePlaceAsync".
- A task runs for at most 5 minutes, and a script is at most 4 MB.
- 5 new tasks and 5 new binary inputs per minute.

Not known:

- Whether a place saved by a task can become the live version.
- Whether `SavePlaceAsync` works on a large place. One [forum report](https://devforum.roblox.com/t/assetservicesaveplaceasync-fails-with-form-data-is-null-if-the-place-exceeds-8-mib/4859850) has it failing above about 8 MiB.
- Whether every model loads inside 5 minutes.
- How Refs across files resolve inside a task.

Revisit when a release ships without something rbx-dom dropped, and it mattered.

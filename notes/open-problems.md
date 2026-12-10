# Open problems

Problems found in the code while the walkthroughs in `notes/how-tether-works.md` were written. None is fixed. Each entry says what a user would see, where the cause is, and how it could be fixed; where there is a real choice the options are numbered and one is recommended.

How each was established:

- **Reproduced**: a throwaway test showed it.
- **Read**: confirmed by reading the code named.
- **Reported**: one reading of the code said so and nobody checked it again. Treat it as a lead.

## Files or data can be lost or changed

### 3. A file rename can leave both the old and the new instance

**Reported.** Under `--auth studio`, renaming a file or changing its class is a removal plus an addition. When the removal is rejected because a window changed that instance since, the addition is still applied.

### 4. A script under a model file the project names is saved inside the model

**Reported.** `takes_children` allows additions under a `$path` that is a `.rbxm`, and `Layout::kept` keeps a pinned source as it is, so the file stays one model with the script inside. The repo's README states this as behaviour. Whether it should instead be refused, like other additions the files cannot hold, is undecided.

### 15. A part scaled very slightly off an axis is built unscaled

**Reproduced.** Studio saves some axis-aligned parts with a rotation scaled just off one, such as `0.9999967` on the diagonal. `tether build` writes it as exactly `1.0`, so a later unpack of Studio's save rewrites the file. The cause is in rbx-dom: `Matrix3::to_basic_rotation_id` (rbx_types 3.1.0) accepts a matrix within `approx_unit_or_zero`'s tolerance as a basic rotation, and rbx-binary then writes only the rotation's id. The fix belongs in rbx-dom: match a basic rotation exactly, as Studio does.

### 16. `Terrain.VoxelGridAssetContentMap` cannot be read

**Reproduced.** Studio saves it as type `0x23`, which rbx-binary 3.0.1, the newest, does not decode, so it is lost on every read of a place that holds it (see "Model files that are newer than tether" in the README). The fix is support for the type in rbx-dom.

### 17. Rewriting a model from nothing gives instances without a `UniqueId` a random one

**Reproduced**, by building AnimeExpeditions, emptying its `Source/DataModel` and unpacking the build, then comparing every model file with the one before by instance path. 974 of its 5,680 model files came back with other `UniqueId` values, such as `Workspace/NPCZones/GuildNPC/init.rbxm`.

rbx-binary stores a property once per class, as one column, so a built place gives every instance that held no `UniqueId` the type's default, nil. Reading the place back, rbx_dom_weak (4.2.0, `WeakDom::inner_insert`) replaces any `UniqueId` already in the dom with `UniqueId::now()`, so every nil after the first becomes a new random id, and the unpack writes it. `HistoryId` goes from absent to an explicit nil in the same files. Both are in `NEVER_COMPARED`, so a sync never writes them on their own; only a file written from nothing changes.

1. Leave `UniqueId` and `HistoryId` out of the files, as the derived caches are. Only if Studio gives an instance without one a new one on load, which has not been checked.
2. Keep them, and after reading a place put back nil where the file's `UniqueId` column held nil, so a generated id never reaches the files.

### 18. Link ids change when a model is written from nothing

**Reproduced** the same way: 561 model files came back with other `Rojo_Id` and `Rojo_Target_<Property>` values. A link takes its id from the file it replaces; with no file there, the writer gives a new one. The cause is from the walkthroughs, not read again in the code. A stable id, such as one made from the target's path, would make the files the same whatever is on disk.

### 19. Siblings whose names differ only in case can swap their file suffixes

**Reproduced** the same way: `Ground3` and `ground3` under `MaterialService/SchoolGrounds` and `MaterialService/SpiritCity`, and `Bird` and `BIRD` under an `Enel/Skill1/Meshes` folder, traded `.__2`. On a file system that ignores case they share a stem, and the suffixes follow the place's order of the children, which only the files on disk otherwise hold steady. Numbering them by something the instances keep, such as their exact names, would make it stable.

### 20. An unpack into an emptied folder leaves out `StarterCharacterScripts`

**Reproduced** the same way: `StarterPlayer/StarterCharacterScripts.model.json` was not written again. `StarterCharacterScripts` is among the classes `place::walk` never syncs, so its file lasts only as long as nobody deletes it. Whether its properties matter has not been checked.

### 21. A few model files differ after a rewrite from nothing for reasons not found

**Reported.** About 20 files of the comparison in 17 differ in `Humanoid` and part properties. They may be same-named siblings that the comparison, which matches instances by class, name and position among same-named siblings, paired the wrong way round.

## Feedback that is missing or misleading

### 5. An instance added where the files take no children stays in Studio

**Read.** It is not removed from Studio: it stays there, unbound and unsaved, with a notice in the window and the terminal.

1. Leave the instance in Studio, as now (recommended: destroying a user's new work is worse than not saving it).
2. Destroy it, so Studio always matches the files.

### 6. A test's name says the opposite of what it asserts

**Read.** `two_windows_setting_one_property_keep_the_first_to_arrive` asserts the second window's value. Every window counts as the Studio side, so under `--auth studio` neither conflicts with the other and the later one wins.

1. Rename the test to what happens (recommended).
2. Make windows conflict with each other whatever the authority.

### 7. Smaller ones

All **reported**.

- The rewrite note gives the reason "its instances were added, removed, moved or renamed" when the real reason is that the model became the target of a new link (`Files::write`, the `newly_linked` loop).
- Properties that become unreadable during a session, when a file is saved by a newer Studio, are not printed. Only `build` and the start of `serve` print them.
- The message for a `globIgnorePaths` that is not a list of text reads the wrong way round.
- `FromPlugin::Applied` is ignored, so what a window failed to apply is never shown.
- `outgoing::patch` drops an attribute it cannot serialise without saying so.
- `Files.lost` keeps old entries after a file is reread cleanly. Nothing reads them afterwards.
- The README says a saved file reaches Studio about 30 ms after the last write of a burst. A long burst is also cut every 250 ms (`LONGEST_BATCH`).

## The plugin

### 8. Smaller ones

All **reported**.

- A flush whose new instances are disturbed while it walks and serializes them (one is moved, or gets a new child) sends nothing and starts again at the next flush. Something that keeps adding under a large new subtree, such as a plugin building it step by step, restarts the flush each time, and nothing reaches the files until it stops.
- `Shallow.copy` failing for a changed instance skips its carrier without a word, so that change never reaches the files.
- Capture can send a change with a base older than a patch the window is in the middle of applying.
- `bind` carries the current revision, sent before the catch-up patches that follow it are applied, so an early change can claim a base it has not reached.
- A reference to an instance a window has not bound is set to nil in that window.
- A cleared property with no default in the reflection database is not sent to Studio.
- Binding by shape pairs the instances below a root by position, which holds only if Studio keeps child order through a save and a load.

## The server, the sourcemap and the watcher

All **reported**, except the last, which is **read**.

- A socket's reader thread writes pong and close frames on the stream the writer thread uses, with no lock between them, so two frames could interleave. Studio sent no ping in any session measured, so only the reply to Studio's close can land inside a message, and Studio has stopped taking messages by then.
- A sourcemap path outside the project folder (a `$path` with `..`) is written with its root, which doubles the leading `/` on Unix.
- A meta file appearing or disappearing beside a script changes which files the sourcemap lists, but does not mark the sourcemap stale.
- When `$path` names a single file, only that file is watched, so a meta file beside it is never noticed.
- After a case-only rename from Studio, `Files::as_spelled_on_disk` recognises the watcher's report of the old spelling only when tether's recorded paths are canonical. A `$path` that goes through a symlink is not, and there the old spelling reads as a new file.

## Large places

Measured on AnimeExpeditions: 300,892 instances, 17,045 files.

### 9. A restarted serve runs the whole first sync again

**Read.** A window whose socket drops resumes its session when it reconnects to the same `serve` ([A window resuming](how-tether-works.md#a-window-resuming)). A restarted `serve` gives every instance new ids and knows no session, so the plugin walks the place, uploads every synced root and the CLI compares all of it with the tree: about 4.8 s on AnimeExpeditions, 2.1 s of it uploading. Edits made in Studio meanwhile are found by that comparison, so nothing is lost; the cost is time.

1. Make the first sync cheaper: upload only roots whose shape differs from the tree, and bind the rest by shape as `--open` does. It trusts the shape alone for every root whose structure matches, so property edits made while disconnected would be missed unless the plugin also sends a cheap fingerprint of each root.
2. Leave it: a restart is something the user does on purpose.

### 13. A full join still holds a few frames

**Measured** on AnimeExpeditions (300,813 instances) with Studio focused. Each serializer call holds at most 8,000 instances ([segments](how-tether-works.md#segments)) and every long loop yields after 4 ms. A full join after restarting `serve` takes 4.8 s; its longest frames are 48 to 65 ms. What remains are single engine calls that cannot be split or moved off the main thread ([quirk](quirks.md#studio-serializes-and-deserializes-on-the-main-thread-only)): one segment's serialization, and the terrain snapshot capture takes when it starts. This is accepted for now.

Each segment is sent as a [part](how-tether-works.md#part) of its own and up to four serializer calls start a frame; the 4.8 s was measured when the segments were joined into one 58 MB message, and a full join of that place has not been measured with parts.

The files going into an emptied window, which used to pause for 3.3 s in all, has not been measured since segments.

### 14. A joint to an instance a join does not fetch has not been run

**Read.** A join fetches only the spans whose shape differs from the files. When a fetched `Weld`, `Motor6D` or attachment constraint joins an instance outside them, Studio leaves the joint out of a call that holds it as it is ([quirk](quirks.md#a-joint-is-left-out-when-what-it-joins-is-not-serialized-with-it)). `Segments.pack` sends such a joint as a copy in a piece of its own, and `Upload.fetch` names its target by place as an [outward reference](how-tether-works.md#outward-reference). The same cut keeps a pasted weld in a live change, which was seen; in a join it has not been run in Studio.

## Windows

tether has never run on Windows. These come from reading the code against how Windows behaves.

### 12. Other Windows risks

**Read.**

- **Lost watcher events on Windows.** When the system says events were lost, `watch::start` reports every watched folder and tether rereads them whole; macOS (`MustScanSubDirs`) and Linux (`IN_Q_OVERFLOW`) say so through `notify`. On Windows they do not reach tether. `notify` 8.2.2 watches with `ReadDirectoryChangesW` and a 16 KB buffer per folder, and a branch switch or a large `unpack` can overflow it. Windows then completes the read with zero bytes, which `notify` parses as one entry it does not recognise and drops, so nothing is reported; an error code it does not know makes it stop watching that folder, with only a log line.
- **Path length.** On AnimeExpeditions's `tether` branch, where `syncbackRules.models` keeps deep subtrees in one file, the longest path in the repo is 165 characters. Behind a usual clone folder such as `C:\Users\name\Documents\GitHub\AnimeExpeditions\` that is about 215, under Windows' 260, so git's `core.longpaths` is not needed. A clone folder about 95 characters deep, or a new instance with a long name deep in a folder tree, would pass it.

## Not yet checked in Studio

- The format of Studio's `.lock` file. `studio::holds_open` assumes the first number in it is a process id.
- Whether `Instance.fromExisting` copies `Source`, attributes and tags. `Shallow.copy` sets them by hand.
- Whether `SerializeInstancesAsync` leaves out an instance with `Archivable` off. If it does, the delivery no longer fills the positions the plugin walked, and the CLI drops the window: "the plugin listed different pieces than it sent" for the carrier of a bound instance switched to `Archivable` off, "Studio serialized fewer instances than the plugin walked" for one inside a new subtree switched to `Archivable` off after the flush walked it.
- A first sync that fetches all of AnimeExpeditions under protocol 8. A fetch of 1,153,964 instances ran on a scratch place (13.5 s, every instance in the files); in AnimeExpeditions only a first sync that fetched nothing has run with parts and a [delivery](how-tether-works.md#delivery).
- A window resuming with a change in flight tether never received, which sends its parts and header again.
- A flush that starts again because its new instances were disturbed (`putBack`).
- Sending a large drop with Studio at 120 or at 15 frames a second. The serializer calls are paced per frame, measured at 60.
- Whether putting back a rejected change with `replace` destroys an instance after a Studio-wins first sync. `Apply`'s `replace` destroys the old instance after moving its children, and the README says such a sync destroys nothing in Studio.
- Whether rbx-binary orders a dom's children as the file's PRNT chunk lists them. `patch::paired` assumes it and checks only class names and child counts.

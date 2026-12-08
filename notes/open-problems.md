# Open problems

Problems found in the code while the walkthroughs in `notes/how-tether-works.md` were written. None is fixed. Each entry says what a user would see, where the cause is, and how it could be fixed; where there is a real choice the options are numbered and one is recommended.

How each was established:

- **Reproduced**: a throwaway test showed it.
- **Read**: confirmed by reading the code named.
- **Reported**: one reading of the code said so and nobody checked it again. Treat it as a lead.

Nothing here was observed in Studio, because the plugin has not been run there yet.

## Files or data can be lost or changed

### 3. A file rename can leave both the old and the new instance

**Reported.** Under `--auth studio`, renaming a file or changing its class is a removal plus an addition. When the removal is rejected because a window changed that instance since, the addition is still applied.

### 4. A script under a model file the project names is saved inside the model

**Reported.** `takes_children` allows additions under a `$path` that is a `.rbxm`, and `Layout::kept` keeps a pinned source as it is, so the file stays one model with the script inside. The repo's README states this as behaviour. Whether it should instead be refused, like other additions the files cannot hold, is undecided.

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
- `server::client::outgoing` drops an attribute it cannot serialise without saying so.
- `Files.lost` keeps old entries after a file is reread cleanly. Nothing reads them afterwards.
- The README says a saved file reaches Studio about 30 ms after the last write of a burst. A long burst is also cut every 250 ms (`LONGEST_BATCH`).

## The plugin

### 8. Smaller ones

All **reported**.

- If `shallowCopy` fails for a new instance, the instance keeps a provisional id that is never sent, and nothing resolves it.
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

### 9. Reconnecting runs the whole first sync again

**Read.** When the socket closes, the plugin's `forget` (`plugin/Session.luau`) clears every binding and stops capture, and the CLI drops the client. Reconnecting is a new first sync: the plugin walks the place, serializes every synced root in one `SerializeInstancesAsync` call and uploads it, and the CLI compares all of it with the tree. Binding by shape skips the upload only for a place `--open` built. Edits made in Studio while disconnected are found by that comparison, so nothing is lost; the cost is time. A disconnect happens when Studio or the laptop sleeps, when the socket drops, and whenever `serve` is restarted.

1. Measure the first sync on AnimeExpeditions before choosing. If it takes a few seconds, keep it as it is (recommended first step).
2. Resume a dropped socket. The CLI keeps a closed client's ids and revision for a while, keyed by a session token sent in `welcome`. The plugin keeps its bindings and leaves capture armed while offline. On reconnect it sends `hello` with the token and its revision. When the journal still reaches back to that revision, the CLI sends the patches since then and the plugin sends what it captured, so nothing is walked or uploaded. Otherwise it falls back to a first sync. This covers sleep and dropped sockets. A restarted `serve` gives every instance new ids, so it still needs a first sync.
3. Make the first sync cheaper instead: upload only roots whose shape differs from the tree, and bind the rest by shape as `--open` does. This also helps a restarted `serve`. It trusts the shape alone for every root whose structure matches, so property edits made while disconnected would be missed unless the plugin also sends a cheap fingerprint of each root.

### 13. Syncing AnimeExpeditions's files into an empty place stalls in several places

**Measured** on AnimeExpeditions's `tether` branch (300,813 instances), with frames of 50 ms or more counted as pauses. The goal is a sync that stays smooth in any case, however large the place or the change.

| Case | Join | Longest frame | Paused in all |
| --- | --- | --- | --- |
| tether builds the place and opens it | 1.3 s | 56 ms | 0.1 s |
| The files go into an emptied window | 4.7 s | 1,010 ms | 3.3 s |
| A window that already matches reconnects | 3.9 s | 732 ms | 1.1 s |

The pauses come from single engine calls, each one frame:

- **One payload.** An emptied window gets one 157 MB payload, and `DeserializeInstancesAsync` holds the frame for 752 ms.
- **One parenting per added root.** Parenting `ServerScriptService.ToDispatch` (157,175 instances) takes 718 ms; `ServerStorage.AnimEditorSavesArchive_20261017` 179 ms and `ServerStorage.Assets` 169 ms.
- **A reconnect uploads the whole place.** Without a built place to trust, the window serializes all 109 synced roots (621 ms in one frame), and the CLI compares them for 1.4 s.
- **False differences.** A window that matches the files is still sent 1,119 updates on each reconnect, and the 630 whose property a plugin cannot write are replaced: `ParticleEmitter.TextureContent` (407), `Texture.TexturePackContent` (242), `MaterialVariant.TexturePackContent` (217), `Decal.ResampleMode` (119), `MeshPart.PivotOffset` (61), `Atmosphere.StartDistance` (43), `CFrame` of bones, attachments and a part (18), `Actor.SlimNormalizationData` (5), `Sky` textures (6), one `ObjectValue.Value`.
- **Echoes after a join.** After the files go into an emptied window, Studio sends about 500 copies over 2.5 s that differ from nothing, and the terrain is read back and its file written twice with the same bytes.
- **Studio moves a rig.** After a reconnect Studio changes `Workspace.Workplate.Units.Rukia_Bankai.HumanoidRootPart.CFrame`, and tether writes `Rukia_Bankai.rbxm`.

The reference lookup for a [replace](how-tether-works.md#how-a-property-travels) was one such: walking the tree for references to a replaced instance took about 150 ms on a 330,000-instance tree, and an index kept by the tree (`Tree::referrers`) answers in under a microsecond, for about 25 ms more when the tree is built. Other walks of the whole tree on each change are candidates for the same treatment.

### 14. A joint to an instance a join does not fetch fails the join

**Read**, from the joint quirk, which was seen. A join fetches only the spans whose shape differs from the files. When a fetched `Weld`, `Motor6D` or attachment constraint joins an instance outside them, Studio leaves the joint out of the serialization ([quirk](quirks.md#a-joint-is-left-out-when-what-it-joins-is-not-serialized-with-it)), and `Client::fetched` stops the join with `Studio serialized … with N children where the plugin walked N+1`. It has not been seen on AnimeExpeditions, whose joints have so far always been fetched with what they join.

1. Serialize each instance such a joint refers to along with it, as a companion the CLI drops after reading, so the joint survives; the reference itself already travels by place.
2. Fetch the span of what the joint refers to as well, so the target is sent.

## Windows

tether has never run on Windows. These come from reading the code against how Windows behaves.

### 12. Other Windows risks

**Read.**

- **Lost watcher events on Windows.** When the system says events were lost, `watch::start` reports every watched folder and tether rereads them whole; macOS (`MustScanSubDirs`) and Linux (`IN_Q_OVERFLOW`) say so through `notify`. On Windows they do not reach tether. `notify` 8.2.2 watches with `ReadDirectoryChangesW` and a 16 KB buffer per folder, and a branch switch or a large `unpack` can overflow it. Windows then completes the read with zero bytes, which `notify` parses as one entry it does not recognise and drops, so nothing is reported; an error code it does not know makes it stop watching that folder, with only a log line.
- **Path length.** On AnimeExpeditions's `tether` branch, where `syncbackRules.models` keeps deep subtrees in one file, the longest path in the repo is 165 characters. Behind a usual clone folder such as `C:\Users\name\Documents\GitHub\AnimeExpeditions\` that is about 215, under Windows' 260, so git's `core.longpaths` is not needed. A clone folder about 95 characters deep, or a new instance with a long name deep in a folder tree, would pass it.

## Not knowable until the plugin runs in Studio

- The format of Studio's `.lock` file. `studio::holds_open` assumes the first number in it is a process id.
- The `Host` and `Origin` headers Studio sends. The endpoint refuses any request with an `Origin`.
- Whether `DeserializeInstancesAsync` returns roots and children in file order. Binding and carriers are matched by position.
- Whether `game.ItemChanged` reports attribute and tag changes. Capture assumes it does not and watches the selection instead.
- Whether `Instance.fromExisting` copies `Source`, attributes and tags. `shallowCopy` sets them by hand.
- Whether `SerializeInstancesAsync` leaves out an instance with `Archivable` off. If it does, a bound instance switched to `Archivable` off makes the CLI drop the window with "the plugin listed a different number of copies than it sent".
- Whether putting back a rejected change with `replace` destroys an instance after a Studio-wins first sync. `Apply`'s `replace` destroys the old instance after moving its children, and the README says such a sync destroys nothing in Studio.
- Whether rbx-binary orders a dom's children as the file's PRNT chunk lists them. `patch::paired` assumes it and checks only class names and child counts.

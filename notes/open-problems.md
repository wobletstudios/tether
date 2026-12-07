# Open problems

Problems found in the code while the walkthroughs in `notes/how-tether-works.md` were written. None is fixed. Each entry says what a user would see, where the cause is, and how it could be fixed; where there is a real choice the options are numbered and one is recommended.

How each was established:

- **Reproduced**: a throwaway test showed it.
- **Read**: confirmed by reading the code named.
- **Reported**: one reading of the code said so and nobody checked it again. Treat it as a lead.

Nothing here was observed in Studio, because the plugin has not been run there yet.

## Files or data can be lost or changed

### 1. A Studio-wins first sync forgets `ignoreUnknownInstances`

**Read.** After the default first sync, instances Studio adds under an open node below a service start being saved, and the setting is dropped from a meta file the next time tether rewrites it. Studio's upload never fills `fragment.open`, so `Difference::toward_tree` (`cli/src/core/compare.rs`) sets `open = Some(false)` on every paired node.

1. A window's patch never carries the open mark, since Studio has no way to express it (recommended: it makes the mistake impossible).
2. `Client` copies the tree's open marks onto the paired fragment nodes before comparing.

### 2. A case-only rename made by hand adds a second instance

**Read, not reproduced.** On a filesystem that ignores case, renaming `Maths.luau` to `maths.luau` in Finder or an editor makes the watcher report both spellings. `Files::changed` (`cli/src/files.rs`) reads the new spelling as a new file, and never removes the old instance, because its path still opens. The tree ends with `Maths` and `maths` backed by one file.

Fix: in `Files::changed`, a known path whose on-disk spelling has changed is treated as gone.

### 3. A file rename can leave both the old and the new instance

**Reported.** Under `--auth studio`, renaming a file or changing its class is a removal plus an addition. When the removal is rejected because a window changed that instance since, the addition is still applied.

### 4. A script under a model file the project names is saved inside the model

**Reported.** `takes_children` allows additions under a `$path` that is a `.rbxm`, and `Layout::kept` keeps a pinned source as it is, so the file stays one model with the script inside. The repo's README states this as behaviour. Whether it should instead be refused, like other additions the files cannot hold, is undecided.

## Feedback that is missing or misleading

### 5. Refused Studio changes are shown only in the Tether window

**Read.** `Session::heard` (`cli/src/commands/serve.rs`) sends the notes from `Files::fitted` to the window that made the change and not to the terminal. Three cases say less still:

- A property edit on a node declared in the project file is put back with no notice.
- An instance added where the files take no children is not removed from Studio. It stays there, unbound and unsaved, with a notice.
- A step `Core::accept` rejects (a conflict with another origin) is put back with no notice.

Fix for the first and third: add the notices, and print every such note in the terminal as well. For the second there is a choice:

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

- If `Apply.patch` raises, the undo recording it opened is never closed.
- If `shallowCopy` fails for a new instance, the instance keeps a provisional id that is never sent, and nothing resolves it.
- Capture can send a change with a base older than a patch the window is in the middle of applying.
- `bind` carries the current revision, sent before the catch-up patches that follow it are applied, so an early change can claim a base it has not reached.
- A reference to an instance a window has not bound is set to nil in that window.
- A cleared property with no default in the reflection database is not sent to Studio.
- Binding by shape pairs the instances below a root by position, which holds only if Studio keeps child order through a save and a load.

## The server, the sourcemap and the watcher

All **reported**, except the last, which is **read**.

- A socket's reader thread writes pong and close frames on the stream the writer thread uses, with no lock between them. Two frames could interleave.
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

### 10. The sourcemap lists every instance, including the inside of model files

**Read and measured.** `sourcemap::written` (`cli/src/sourcemap.rs`) writes every instance in the tree. On AnimeExpeditions that is 17 MB and 300,892 nodes. Rojo's `sourcemap`, which AnimeExpeditions runs today, lists only scripts and their ancestors unless given `--include-non-scripts`. The same filter on tether's tree gives 1.3 MB and 8,330 nodes. Leaving out only the inside of model files gives 2.9 MB and 18,920 nodes.

The size matters twice. luau-lsp reloads the whole file each time it changes. And `serve --sourcemap` rebuilds the whole text on the loop thread after every addition, removal, move or rename, including one inside a model file, so a large map holds up the loop that applies edits.

1. List scripts and their ancestors by default, with `--include-non-scripts` for the full tree, as Rojo does. Also mark the map stale only when a change touches a script or an ancestor of one (recommended: it is what luau-lsp users already have, and most Studio edits then cost nothing).
2. List every instance outside model files. This keeps completion for folders and models a project stores as files, at about twice the size of option 1.
3. Keep the full tree and build it off the loop thread. This keeps every instance for completion, but luau-lsp still reloads 17 MB.

## Windows

tether has never run on Windows. These come from reading the code against how Windows behaves.

### 11. Numbered siblings can collide with NTFS short names

**Read, not reproduced.** NTFS gives a file or folder whose name does not fit the old 8.3 format a short alias such as `FLOWER~2`. Short names are created by default on the system drive, where most clones live. Windows matches a path against both the long names and these aliases. tether numbers same-named siblings `Name~2`, `Name~3` (`names::among`, `cli/src/files/names.rs`), and a folder or a file with a three-letter ending named that way has the same shape as an alias.

Example: a folder holds folders `FlowerAEL1` and `FlowerAEL2` (aliases `FLOWER~1` and `FLOWER~2`) and two folders named `Flower`. tether writes the second `Flower` as `Flower~2`. Windows resolves that path to `FlowerAEL2`, so `create_dir_all` succeeds without creating anything, and the second `Flower`'s files are written into `FlowerAEL2`. Folders are the exposed case: a `.luau` or `.rbxm` name never fits 8.3 because the ending is four letters, so it cannot equal an alias, and the new `.txt` form is exposed in the same way as folders. AnimeExpeditions has 34 numbered folders, 10 of them eight characters or shorter, like `Model~5`. Rojo+ moved off `~N` for this reason in `7.7.1-horse.2.15`.

Any number marker without `~` is safe, because every generated alias contains one.

1. Number with `.__2`, `.__3`, as Rojo+ does (recommended). A project moved from Rojo+ keeps its file names, and `Name.__2` cannot read as a script or model ending. `names::stem` would turn a real name ending in `.__` and digits into `_` and digits, as it does with `~` today.
2. Number with `__2` and no dot. This is shorter, but `_` is also the stand-in for refused characters, so `Part_2` and `Part__2` would be hard to tell apart.
3. Keep `~N` and on Windows ask `GetShortPathNameW` whether a candidate is an alias. That is Windows-only code, and it still breaks when another program later creates a file whose alias is taken.

With options 1 and 2 the reader should keep reading `~N`, so existing files load in order; a stem stays until its instance is renamed, so old names change only as instances are touched.

### 12. Other Windows risks

**Read.**

- **Lost watcher events.** `notify` watches with `ReadDirectoryChangesW` and a 16 KB buffer per folder. A branch switch or a large `unpack` can overflow it. Windows then reports no paths for that batch, or fails the read, and `notify` stops watching that folder with only a log line. `watch.rs` drops `notify`'s errors and never checks `need_rescan`, so tether keeps running with files it did not reread. The fix is to rescan the folder, or the project, when an event batch is lost.
- **A failed write is not retried.** `Files::write` (`cli/src/files/write.rs`) writes with `fs::write` and only notes an error. On Windows, an editor, antivirus or the search indexer holding the file open makes a write or rename fail for a moment. The file then stays stale until that instance changes again. The fix is a short retry, then a note in the terminal.
- **Path length.** Under `Source/DataModel`, AnimeExpeditions has 144 paths longer than 200 characters, and the longest is 223. With a usual clone folder such as `C:\Users\name\Documents\GitHub\AnimeExpeditions\` in front, the longest pass 260. Rust's standard library handles long paths itself, but git needs `core.longpaths` and some editors and tools still stop at 260. `syncbackRules.models` keeps a deep subtree in one file; the README should name the git setting.

## Not knowable until the plugin runs in Studio

- The format of Studio's `.lock` file. `studio::holds_open` assumes the first number in it is a process id.
- The `Host` and `Origin` headers Studio sends. The endpoint refuses any request with an `Origin`.
- Whether `DeserializeInstancesAsync` returns roots and children in file order. Binding and carriers are matched by position.
- Whether `game.ItemChanged` reports attribute and tag changes. Capture assumes it does not and watches the selection instead.
- Whether `Instance.fromExisting` copies `Source`, attributes and tags. `shallowCopy` sets them by hand.
- Whether `SerializeInstancesAsync` leaves out an instance with `Archivable` off. If it does, a bound instance switched to `Archivable` off makes the CLI drop the window with "the plugin listed a different number of copies than it sent".
- Whether putting back a rejected change with `replace` destroys an instance after a Studio-wins first sync. `Apply`'s `replace` destroys the old instance after moving its children, and the README says such a sync destroys nothing in Studio.
- Whether rbx-binary orders a dom's children as the file's PRNT chunk lists them. `patch::paired` assumes it and checks only class names and child counts.

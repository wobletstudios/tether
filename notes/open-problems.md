# Open problems

Problems found in the code while the walkthroughs in `notes/how-tether-works.md` were written. None is fixed. Each entry says what a user would see, where the cause is, and how it could be fixed; where there is a real choice the options are numbered and one is recommended.

How each was established:

- **Reproduced**: a throwaway test showed it.
- **Read**: confirmed by reading the code named.
- **Reported**: one reading of the code said so and nobody checked it again. Treat it as a lead.

Nothing here was observed in Studio, because the plugin has not been run there yet.

## Files or data can be lost or changed

### 1. A rename in Studio to a name with the same file name is not written

**Reproduced.** Renaming `a/b` to `a?b` leaves `a_b.meta.json` saying `"name": "a/b"`, so the next read brings the old name back. Both names give the stem `a_b`, so the instance keeps its file, and `Files::write` skips an instance that keeps its file unless it is touched. `Files::renamed` (`cli/src/files/write.rs`) queues the instance for a layout but does not mark it touched.

Fix: `Files::renamed` marks the instance touched. `Files::respelled` already does this for a rename that only changes case, and that marking would then be redundant.

### 2. A Studio-wins first sync forgets `ignoreUnknownInstances`

**Read.** After the default first sync, instances Studio adds under an open node below a service start being saved, and the setting is dropped from a meta file the next time tether rewrites it. Studio's upload never fills `fragment.open`, so `Difference::toward_tree` (`cli/src/core/compare.rs`) sets `open = Some(false)` on every paired node.

1. A window's patch never carries the open mark, since Studio has no way to express it (recommended: it makes the mistake impossible).
2. `Client` copies the tree's open marks onto the paired fragment nodes before comparing.

### 3. Attributes of some types are deleted in Studio

**Read.** When an instance's attributes are sent to a window, attributes holding a `NumberSequence`, `ColorSequence`, `Font` or enum item disappear from that instance in Studio. `server::client::outgoing` sends only the values `wire::is_tagged_plainly` accepts, and `Apply.setAttributes` clears every attribute that was not sent.

1. Send the other attributes in the binary payload, on the carrier instance, the way non-JSON properties already travel (recommended; needs designing).
2. The plugin clears only attributes the CLI lists as removed. Nothing is deleted, but those types still do not sync.

### 4. Ctrl+C drops writes that are still waiting

**Read.** Studio edits from the last second, five at most, never reach their files when `serve` is stopped. They remain in Studio. `serve` has no signal handling, and `Files::write` runs only from the loop's timer.

Fix: catch the signal and write what is queued before exiting. The standard library cannot catch signals, so this needs a dependency such as `ctrlc`.

### 5. A rename onto the name of a file tether does not know leaves the instance without a file

**Read.** `Files::put` refuses to overwrite an existing file that is not in `seen`, and prints that it left the file alone. The stale sweep in `Files::write` then deletes the instance's old file anyway. The instance stays in the tree with no file. A file tether does not know is one excluded by `globIgnorePaths`, or created while `--mode studio` runs without a watcher.

1. When a write is refused, keep the old source and its file, and put the rename back in Studio (recommended).
2. Give the instance the next free numbered stem (`name~2`).

### 6. Renaming or moving a folder rewrites the model files below it

**Read.** A model that holds properties this tether cannot read loses them when a folder above it is renamed or moved in Studio, although the model did not change. Every instance below gets a new path, so `Files::write` treats each as a new file and writes it from the tree. tether prints the "was rewritten without" note for each.

1. Move the files on disk when only their path changes (recommended; this is what a case-only rename does now).
2. Copy the old file's bytes to the new path when the instance is otherwise untouched.

### 7. A case-only rename made by hand adds a second instance

**Read, not reproduced.** On a filesystem that ignores case, renaming `Maths.luau` to `maths.luau` in Finder or an editor makes the watcher report both spellings. `Files::changed` (`cli/src/files.rs`) reads the new spelling as a new file, and never removes the old instance, because its path still opens. The tree ends with `Maths` and `maths` backed by one file.

Fix: in `Files::changed`, a known path whose on-disk spelling has changed is treated as gone.

### 8. A file rename can leave both the old and the new instance

**Reported.** Under `--auth studio`, renaming a file or changing its class is a removal plus an addition. When the removal is rejected because a window changed that instance since, the addition is still applied.

### 9. A script under a model file the project names is saved inside the model

**Reported.** `takes_children` allows additions under a `$path` that is a `.rbxm`, and `Layout::kept` keeps a pinned source as it is, so the file stays one model with the script inside. The repo's README states this as behaviour. Whether it should instead be refused, like other additions the files cannot hold, is undecided.

## Feedback that is missing or misleading

### 10. Refused Studio changes are shown only in the Tether window

**Read.** `Session::heard` (`cli/src/commands/serve.rs`) sends the notes from `Files::fitted` to the window that made the change and not to the terminal. Three cases say less still:

- A property edit on a node declared in the project file is put back with no notice.
- An instance added where the files take no children is not removed from Studio. It stays there, unbound and unsaved, with a notice.
- A step `Core::accept` rejects (a conflict with another origin) is put back with no notice.

Fix for the first and third: add the notices, and print every such note in the terminal as well. For the second there is a choice:

1. Leave the instance in Studio, as now (recommended: destroying a user's new work is worse than not saving it).
2. Destroy it, so Studio always matches the files.

### 11. A test's name says the opposite of what it asserts

**Read.** `two_windows_setting_one_property_keep_the_first_to_arrive` asserts the second window's value. Every window counts as the Studio side, so under `--auth studio` neither conflicts with the other and the later one wins.

1. Rename the test to what happens (recommended).
2. Make windows conflict with each other whatever the authority.

### 12. Smaller ones

All **reported**.

- The rewrite note gives the reason "its instances were added, removed, moved or renamed" when the real reason is that the model became the target of a new link (`Files::write`, the `newly_linked` loop).
- Properties that become unreadable during a session, when a file is saved by a newer Studio, are not printed. Only `build` and the start of `serve` print them.
- The message for a `globIgnorePaths` that is not a list of text reads the wrong way round.
- `FromPlugin::Applied` is ignored, so what a window failed to apply is never shown.
- `server::client::outgoing` drops an attribute it cannot serialise without saying so.
- `Files.lost` keeps old entries after a file is reread cleanly. Nothing reads them afterwards.
- The README says a saved file reaches Studio about 30 ms after the last write of a burst. A long burst is also cut every 250 ms (`LONGEST_BATCH`).

## The plugin

### 13. A message that fails to decode stalls every later message

**Read.** `handle` in `plugin/Session.luau` runs `frame.decode` and `JSONDecode` outside its `pcall`. An error leaves `working` set, and the queue is never drained again.

Fix: decode inside the `pcall`.

### 14. Smaller ones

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

## Not knowable until the plugin runs in Studio

- The format of Studio's `.lock` file. `studio::holds_open` assumes the first number in it is a process id.
- The `Host` and `Origin` headers Studio sends. The endpoint refuses any request with an `Origin`.
- Whether `DeserializeInstancesAsync` returns roots and children in file order. Binding and carriers are matched by position.
- Whether `game.ItemChanged` reports attribute and tag changes. Capture assumes it does not and watches the selection instead.
- Whether `Instance.fromExisting` copies `Source`, attributes and tags. `shallowCopy` sets them by hand.
- Whether `SerializeInstancesAsync` leaves out an instance with `Archivable` off. If it does, a bound instance switched to `Archivable` off makes the CLI drop the window with "the plugin listed a different number of copies than it sent".
- Whether putting back a rejected change with `replace` destroys an instance after a Studio-wins first sync. `Apply`'s `replace` destroys the old instance after moving its children, and the README says such a sync destroys nothing in Studio.
- Whether rbx-binary orders a dom's children as the file's PRNT chunk lists them. `patch::paired` assumes it and checks only class names and child counts.

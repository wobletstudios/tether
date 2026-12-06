# Serve: a saved file reaches Studio

While `tether serve` runs, a file saved under the project is reread, turned into a [patch](README.md#patch) against the [tree](README.md#tree), accepted, and forwarded as a `patch` message to every live [window](README.md#window), whose plugin applies it to the place. It leaves behind a changed tree and [journal](README.md#journal), updated maps in the [files view](README.md#files-view), each live window made to match, and, when part of the file's change lost a conflict, the losing files queued to be rewritten from the tree.

## In and out

| | |
| --- | --- |
| Trigger | A filesystem event under a watched root while `serve` runs in `two-way` or `files` [mode](README.md#mode). In `studio` mode no watcher is started and this flow never runs. |
| Read | The changed files and the files around them, the tree, the journal. |
| Written | The tree and journal (through `Core::accept`); the files view's maps; when part of the change is [rejected](README.md#rejected), files queued for the next write; one `patch` message per live window; in Studio, the [instances](README.md#instance) the patch names. |
| Messages | On stderr and as a `warn` [notice](README.md#notice) to every live window: `the project file changed; restart tether to use it`, and any read error as `<path>: <problem>`. In the plugin's widget, one `Studio would not take <what>` warning per write Studio refused. |
| Reply | The plugin answers each `patch` with `applied`; the CLI ignores it. |

## Walkthrough

1. **`watch::start`** (files/watch.rs). Started once by `serve` (see [serve.md](serve.md)) with the roots `Files::watched` returns, and a callback that posts `Happened::Files(paths)` to the event loop.

   `Files::watched` (files.rs) lists the project file and the path of every recorded [source](README.md#source) whose [form](README.md#form) is not `Project`, then keeps only the outermost of them (`watch::covering`). The roots are fixed at start-up. A root that is a directory is watched recursively, a file non-recursively.

   ```text
   notify callback(event):
       if event is ok and not an access event:
           send every path in event.paths down the channel

   batching thread:
       while first = channel.recv():                  # blocks until a path arrives
           started = now; batch = [first]
           while now - started < LONGEST_BATCH (250 ms):
               match channel.recv_timeout(QUIET_FOR (30 ms)):
                   path         -> batch += path
                   timeout      -> break               # 30 ms without an event ends the batch
                   disconnected -> end the thread
           sort and deduplicate batch
           report(batch)                               # posts Happened::Files(batch)
   ```

   A batch closes 30 ms after its last event, or once 250 ms have passed since its first.

2. **`Session::files_changed`** (commands/serve.rs). Called by the loop for each batch ([serve.md](serve.md) owns the loop). All rereads of the batch are computed first, against the tree as it stands; then each [change](README.md#change) is accepted in turn.

   ```text
   files_changed(paths):
       changes = files.changed(paths, core.tree, core.journal.revision())
       for note in changes.notes:
           say("warn", note)                  # stderr "warn: <note>", and a notice to each live window
       for change in changes.changes:
           accepted = core.accept(Origin::Files, change.base, change.patch, &mut change.fragment)
           files.settled(core.tree, change.arriving, accepted.applied, core.journal.revision())
           files.restore(core.tree, accepted.rejected, now)
           forward(accepted.applied)
   ```

3. **`Files::changed`** (files.rs). Filters the batch down to paths that really changed, maps each to the [entry](README.md#entry) that must be reread, and rereads each entry once.

   ```text
   changed(paths, tree, revision):
       entries = []
       for path in paths:
           path = as_spelled_on_disk(path)
           now = hash of the file's bytes, or None when it cannot be read (gone, a directory)
           was = seen[path]
           if path is a file and now == was: skip              # contents unchanged
           if path does not exist and was is None and by_path has no path: skip
           if now is None: forget seen[path]
           if path == project file:
               notes += "the project file changed; restart tether to use it"; skip
           entries += entry_of(path), when it maps to one
       for entry in watch::covering(entries):                  # outermost entries only
           match reread(entry, tree, revision):
               Ok(Some(change)) -> changes += change
               Ok(None)         -> nothing
               Err(problem)     -> notes += problem
   ```

   `as_spelled_on_disk(path)` exists for filesystems that ignore case. After a file is renamed from `Maths.luau` to `maths.luau`, the watcher reports both spellings, and both still open the file. A reported path that is neither in `seen` nor in `by_path` is passed through `fs::canonicalize`, which gives the name as the folder stores it; when that name is one tether knows, it is used in place of the reported one. Without this the old spelling would read as a new file beside the renamed one.

   [Seen](README.md#seen) holds the hash of each file as tether last read or wrote it. Because the writer stores the hash of every file it writes ([serve-studio-to-files.md](serve-studio-to-files.md)), tether's own writes arrive here with `now == was` and are dropped, so they do not [echo](README.md#echo) back as file changes.

4. **`Files::entry_of`** (files.rs). Maps a changed path to the file or folder whose reading produces the instance it belongs to, and climbs to the outermost path the files view does not yet know.

   ```text
   entry_of(path):
       name = file name of path
       if name == ".gitkeep": None
       if name starts with "." or the project ignores path: None
       named = forms::named(name)                     # stem and kind from the ending, or None
       entry =
           named with stem "init"           -> the folder holding it          # init.luau, init.meta.json, init.rbxm
           named of kind Meta (X.meta.json) -> the known path in the same folder whose source's meta file is path;
                                               else the first file in the folder with stem X that is not a meta file;
                                               else None
           any other named file             -> path
           not named, and path is a directory or by_path knows it -> path
           otherwise                        -> None
       if by_path knows entry: return entry
       loop:                                          # a new file or folder: find where it joins
           parent = parent folder of entry, else None
           if by_path knows parent:
               return entry if parent's source has a folder (a directory or a nested script or model), else None
           entry = parent
   ```

   `by_path` maps each recorded source path to its [id](README.md#id). A new file deep inside new folders maps to the topmost new folder, so the whole new branch is read as one subtree. `watch::covering` then drops any entry inside another entry of the same batch.

5. **`Files::reread`** (files.rs). Reads the entry again with `Reader::at` (files/read.rs) and turns what it finds into one change. `Reader::at` reads a path the project file names as that project node, and any other path as a file or directory entry, in the same way the project was read at start-up; [reading-the-project.md](reading-the-project.md) owns every file form. It returns `None` when nothing tether reads is there (missing, hidden, ignored, an unrecognised ending, an `init` file or a meta file on its own), and an error for a file it cannot parse.

   The [base](README.md#base) is the [revision](README.md#revision) at which the entry's files were last known to agree with the tree (`in_step_at`), or the current revision for an entry the files view does not know.

   ```text
   reread(entry, tree, revision):
       known     = by_path[entry]
       described = Reader::at(entry)?              # an error becomes a note; the tree keeps what it had
       base      = in_step_at[known] if known has one, else revision

       (None, None)        -> Ok(None)
       (Some(id), None)    -> Change { base, patch: removed = [id] }
       (None, Some(d))     ->
           parent = by_path[parent folder of entry], else Ok(None)
           taken  = taken(d, tree)
           Change { base, patch: added = [{ parent, root: taken.root }], taken.fragment, taken.arriving }
       (Some(id), Some(d)) ->
           taken = taken(d, tree)
           difference = compare(tree, id, taken.fragment, taken.root)
           for (referent, source) in taken.arriving.sources:
               paired node -> record(its id, source, base)     # already in the tree: record now
               otherwise   -> still_arriving.sources += it
           for link in taken.arriving.links:
               paired node -> link(its id, link.id)
               otherwise   -> still_arriving.links += it
           Change { base, patch: difference.toward_tree(tree, &mut fragment), fragment, still_arriving }
   ```

   `Files::taken` puts the [described](README.md#described) root into a fresh [fragment](README.md#fragment), resolves cross-file [links](README.md#link) against the fragment first and the tree second (`links::resolved`, with `linked` mapping a link id to a tree id), copies the [unknown properties](README.md#unknown-properties) and [open nodes](README.md#open-node) into the fragment, adds the read files' hashes to `seen`, and replaces the [lost](README.md#lost) entries of every file it reread. Its sources and links are the [arriving](README.md#arriving) ones: they name fragment [referents](README.md#referent), because the new instances have no ids until the patch is applied.

   A paired instance keeps `base` as its `in_step_at`, not the new revision. The file still reflects nothing another [origin](README.md#origin) did after `base`, so the next reread must still see those later changes as conflicts.

   The comparison and `toward_tree` are described in [accepting-a-patch.md](accepting-a-patch.md#comparing-the-tree-with-a-fragment). Two consequences for files:

   1. An entry whose class changes (adding `init.luau` to a plain folder turns a `Folder` into a `ModuleScript`) is one removal and one addition: the whole subtree gets new ids.
   2. Renaming a file on disk arrives as two paths: the old one rereads to `(Some, None)`, a removal, and the new one to `(None, Some)`, an addition.

6. **`Core::accept`** with `Origin::Files`. See [accepting-a-patch.md](accepting-a-patch.md). A file change wins every conflict when the [authority](README.md#authority) is `files`; under `studio` authority, a step that another origin changed after `base` is rejected.

7. **`Files::settled`** (files.rs). Brings the files view's maps up to date with what was [applied](README.md#applied).

   ```text
   settled(tree, arriving, applied, revision):
       for removed in applied.removed, for id in removed.ids:
           forget in_step_at[id], its source and by_path entry, and its link
       for (referent, source) in arriving.sources:
           if tree.id_of(referent) is some id: record(id, source, revision)    # by_path, sources, in_step_at
       for link in arriving.links:
           if tree.id_of(link.node) is some id: link(id, link.id)
       root = tree.root()
   ```

   An arriving source whose instance was not added (its parent was gone) has no id and is dropped.

8. **`Files::restore`** (files/write.rs). Queues the files of every rejected step to be rewritten from the tree. See [Putting a rejected file change back](#putting-a-rejected-file-change-back).

9. **`Session::forward`** (commands/serve.rs). Hands the journal entry just recorded to every window.

   ```text
   forward(applied):
       if applied.is_empty(): return
       entry = core.journal.latest()                  # the journal entry this accept recorded
       for client in clients: client.entry(entry, core.tree)
       if applied adds, removes, moves or renames anything: mark the kept sourcemap stale   # serve.md
   ```

10. **`Client::entry`** and **`Client::forward`** (server/client.rs). A [client](README.md#client) takes the journal entry only when its [state](README.md#state) is `Live` and the journal entry's origin is not its own. A file change has origin `Files`, so every live window takes it; a window that is still greeting, walking or uploading takes nothing here ([serve-first-sync.md](serve-first-sync.md) covers how it catches up). `forward` reduces `Applied` to what must be sent, `Sent`:

    | `Sent` field | From `Applied` |
    | --- | --- |
    | `added` | `applied.added` (root ids) |
    | `removed` | each `Removed.id` (root ids only) |
    | `moved` | each `(Relocated.id, Relocated.to)` |
    | `updated` | each `Changed` as `SentUpdate { id, renamed: renamed_from is Some, properties }` |

    `Client::patch` passes it to `outgoing` with the journal entry's revision, and puts the bytes, if any, in the client's outbox; the socket sends them ([serve.md](serve.md)). The client remembers nothing about what it sent.

11. **`server::client::outgoing`** (server/client.rs). Builds one `patch` [frame](README.md#frame) from `Sent`, reading every value from the tree as it is now. The message is described in [The patch message](#the-patch-message); how each property is sent is in [How a property travels](#how-a-property-travels).

    ```text
    outgoing(sent, revision, tree):
        patch.revision = revision
        patch.removed  = sent.removed
        patch.moved    = sent.moved where the tree still holds both ids
        added = sent.added where the tree still holds the instance
        within = every id in the subtrees of added
        for id in added:
            patch.added += { parent: tree.parent(id), ids: runs(tree.subtree(id)) }
        for every instance in within, for every Ref property pointing at a tree id outside within:
            patch.refs += (id, property, target)
        sort patch.refs
        payload roots = clones of the added subtrees, in `added` order
        for update in sent.updated:
            skip if the instance is gone, or its id is in within      # an added subtree already carries it
            out = UpdatedOut { id, name: the current name if update.renamed }
            for property in update.properties: route it (see How a property travels)
            if out.replace or out.carried is not empty:
                out.carrier = number of payload roots so far; payload roots += a carrier copy
            if out.replace: patch.refs += every Ref property of the instance that points at a tree id
            patch.updated += out
        if removed, added, moved, updated and refs are all empty: send nothing
        payload = binary::write(payload roots, Packing::Plain) if there are roots, else empty
        return wire::encoded(ToPlugin::Patch(patch), payload)
    ```

12. **The plugin's message queue** (plugin/Session.luau). The WebSocket client in `Bridge.luau` calls `handlers.message` with each message. Messages are handled one at a time, in arrival order, even when a handler yields:

    ```text
    message(text):
        if this connection is no longer the current one (generation changed): drop it
        inbox += text
        if working: return                        # the running loop below will reach it
        working = true
        while inbox is not empty and the connection is still current:
            handle(first of inbox)
        working = false

    handle(text):
        frame  = Frame.decode(text)               # header and payload, see The patch message
        header = HttpService:JSONDecode(frame.header)
        handler = handlers[header.type]; if none: ignore the message
        ok, problem = pcall(handler, header, frame.payload)
        if not ok and the connection is still current:
            reconnectTo = nil
            note("error", `tether stopped at "<type>": <problem>`)
            leave()                                # closes the connection; no automatic reconnect
    ```

13. **`handlers.patch`** (plugin/Session.luau).

    ```text
    patch(header, payload):
        outcome  = Apply.patch(header, payload)
        revision = header.revision                # the base of the next change Capture sends
        send({ type = "applied", revision = header.revision })
        for failed in outcome.failed: note("warn", `Studio would not take <failed>`)
        view.bound = Binding.count(); render the widget
    ```

14. **`Apply.patch`** (plugin/Apply.luau). Makes the place match the patch, adding each added instance to the window's [binding](README.md#binding) under its id. The steps run in this order:

    ```text
    Apply.patch(header, payload):
        roots = SerializationService:DeserializeInstancesAsync(payload) if payload, else {}
        Scheduler.begin()
        recording = ChangeHistoryService:TryBeginRecording("tether", "tether")

        # 1. bind every added instance to its id, still without a parent
        for index, added in header.added:
            root = roots[index]                    # the payload's roots come in `added` order
            if root is nil: failed += `an added instance under <added.parent> did not arrive`; continue
            below = Walk.of(root, keep everything)  # depth first, parent before children
            for at, id in Runs.expand(added.ids): Binding.bind(id, below.instances[at]) when present
            waitingForAParent += { root, parent = added.parent, instances = below.instances }

        # 2. updates
        for updated in header.updated:
            instance = Binding.instance(updated.id); skip if not bound
            carrier  = roots[updated.carrier + 1] if updated.carrier is set
            if updated.replace and carrier: replace(instance, carrier, updated.id); continue
            if updated.name:        set(instance, "Name", updated.name)
            for property, tagged in updated.values:
                decoded = Values.decode(tagged)
                if decoded.known: set(instance, property, decoded.value)
                else: failed += `<full name>.<property>`
            if carrier:
                for property in updated.carried:
                    read carrier[property]; set(instance, property, it), or failed += `<full name>.<property>`
            if updated.source:      setSource(instance, updated.source)
            if updated.tags:        setTags(instance, updated.tags)
            if updated.attributes:  setAttributes(instance, updated.attributes)
            Scheduler.breathe()

        # 3. moves
        for (id, to) in header.moved:
            if both are bound: set(instance, "Parent", parent); Binding.settle(instance)

        # 4. parent the added subtrees
        for waiting in waitingForAParent:
            parent = Binding.instance(waiting.parent)
            if parent is nil:
                unbind the root and everything below it
                failed += `the parent of <root name> is not in this place`; continue
            waiting.root.Parent = parent
            Binding.settle(each instance of the walk)
            Scheduler.breathe()

        # 5. references
        for (id, property, target) in header.refs:
            if id is bound: set(instance, property, nil if target == 0 else Binding.instance(target))

        # 6. removals
        for id in header.removed:
            if bound: unbind it and everything below it; pcall(instance.Destroy)
            Scheduler.breathe()

        if recording: ChangeHistoryService:FinishRecording(recording, Commit)
        for root in roots: if root has no parent and no binding: root:Destroy()   # unused carriers, orphaned additions
        return { failed }
    ```

    Binding first means a move into an instance added by the same patch finds its new parent, and every reference target exists before references are set. Each added subtree is bound before it is parented, so [capture](README.md#capture) sees known instances arrive rather than new ones (see [Keeping tether's own writes out of capture](#keeping-tethers-own-writes-out-of-capture)). Moves run before removals, as in the tree, so an instance moved out of a removed subtree survives. Updates can run before the additions are parented because `outgoing` never sends an update for an instance inside an added subtree.

    The writing helpers:

    | Helper | What it does |
    | --- | --- |
    | `set(instance, property, value, failed)` | Writes inside `pcall`; on failure adds `<full name>.<property>` to `failed`. On success reads the property back and records an [expectation](README.md#expectation) of the value read (or the value written when it cannot be read). |
    | `setSource(instance, source, failed)` | Records the expectation first, then calls `ScriptEditorService:UpdateSourceAsync` with a function returning `source`; when that fails, falls back to `set(instance, "Source", source)`. |
    | `setTags(instance, tags)` | Adds each listed tag the instance lacks, then removes every tag the list does not hold. |
    | `setAttributes(instance, attributes, failed)` | Decodes and sets each listed attribute (`SetAttribute` in `pcall`; an unknown tag or a refusal adds `<full name> attribute <name>`), then sets to `nil` every attribute the instance has that the map does not list. |
    | `replace(old, new, id)` | For each child of `old`: records an expectation that its `Parent` becomes `new`, then reparents it. Binds `id` to `new` (which unbinds `old`), parents `new` where `old` was, settles it, and destroys `old`. |

    `Binding.settle(instance)` records the id of the instance's current parent; Capture compares it with the live parent to detect moves. `Binding.bind(id, instance)` unbinds whatever held that id or that instance before.

    The [scheduler](README.md#scheduler) (plugin/Scheduler.luau) spreads a long patch across frames: `begin` notes the clock, and `breathe` yields with `task.wait()` once more than `SECONDS_OF_WORK_A_FRAME` (0.004 s) have passed since the last resume. It is called after each update, each parented addition and each removal, not after moves or references. While a patch yields, later messages wait in the inbox (step 12).

15. **The `applied` reply.** `{ "type": "applied", "revision": <the patch's revision> }`, with no payload. The CLI decodes it as `FromPlugin::Applied { revision }`, and `Client::received` returns `Ok(None)` for it without looking at the revision. Nothing else happens.

## The patch message

Every `patch` the CLI sends is built by `outgoing`: a forwarded journal entry (this flow, and the catch-up after a `bind`, see [serve-first-sync.md](serve-first-sync.md)), the files-win first sync ([serve-first-sync.md](serve-first-sync.md)), and the restoration sent to a window after its change was rejected ([serve-studio-to-files.md](serve-studio-to-files.md)).

The frame is a 4-byte little-endian header length, the JSON [header](README.md#header), then the [payload](README.md#payload) bytes (`wire::encoded`, mirrored by `Frame.luau`). The header (`ToPlugin::Patch(wire::Patch)`):

| Field | Type | Meaning |
| --- | --- | --- |
| `type` | `"patch"` | |
| `revision` | number | The revision the window is at after applying it. |
| `removed` | `[id]` | Instances to destroy with everything below them. |
| `added` | `[{ parent, ids }]` | One per added subtree, in payload order. `parent` is the id to parent it under. `ids` is the subtree's ids in depth-first order, folded into [runs](README.md#runs) (`wire::runs`: `[start, count, ...]`, where positive starts count up). |
| `moved` | `[[id, parent]]` | Reparent `id` under `parent`. |
| `updated` | `[UpdatedOut]` | See below. |
| `refs` | `[[id, property, target]]` | Set reference `property` of `id` to `target`; `0` means nil. Sorted. |

The top-level lists are always present, empty or not. Each `UpdatedOut` holds `id` and only the fields that are set:

| Field | Meaning |
| --- | --- |
| `name` | The new name. |
| `values` | Property name to tagged value, `{ "<Type>": <value> }`. |
| `source` | A script's `Source`. |
| `tags` | The full list of tags. |
| `attributes` | The full map of attributes, as tagged values. |
| `carried` | Property names whose values are read from the [carrier](README.md#carrier). |
| `carrier` | 0-based index of this update's carrier among the payload's roots. |
| `replace` | `true`: replace the instance with the carrier. |

The payload is one uncompressed `.rbxm` (`binary::write` with `Packing::Plain`) whose top-level instances are, in order: one clone per `added` entry, then one carrier per update that has one. It is empty when there are neither.

Tagged values are `serde_json`'s form of an `rbx_types` variant, and `Values.decode` reads exactly the types `wire::is_tagged_plainly` lets through:

| Tag | Value | Decoded as |
| --- | --- | --- |
| `Bool`, `Int32`, `Int64`, `Float32`, `Float64`, `String`, `ContentId` | the JSON value | itself |
| `Enum` | number | the number |
| `BrickColor` | number | `BrickColor.new(n)` |
| `Vector2`, `Vector3` | `[x, y]`, `[x, y, z]` | the vector |
| `Color3` | `[r, g, b]`, 0 to 1 | `Color3.new` |
| `Color3uint8` | `[r, g, b]`, 0 to 255 | `Color3.fromRGB` |
| `UDim` | `[scale, offset]` | `UDim.new` |
| `UDim2`, `Rect` | `[[a, b], [c, d]]` | `UDim2.new(a, b, c, d)`, `Rect.new(a, b, c, d)` |
| `NumberRange` | `[min, max]` | `NumberRange.new` |
| `CFrame` | `{ position: [x, y, z], orientation: [[..], [..], [..]] }` | `CFrame.new` with the twelve numbers |

Any other tag decodes as unknown.

## How a property travels

For each property of an update, `outgoing` takes the tree's value, or the class default when the tree no longer stores it (`reflection::default_of`); with neither, the property is not sent. The value then takes the first route that matches:

| Order | When | Sent as |
| --- | --- | --- |
| 1 | `Source`, a `String`, on a script class | `source` |
| 2 | `Tags`, a `Tags` value | `tags` |
| 3 | `Attributes`, an `Attributes` value | `attributes`, keeping only values `is_tagged_plainly` accepts |
| 4 | any `Ref` | a `refs` entry; a target outside the tree becomes `0` |
| 5 | a property the reflection database knows, that scripts cannot write (`scripts_can_write` false), on a class that is not [fixed in place](README.md#fixed-in-place) (`reflection::is_fixed_in_place`: services, `DataModel`, `StarterPlayerScripts`, `StarterCharacterScripts`) | `replace = true` |
| 6 | a value `is_tagged_plainly` accepts | `values[property]` |
| 7 | anything else, on a class not fixed in place | `carried` |
| 8 | anything else, on a class fixed in place | nothing |

A carrier is added when `replace` is set or `carried` is not empty: a new instance of the same class and name holding every property of the tree instance except references. With `replace`, every reference of the instance is also sent in `refs`, because the carrier holds none. Instances of a fixed-in-place class never get a carrier.

An added subtree travels whole in the payload, cloned from the tree. `refs` lists only the references whose target lies outside every subtree being added; a reference between two instances inside them relies on the clone in the `.rbxm`.

## Keeping tether's own writes out of capture

Capture ([serve-studio-to-files.md](serve-studio-to-files.md)) watches the place for edits. Without help it would see every write `Apply` makes and send it back as a change. `Expect.luau` holds the help.

```text
Expect.wrote(instance, property, value):
    written[instance][property] = value, or the NOTHING sentinel for nil     # weak keys: forgotten with the instance

Expect.explains(instance, property, value) -> boolean:
    expected = written[instance][property]; if none: false
    remove it (and the instance's table when empty)        # each expectation explains one event
    expected == NOTHING ? value == nil : expected == value
```

Capture asks `explains` when `ItemChanged` fires for any property but `Parent`, and when `DescendantAdded` fires for an instance that is already bound (`Parent`). An explained event is not captured.

| Write in `Apply` | Kept out of capture by |
| --- | --- |
| `set` (name, values, carried values, references) | the expectation `set` records, of the value read back |
| `setSource` | the expectation recorded before the write |
| a move | the `Parent` expectation, and `Binding.settle`, so the bound parent id matches the live parent |
| parenting an added subtree | every instance is bound before it is parented, and settled after |
| `replace` | `Parent` expectations for the children; the new instance is bound before it is parented |
| a removal | the subtree is unbound before `Destroy`, and Capture ignores unbound instances leaving |
| `setTags`, `setAttributes` | nothing |

## Putting a rejected file change back

Under `studio` authority, a file change that conflicts with a later change from a window loses. The tree keeps the window's value, so the file now disagrees with the tree. `Files::restore` (files/write.rs) queues the file to be rewritten from the tree; nothing is sent to any window, since they already hold the winning value.

```text
restore(tree, rejected, now):
    for rejected in rejected:
        Set { id, property }                     -> rewrite(tree, id, [property])
        Rename { id } where id has its own source -> rewrite(tree, id, [])
        Rename { id }                            -> rewrite(tree, id, ["Name"])
        Removal { id } ->
            for below in tree.subtree(id):
                forget below's source and by_path entry; drop the seen hash of each file it owned
                    (its file, meta file and folder's .gitkeep)
            arrived(tree, id)
        Move or Missing -> continue              # nothing to put back
        wait(now)                                # starts or extends the write delay
```

`rewrite` finds the owner (the nearest instance at or above `id` that has a source), marks it [touched](README.md#touched) and an [alone owner](README.md#alone-owner), and records the edited property against it. `arrived` queues the instance to be laid out again whole: under a project node or a directory it becomes a [whole anchor](README.md#whole-anchor) itself (and the directory is rewritten alone); elsewhere its parent's owner is reshaped and the topmost instance that must be re-laid-out is queued. When the write happens, how files are laid out, and the delay `wait` starts are owned by [serve-studio-to-files.md](serve-studio-to-files.md).

## Edge cases

1. A file that cannot be parsed leaves the tree as it was and produces one `warn` note; the next save retries it.
2. `Files.lost` is updated by a reread, but `files_changed` never prints it: a property that becomes unreadable while serving is not reported until the next start-up.
3. A change to a file under the project that tether does not read (`README.md`, `x.txt`) maps to no entry and is dropped.
4. A file rename, and a change of class, are a removal plus an addition, so the instance gets new ids. They are accepted as one patch for a class change and as two for a rename, but in both cases each step is settled on its own: under `studio` authority, when a window touched the old instance after `base`, the removal is rejected and restored while the addition is applied, and the tree then holds both instances.
5. An `UpdatedOut` whose properties were all skipped (no value and no default) is still sent as `{ "id": n }`, and the plugin does nothing with it.
6. A reference whose target id is not bound in the window is set to nil by step 5 of `Apply.patch`.
7. If a handler raises partway through `Apply.patch`, the recording begun with `TryBeginRecording` is not finished, and the connection is dropped (step 12).
8. Capture keeps flushing while `Apply.patch` yields; a change flushed then carries the previous patch's revision as its base.
9. An expectation that no event consumes (a write that left the value as it was) stays until the instance is collected or an event on that property consumes it; a later user edit that sets exactly the expected value is then not captured.
10. If `binary::write` fails on the payload, `outgoing` returns `None` and the window is sent nothing for that journal entry, without a note.
11. The CLI keeps no record of what it sent a window and reads nothing from `applied`, so a patch a window failed to apply in part (`outcome.failed`) is only reported in that window's widget.
12. In `handle`, `Frame.decode` and `JSONDecode` run outside the `pcall`. If either raises, the error leaves the `message` callback with `working` still `true`, and the code never resets it, so every later message on that connection waits in the inbox unhandled.

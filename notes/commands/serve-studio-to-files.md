# Studio to files

One edit made in a live Studio [window](README.md#window): the plugin notices it, sends it as a [change message](README.md#change-message), the CLI turns it into a [proposal](README.md#proposal), fits it to what the project allows, accepts it into the [tree](README.md#tree), answers the window with [settled](README.md#settled) and puts back whatever was refused, and some time later writes the affected files. It leaves behind the edit in the tree, every other live window updated, the files on disk rewritten to match the tree, and, for each refused step, the window's instance put back.

## In and out

| | |
| --- | --- |
| Trigger | A property, name, attribute or tag edit, an insertion, a deletion or a re-parenting of an [instance](README.md#instance) in a window whose [mode](README.md#mode) is not `files` and that is live. |
| Plugin reads | Engine signals; the [binding](README.md#binding); the reference properties per class sent in `welcome`. |
| Wire, plugin → CLI | One `change` [frame](README.md#frame) per flush, with a [payload](README.md#payload) of shallow [copies](README.md#copy). |
| Wire, CLI → plugin | One `settled`; then a `patch` when a step was refused; then one [notice](README.md#notice) per refusal note; later, `notice`s for write problems. |
| CLI writes | The tree and one [journal](README.md#journal) [entry](README.md#entry); files under the project folder (`.luau`, `.rbxm`, `.meta.json`, `.gitkeep`) and empty folders removed. |
| Terminal | `warn: <note>` on stderr for each write note. `error: Studio: <problem>` when the change cannot be read, after which the [client](README.md#client) is dropped. |
| Ends | The flow has no exit; the loop goes on. |

## Walkthrough

### In the plugin

1. **`Capture.arm(setting)`** (plugin/Capture.luau), called by `handlers.welcome` in plugin/Session.luau unless the welcome's mode is `"files"`. It starts [capture](README.md#capture): connects four signals that fill sets between flushes, and a loop that flushes every `SECONDS_BETWEEN_FLUSHES` = 0.2 s. `setting` holds `refs` (class → reference property names, from `welcome.refs`, built by `reflection::classes_with_references`: every canonical, script-readable `Ref` property of the class or its superclasses except `Parent`), `send` (Session's framer) and `revision` (a function returning the last revision Session got from `bind` or `patch`).

   ```text
   arm(setting):
       stop()                                   # disconnect, clear every set, generation += 1
       generation += 1; armed = generation
       game.ItemChanged(instance, property):
           if property == "Parent" or expect.explains(instance, property, current value): ignore
           dirty[instance] = true               # bound or not; filtered at flush
       game.DescendantAdded(instance):
           if binding.id(instance) == nil: fresh[instance] = true
           elif not expect.explains(instance, "Parent", instance.Parent): arriving[instance] = true
       game.DescendantRemoving(instance):
           if binding.id(instance) != nil: leaving[instance] = true; arriving[instance] = true
       Selection.SelectionChanged: watchSelection()
       spawn: while armed == generation: wait 0.2 s; if armed == generation: flush()
   ```

   What each signal is for:

   | Signal | Catches | Why it is needed |
   | --- | --- | --- |
   | `game.ItemChanged` | Any property or `Name` set on any instance in the place. | The one place-wide report of property edits. `Parent` is skipped because the two descendant signals handle re-parenting. |
   | `game.DescendantAdded` | An unbound instance entering the place (insert, paste, duplicate), and a bound instance entering a new parent. | New instances become `fresh`; a bound instance arriving somewhere is a move candidate. |
   | `game.DescendantRemoving` | A bound instance leaving its parent. | Puts it in both `leaving` and `arriving`, so that the flush can tell a deletion (no synced parent any more) from a re-parenting (it arrived under a bound parent). |
   | `Selection.SelectionChanged` → `watchSelection` | The selection. | Attributes and tags are captured only for selected instances: each selected bound instance gets an `AttributeChanged` connection that marks it dirty, and its tags (joined with `"\0"`) are remembered and compared at every flush. `ItemChanged` is not relied on for them; the repo README says Studio does not announce them as it does properties. Instances leaving the selection are disconnected. |

   Writes the plugin made itself (applying a `patch`) are recognised in two ways, so they are not sent back as an [echo](README.md#echo):

   1. An [expectation](README.md#expectation): `Apply` calls `expect.wrote(instance, property, value)` for each property, `Source` and `Parent` it sets (plugin/Expect.luau). `expect.explains(instance, property, value)` consumes the one expectation held for that pair and answers whether the current value equals it (`nil` is stored as a frozen sentinel `NOTHING`). Only the latest write per pair is held; the table is weak-keyed.
   2. A settled parent: `binding.settle(instance)` records the id of the instance's current parent (`binding.parentId`). `Apply` settles every instance it places, so when such an instance shows up in `arriving` its recorded parent equals its current one and it is not a move.

2. **`Capture.go(fixed)`** (Capture.luau), called by `handlers.bind` unless the mode is `"files"`. Stores the [wire anchors](README.md#wire-anchor) resolved during the pull in `anchors`, sets `live = true`, and calls `watchSelection()`. From arming until `go`, the sets fill but `flush` returns at once.

3. **`flush()`** (Capture.luau), every 0.2 s. Turns the sets into one `change`. It does nothing while not live or while `awaiting` holds the sequence number of a change not yet answered by `settled`, so a window has at most one change in flight and everything that happens meanwhile accumulates.

   ```text
   flush():
       if setting == nil or not live or awaiting != nil: return
       for instance, watching in watched:                      # selected, bound
           if tagsOf(instance) != watching.tags: watching.tags = it; dirty[instance] = true
       if dirty, fresh, leaving and arriving are all empty: return
       scheduler.begin()

       # removals
       gone = [i in leaving  where binding.id(i) and not anchors[i] and not isSynced(i)]
       removed = [binding.id(i) for i in gone
                  where binding.parentId(i) is nil or not the id of another gone instance]
       for i in gone: binding.unbind(i); dirty[i] = nil; arriving[i] = nil
       clear leaving

       # additions
       taken = {}; added = []
       repeat until a pass takes nothing:
           for i in fresh:
               if not taken[i] and binding.id(i) == nil and takesRoot(i, taken):
                   taken[i] = true; added += i
       clear fresh
       for i in added: binding.bind(nextProvisional, i); provisional[nextProvisional] = i; nextProvisional -= 1

       # moves
       for i in arriving:
           id = binding.id(i); parentId = binding.id(i.Parent)
           if id and parentId and not taken[i] and not anchors[i] and binding.parentId(i) != parentId:
               moved += {id, parentId}; binding.settle(i)
       clear arriving

       # copies
       for i in added, in order:
           if i.Parent: binding.settle(i); copy(i, binding.id(i.Parent))
           dirty[i] = nil
       for i in dirty:
           if binding.id(i) and not anchors[i] and isSynced(i): copy(i, nil)
       clear dirty

       if removed, moved and listed are all empty: return
       sequence += 1; awaiting = sequence; sending = generation
       payload = SerializationService:SerializeInstancesAsync(copies) if copies else nil
       destroy every copy
       if sending != generation: return                        # stopped or re-armed while serializing
       setting.send({ type = "change", base = setting.revision(), seq = sequence,
                      removed, moved, copies = listed }, payload)
   ```

   - `isSynced(i)`: `i` has a parent, the parent is bound, and `i` is a descendant of `game`.
   - `takesRoot(i, taken)`: false when `i` is [never synced](README.md#never-synced) (`neverSynced.is`: `Archivable` off, class `Terrain`, `StarterPlayerScripts` or `StarterCharacterScripts`, or `Workspace.CurrentCamera`) or [left alone](README.md#leave-alone); false when it has no parent or is outside `game`; when its parent is bound, true unless the parent is left alone; otherwise true only if the parent was taken earlier in this flush. The repeat loop exists because `fresh` is a set with no order: a child can be visited before its parent is taken.
   - A fresh instance not taken in the flush it arrived in is dropped from `fresh` and never sent.
   - Removals list only the topmost removed instance of each removed subtree; the CLI removes the subtree.
   - A wire anchor is never removed, moved or copied, so property edits to services and other wire anchors never leave Studio.
   - Each new instance gets a [provisional id](README.md#provisional-id): negative, counting down from -1 for the life of the plugin, bound at once so that its children, its references and later moves can name it. Its children's `parent` is therefore the parent's provisional id.
   - `scheduler.breathe()` (plugin/Scheduler.luau, the [scheduler](README.md#scheduler)) yields a frame (`task.wait()`) whenever more than `SECONDS_OF_WORK_A_FRAME` = 0.004 s have passed since `scheduler.begin()` or the last yield. It is called after each copy.

4. **`copy(instance, parentId)`** inside `flush`. Makes one shallow copy and lists it.

   ```text
   copy(instance, parentId):
       made = shallowCopy(instance) or return          # a failed copy is skipped without a word
       copies += made
       listed += { id = binding.id(instance), parent = parentId, refs = refsOf(instance) }
       scheduler.breathe()

   shallowCopy(instance):
       made = pcall(Instance.fromExisting, instance) or return nil
       if instance:IsA("LuaSourceContainer"): made.Source = instance.Source
       for name, value in instance:GetAttributes(): pcall(made.SetAttribute, made, name, value)
       for tag in instance:GetTags(): made:AddTag(tag)
       return made

   refsOf(instance):
       for property in setting.refs[instance.ClassName] or []:
           target = instance[property] (nil if reading fails)
           pair = { property, binding.id(target) if target is an Instance and bound, else 0 }
   ```

   A copy carries the instance's own properties, name, `Source`, attributes and tags, never its children: `Source`, attributes and tags are set on it by hand after `Instance.fromExisting`. References are sent beside it as ids, because each copy is serialized without the instances it points at; `0` means "points at nothing, or at something unbound".

5. **`send(header, payload)`** (Session.luau) encodes the frame with `frame.encode` (plugin/Frame.luau): a 4-byte little-endian length of the JSON header, the header from `HttpService:JSONEncode`, then the payload bytes. The fields are listed in [The `change` message](#the-change-message).

### In the CLI

6. **`Session::studio` → `Session::heard`** (cli/src/commands/serve.rs). The endpoint posts the frame as `Event::Message { client, bytes }`; how it gets there is [serve.md](serve.md). `heard` builds a `Setting` (project name, mode, [authority](README.md#authority), built place, whether another window is live) and calls `Client::received`. An `Err` prints `error: Studio: <problem>` to stderr, sends `notice { level: "error", text: <problem> }` and removes the client.

7. **`Client::received`, `FromPlugin::Change`** (cli/src/server/client.rs). Ignores the change (`Ok(None)`, and no `settled` is sent) when the client is not `Live` or the serve mode is `Mode::Files`; the plugin never arms capture in files mode. Otherwise calls `changed`.

8. **`changed(change, payload, tree)`** (client.rs). Builds the [proposal](README.md#proposal): a [patch](README.md#patch) against the plugin's [base](README.md#base), the [fragment](README.md#fragment) holding the copies, and a [receipt](README.md#receipt) of the provisional ids.

   ```text
   changed(change, payload, tree):
       fragment = Fragment::empty() if payload is empty
                  else Fragment::holding(binary::read(payload)?.dom), then mark_unknown(read.lost)
       nodes = fragment.roots()                                # the copies, in payload order
       if nodes.len() != change.copies.len():
           Err("the plugin listed a different number of copies than it sent")
       proposed = { copy.id -> node  for each copy with copy.id < 0 }
       pointed(target) = tree.referent(target)  if target > 0
                         proposed[target]       otherwise
                         Ref::none()            when neither is found
       for (copy, node) in zip(change.copies, nodes):
           for (property, target) in copy.refs: node.properties[property] = Ref(pointed(target))
           match (copy.id > 0, copy.parent):
               (true, _)                 -> pairs += Pair { id: copy.id, node }
               (false, Some(p)) if p > 0 -> patch.added += Added { parent: p, root: node }
               (false, Some(p))          -> if proposed[p]: fragment.dom.transfer_within(node, proposed[p])
               (false, None)             -> nothing
       pairs.retain(tree.holds(pair.id))
       patch.updated = compare_alone(tree, pairs, fragment).toward_tree(tree, fragment).updated
       patch.removed = [id for id in change.removed if id > 0]
       patch.moved   = [Moved { id, parent: Known(p) if p > 0 else Added(proposed[p]) }
                        for (id, p) in change.moved if id > 0 and (p > 0 or proposed has p)]
       return Proposal { base: change.base, patch, fragment,
                         receipt: Receipt::Live(Proposed { seq: change.seq, ids: proposed as pairs }) }
   ```

   - `binary::read` errors (a payload that is not a binary model) end `received` with that error; its losses are owned by [reading-the-project.md](reading-the-project.md#model-files-the-reader-cannot-fully-decode). `mark_unknown` gives every fragment instance of a class with a [lost](README.md#lost) property that property as one of its [unknown properties](README.md#unknown-properties).
   - A new instance under another new instance is moved under its parent's node inside the fragment, so each new subtree is one `Added` whose root's parent is a real id.
   - A copy of an existing instance is compared alone, without children: `compare_alone` and `toward_tree` are owned by [accepting-a-patch.md](accepting-a-patch.md#comparing-the-tree-with-a-fragment). Only the `updated` steps of their patch are kept: a name that differs becomes `Updated.name`, each differing property a `Set`.

9. **`Files::fitted(tree, &mut patch)`** (cli/src/files/write.rs), called by `heard` before acceptance. Removes from the patch what the files cannot hold, and returns `Fitted { rejected, notes }`: the [rejected](README.md#rejected) steps to put back and the notes for the window. The rules are in [What Studio may not change](#what-studio-may-not-change).

10. **`Core::accept(client.origin(), proposal.base, proposal.patch, &mut proposal.fragment)`**. Owned by [accepting-a-patch.md](accepting-a-patch.md). The [origin](README.md#origin) is `Origin::Client(n)`. `heard` appends `fitted.rejected` to the [accepted](README.md#accepted) result's `rejected`.

11. **`Client::settled(receipt, tree, rejected, now)`** (client.rs), `Receipt::Live` half. Answers the change and puts back every refused step.

    ```text
    settled(Receipt::Live(proposed), tree, rejected, now):
        restored = Sent::default()
        for r in rejected:
            Set { id, property } -> restored.updated += SentUpdate { id, renamed: false, properties: [property] }
            Rename { id }        -> restored.updated += SentUpdate { id, renamed: true, properties: [] }
            Removal { id }       -> restored.added += id
            Move { id }          -> restored.moved += (id, tree.parent(id))   if it has one
            Missing { .. }       -> nothing
        send settled { seq: proposed.seq,
                       ids: [(provisional, tree.id_of(node) or 0) for (provisional, node) in proposed.ids] }
        patch(restored, now, tree)                     # one `patch` message, or none when it is empty
    ```

    A new instance gets its real id when acceptance added its node to the tree (nodes keep their referents when moved into the tree). It gets `0` when its step was dropped by `fitted` or by `accept`. The restoration is sent as an ordinary `patch` at revision `now`: a restored property carries the tree's value (or the class default when the tree has none, and is skipped when there is neither), a restored rename carries the tree's name, a restored removal re-sends the whole subtree with its existing ids, a restored move names the tree's parent. How `outgoing` encodes them, including [carriers](README.md#carrier), and how the plugin applies them is [serve-files-to-studio.md](serve-files-to-studio.md#the-patch-message).

12. **`Capture.settled(message)`** (Capture.luau), via `handlers.settled` in Session.luau.

    ```text
    settled(message):
        for (provisional, real) in message.ids:
            instance = provisional table[provisional]; remove that entry
            if instance and binding.id(instance) == provisional:
                if real > 0: binding.bind(real, instance) else: binding.unbind(instance)
        for (provisional, real) in message.ids:
            instance = binding.instance(real)
            if instance: binding.settle(instance); binding.settle each bound child of it
        if awaiting == message.seq: awaiting = nil          # the next flush may run
    ```

    An instance answered with `0` stays in Studio, unbound: later edits to it are not captured, and instances added under it are not taken.

13. **Notes to the window.** `heard` sends each `fitted` note to the same client as `notice { level: "warn", text }`, after `settled` and the restoration `patch`. They reach neither the terminal nor other windows.

14. **`Files::reflect(tree, &accepted.applied, Instant::now())`** (write.rs). Marks what must be rewritten; writes nothing. See [Marking what to write](#marking-what-to-write).

15. **`Session::forward(&accepted.applied)`** (serve.rs). Sends the new journal entry to every other live window and marks the [sourcemap](README.md#sourcemap) stale when an instance was added, removed, moved or renamed. Forwarding is [serve-files-to-studio.md](serve-files-to-studio.md); the window that made the change is skipped because `Client::entry` ignores entries of its own origin.

### The write

16. **The loop** (serve.rs `serve`). Before each wait it asks `Files::next_write()`; `recv_timeout` waits until then, or for `IDLE` = 3600 s when nothing is queued. After every event or timeout it calls `write_what_is_due`.

    ```text
    next_write():  Some(min(queue.last + QUIET_FOR, queue.first + LONGEST_WAIT))   # None when either is unset
    QUIET_FOR = 1000 ms; LONGEST_WAIT = 5 s
    wait(now):     queue.first = queue.first or now; queue.last = now          # called by reflect

    write_what_is_due():
        if next_write() is None or later than now: return
        written = files.write(tree, journal.revision())
        for note in written.notes: say("warn", note)
        if written.written or written.deleted or written.respelled: sourcemap is stale
    ```

    A write therefore happens once Studio has been quiet for one second, and at most five seconds after the first change since the last write, however long a drag goes on. It writes the tree as it is then, not the intermediate edits. `write` takes the whole queue, so `next_write()` is `None` again afterwards.

17. **`Files::write(tree, revision)`** (write.rs). Lays out what the [queue](README.md#queue) names, writes each file through `put`, then deletes what is no longer wanted. Step by step in [Files::write](#fileswrite).

18. **Echo from the watcher.** The file watcher reports tether's own writes like any other change. `Files::changed` (cli/src/files.rs) drops a report of an existing file whose content hash equals the hash `put` recorded in [seen](README.md#seen), and a report of a path that no longer exists, is not in `seen` and belongs to no source (which is what a file or folder `write` deleted looks like). Anything else reported, such as a folder `write` created, is reread as described in [serve-files-to-studio.md](serve-files-to-studio.md). In `Mode::Studio` there is no watcher at all.

## The `change` message

Header (JSON), as `FromPlugin::Change(wire::Change)` (cli/src/wire.rs):

| Field | Type | Meaning |
| --- | --- | --- |
| `type` | `"change"` | |
| `base` | [revision](README.md#revision) | The last revision the plugin got from `bind` or `patch`. `settled` carries no revision, so the base does not move on the plugin's own accepted changes. Used by `Core::accept` to find what other origins changed since. |
| `seq` | integer | The flush's sequence number, counting up from 1 for the life of the plugin. Echoed in `settled`. |
| `removed` | `[id]` | The topmost bound instance of each removed subtree. Non-positive ids are ignored by the CLI. |
| `moved` | `[[id, parent]]` | A bound instance and its new parent's id; the parent may be a provisional id from the same change. Moves of non-positive ids are ignored. |
| `copies` | `[{ id, parent?, refs }]` | One per instance in the payload, in payload order. `id`: the bound id, or a provisional id (negative) for a new instance. `parent`: present only for a new instance, the id (real or provisional) of its parent. `refs`: `[[property, id]]` for each reference property of the class, `id` real, provisional or `0`. |

Every list defaults to empty and `parent` to absent when missing, so Luau's empty tables decode as nothing (the unit test `what_luau_sends_for_an_empty_table_reads_as_nothing`).

Payload: the bytes `SerializeInstancesAsync` returns for the copies, a binary model whose top-level instances are the copies in the order of `copies`; empty when there are no copies. Each copy is shallow, so every top-level instance is childless.

The answer, `ToPlugin::Settled`:

| Field | Meaning |
| --- | --- |
| `type` | `"settled"` |
| `seq` | The change's `seq`. The plugin clears `awaiting` only when it matches. |
| `ids` | `[[provisional, real]]` for every provisional id in the change, in no particular order; `real` is `0` when the instance did not enter the tree. |

Invariant: every `change` that `received` processes is answered by exactly one `settled`, even when nothing was accepted. The plugin relies on it: until it arrives, `flush` sends nothing.

## What Studio may not change

`Files::fitted(tree, patch)` (write.rs) applies these rules in this order. A [pinned](README.md#pinned) instance (`Files::is_pinned`) is one whose recorded [source](README.md#source) has `Form::Project` (a [node](README.md#node) declared in the [project](README.md#project) file without `$path`) or whose path is a `$path` of the project file.

`takes_children(tree, id)`, whether the files can hold a new child of `id`:

```text
takes_children(id):
    if tree.is_open(id): false                         # an open node
    match sources[id]:
        form Project                         -> false
        path named by the project (a $path)  -> source has a folder (Directory or nested) or form Model
        no source, or any other source       -> true
```

| Step | Kept when | Otherwise | `Rejected` | Note (to the window only) |
| --- | --- | --- | --- | --- |
| `added` | `takes_children(parent)` | dropped | none | `<parent path> takes no new instances from Studio, so what was added to it is not saved` |
| `moved` | not pinned, and the new parent is `Added` or `takes_children(parent)` | dropped | `Move { id }` | `<path> cannot be moved there from Studio, so it was put back` |
| `removed` | not pinned | dropped | `Removal { id }` | `<path> is named by the project file, so it was put back` |
| `updated.name` | not pinned, or the instance has no source | cleared | `Rename { id }` | `<path> is named by the project file, so its name was put back` |
| `updated.properties` | the source is not `Form::Project` | every `Set` drained | `Set { id, property }` per property | none |

An `updated` with no source of its own (an instance inside a model file) is kept as it is. An `updated` left empty is dropped. Consecutive equal notes are collapsed (`Vec::dedup`).

Consequences: an instance added directly under a service or any other node declared in the project file without `$path` is never saved, since that node's source has `Form::Project`. It stays in Studio and is answered with id `0`. A dropped addition is not put back in Studio; a refused move, removal, rename or property edit is.

## Marking what to write

`Files::reflect(tree, applied, now)` (write.rs) translates an [applied](README.md#applied) result into the [queue](README.md#queue). It returns at once when `applied` is empty. The [files view](README.md#files-view)'s state it reads: `sources` (id → [source](README.md#source)), `named_by_the_project` (every `$path` in the project file), `link_of`.

```text
reflect(tree, applied, now):
    for r in applied.removed:
        for id in r.ids: doom(id); unlink(id)
        shrank(r.parent)
    for id in applied.added: arrived(id)
    for m in applied.moved:
        for id in tree.subtree(m.id): doom(id)
        shrank(m.from); arrived(m.id)
    for c in applied.updated:
        if c.renamed_from: renamed(c.id)
        if c.properties: rewrite(c.id, c.properties)
    wait(now)

doom(id):        in_step_at.remove(id); if forget(id) gives a source: queue.doomed += it
owner(id):       id itself or the nearest ancestor that has a source
anchor(id):      climb from id; stop at a pinned instance, at the root, or at an instance
                 whose parent's source is Directory or Project
rewrite(id, ps): o = owner(id); queue.touched += o; queue.alone += o; queue.set[o] += Edited { id, p } for p in ps
renamed(id):     if id has a source: queue.renamed += id; arrived(id)
                 else: rewrite(id, ["Name"])
arrived(id):     match form of sources[parent(id)]:
                     Project   -> queue.whole += id
                     Directory -> queue.whole += id; queue.alone += parent
                     otherwise -> reshaped(parent)
shrank(parent):  match form of sources[parent]:
                     Project   -> nothing
                     Directory -> queue.alone += parent
                     otherwise -> reshaped(parent)
reshaped(id):    if owner(id): queue.touched += it; queue.reshaped += it
                 queue.whole += anchor(id)
```

`forget(id)` removes the source and its `by_path` entry. A directory whose children change is queued alone because its `.gitkeep` depends on whether it has children.

### The queue

`write::Queue` (write.rs), held in `Files.queue` until `write` takes it:

| Field | Holds | Means |
| --- | --- | --- |
| `whole` | ids | [Whole anchors](README.md#whole-anchor): instances whose whole subtree must be laid out again, because an instance arrived, moved, was renamed or changed shape below them. |
| `alone` | ids | [Alone owners](README.md#alone-owner): instances whose own files must be rewritten without re-laying out their subtree (a property change, a directory whose children changed). |
| `touched` | ids | Owners whose contents changed. During a whole re-layout an instance that keeps its path is rewritten only when [touched](README.md#touched). |
| `renamed` | ids | Instances with a source whose name changed; their stem is not kept. |
| `reshaped` | ids | Owners whose model file gained, lost or moved instances, so it cannot be patched in place. |
| `set` | owner → `[Edited { id, property }]` | Every property edit inside an owner's file, for the [in-place patch](README.md#in-place-patch). `"Name"` stands for a rename inside a model. |
| `doomed` | sources | [Doomed](README.md#doomed) sources: files of removed or moved instances, deleted at the next write unless laid out again. |
| `first`, `last` | instants | The first and latest `reflect` since the last write; they give `next_write`. |

## `Files::write`

```text
write(tree, revision):
    queue = take(self.queue)
    wanted = {}; folders = {}; stale = queue.doomed

    anchors = [id in queue.whole if tree.holds(id)], sorted by id
    outermost = [a in anchors if no other anchor contains a]
    for anchor in outermost:
        placed = layout(tree, queue.renamed).standing(anchor)
                 or note "<path> has no folder to be saved in"; continue
        for id in respelled(placed, stale):                    # see "A new name that is the old one respelled"
            queue.touched += id; queue.set[id] += Edited { id, "Name" }
        before = [(id, sources[id]) for id in tree.subtree(anchor) if it has a source]
        same = { p.id for p in placed if sources[p.id] == p.source }
        for (id, source) in before: forget(id); stale += source
        for p in placed: claim(p.source); record(p.id, p.source, revision)
        for p in placed:                                       # layout order: parent before children
            if p.id in same and p.id not in queue.touched: continue      # file already right
            put(tree, p, queue.edits_alone(p.id, p.id in same))

    for id in queue.alone:                                     # set order: unspecified
        if id is an outermost anchor or inside one, or tree lacks id: continue
        source = layout(tree, queue.renamed).alone(id) or continue
        was = forget(id)
        edits = queue.edits_alone(id, was == source)
        stale += was; claim(source); record(id, source, revision)
        put(tree, Placed { id, source }, edits)

    while target = newly_linked.pop():                         # targets that just got a link id
        o = owner(target); put(tree, Placed { o, sources[o] }, None)

    sort stale by path depth, deepest first
    for source in stale: for path in owned(source):
        if path not in wanted and seen.remove(path) was Some and remove_file(path) succeeds:
            written.deleted += path
    for source in stale:
        if source has a folder not in folders: remove_dir(folder)          # succeeds only when empty
    return written
```

- `claim(source)` adds `owned(source)` to `wanted` and the source's folder to `folders`. `owned(source)`: nothing for `Form::Project`; otherwise its file (if any), its [meta file](README.md#meta-file), and `<folder>/.gitkeep` when it has a folder.
- `record(id, source, revision)` stores the source, its `by_path` entry and `in_step_at[id] = revision`.
- `queue.edits_alone(id, same)` is `Some(queue.set[id] or [])` when the instance keeps its file and is not reshaped, else `None`. `Some` allows the in-place patch.
- A file that moved (renamed, re-formed, re-parented) is written at its new path, and its old path, now stale and not wanted, is deleted after all writes.

### A new name that is the old one respelled

On a filesystem that ignores case, `Maths.luau` and `maths.luau` are one file. Writing the new path and deleting the old one would delete it, so `respelled` runs first and renames on disk instead.

```text
respelled(placed, stale):                                  # layout order: a folder before what it holds
    renamed = []
    for p in placed with a recorded source r = sources[p.id]:
        if respell(r.path, p.source.path): renamed += p.id
        if neither r nor p.source has a folder: respell(r.meta(), p.source.meta())
    return renamed

respell(old, new):
    if old == new: return false
    if fs::canonicalize(old) != fs::canonicalize(new), or either fails: return false   # is_one_entry
    if fs::rename(old, new) fails: return false
    in seen, by_path, sources, lost and stale: replace the prefix `old` with `new` in every path at or under it
    written.respelled += new
    return true
```

- `fs::canonicalize` gives a path as the folders on the way store it, so two spellings are one entry exactly when both resolve to the same result. On a filesystem that tells case apart the new spelling does not exist, the check fails, and the rename goes the ordinary way.
- Renaming a folder carries everything in it, and the records of everything below follow by prefix. By the time the loop reaches those instances their recorded sources equal their placed ones, so they count as being in the same file and are not written.
- The renamed instance itself is marked [touched](README.md#touched) with a `Name` edit, so `put` still runs for it. That refreshes a name kept outside the file name: the `name` in a [meta file](README.md#meta-file), or the name stored in a model file, which goes through the [in-place patch](README.md#in-place-patch) when the model holds [unknown properties](README.md#unknown-properties).

### `put`

`Files::put(tree, placed, edits, written)` writes what `wanted` returns, one path at a time:

```text
put(placed, edits):
    list = wanted(tree, placed, edits, notes) or note "<source path>: <problem>"; return
    for (path, bytes) in list:
        if bytes is None:                                      # this file should not exist
            if seen.remove(path) was Some and remove_file(path) succeeds: deleted += path
            continue
        now = hash(bytes); known = seen[path]
        if path exists and known == now: continue              # already right
        if path exists and known is None:                      # not ours
            if file name != ".gitkeep": note "<path> is not a file tether reads, so it was left as it is"
            continue
        create_dir_all(parent); write(path, bytes)
            ok  -> seen[path] = now; written += path
            err -> note "<path>: <error>"
```

`wanted` errors that become the `"<source path>: <problem>"` note: `a script without a file`, `a model without a file`, `an instance left the tree`, `a model could not be copied`, or the binary writer's error.

## The layout

`Layout { tree, recorded: sources, named_by_the_project, renamed, emits_legacy }` (cli/src/files/layout.rs) is the [layout](README.md#layout): it decides each instance's [form](README.md#form), path and [stem](README.md#stem). Its output is a list of [placed](README.md#placed) instances, `Placed { id, source }`.

### Forms

`Layout::own(id, folder, stem)` chooses the source for one instance, first match wins:

| Instance | Form | Path | Nested |
| --- | --- | --- | --- |
| A script (`Script::of` gives a kind) with children | `Script(kind)` | `folder/stem` (file `init<ending>` inside) | yes |
| A script without children | `Script(kind)` | `folder/stem<ending>` | no |
| A `Folder`, or an instance already recorded as `Directory` | `Directory` | `folder/stem` | no |
| Anything else with a script anywhere below it | `Model` | `folder/stem` (file `init.rbxm` inside) | yes |
| Anything else | `Model` | `folder/stem.rbxm` | no |

The script kind and its ending follow `Script::of(class, RunContext, emitLegacyScripts)` (cli/src/files/forms/script.rs): `ModuleScript` → `.luau`; `LocalScript` → `.client.luau` with legacy scripts emitted, else `.local.luau`; `Script` with `RunContext` `Plugin` → `.plugin.luau`; with legacy scripts emitted, any other `Script` → `.server.luau`; without, `RunContext` `Client` → `.client.luau`, `Server` → `.server.luau`, anything else → `.legacy.luau`. The reading direction is in [reading-the-project.md](reading-the-project.md#what-each-file-becomes).

A form flips when the rule's input changes, and the flip always comes through a whole re-layout or an alone rewrite:

1. A script gains its first child or loses its last: file ↔ nested folder.
2. A non-folder instance gains its first script anywhere below or loses its last: `Name.rbxm` ↔ `Name/init.rbxm` with the children laid out beside it.
3. A script's `RunContext` changes: its ending changes (`.server.luau` ↔ `.client.luau` and so on).

The stem is kept through every flip. An instance recorded as `Directory` stays a directory whatever its class. A pinned instance keeps its recorded form and path, whatever its shape: `Layout::kept` never re-forms it.

A source read from disk can name a `.lua` file: a script `Name.lua`, or an init file `init.lua`. `own` only gives `.luau` names, and `as_written` does the same for the init file of a pinned source. The placed source then differs from the recorded one, so the script is written at the `.luau` path and the `.lua` file leaves with the stale sweep. A `.lua` file the project file names directly with `$path` is the exception: its path is pinned.

### Placing a subtree

```text
standing(id):                                  # a whole anchor
    if pinned(id): return kept(id)
    folder = sources[parent(id)].folder() or return None
    stem = stem(id, folder, taken_beside(id))  # siblings' recorded stems in that folder
    return placed(id, folder, stem)

kept(id):                                      # a pinned instance
    source = sources[id]
    Project form         -> kept(child) for each pinned child
    has a folder         -> within(id, folder)
    otherwise            -> nothing below
    return [Placed { id, source }] + that

placed(id, folder, stem):
    source = own(id, folder, stem)
    return [Placed { id, source }] + (within(id, source.folder()) if it has one)

within(parent, folder):
    taken = kept stems of all children
    for child in children(parent), in tree order:
        if pinned(child): kept(child); continue
        stem = its kept stem, or names::among(names::stem(child.name), taken) appended to taken
        placed(child, folder, stem)

alone(id):                                     # an alone owner
    if pinned(id) or sources[id] is Directory: return sources[id]
    return own(id, parent folder of sources[id].path, stem_of(sources[id]))
```

### Stems

- `stem_of(source)`: the folder name for a source with a folder; otherwise the file name without its ending (`forms::named`), or the whole file name when no ending matches.
- A kept stem: an instance keeps its recorded stem when its recorded source is not `Form::Project`, lies directly in the folder being laid out, is not in `queue.renamed`, and is not pinned. So a file keeps its name until its instance is renamed or moves to another folder, even if its name would now give another stem.
- A new stem is `names::stem(name)` (the stand-in rules, in [reading-the-project.md](reading-the-project.md#names-and-stems): characters a filesystem refuses become `_`, names that would read as an ending or as `init` have their dots replaced, Windows reserved names and trailing dots get `_` appended), then numbered by `names::among(stem, taken)` (cli/src/files/names.rs): the stem itself if no taken stem equals it ignoring ASCII case, otherwise the first of `stem~2`, `stem~3`, … that is free. `names::stem` turns every `~` in a name into `_`, so a `~N` suffix only ever comes from numbering.
- Kept stems are claimed first, so a new sibling never takes an existing file's name.
- A renamed instance whose new name gives the same stem keeps the same source. It is not touched by a rename (`Files::renamed` only queues it as a whole anchor), so the whole re-layout skips it and its files are not rewritten: the new name reaches neither a meta file's `name` nor a model file's stored name.

## What each form writes

`Files::wanted(tree, placed, edits, notes)` (write.rs) returns `(path, Some(bytes) | None)` pairs; `None` means the file should not exist. Common inputs:

- `pinned` = the source's path is a `$path`; `node` = that project node (`read::rooted_at`).
- `left_out`: properties the project node sets (canonical names), plus `Attributes` when the node has `$attributes`. They stay in the project file.
- `name_in_meta` = the instance's name when it is not pinned and its stem differs from it (a stand-in or a number).
- `kept_in_meta` = the instance's properties, with `Attributes` replaced by `links::marked(Attributes, link)` (the attributes plus `Rojo_Id = <link>`) when the instance is the target of a [link](README.md#link).
- `opened_here` = the instance is an [open node](README.md#open-node) and the project node does not already say `$ignoreUnknownInstances: true`.

| Form | Writes |
| --- | --- |
| `Project` | Nothing. |
| `Directory` | Its meta file `folder/init.meta.json`, with `className` unless the class is `Folder` or the project node gives a `$className` or an inferred one; and `folder/.gitkeep` (empty) only when there is no meta file and the instance has no children, else `None` for it. |
| `Script(kind)` | The file, from `Source` (empty when absent), through `script::written`: if the file on disk has any `\r\n`, every line ending is written as `\r\n`, else the text as it is. And the meta file, leaving out `Source`, and `RunContext` when it equals what the ending implies. |
| `Model` | The model file, and for a nested model a meta file. See [Model files](#model-files). |

### Meta files

`meta::written(kept, properties)` (cli/src/files/forms/meta.rs) returns `None` when there is nothing to record, so a meta file that is no longer needed is deleted (if tether owns it). Otherwise pretty-printed JSON plus a newline, with fields in this order:

1. `className`, when given.
2. `name`, when `name_in_meta`.
3. `ignoreUnknownInstances: true`, when `opened_here`.
4. `properties`, sorted by name, each written by `json::written` in its short form when that reads back as the same value, else the explicit typed form (`{ "Vector3": [...] }`).
5. `attributes`, sorted by name: `Bool`, finite `Float64` and `String` written plainly, every other type in the explicit typed form.

A property is left out when it is in `left_out`, is never compared (`ScriptGuid`, `SerializedOverrides`, `ExplorerIconContent`, `UniqueId`, `HistoryId`), is not saved (`DoesNotSerialize` in the reflection database), is a reference, or goes without saying: equal to the class default, or, for a property with no default, an empty `Tags`, `BinaryString` or `String`. References of scripts and directories are therefore never written. An empty `Attributes` is left out.

### Model files

A model file holds the instance and its whole subtree when not [nested](README.md#nested), the instance alone (no children) when nested (`folder/init.rbxm`). A nested model also gets `folder/init.meta.json`, holding only `ignoreUnknownInstances` when `opened_here`.

```text
model part of wanted(placed, edits):
    held = [id] if nested else tree.subtree(id)                # preorder
    dropped = sorted, deduplicated "<Class>.<property>" for each unknown property of each held instance
    leaving = (index in held, property, target) for each Ref in held whose target is in the tree but not in held
    marks   = (index in held, link) for each held instance that is a link target
    is_linked = leaving or marks

    if dropped:                                                # the file holds what tether cannot read
        attempt = Some(_) and is_linked -> Err("it holds references to instances in other files")
                  Some(edits)           -> in_place(tree, id, file, edits)
                  None                  -> Err("its instances were added, removed, moved or renamed")
        if attempt is Ok(bytes): return [(file, bytes)] + meta
        notes += "<file> was rewritten without <dropped, joined by \", \">, which this tether cannot read (<why>). Update tether, then save the model from Studio again."
        self.lost.retain(path != file)                         # the file no longer holds what was lost

    if not is_linked and not nested:
        bytes = model::written(tree.dom(), referent)           # the tree's own subtree
    else:
        copy = new dom; root = nested ? a builder of the instance's class, name and properties
                                      : the subtree cloned out of the tree
        nodes = preorder of copy                                # lines up with held
        for (index, property, target) in leaving: links::point(nodes[index], property, link_for(target))
        for (index, link) in marks: links::mark(nodes[index], link)
        bytes = model::written(copy, root)
    return [(file, bytes)] + meta
```

- `model::written` serializes one root with LZ4 compression (`Packing::Compressed`).
- `links::point` removes the reference property and adds the attribute `Rojo_Target_<Property> = <link>`; `links::mark` adds `Rojo_Id = <link>`. Reading turns both back into a reference and removes them ([reading-the-project.md](reading-the-project.md#links)).
- `link_for(target)` returns the target's existing link, or makes one from the target's tree referent as text, records it, and pushes the target to `newly_linked`, so that the end of `write` rewrites the target's owner with its `Rojo_Id`.
- A nested model's references to its own children leave its file (it holds the instance alone), so they always become links.
- The in-place path and how its edits are built are in [patching-a-model-in-place.md](patching-a-model-in-place.md). It is tried only for a model that holds unknown properties; any other model is rewritten from the tree.
- The rewrite note goes to the terminal and to every live window (see [Notes](#notes)). `why` is one of the two texts above or the refusal from the in-place patch.

## What tether will not delete or overwrite

1. It deletes a file only when the path is in `seen`: a file it read or wrote during this run. Both `put` (for a `None`) and the stale sweep check this, and remove the path from `seen` as they go.
2. It never deletes a path another placed source claims in the same write.
3. It removes a folder only with `remove_dir`, which fails on a folder that is not empty, and only when no placed source claims that folder.
4. It never overwrites an existing file absent from `seen`; it notes `<path> is not a file tether reads, so it was left as it is` and moves on (silently for a `.gitkeep`). A file excluded by `globIgnorePaths` is never read, so it is never in `seen` (the unit test `a_file_tether_does_not_read_is_never_overwritten`).
5. It does not rewrite a file whose new bytes hash to what `seen` holds for it.

## Notes

| Note | Made by | Goes to |
| --- | --- | --- |
| The four refusals in [What Studio may not change](#what-studio-may-not-change) | `Files::fitted` | The window that made the change, as `notice` level `warn`. |
| `<path> has no folder to be saved in` | `Files::write` | `Session::say("warn", …)`: stderr as `warn: <note>`, and `notice` level `warn` to every live window. |
| `<path> is not a file tether reads, so it was left as it is` | `Files::put` | Same. |
| `<path>: <io error>` | `Files::put` | Same. |
| `<source path>: <problem>` | `Files::put`, from `wanted` | Same. |
| `<file> was rewritten without …` | `Files::wanted` | Same. |
| `<problem>` from `received` | `Session::heard` | stderr as `error: Studio: <problem>`, and `notice` level `error` to that window, which is then dropped. |

In the window, `handlers.notice` adds the text to the widget's notice list (the latest `MOST_NOTICES` = 20 are kept); a notice of level `error` also stops the plugin from reconnecting to that server on its own.

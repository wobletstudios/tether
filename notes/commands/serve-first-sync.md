# First sync

The first sync takes one Studio [window](README.md#window) from finding a `tether serve` to being live: both sides agree on which Studio [instance](README.md#instance) is which [id](README.md#id) of the [tree](README.md#tree), and Studio's place and the files hold the same thing. One side wins where they differ. Afterwards every bound instance in Studio carries its id in the plugin's [binding](README.md#binding), and the window receives and sends [patches](README.md#patch) ([serve-files-to-studio.md](serve-files-to-studio.md), [serve-studio-to-files.md](serve-studio-to-files.md)).

## In and out

| | |
| --- | --- |
| Starts | The plugin's [sweep](README.md#sweep) finds the server and connects by itself, or the user presses Connect. |
| Reads | Studio: the children of every [wire anchor](README.md#wire-anchor) and their descendants. CLI: the tree, the [journal](README.md#journal), the [mode](README.md#mode), the [authority](README.md#authority), the [built](README.md#built) place, whether another window is live, and the terminal's answer when asked. |
| Writes | Files win: Studio instances are destroyed, added and updated; the tree is not changed. Studio wins: the tree changes, file writes and deletions are [queued](README.md#queue), other live windows are sent the change, and Studio is sent only what the [files view](README.md#files-view) or the [core](README.md#core) rejected and the anchors' own properties. |
| Ends | The CLI's [client](README.md#client) is in [state](README.md#state) `Live`, the terminal shows `Studio connected.`, and the plugin's status is `live`. Or the window is dropped with an error [notice](README.md#notice) (see [Failure paths](#failure-paths)). |

### The messages, in the order they cross

| # | Direction | Message | Carries |
| --- | --- | --- | --- |
| 1 | plugin → CLI | `GET /hello` (HTTP, all 16 ports) | nothing; the answer carries `tether`, `protocol`, `project`, `key`, `launch` |
| 2 | plugin → CLI | `GET /socket` upgrade | `Sec-WebSocket-Key` |
| 3 | plugin → CLI | [`hello`](README.md#hello) | `protocol`, `launch`, `place` |
| 4 | CLI → plugin | [`welcome`](README.md#welcome) | `protocol`, `project`, `session`, `mode`, `refs` |
| 5 | CLI → plugin | [`pull`](README.md#pull) | `bytes`, `anchors` |
| 6 | plugin → CLI | `tree` | `anchors` (id, found, roots with name, class, shape); [payload](README.md#payload): the serialized roots when `bytes` was true |
| 5′, 6′ | | `pull` with `bytes: true` and its `tree` again | only when a built place failed to bind by shape |
| 7 | CLI → plugin | [`bind`](README.md#bind) | `revision`, `anchors` (id, roots as [runs](README.md#runs)) |
| 8 | CLI → plugin | `patch` (zero or more) | see [serve-files-to-studio.md](serve-files-to-studio.md) |
| 9 | CLI → plugin | `notice` (zero or more) | `level`, `text` |
| 10 | plugin → CLI | `applied`, one per `patch` | `revision`; the CLI ignores it |

Messages 3 to 10 are each one wire [frame](README.md#frame): a JSON [header](README.md#header) whose `type` names the message, then the payload.

## Walkthrough

1. **`init.server.luau`, `Session.start`** (`plugin/Session.luau`). The plugin runs only when `RunService:IsEdit()` is true, so a play test does not connect. `Session.start` reads the attribute `TetherLaunch` on `ServerStorage` into `launchKey` (empty when absent or not a string); a place `serve --open` built carries one ([serve.md](serve.md#walkthrough), step 4). It mounts the widget, which is shown a `View` (`status`, `project`, `mode`, `bound`, `servers`, `notices`) and may call two `Actions`: `connect(port)` and `disconnect()`. Then it starts two loops: every 3 s (`SECONDS_BETWEEN_SWEEPS`), `look()` when there is no connection; every 0.5 s, the bound count is refreshed in the view while live.

2. **`Session.look`, `Bridge.sweep`** (`plugin/Bridge.luau`). The sweep asks every port at once for the `/hello` answer, so the plugin needs no setting for which port a project uses.

   ```text
   sweep():
       for port in 34900..34915, each in its own task:
           GET http://127.0.0.1:{port}/hello
           keep it when the status is 200 and the body decodes to a table with a "tether" field; add .port
       wait for all 16; sort by port

   look():
       found = sweep()
       if a connection was made meanwhile: return
       view.servers = [{ port, project }] for found
       view.status  = "searching" if none, else "offline"
       for server in found (by port):
           wasLaunchedForThis = launchKey != "" and not launchKeyIsSpent and server.launch == launchKey
           if wasLaunchedForThis or (reconnectTo != nil and server.key == reconnectTo):
               launchKeyIsSpent = true
               connect(server)
               return
   ```

   The plugin connects by itself to the first server, by port, that meets either rule:
   1. The place was built by `serve --open` and this server announced the same [launch key](README.md#launch-key). After any automatic connection the launch key is spent until the plugin is loaded again.
   2. This server has the [project key](README.md#project-key) of the server the plugin last connected to, and that connection did not end by an error notice, a handler failure or Disconnect (each sets `reconnectTo = nil`). This is how a window reconnects after `serve` is restarted.

   Otherwise the servers are only listed. `Actions.connect(port)` sweeps again and connects to the server on that port, or notes `No tether server answers on port {port} any more`.

3. **`Session.connect`, `Bridge.connect`.** `connect` first calls `leave()`, which closes any current connection and bumps `generation`; every callback of the new connection checks it still has the current [generation](README.md#generation), so a late message from an old [socket](README.md#socket) is ignored. It sets `reconnectTo = server.key`, status `connecting`, and opens a WebSocket to `ws://127.0.0.1:{port}/socket` with `HttpService:CreateWebStreamClient`. On the CLI, the upgrade posts `Event::Opened`, and `Session::studio` adds a `Client` in state `Greeting` ([serve.md](serve.md#the-endpoint)).

4. **`hello`.** When the socket opens, the plugin sends `{ type: "hello", protocol: 1, launch: launchKey, place: game.Name }`. `launch` is sent even when empty or spent. The CLI reads `place` but does nothing with it.

   Incoming messages are queued in `inbox` and handled one at a time, in order. A handler that throws notes `tether stopped at "{type}": {problem}` as an error, clears `reconnectTo` and leaves. A message whose `type` has no handler is ignored.

5. **`Client::received`, `hello`** (`cli/src/server/client.rs`).

   ```text
   on hello { protocol, launch }:
       if protocol != wire::PROTOCOL (1):
           fail "the plugin speaks protocol {protocol} and this tether speaks 1; run `tether plugin install`, then restart Studio"
       send welcome { protocol: 1, project: setting.project, session: self.number,
                      mode: setting.mode.name(), refs: reflection::classes_with_references() }
       built_at = if launch == setting.built.key and not setting.built.claimed:
                      setting.built.claimed = true
                      setting.built.revision
                  else none
       pull(tree, bytes: built_at is none)
   ```

   - `welcome` carries the project name for the window's header, the client's connection number as `session`, the mode's name, and `refs`: every class in the reflection database that has a reference property scripts can read, mapped to those property names (`Parent` excluded). The plugin does not check `welcome.protocol`; the check is the CLI's alone.
   - The launch key is claimed at most once per `serve`, by the first window whose `hello` carries it. That window is the place `--open` just built from the tree, so it is asked for [shapes](README.md#shape) without bytes.
   - `hello` is not tied to a state: a second `hello` on the same socket starts the first sync again.

6. **Plugin, `handlers.welcome`.** Shows the project and mode, sets status `syncing`, and, unless the mode is `files`, arms [capture](README.md#capture) with `refs`, `send` and the plugin's current [revision](README.md#revision). Armed capture records edits from now on but sends nothing until `bind` ([serve-studio-to-files.md](serve-studio-to-files.md)).

7. **`Client::pull`, `server::client::anchors`.** The pull tells the plugin which parts of the place to walk. Only instances [fixed in place](README.md#fixed-in-place) can be found by a path that means the same in every place, so each of them becomes a wire anchor and the plugin walks the anchor's other children.

   ```text
   anchors(tree):
       waiting = [(root, path [])] if the root is fixed in place, else []
       while (id, path) = waiting.pop():                        # depth first, in child order
           names = []
           for child in tree.children(id):
               if child is fixed in place: waiting.push((child, path + [{ name, class }]))
               else: names.push(child.name)
           anchors.push(Anchor { id, path, open: tree.is_open(id), names })

   pull(tree, bytes):
       asked = [anchor.id for anchor in anchors(tree)]
       state = if bytes: Uploading else: Walking
       send pull { bytes, anchors }
   ```

   A class is fixed in place when the reflection database tags it a service, or it is `DataModel`, `StarterPlayerScripts` or `StarterCharacterScripts`. The root `DataModel` is the anchor with the empty path; each service in the tree is an anchor whose path is one step. `names` lists the anchor's [loose children](README.md#loose-child). `open` is whether the anchor is an [open node](README.md#open-node).

8. **Plugin, `handlers.pull`, `Upload.pull`** (`plugin/Upload.luau`, `Walk.luau`, `NeverSynced.luau`).

   ```text
   pull(asked):
       for anchor in asked.anchors:
           instance = resolved(anchor.path)
           if instance:
               binding.bind(anchor.id, instance)                  # anchors are bound now, before bind
               for child in instance:GetChildren():
                   leftOut = neverSynced.is(child)
                             or neverSynced.isService(child)
                             or (anchor.open and child.Name not in anchor.names)
                   if not leftOut:
                       below = walk.of(child, neverSynced.is)
                       listed += { name: child.Name, class: child.ClassName, shape: below.shape }
                       walks[anchor.id] += [below.instances]
                       roots += child
           anchors_out += { id: anchor.id, found: instance != nil, roots: listed }
       payload = if asked.bytes and roots not empty: SerializationService:SerializeInstancesAsync(roots)
       send tree { anchors: anchors_out }, payload
   ```

   - `resolved(path)` starts at `game`. Directly under `game` a step is `game:GetService(class)`, falling back to `game:FindFirstChild(name)` if that call fails; below that it is `FindFirstChildOfClass(class)`, else `FindFirstChild(name)`. Any step that finds nothing gives `found: false`.
   - [Never synced](README.md#never-synced): an instance whose `Archivable` is false, whose class is `Terrain`, `StarterPlayerScripts` or `StarterCharacterScripts`, or that is `workspace.CurrentCamera`. A never-synced instance is left out with everything below it. A service is never walked as a child; the services the tree holds are anchors of their own.
   - Under an open anchor, a child the tree does not name is not walked, uploaded or touched at all.
   - `Walk.of` lists the root and its kept descendants depth first, parent before children, in `GetChildren` order. The shape is, in that same order, the number of kept children of each instance. The plugin keeps each walk's instance list in `walks`, keyed by anchor id; `bind` will address instances by their position in it.
   - All roots of all anchors go into one payload, in the order they were listed.

9. **CLI, a `tree` while `Walking`: a built place.** See [Binding by shape](#binding-by-shape). When every anchor matches, the client sends `bind`, becomes live and catches up; otherwise it pulls again with `bytes: true` and is `Uploading`.

10. **CLI, a `tree` while `Uploading`: `Client::uploaded`.** This reads Studio's place into a [fragment](README.md#fragment), pairs it with the tree, and either answers itself (files win) or returns a [proposal](README.md#proposal) (Studio wins).

    ```text
    uploaded(anchors, payload, tree, journal, setting):
        fragment = empty, or binary::fragment(binary::read(payload))
        nodes = fragment.roots()                                  # in upload order
        anchored = []; walked = Walked { anchors: [], paired: {}, left_alone: {} }
        for uploaded in anchors:
            if uploaded.id not in self.asked or not tree.holds(uploaded.id):
                fail "the plugin sent a part of the place nobody asked for"
            roots = []
            for listed in uploaded.roots:
                node = nodes.next() or fail "the plugin listed more instances than it sent"
                walk = fragment.subtree(node)                     # depth first, like Walk.of
                if shape of walk != listed.shape:
                    fail "Studio serialized {listed.name} differently from how the plugin walked it"
                roots.push(walk)
            if not uploaded.found:
                notice("warn", "{tree.path(uploaded.id)} is not in this place, so it is not synced")
                continue
            anchored.push(Anchored { id: uploaded.id, roots: [walk[0] for walk in roots] })
            walked.anchors.push({ id: uploaded.id, roots })
        { difference, left_alone } = compare::compare_anchors(tree, fragment, anchored)
        walked.left_alone = fragment.subtree(root) for root in left_alone
        walked.paired = { pair.node -> pair.id for pair in difference.pairs }
        if files_win(setting, self.built_at): send bind and patch, state = Live, return none   # step 11
        return Proposal { base: journal.revision(), patch: difference.toward_tree(tree, fragment),
                          fragment, receipt: Receipt::First(walked) }               # step 12
    ```

    - `binary::fragment` takes the `(class, property)` pairs `binary::read` could not decode ([lost](README.md#lost)) and lists those property names as [unknown properties](README.md#unknown-properties) of every fragment instance of that class, so the comparison skips them.
    - The shape check guards the plugin's positional `walks`: `bind` addresses Studio's instances by position in the plugin's walk, and the CLI computes positions in the deserialized fragment, so the two must have the same structure.
    - An anchor Studio lacks is warned about and skipped: it is not compared, not bound, and nothing under it in the tree is removed.
    - [`walked`](README.md#walked) is the [receipt](README.md#receipt) of the walk: per anchor, the fragment nodes of each root in walk order; which fragment node is paired with which id; which nodes to leave alone. The rules of `compare_children` are in [Pairing Studio with the tree](#pairing-studio-with-the-tree).

11. **Files win** (still in `Client::uploaded`). The tree is not changed; Studio is made to match it.

    ```text
    send bind { revision: journal.revision(), anchors: bound(walked, tree, unplaced = DESTROY) }
    state = Live
    patch(Sent { added: difference.missing,
                 updated: of_anchors(tree, asked) + [{ id, renamed: name, properties } for differing] },
          journal.revision(), tree)
    ```

    Every Studio node that is neither paired nor left alone is told to be destroyed; every tree instance Studio lacks is sent as an addition with its whole subtree and its own ids; every pair that differs is sent the tree's values. The walk never uploads an anchor's own properties; `of_anchors` sends Studio all of the tree's, for every asked anchor that has any. How `patch` turns this into a message is [serve-files-to-studio.md](serve-files-to-studio.md). `Session::heard` gets `None` back and only prints `Studio connected.`.

12. **Studio wins** (`Session::heard`, `commands/serve.rs`). The proposal goes through the same steps as a live change, plus the terminal question.

    ```text
    fitted = files.fitted(tree, proposal.patch)
    if not agrees_to_everything and not commands::agrees_to(at_stake(proposal.patch), ...): decline   # see The confirmation in the terminal
    accepted = core.accept(Origin::Client(number), proposal.base, proposal.patch, proposal.fragment)
    client.settled(Receipt::First(walked), tree, accepted.rejected + fitted.rejected, journal.revision())
    for note in fitted.notes: client.notice("warn", note)
    files.reflect(tree, accepted.applied, now)                 # serve-studio-to-files.md
    forward(accepted.applied)                                  # other live windows; serve.md
    ```

    - `Files::fitted` (`files/write.rs`) takes out of the patch what the files cannot hold, before anything is asked or applied ([fitted](README.md#fitted)). In a first sync the patch has no moves, so three rules apply:
      1. An addition under a parent that takes no children is dropped with the note `{path} takes no new instances from Studio, so what was added to it is not saved`. A parent takes no children when it is an open node, when its [source](README.md#source)'s [form](README.md#form) is `Project`, or when its path is named by the project file and it is neither laid out as a directory nor a model.
      2. A removal of a [pinned](README.md#pinned) instance (form `Project`, or a path the project file names) becomes `Rejected::Removal` with the note `{path} is named by the project file, so it was put back`.
      3. An update of a pinned instance loses its rename (`Rejected::Rename`, note `{path} is named by the project file, so its name was put back`), and an update of a `Project`-form instance loses every property (`Rejected::Set` each, no note).
    - `Core::accept` applies the rest with the window's [origin](README.md#origin) at [base](README.md#base) = the revision at upload; see [accepting-a-patch.md](accepting-a-patch.md).
    - `Client::settled` with `Receipt::First`:

      ```text
      restored = Sent from rejected:
          Set { id, property } -> updated (id, that property)
          Rename { id }        -> updated (id, renamed)
          Removal { id }       -> added id
          Move { id }          -> moved (id, its parent in the tree)
          Missing              -> nothing
      send bind { revision: now, anchors: bound(walked, tree, unplaced = LEAVE_ALONE) }
      state = Live
      restored.updated += of_anchors(tree, asked)
      patch(restored, now, tree)                               # sent only when not empty
      ```

      After `accept`, the instances added from the fragment live in the tree under their old [referents](README.md#referent), so `bound` finds their new ids with `tree.id_of(node)`. A node that is in neither the pairing nor the tree (for example, its addition was dropped by `fitted`) is left alone, so Studio keeps it, unbound, and no Studio instance is destroyed by `bind`. What `fitted` or the core rejected is put back in Studio by the patch; an addition `fitted` dropped is not.
    - The fitted notes go to this window only; the terminal does not print them.

13. **Plugin, `handlers.bind`, `Upload.bind`.**

    ```text
    bind(message, walks):
        for anchor in message.anchors:
            for index, folded in anchor.roots:
                instances = walks[anchor.id][index]
                ids = Runs.expand(folded)
                for position, id in ids:
                    instance = instances[position], or skip
                    id > 0       -> binding.bind(id, instance)
                    id == 0      -> instance:Destroy() under pcall, if it still has a parent      # destroy
                    id == -1     -> binding.leaveAlone(instance)                                  # leave alone
                for position, id in ids where id > 0: binding.settle(instances[position])          # records the parent's id
        walks = {}
        revision = message.revision
        if mode != "files": capture.go(anchors)
        view.status = "live"; view.bound = binding.count()
    ```

    `binding.bind` keeps one instance per id and one id per instance, unbinding whichever was bound before. `binding.settle` records the id of the instance's current parent, which capture later compares against to detect moves. The anchors were bound during `pull`.

14. **The patch after `bind`.** The plugin applies it, sets its revision to the patch's, and answers `applied`, which `Client::received` ignores. See [serve-files-to-studio.md](serve-files-to-studio.md).

15. **`Studio connected.`** `Session::heard` prints it once the client is live and was not before this message.

## Which side wins

`Client::uploaded` decides once per first sync, in this order:

```text
files_win = match setting.mode:
    Files  -> true
    Studio -> false
    TwoWay -> self.built_at is some               # this window holds the place --open just built
              or setting.another_is_live          # another window is already live
              or setting.authority == Files       # --auth files
```

1. The mode overrides everything: `--mode files` never takes Studio's place into the tree, and `--mode studio` always does, even when another window is live.
2. In `two-way` mode, the files win for the window that claimed the built place, which `place::built_to_launch` made from the tree. This path is reached only when [binding by shape](#binding-by-shape) failed.
3. A window joining while another is live is given the tree as it stands, so it does not overwrite what the live window made.
4. Otherwise `--auth` decides; the default, `studio`, lets Studio win.

## Pairing Studio with the tree

`core::compare::compare_children` (`core/compare.rs`) produces a [difference](README.md#difference): `pairs`, `missing` (tree ids Studio lacks), `extra` (Studio roots the tree lacks, each with the tree parent it is under) and `differing` (pairs whose name or properties differ).

```text
compare_children(tree, anchor, loose children of anchor, fragment, Studio's root nodes):
    pair_siblings(anchor, loose children, root nodes)         # queues pairs
    pair_below(queued pairs)
    compare_properties(all pairs)

pair_siblings(parent, children, nodes):
    unclaimed = children grouped by (name, class), each group in child order
    for node in nodes, in order:
        id = first unclaimed child with node's (name, class)
        found -> queue Pair { id, node }
        none  -> extra += Extra { parent, root: node }
    missing += every child still unclaimed

pair_below(queue):                                           # breadth first
    while pair = queue.pop_front():
        pairs += pair
        pair_siblings(pair.id, all tree children of pair.id, the node's children)
```

- A [pair](README.md#pair) is a tree id and a fragment node taken to be the same instance. Order among siblings is ignored except between siblings with the same name and class, which pair in the order they appear.
- A Studio instance with the same name as a tree instance but another class is one missing and one extra.
- An extra's whole subtree is unpaired; nothing below it is compared.

`compare_properties` checks each pair:

```text
name differs = tree name != Studio name                      # never true for a pair made by name
for property in tree's property names, then Studio's names the tree lacks:
    skip if in NEVER_COMPARED: ScriptGuid, SerializedOverrides, ExplorerIconContent, UniqueId, HistoryId
    skip if unknown on either side (tree.unknown(id) or fragment.unknown[node])
    skip if one side lacks it and it is filled by the engine (WorldPivotData on Model and its subclasses)
    ours, theirs = each side's value, or the class default from the reflection database
    same when:
        both missing
        both references: both point at nothing, or at the same tree id, where Studio's target is
            mapped through the pairs (a target that is an unpaired fragment instance is never the same)
        one reference, other missing: the reference points at nothing on either side
        both plain values: values::same
    differing += property when not same                      # sorted by name
```

`Difference::toward_tree` turns a difference into the patch that makes the tree match Studio (Studio wins only):

| Difference | Patch |
| --- | --- |
| `missing` | `removed` |
| `extra` | `added { parent, root }`; references inside the extra's subtree that point at a paired node are repointed to the tree's referent |
| `differing` | `updated`: Studio's name when it differs, and `Set` for each differing property with Studio's value (missing → removed), references repointed the same way |
| each pair whose unknown list differs | `updated.unknown = Studio's list` |
| each pair whose open flag differs | `updated.open = whether the node is in fragment.open` |

The `updated` entries come out in pair order.

## The confirmation in the terminal

`commands::agrees_to` (`commands.rs`) runs only for a Studio-wins first sync, on the patch as `fitted` left it, and only without `--yes`. Its purpose is that tether never deletes a file or rewrites a model file to match a place without the user seeing which ones. `tether unpack` asks with it too ([unpack.md](unpack.md)), with its own `why` and `otherwise`.

```text
agrees_to(project, at_stake = files.at_stake(tree, patch), why, otherwise):
    if at_stake.deleted is empty and at_stake.overwritten is empty: return true
    print why        # "Studio's place differs from the files, and Studio wins the first sync."
    list("Not in the place, so these files will be deleted:", at_stake.deleted)
    list("Different in the place, so these model files will be overwritten:", at_stake.overwritten)
    if stdin is not a terminal:
        print "Not going ahead, because nobody can be asked here. {otherwise}"
                     # otherwise: "Pass --yes to allow it, or --auth files to keep the files."
        return false
    print "Go ahead? [y/N] " (no newline, flushed)
    answer = one line of stdin, trimmed, lower-cased
    return answer is "y" or "yes"
```

[At stake](README.md#at-stake) (`Files::at_stake`, `files/write.rs`):

- `deleted`: for each removed id, the file of every instance in its subtree that has a source with a file. A directory, the project file and meta files are not listed; a script or model laid out as a directory is listed by its `init` file.
- `overwritten`: the model file that holds a changed instance. For a removed id that has no source of its own, an updated id, and the parent of each added root, the owner is found: the instance itself or its nearest ancestor that has a source. If that source is a model, its file is listed.
- Both lists are sorted; `overwritten` is de-duplicated.

`list` prints a heading only when its list is not empty, then up to 12 paths (`MOST_PATHS_LISTED`), each indented two spaces and relative to the project folder, then `  and {n} more` when there are more. An empty answer, end of input, or anything but `y`/`yes` declines.

The loop is blocked while it waits for the answer: no file event, other window or write is handled.

**Declining.** `Session::heard` removes the client and sends it the error notice `The first sync was declined in the terminal, so nothing was changed.` Nothing was applied: the tree, the files and Studio's instances are as before. The plugin notes the error and clears `reconnectTo`, so it does not reconnect by itself; the CLI closing the socket then makes the plugin clear its binding and capture and show `offline`. Capture had been armed and the anchors bound, but no `bind` arrived, so nothing was sent.

## Bind

`bind` tells the plugin, for every Studio instance it walked, which id it is, or what to do with it. It is sent by `server::client::bound` after an upload and by `bound_by_shape` for a built place.

```text
bound(walked, tree, unplaced):
    for anchor in walked.anchors:
        for walk in anchor.roots:                              # fragment nodes in walk order
            ids = [ LEAVE_ALONE (-1)            if node in walked.left_alone
                    walked.paired[node]         if paired
                    tree.id_of(node)            if the node is now in the tree (Studio won, added)
                    unplaced                    otherwise ]
            roots.push(wire::runs(ids))
        Bound { id: anchor.id, roots }
```

| Sentinel | Value | Plugin does | Used for |
| --- | --- | --- | --- |
| [destroy](README.md#destroy) | `0` (`wire::DESTROY`) | destroys the instance if it still has a parent | unplaced nodes when files win |
| [leave alone](README.md#leave-alone) | `-1` (`wire::LEAVE_ALONE`) | marks it left alone and does not bind it | extras under an open node (both paths); unplaced nodes when Studio wins |

`wire::runs` folds the list into pairs `[start, count]`: a positive start counts up (`[5, 3]` is 5, 6, 7), and a sentinel repeats (`[0, 3]` is 0, 0, 0). Ids from one subtree are consecutive because the tree numbers a new subtree depth first as it adds it, so a root that matches usually folds to one pair. `Runs.expand` in the plugin unfolds it. The plugin applies the ids by position in its own walk, which is why the CLI checked shapes.

## Binding by shape

A place `serve --open` built holds exactly the tree as of `Built.revision`, so the plugin is asked for shapes only (`pull` with `bytes: false`) and the CLI binds each Studio instance to the id at the same position in the tree.

```text
on tree while Walking:
    caught_up = journal.since(built_at)               # none when the journal no longer holds entries that old
    bound = bound_by_shape(tree, asked, anchors)
    if bound and caught_up:
        send bind { revision: journal.revision(), anchors: bound }
        state = Live
        for entry in caught_up: self.forward(entry.applied, entry.revision, tree)   # one patch per entry, at its own revision
    else:
        pull(tree, bytes: true)                       # Uploading; built_at stays, so files win in two-way mode

bound_by_shape(tree, asked, uploaded):
    for anchor in asked:
        uploaded = the entry for anchor, or fail
        unclaimed = loose_children(tree, anchor)
        fail unless uploaded.found and len(uploaded.roots) == len(unclaimed)
        for listed in uploaded.roots:
            child = first unclaimed with listed's name and class, or fail; claim it
            ids = tree.subtree(child)                 # depth first, in child order
            fail unless shape of ids == listed.shape
            roots.push(wire::runs(ids))
        Bound { id: anchor, roots }
```

Roots are matched by name and class; below a root, only the shape is compared, and the n-th instance of Studio's walk is bound to the n-th id of the tree's subtree. The journal keeps the last 16,384 [entries](README.md#journal-entry) (`MOST_ENTRIES_KEPT`); `since` gives none when `built_at` is older than that. The entries since the build are sent as ordinary patches, so a file saved while Studio was starting arrives after `bind`.

## State when live

**CLI, `Client`** (`server/client.rs`):

| Field | Value |
| --- | --- |
| `number` | The connection number; the window's origin is `Origin::Client(number)`. |
| `outbox` | The sender to this socket's writer thread. |
| `state` | `Live`. The states run `Greeting` → `Walking` (built place) or `Uploading` → `Live`; `Walking` falls back to `Uploading`. |
| `asked` | The anchor ids of the last `pull`. |
| `built_at` | The built revision when this window claimed the launch key, else `None`. |

From now on `Client::entry` forwards every journal entry from another origin, and `change` messages are accepted unless the mode is `files`.

**Plugin** (`Session.luau`, `Binding.luau`):

- `binding` maps each anchor and each bound walked instance to its id and back, with each bound instance's parent id; left-alone instances are marked.
- `revision` is the last `bind` or `patch` revision; capture sends it as the `base` of each change.
- `walks` is empty; `anchors` holds the anchor instances, which capture watches (unless the mode is `files`).
- The view shows status `live`, the project, the mode and the bound count.

## Failure paths

Every failure below drops the window: the CLI prints `error: Studio: {problem}` on stderr, sends `{problem}` as an error notice, and removes the client, which closes the socket.

| Problem | Raised in |
| --- | --- |
| `the plugin speaks protocol {n} and this tether speaks 1; run `tether plugin install`, then restart Studio` | `hello` |
| `the plugin sent a tree nobody asked for` | `tree` in state `Greeting` or `Live` |
| `the plugin sent a part of the place nobody asked for` | `uploaded`: an anchor id not in the last pull, or no longer in the tree |
| `the plugin listed more instances than it sent` | `uploaded`: fewer roots in the payload than listed |
| `Studio serialized {name} differently from how the plugin walked it` | `uploaded`: shape mismatch |
| a `binary::read` error | `uploaded`: the payload does not decode |
| a frame or JSON error | `wire::decoded`: the message is cut short or its header does not parse |

An error notice also makes the plugin clear `reconnectTo`. On the plugin's side, a handler that throws leaves with `tether stopped at "{type}": {problem}`; a socket error leaves with the warning `Lost the tether server: {why}`.

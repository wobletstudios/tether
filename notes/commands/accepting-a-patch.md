# Accepting a patch

Every change to the [tree](README.md#tree), whatever its [origin](README.md#origin), arrives as a [patch](README.md#patch) written against a [base](README.md#base) [revision](README.md#revision), and goes through one function: `Core::accept(origin, base, patch, &mut fragment)`. It drops the steps that can no longer apply, [rejects](README.md#rejected) by name the steps that lost a conflict, applies the rest to the tree, and records what changed in the [journal](README.md#journal). It leaves behind a changed tree, at most one new journal entry, and an [accepted](README.md#accepted) result whose two lists, [applied](README.md#applied) and rejected, tell the caller what to forward and what to put back.

## In and out

| | |
| --- | --- |
| Arguments | `origin`: `Origin::Files` or `Origin::Client(n)`, where `n` is the [window](README.md#window)'s [client](README.md#client) number. `base`: the revision the patch was written against. `patch`: the steps. `fragment`: the [fragment](README.md#fragment) holding every [instance](README.md#instance) the patch adds. |
| Reads | The tree, the journal entries newer than `base`, and the [core](README.md#core)'s [authority](README.md#authority). |
| Writes | The tree (instances, [ids](README.md#id), [unknown properties](README.md#unknown-properties), [open nodes](README.md#open-node)); one journal entry when anything changed. Added subtrees are moved out of the fragment into the tree. |
| Returns | `Accepted { revision, applied, rejected }`. `revision` is `Some` only when `applied` is not empty. |
| Ends | Never fails and prints nothing. Every refusal is either a `Rejected` value or a step dropped without a word (see [Steps dropped silently](#steps-dropped-silently)). |

Callers, each of which acts on the result in its own way:

| Caller | Origin | Base | Owned by |
| --- | --- | --- | --- |
| `commands::read`, at start-up | `Files` | `0` | [reading-the-project.md](reading-the-project.md) |
| `Session::files_changed` (serve.rs), for each reread file | `Files` | the [entry](README.md#entry)'s `in_step_at`, or the current revision | [serve-files-to-studio.md](serve-files-to-studio.md) |
| `Session::heard` (serve.rs), for a Studio-wins first sync | `Client(n)` | the revision when the upload arrived | [serve-first-sync.md](serve-first-sync.md) |
| `Session::heard`, for a `change` from a live window | `Client(n)` | the `base` the plugin sent | [serve-studio-to-files.md](serve-studio-to-files.md) |

## Walkthrough

1. **`Core::accept`** (core.rs). Settles the patch against the journal, applies what survives, records it.

   ```text
   accept(origin, base, patch, fragment):
       rejected = settle(origin, base, &mut patch)     # drops steps; some drops are named in `rejected`
       applied  = tree.apply(patch, fragment)
       revision = if applied.is_empty(): None
                  else: Some(journal.record(origin, applied.clone()))
       return Accepted { revision, applied, rejected }
   ```

   A patch that changes nothing (every value already equal, every step dropped) takes no revision, so the journal holds only real changes.

2. **`Core::wins`** (core.rs). Decides once per patch whether its origin overrides conflicts.

   ```text
   wins(origin):
       Origin::Files     -> authority == Authority::Files
       Origin::Client(_) -> authority == Authority::Studio
   ```

   Under `Studio` authority every window wins, including against another window, so of two windows that set one property the later arrival stands. When an origin wins, no journal lookup is made for its updates or removals.

3. **`Core::settle`** (core.rs). Walks the four kinds of step in this order and filters each list in place. The journal queries it calls are in step 4.

   ```text
   settle(origin, base, patch):
       wins = wins(origin)

       for updated in patch.updated:                      # keep or drop each Updated
           if tree has no instance updated.id:
               rejected += Missing { id }; drop; continue
           if wins: keep; continue
           if updated.name is Some and journal.renamed_since(base, origin, id):
               rejected += Rename { id }; updated.name = None
           for set in updated.properties:
               if journal.set_since(base, origin, id, set.property):
                   rejected += Set { id, property }; drop set
           keep updated only if it still carries a name, a set, an `unknown` list or an `open` flag

       for id in patch.removed:
           if tree has no instance id: drop                 # silently
           elif not wins and journal.touched_since(base, origin, tree, id):
               rejected += Removal { id }; drop

       for moved in patch.moved:
           parent_is_there = match moved.parent:
               Parent::Known(parent) -> tree.holds(parent)
               Parent::Added(_)      -> true
           if tree has no instance moved.id or not parent_is_there:
               rejected += Missing { id: moved.id }; drop

       for added in patch.added:
           if not tree.holds(added.parent): drop            # silently

       return rejected
   ```

   Moves are never checked against the journal: a move that still has both ends is applied whatever the authority. `Updated.unknown` and `Updated.open` are never checked either. `Rejected::Move` is never produced here; only `Files::fitted` makes it (see [What each rejection means](#what-each-rejection-means)).

4. **The journal queries** (core/journal.rs). Each answers "did another origin change this since `base`?" through `Journal::by_others_since(base, origin, touches)`.

   ```text
   by_others_since(base, origin, touches):
       if base >= journal.revision: return false          # nothing happened since base
       oldest_kept = first kept entry's revision (or journal.revision when none is kept)
       if base + 1 < oldest_kept: return true             # the history needed is gone: assume overlap
       return any entry, newest first, while entry.revision > base,
              with entry.origin != origin and touches(entry.applied)
   ```

   | Query | `touches(applied)` is true when |
   | --- | --- |
   | `set_since(base, origin, id, property)` | some `Changed` in `applied.updated` has this `id` and lists `property` |
   | `renamed_since(base, origin, id)` | some `Changed` has this `id` and a `renamed_from` |
   | `touched_since(base, origin, tree, id)` | some updated id, added root id, or moved id lies within `id`'s subtree, judged by the tree as it is now (`Tree::is_within`) |

   An origin's own entries never conflict with it. Two windows are two origins. A removal made by another origin is not a touch: `touched_since` reads only `updated`, `added` and `moved`.

5. **`Tree::apply`** (core/tree.rs). Applies the surviving steps in a fixed order: all additions, then all moves, then all removals, then all updates. The order lets a move name a parent added by the same patch, lets a move carry an instance out of a subtree before that subtree is removed, and lets an updated reference point at an instance added by the same patch.

   ```text
   apply(patch, fragment):
       for added in patch.added:   applied.added   += add(added, fragment)      # root id only
       for moved in patch.moved:   applied.moved   += relocate(moved)
       for id in patch.removed:    applied.removed += remove(id)
       for updated in patch.updated: applied.updated += update(updated)
       return applied
   ```

   Each helper returns `None` when it does nothing, and nothing is then reported for that step.

   ```text
   add(added, fragment):
       parent = referent of added.parent, else None
       added.root must exist in fragment.dom and must not be the fragment's holder, else None
       fragment.dom.transfer(added.root, into tree.dom under parent)            # referents are kept
       first = next
       for referent in the subtree, depth first, parent before children, children in order:
           ids[referent] = next; referents[next] = referent; next += 1
           move fragment.unknown[referent] to tree.unknown[id], if any
           move fragment.open membership of referent to tree.open, if any
       return Some(first)

   relocate(moved):
       to   = Known(id) -> id;  Added(referent) -> id_of(referent), else None
       from = parent of moved.id, else None
       if from == to or `to` lies within moved.id: None                         # no-op, or into itself
       move the instance under `to`; return Relocated { id, from, to }

   remove(id):
       parent = parent of id, else None                                         # also None for an id already gone
       ids = subtree(id)                                                        # id first, depth first
       forget every id in ids: referent mapping, unknown list, open flag
       destroy the instance in the dom
       return Removed { id, parent, ids }

   update(updated):
       if updated.id == HOLDER or it has no referent: None
       if updated.unknown is Some(list): replace the instance's unknown list (empty list removes it)
       if updated.open is Some(flag): add or remove the id from the open set
       renamed_from = old name, if updated.name is Some and differs from the current name
       for set in updated.properties:
           skip if set.property is in the instance's unknown list
           Some(value): skip if the current value is values::same as value; else store it
           None:        skip if the property is not stored; else remove it
           changed properties += set.property
       None if nothing was renamed and no property changed
       return Changed { id, renamed_from, properties }
   ```

   An `Updated` that only changes `unknown` or `open` returns `None`: those changes reach the tree but are not reported in `applied` and alone do not take a revision.

6. **`Journal::record`** (core/journal.rs). Increments the revision and appends an entry `{ revision, origin, applied }`. When more than `MOST_ENTRIES_KEPT` (16,384) entries are held, the oldest is dropped. The new revision is returned as `Accepted.revision`.

## Data shapes

### Patch and fragment

A patch names existing instances by id and new instances by their referent in the fragment. The fragment is a separate `WeakDom` whose root is a `Folder` [holder](README.md#holder); each child of that holder is the root of one subtree to add.

| `Patch` field | Element | Meaning |
| --- | --- | --- |
| `added` | `Added { parent: Id, root: Ref }` | Put the fragment subtree at `root` under the tree instance `parent`. |
| `moved` | `Moved { id, parent: Parent }` | Reparent `id`. `Parent::Known(id)` is an instance already in the tree; `Parent::Added(ref)` is a fragment node added by this same patch. |
| `removed` | `Id` | Remove this instance and everything below it. |
| `updated` | `Updated { id, name, properties, unknown, open }` | `name: Some` renames. `properties` is a list of `Set { property, value }`: `Some(value)` stores, `None` removes the property. `unknown: Some(list)` replaces the instance's unknown-property list. `open: Some(flag)` sets whether it is an open node. |

| `Fragment` field | Meaning |
| --- | --- |
| `dom` | The instances to add, under the holder. |
| `unknown` | Per fragment [referent](README.md#referent), the property names its reader could not read. |
| `open` | The fragment referents that are open nodes. |

A `Variant::Ref` value inside a `Set` or inside an added instance may hold either a tree referent or a fragment referent. Both stay valid after `apply`, because `WeakDom::transfer` keeps referents, and the tree maps each referent to an id (`Tree::id_of`).

### The tree's own state

| `Tree` field | Meaning |
| --- | --- |
| `dom` | A `WeakDom` whose root is the holder, a `Folder` with id `HOLDER` (`0`). The project root is the holder's first child (`Tree::root`). `Tree::instance(HOLDER)` returns `None`, so no step can update or remove the holder. |
| `ids`, `referents` | The two directions of the id-to-referent map. |
| `unknown` | Per id, the property names that could not be read. |
| `open` | The set of ids that are open nodes. |
| `next` | The next id to mint. Starts at `HOLDER + 1` (`1`). |

### Ids

Ids are minted only by `Tree::add`, one per instance, counting up from `next` in depth-first order, parent before children, children in their stored order. A subtree added in one step therefore holds the consecutive ids `first ..= first + size - 1`, in the same order `Tree::subtree` lists them, which is what lets [serve-files-to-studio.md](serve-files-to-studio.md#the-patch-message) send a whole subtree's ids as one run. An id is never reused: a removed instance's id stays unknown forever, and a move keeps the instance's id. A change of class is a removal and an addition (see [Comparing the tree with a fragment](#comparing-the-tree-with-a-fragment)), so it gives the instance new ids.

### Applied

`Applied` is what actually changed, in the order `apply` ran. It is stored in the journal entry and handed to the views.

| Field | Element | Meaning |
| --- | --- | --- |
| `added` | `Id` | The root id of each added subtree. The rest of the subtree follows in consecutive ids. |
| `moved` | `Relocated { id, from, to }` | The instance and its old and new parent ids. |
| `removed` | `Removed { id, parent, ids }` | The removed root, its former parent, and every id that went, root first. |
| `updated` | `Changed { id, renamed_from, properties }` | `renamed_from` is the old name when the name changed. `properties` lists only the properties whose stored value really changed. |

### The journal

`Journal { entries, revision }`. `revision` starts at `0` (the empty tree) and only grows. Each entry is `Entry { revision, origin, applied }`, called a journal entry below. At most 16,384 entries are kept; older ones are dropped from the front. Two consequences:

1. `by_others_since` treats a base older than the oldest kept entry as conflicting with everything, so a patch from an origin without authority, written against history the journal no longer holds, loses every update and removal it carries.
2. `Journal::since(base)` returns `None` in the same case. It is the catch-up list a built place is replayed from ([serve-first-sync.md](serve-first-sync.md)); `Journal::latest` is what `Session::forward` hands to each window ([serve-files-to-studio.md](serve-files-to-studio.md)).

### Unknown properties and open nodes

Unknown properties are recorded per instance so that what a reader could not read is never overwritten or compared. `Tree::update` skips any `Set` naming one; `compare` skips them on either side. The list arrives with an added instance (from `Fragment.unknown`) and is replaced only by an `Updated.unknown`. Where the lists come from is owned by [reading-the-project.md](reading-the-project.md) for files, and by [serve-first-sync.md](serve-first-sync.md) and [serve-studio-to-files.md](serve-studio-to-files.md) for what a window sends.

An open node is an instance whose unknown children are left alone (from `ignoreUnknownInstances`, see [reading-the-project.md](reading-the-project.md)). The tree only stores the flag: it arrives with an added instance and changes through `Updated.open`. `Tree::is_open` is read by the [files view](README.md#files-view) and by the first sync, not by `accept`.

## What each rejection means

`Rejected` names a step that did not happen, so that the origin can put its own side back to match the tree. The core does not put anything back itself.

| Variant | Made by | Means | From files: `Files::restore` | From a window: `Client::settled` |
| --- | --- | --- | --- | --- |
| `Set { id, property }` | `settle`, when `set_since`; `Files::fitted`, for any property of an instance whose source is the project file | The property keeps the tree's value. | Rewrites that property in the owner's files. | Sends the tree's current value back in a `patch`. |
| `Rename { id }` | `settle`, when `renamed_since`; `Files::fitted`, for a [pinned](README.md#pinned) instance | The instance keeps the tree's name. | Rewrites the files that carry the name. | Sends the current name back. |
| `Removal { id }` | `settle`, when `touched_since`; `Files::fitted`, for a pinned instance | The instance stays, with whatever another origin did inside it. | Lays the subtree out again as if it had just arrived. | Sends the subtree back as an addition with its existing ids. |
| `Move { id }` | `Files::fitted` only | The instance stays where it is. | Nothing. | Sends a move back to its current parent. |
| `Missing { id }` | `settle`: an update naming an id that is gone, or a move whose instance or `Known` parent is gone | The target no longer exists, so there is nothing to put back. | Nothing. | Nothing. |

The files column is detailed in [serve-files-to-studio.md](serve-files-to-studio.md#putting-a-rejected-file-change-back); the window column is detailed in [serve-studio-to-files.md](serve-studio-to-files.md), and the message it sends is the `patch` described in [serve-files-to-studio.md](serve-files-to-studio.md#the-patch-message).

### Steps dropped silently

These steps disappear without a `Rejected`, because the tree already shows the outcome the origin wanted, or because the step can no longer mean anything:

1. A removal of an id that is gone (including the holder).
2. An addition under a parent the tree does not hold.
3. A move to the parent the instance already has, or into its own subtree (`Tree::relocate`).
4. A `Set` naming an unknown property, a `Set` to a value that is already stored, and a removal of a property that is not stored (`Tree::update`).
5. An update to an instance removed earlier in the same patch (`Tree::update` finds no referent).

## Comparing the tree with a fragment

Rereading a file, the Studio-wins first sync and a live Studio change all hold a fresh description of instances the tree already has. `core/compare.rs` turns the difference between the two into a patch, which then goes through `accept` like any other.

### Entry points

| Function | Pairs | Used by |
| --- | --- | --- |
| `compare(tree, id, fragment, node)` | One tree instance with one fragment node, then everything below both. | `Files::reread` ([serve-files-to-studio.md](serve-files-to-studio.md)) |
| `compare_children(tree, parent, children, fragment, nodes)` | A given list of tree children against a given list of fragment nodes, then below. | `compare_anchors` |
| `compare_anchors(tree, fragment, anchored)` | `compare_children` for each [wire anchor](README.md#wire-anchor), with its loose children and the place's roots under it. Extras under an open node are taken out and returned as `left_alone`. | `Client::uploaded`, the first sync ([serve-first-sync.md](serve-first-sync.md)); `tether unpack` ([unpack.md](unpack.md)) |
| `compare_alone(tree, pairs, fragment)` | Nothing: takes the pairs as given and compares only their own names and properties. | `server::client::changed`, a live change ([serve-studio-to-files.md](serve-studio-to-files.md)) |

Each returns a `Difference`:

| Field | Element | Meaning |
| --- | --- | --- |
| `pairs` | `Pair { id, node }` | A tree instance and the fragment node that describes it, in breadth-first order. |
| `missing` | `Id` | Tree instances with no counterpart: to be removed. |
| `extra` | `Extra { parent, root }` | Fragment nodes with no counterpart, and the tree id to add them under. |
| `differing` | `Differing { id, node, name, properties }` | A pair whose name differs (`name`), or whose listed properties differ, sorted by name. |

### How instances are paired

```text
compare(tree, id, fragment, node):
    if either side is absent: return an empty Difference
    if the classes differ:
        missing = [id]; extra = [{ parent of id, node }]       # replaced whole, never paired
        return
    pair_below(queue = [Pair { id, node }])
    compare_properties()

pair_below(queue):
    while a pair is queued (first in, first out):
        pairs += pair
        pair_siblings(tree children of pair.id, fragment children of pair.node)

pair_siblings(parent, children, nodes):
    group the tree children by (name, class), each group in child order
    for node in nodes, in order:
        if its (name, class) group has a child left: take the first, queue the pair
        else: extra += { parent, root: node }                  # the whole fragment subtree is added
    missing += every child left in any group, in child order
```

Pairing is by name and class, never by position, so reordering siblings is not a difference. Siblings sharing a name and class pair in the order they appear on each side. A renamed instance therefore does not pair below the compared root: it shows up as one missing and one extra. Only the root of `compare`, and the pairs handed to `compare_alone`, can differ by name.

### Which properties are compared

For each pair, the property names are those stored on the tree instance followed by those stored only on the fragment node. A name is skipped when:

1. it is one of `NEVER_COMPARED` (reflection.rs): `ScriptGuid`, `SerializedOverrides`, `ExplorerIconContent`, `UniqueId`, `HistoryId`;
2. it is in the unknown list of either side;
3. one side lacks it and `reflection::is_filled_by_the_engine` holds: `WorldPivotData` on `Model` and every class that is a `Model`.

A side that lacks a property is given the class default (`reflection::default_of`, the nearest class in the lineage that declares one), so a value equal to the default matches a property left out. Then:

```text
same(ours, theirs):
    (None, None)                      -> same
    (Ref a, Ref b)                    -> same when both point nowhere, or both point at the same tree id
    (value, value)                    -> values::same
    (Ref r, None) or (None, Ref r)    -> same when r points at nothing in the tree or the fragment
    otherwise                         -> differ
```

Where a fragment reference points (`target`): a fragment node that was paired counts as its tree id; a tree referent counts as its id; an unpaired fragment node (an instance that will be added) never equals anything; anything else is nothing. So a reference is compared by what it points at, not by referent.

`values::same` (core/values.rs): equal variants are the same. Otherwise the second value is coerced to the first one's type (`values::coerced`: `Color3` and `Color3uint8`, the number types when nothing is lost, numbers to `Enum` and `BrickColor`, text to `ContentId`, `Content` and `BinaryString` and back); if no coercion exists they differ. The two are then serialized to JSON and compared number by number with a relative tolerance of `1e-6` (`CLOSE_ENOUGH`, scaled by the larger magnitude, at least 1). NaN serializes as `null`, so NaN is the same as NaN.

### `Difference::toward_tree`

Builds the patch that makes the tree match the fragment. It mutates the fragment so that the added instances refer to the tree where they should.

```text
toward_tree(tree, fragment):
    paired = { pair.node -> tree referent of pair.id }
    patch.removed = missing
    for extra in extra:
        in every node of the extra subtree, rewrite a Ref that points at a paired node
            to that node's tree referent
        patch.added += Added { parent: extra.parent, root: extra.root }
    for differing:
        Updated.of(id):
            name = fragment name, if differing.name
            properties = for each differing property:
                Set { property, value: the fragment's value, a Ref to a paired node mapped to its tree referent;
                      None when the fragment lacks it }        # None removes it from the tree
    for every pair:
        if the tree's unknown list differs from the fragment node's: Updated.unknown = the fragment's list
        if the tree's open flag differs from the fragment node's:     Updated.open = the fragment's flag
    patch.updated = the Updated values, in pair order
```

A reference to an unpaired fragment node is left as a fragment referent; it becomes valid in the tree when that node is added by the same patch. No `moved` step is ever produced by a comparison.

## Invariants other steps rely on

1. Ids are stable for an instance's lifetime and never reused, so a window's [binding](README.md#binding) and the files view's maps can key on them.
2. `Applied.added` holds subtree roots only; the ids below follow consecutively in `Tree::subtree` order.
3. `Applied.removed[*].ids` lists every id that left the tree, so views can forget them without walking a tree that no longer holds them.
4. A revision is taken only when something changed, and `Journal::latest` after a non-empty `accept` is the entry of that accept.
5. A `Set` reported in `Applied` changed the stored value; setting a value to itself is never forwarded or written.

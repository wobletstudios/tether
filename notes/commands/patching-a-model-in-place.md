# Patching a model in place

`binary::patch::patched(original, edits)` (cli/src/binary/patch.rs) is the [in-place patch](README.md#in-place-patch): it changes some property values inside an existing `.rbxm` by replacing only the property chunks those values live in, keeping every other chunk byte for byte. It exists for model files that hold [unknown properties](README.md#unknown-properties): rewriting such a file from the [tree](README.md#tree) would drop what tether could not read, while patching leaves those bytes where they were. It leaves behind nothing but the returned bytes, which the caller writes; on any doubt it refuses with a reason, and the caller rewrites the file instead and says so.

## In and out

| | |
| --- | --- |
| Called by | `in_place` in cli/src/files/write.rs, from `Files::wanted`, during `Files::write` ([serve-studio-to-files.md](serve-studio-to-files.md#model-files)). Nothing else calls it outside tests. |
| Arguments | `original`: the model file's bytes as they are on disk. `edits`: `[Edit { at, property, value }]`. |
| `Edit.at` | Child indexes from the file's top-level [instance](README.md#instance) down to the edited instance; `[]` is the top-level instance itself. |
| `Edit.property` | The property's name as the tree holds it (canonical), or `"Name"` for the instance's name. |
| `Edit.value` | The new value. |
| Reads | Nothing but its arguments, the reflection database (defaults, canonical names) and the process-wide memory of `binary::read`. |
| Returns | `Ok(bytes)`: the patched file. `Err(reason)`: a sentence the caller puts in its note. |
| Side effects | None. It writes no file and prints nothing. |

## Walkthrough

1. **Deciding to patch** (`Files::wanted`, `Form::Model` branch, cli/src/files/write.rs). A model file is patched only when all of these hold; otherwise it is rewritten from the tree.

   ```text
   held     = [id] if the source is nested else tree.subtree(id)
   dropped  = every "<Class>.<property>" among tree.unknown(h) for h in held
   if dropped is empty:  rewrite from the tree                  # nothing would be lost
   match edits:
       Some(_) and the file holds or receives a link  -> Err("it holds references to instances in other files")
       Some(edits)                                    -> in_place(tree, id, file, edits)
       None                                           -> Err("its instances were added, removed, moved or renamed")
   Ok(bytes)  -> write bytes (and the nested model's meta file)
   Err(why)   -> rewrite from the tree, note:
       "<file> was rewritten without <dropped joined by \", \">, which this tether cannot read (<why>). Update tether, then save the model from Studio again."
   ```

   "Holds or receives a link" means a held instance has a reference to an instance outside the file, or is itself the target of a [link](README.md#link): either needs link attributes written into the file, which a patch does not do.

2. **`Queue::edits_alone(id, is_in_the_same_file)`** (write.rs). Supplies `edits`.

   ```text
   edits_alone(id, same) = Some(queue.set[id] or [])   if same and id not in queue.reshaped
                           None                        otherwise
   ```

   - `same` is true when the instance's newly laid out [source](README.md#source) equals its recorded one (same form, path and nesting): the file is the one on disk. In the whole re-layout loop of `Files::write` only [touched](README.md#touched) instances that keep their file get this far; in the alone loop `same` compares the recorded source with `Layout::alone`'s.
   - `queue.reshaped` holds owners whose file gained, lost or moved instances (`Files::reshaped`), and gives `None`. A renamed instance with its own source is laid out again with a new stem; when that stem differs, the path differs and `same` is false, giving `None`.
   - `queue.set[owner]` gathers, since the last write, one `Edited { id, property }` per property in each [applied](README.md#applied) update inside the owner's file (`Files::rewrite`), and `Edited { id, "Name" }` for each instance inside a model file that was renamed (`Files::renamed`). Repeats are kept; they carry the same current value.
   - `Some([])` is possible (an owner touched with no property). Patching with no edits returns the original bytes, which `put` then finds already written.

3. **`in_place(tree, model, file, edits)`** (write.rs). Builds the `Edit`s from the tree as it is at write time and calls `patched`.

   ```text
   in_place(tree, model, file, edits):
       original = fs::read(file)                           # an io error ends it with that error's text
       for Edited { id, property } in edits:
           instance = tree.instance(id) or Err("an edited instance left the tree")
           value = String(instance.name)                   if property == "Name"
                   instance.properties[property]
                   or reflection::default_of(class, property)
                   or Err("<property> was cleared and has no default")
           at = []; node = id
           while node != model:
               parent = tree.parent(node)                  or Err("an edited instance left the model")
               at.push(index of node in tree.children(parent))
               node = parent
           at.reverse()
       return patched(original, edits)
   ```

   The path uses the tree's child order. It matches the file's because the tree's children of a model come from reading that file, and any change to the set or order of instances inside it makes the owner reshaped. A nested model's file holds the instance alone and its children have their own files, so its edits always have `at = []`.

4. **`chunks::stored(original)`** (cli/src/binary/chunks.rs). Splits the file into its header and chunks, decompressing each, and keeps every chunk's raw bytes and compression. See [The file layout](#the-file-layout).

5. **`chunks::classes(&stored.file)`**. Reads every `INST` chunk into `Class { index, name, instances }`, keyed by class index.

6. **`expected = binary::read(original)`** (cli/src/binary.rs). Reads the file the way every other reader does, giving the instances and the [lost](README.md#lost) properties ([reading-the-project.md](reading-the-project.md#model-files-the-reader-cannot-fully-decode)). `expected.dom` is what the patched file must read back as; each replacement updates it.

7. **`paired(dom, file, classes)`**. Pairs each instance of `expected.dom` with its referent in the file, so that a path of child indexes can be turned into a referent and a column's referents into instances.

   ```text
   paired(dom, file, classes):
       class_of = referent -> its INST class
       parents  = parents(file)                            # from the PRNT chunk
       tops = dom.root().children()
       if tops.len() != 1 or parents.roots.len() != 1:
           Err("the file does not hold exactly one top-level instance")
       pending = [(tops[0], parents.roots[0])]
       while (instance, referent) = pending.pop():
           class = class_of[referent] or Err("an instance in the PRNT chunk has no INST chunk")
           children = parents.children[referent] or []
           if class.name != instance.class or children.len() != instance.children().len():
               Err("the file and the dom it reads as do not line up")
           pending += zip(instance.children(), children)   # the i-th child with the i-th listed child
           referent_of[instance] = referent; instance_of[referent] = instance
   ```

   `parents(file)` requires exactly one `PRNT` chunk of version 0 and splits its pairs: a parent of `-1` makes the subject a root, otherwise the subject is appended to its parent's children in the order the chunk lists them.

8. **`columns(dom, pairing, classes, edits)`**. Groups the edits by the chunk they change: one `Column { class, property, edited: referent -> value }` per (class index, property name).

   ```text
   for edit in edits:
       refuse_written_against_other_chunks(edit.property, edit.value)
       instance = reached(dom, edit.at)                    # top-level instance, then child by index
       referent = referent_of[instance]  or Err("an edited instance is not in the file's tree")
       class    = the INST class listing referent  or Err("an edited instance has no INST chunk")
       column(class, edit.property).edited[referent] = edit.value       # a later edit wins
   ```

   `reached` fails with "the file holds no instance" when the dom is empty and "`<at>` does not lead to an instance" (the index list in Rust debug form, as in `[0, 9]`) when an index is out of range.

9. **`replacement(stored, classes, &mut expected, pairing, column)`**, once per column, in the order columns were first named. Computes the column's new chunk and where it goes.

   ```text
   replacement(column):
       named = "<Class>.<property>"
       if expected.lost has (Class, property or its canonical name):
           Err("<named> could not be read, so it cannot be patched")
       instances = instance_of[r] for r in class.instances      # INST order = column order
                   or Err("an instance of <Class> is outside the tree")
       before = each instance's current value (held), None where it has none
       after  = for each referent: column.edited[r] or before[r] or default_of(Class, property)
                or Err("<named> has no default for the instances not edited")
       refuse_written_against_other_chunks for every value in after
       wanted = written(Class, property, after)                 # how rbx-binary writes this column
       existing = PROP chunks of this class index named wanted.name
       place = match existing:
           []   -> if any before is Some: Err("<named> is stored under a name other than <wanted.name>")
                   After(index of the last INST or PROP chunk of this class)
                         or Err("an edited class has no INST chunk")
           [at] -> if its type id != wanted.type_id:
                       Err("<named> is stored as type 0x.., not the 0x.. it would be written as")
                   unedited = before, all Some  or Err("<named> is missing from some instances")
                   if written(Class, property, unedited).values != the stored values:
                       Err("<named> would not be written back as it was stored, so patching would lose data")
                   Instead(at)
           _    -> Err("<named> is stored in more than one chunk")
       for (instance, value) in zip(instances, wanted.read_back): hold(expected.dom, instance, property, value)
       return Replacement { place, class, name: wanted.name,
                            chunk: property_chunk(class index, wanted.name, wanted.type_id, wanted.values),
                            compression: stored.raw[place.at()].compression }
   ```

   `patched` refuses a second replacement with the same class and stored name: "two edited properties are both stored as `<name>`".

10. **`written(class, property, values)`**. Encodes a column by letting rbx-binary write it, so tether never encodes a value type itself.

    ```text
    written(Class, property, values):
        dom = a "DataModel" holder with one new Class instance per value, holding only
              that value: as its Name when property == "Name" (a non-String is
              Err("<Class>.<property> takes a String")), else as the one property
        bytes = binary::write(dom, those instances, Packing::Plain)   # rbx-binary's error passes through
        file = chunks::parse(bytes)
        if the file has not exactly one class, or its referents are not 0, 1, …, n-1 in order:
            Err("<Class>.<property> was not written as one column in order")
        column = the one PROP chunk named "Name" when property == "Name",
                 else the one PROP chunk not named "Name"
                 or Err("<Class>.<property> is not written as exactly one chunk")
        read = binary::read(bytes)
        read_back = each instance's value as read
                    or Err("<Class>.<property> does not read back from what it is written as")
                    (also when anything was lost, or a value is missing)
        return Written { name: column.name, type_id: column.type_id, values: column bytes, read_back }
    ```

    `wanted.name` is the name rbx-binary stores the property under, which can differ from the tree's name (a saved alias). `read_back` is how the new column reads, which is what the patched file will hold even where it differs from the requested value in representation.

11. **`spliced(original, stored, replacements)`**. Assembles the file.

    ```text
    bytes = stored.file.header                             # the 32 header bytes, unchanged
    for (at, raw) in stored.raw:
        bytes += packed(replacement.chunk, replacement.compression)  if a replacement is Instead(at)
                 raw.bytes                                           otherwise, byte for byte
        bytes += packed(r.chunk, r.compression) for each replacement r that is After(at)
    bytes += original[end of the END chunk ..]             # anything after END, unchanged
    ```

    A replaced chunk keeps the compression of the chunk it replaces; a new chunk takes the compression of the chunk it follows. `packed` compresses with LZ4 (`lz4_flex` block) or zstd (level 0) and writes the chunk header; a zstd failure is "`<NAME>` chunk: `<error>`".

12. **`confirmed(bytes, expected)`**. Rereads the result and refuses it unless it reads as the original with exactly the edits.

    ```text
    reread = binary::read(bytes)
    if not same_instances(reread.dom, expected.dom): Err("the patched file would not read back as edited")
    if not same_losses(reread.lost, expected.lost):  Err("the patched file would lose different properties on reading")
    ```

    - `same_instances` walks both doms from their roots in parallel, requiring equal names, classes and child counts, and builds a map of counterparts; then every pair must have the same number of properties and equal values. A `Ref`, or a `Content` that names an object, is equal when both are none or the left target's counterpart is the right target.
    - `same_losses` requires the same number of losses and each loss to occur equally often in both.

## The file layout

Only what `patched` reads or writes. Numbers are little-endian unless said otherwise.

**Header.** The first 32 bytes, starting with `<roblox!` followed by `89 ff 0d 0a 1a 0a` (`chunks::FILE_START`). A shorter file or another start is "not a Roblox binary file". The header is copied unchanged: patching never adds or removes an instance or a class.

**Chunks.** After the header, chunks follow until one named `END`:

| Bytes | Field |
| --- | --- |
| 4 | Name, padded with NUL. `patched` reads `INST`, `PROP` and `PRNT`; a chunk of any other name is passed through untouched |
| 4 | Compressed length; `0` means the data is stored plain |
| 4 | Uncompressed length |
| 4 | Reserved, zero |
| compressed length, or uncompressed length when plain | The data |

A compressed chunk is zstd when its data starts with `28 b5 2f fd`, otherwise an LZ4 block. Running out of bytes is "the file ends inside a chunk"; a decompression failure is "`<NAME>` chunk: `<error>`". `chunks::stored` keeps each chunk's decompressed data, its compression, and its raw bytes (header and stored data as they were in the file), which is what makes byte-for-byte copying possible.

**Referent lists.** Referents are `i32`s stored as a list: the bytes are interleaved (all first bytes of each big-endian value, then all second bytes, and so on), each value is zigzag-encoded, and each is the difference from the previous one (`chunks::numbers`).

**`INST`** (one per class): class index (`u32`), class name (`u32` length then bytes), one byte the code skips, instance count (`u32`), then that many referents.

**`PROP`** (one per class and property): class index (`u32`), property name (`u32` length then bytes), type id (one byte), then the values: one per instance of the class, in the order of that class's `INST` referents. `patched` never decodes values; it compares and replaces this column as a whole.

**`PRNT`**: version byte (must be `0`), count (`u32`), then `count` child referents and `count` parent referents; parent `-1` means top-level. Children of one parent are listed in order.

## `Name`

`Name` is a column like any other in the file (a `PROP` chunk named `Name`), but rbx-dom keeps it as the instance's name rather than a property. The code handles it in four places: `held` reads `instance.name` and `hold` sets it (a non-String is "Name takes a String"); `written` puts the values in the scratch instances' names and picks the `Name` chunk; `in_place` sends the tree's name for an `Edited { property: "Name" }`. Renaming an instance inside a model file is therefore patched like a property edit.

## Values `patched` will not write

`refuse_written_against_other_chunks` refuses a value whose type is one of `WRITTEN_AGAINST_OTHER_CHUNKS`: `Ref`, `SharedString`, `NetAssetRef`, `Content`. The message is "`<property>` holds a `<Type>`, which is written against other chunks of the file". It is checked for each edit and again for every value of the column after defaults are filled in. An edit to a reference inside a model with unknown properties is therefore always rewritten instead.

## Every refusal

In the order they can arise. `<named>` is `<Class>.<property>`.

| Where | Text |
| --- | --- |
| `in_place` | The io error reading the file |
| `in_place` | `an edited instance left the tree` |
| `in_place` | `<property> was cleared and has no default` |
| `in_place` | `an edited instance left the model` |
| `chunks::stored` | `not a Roblox binary file` |
| `chunks::stored`, `chunks::class`, `parents` | `the file ends inside a chunk` |
| `chunks::stored` | `<NAME> chunk: <decompression error>` |
| `binary::read` | Its own refusals ([reading-the-project.md](reading-the-project.md#model-files-the-reader-cannot-fully-decode)) |
| `paired` | `the file does not hold exactly one top-level instance` |
| `parents` | `the file has no PRNT chunk` |
| `parents` | `the file has more than one PRNT chunk` |
| `parents` | `the PRNT chunk is of an unknown version` |
| `paired` | `the dom lost one of its own instances` |
| `paired` | `an instance in the PRNT chunk has no INST chunk` |
| `paired` | `the file and the dom it reads as do not line up` |
| `columns`, `replacement` | `<property> holds a <Type>, which is written against other chunks of the file` |
| `reached` | `the file holds no instance` |
| `reached` | `<at> does not lead to an instance` |
| `columns` | `an edited instance is not in the file's tree` |
| `columns` | `an edited instance has no INST chunk` |
| `replacement` | `<named> could not be read, so it cannot be patched` |
| `replacement` | `an instance of <Class> is outside the tree` |
| `replacement` | `<named> has no default for the instances not edited` |
| `written` | `<named> takes a String` |
| `written` | rbx-binary's serializer error (a type it cannot write, such as `Region3`) |
| `written` | `<named> was not written as one column in order` |
| `written` | `<named> is not written as exactly one chunk` |
| `written` | `<named> does not read back from what it is written as` |
| `replacement` | `<named> is stored under a name other than <stored name>` |
| `last_chunk_of` | `an edited class has no INST chunk` |
| `replacement` | `<named> is stored as type 0x<found>, not the 0x<wanted> it would be written as` |
| `replacement` | `<named> is missing from some instances` |
| `replacement` | `<named> would not be written back as it was stored, so patching would lose data` |
| `replacement` | `<named> is stored in more than one chunk` |
| `hold` | `the dom lost one of its own instances`, `Name takes a String` |
| `patched` | `two edited properties are both stored as <stored name>` |
| `packed` | `<NAME> chunk: <zstd error>` |
| `confirmed` | `the patched file would not read back as edited` |
| `confirmed` | `the patched file would lose different properties on reading` |

Type ids are printed with `{:#04x}`, as in `0x01`.

## Guarantees

1. Every chunk not named by a replacement keeps its raw bytes, including its compression; so does the header and anything after `END` (the unit tests `an_edit_to_one_instance_among_several_changes_only_its_value_and_its_chunk`, `a_compressed_original_stays_compressed_and_keeps_its_untouched_bytes`, `a_chunk_of_an_unknown_type_is_kept_byte_for_byte_and_still_lost`).
2. A property chunk of a type tether cannot read is never edited (`could not be read`) and stays in the file, still lost on reading.
3. An edit that keeps every value of a plain-stored file gives back the original bytes (the unit test `an_edit_that_keeps_the_value_gives_back_the_same_bytes`). A compressed replaced chunk is compressed again by tether, so its bytes need not match the original's.
4. A property with no chunk yet gets a new chunk placed after the class's last `INST` or `PROP` chunk, with the class default for every other instance (the unit test `an_edit_to_a_property_with_no_chunk_adds_one_and_gives_the_rest_their_default`).
5. Every value in a replaced column other than the edited ones is re-encoded, and the replacement is refused unless re-encoding the unedited column reproduces the stored bytes exactly.
6. The result is returned only after it reads back as the original dom with the edits applied and with the same losses.

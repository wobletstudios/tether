# Reading the project

The stage `build`, `sourcemap` and `serve` all begin with. It loads the [project](README.md#project) file, reads every file the project points at into one [described](README.md#described) subtree, and makes that the first [patch](README.md#patch) of an empty [tree](README.md#tree). It leaves behind a [core](README.md#core) whose tree holds the whole project at [revision](README.md#revision) 1, and a [files view](README.md#files-view) that knows which [instance](README.md#instance) came from which file.

## In and out

- In: the `--project` path (a project file, or a folder holding `default.project.json`; `default.project.json` in the current folder when not given), and the [authority](README.md#authority) the command passes: `Authority::Files` for `build` and `sourcemap`, the `--auth` value for `serve`.
- Read: the project file; every file and folder under each `$path`, except those skipped (see [What each file becomes](#what-each-file-becomes)).
- Written: nothing. Warnings go to stderr.
- Ends: with `commands::Read { core, files }`, or an `Err(String)` naming the file and the problem, which `main` prints as `error: <problem>` and exits with failure (see [Failures](#failures)).

## Walkthrough

1. **Load the project file.** `commands::loaded` (`cli/src/commands.rs`) calls `Project::load` (`cli/src/project.rs`), then prints each of the project's warnings as `warning: <project file>: <warning>` on stderr.

   ```text
   Project::load(path):
       file = path is a directory ? path/default.project.json : path
       text = read file as UTF-8                    # error "<file>: <io error>"
       file = canonicalize(file)                    # absolute; every later path is built from it
       Project::parse(text, file)                   # errors prefixed "<file>: "
   ```

2. **Validate it.** `Project::parse` strips comments, parses JSON and refuses anything it does not know by name, so a typo fails loudly instead of being ignored.

   ```text
   Project::parse(text, file):
       folder = file.parent
       value  = JSON(without_comments(text))        # must be an object: "a project file is an object"
       for (key, value) in value, in file order:
           "name"              + string -> project.name
           "tree"              + object -> project.tree = node(tree, "tree")
           "emitLegacyScripts" + bool   -> project.emit_legacy_scripts      # default true
           "globIgnorePaths"   + array  -> project.ignored = GlobSet of each entry
                                           # a non-string entry: "globIgnorePaths holds text"
           key in READ_BUT_UNUSED       -> warning "`<key>` is a Rojo setting tether does not use"
           one of the four, other type  -> error "`<key>` has the wrong kind of value"
           anything else                -> error "`<key>` is not a project setting"
       no "tree"          -> error "a project file needs a `tree`"
       name missing/empty -> name = file name of folder
   ```

   `READ_BUT_UNUSED` is `servePort`, `serveAddress`, `placeId`, `gameId`, `servePlaceIds`, `blockedPlaceIds`, `syncRules`, `syncbackRules`.

   Each object in the tree becomes a [node](README.md#node) (`project::node`):

   ```text
   node(fields, named):
       for (key, value) in fields, in file order:
           "$className"              + string -> class_name
           "$path"                   + string -> path = normalized(folder / value)
           "$properties"             + object -> properties
           "$attributes"             + object -> attributes
           "$ignoreUnknownInstances" + bool   -> ignore_unknown
           "$id"                              -> warning "`$id` in `<named>` is a Rojo setting tether does not use"
           one of the five, other type        -> error "`<key>` in `<named>` has the wrong kind of value"
           any other "$" key                  -> error "`<key>` in `<named>` is not a project setting"
           any other key + object             -> child { name: key, node: node(value, key) }
           any other key, other type          -> error "`<key>` in `<named>` has the wrong kind of value"
   ```

   - `without_comments` drops `//` and `/* */` comments outside strings, keeping their newlines so serde's line and column numbers still point at the right place, and drops a comma followed only by whitespace and `}` or `]`. Meta files use the same function.
   - `serde_json` is built with `preserve_order`, so children keep the order the file gives them.
   - `normalized` works on the path's text, not the disk: `.` is dropped and `..` pops the last part. A `$path` may lead out of the project folder.
   - `globIgnorePaths` is matched by `Project::is_ignored` against a path made relative to the project folder (a path outside it is matched whole).

3. **Make the two halves.** `commands::read` creates both and runs the first change through them.

   ```text
   read(project, authority):
       files  = Files::new(project)
       core   = Core::new(authority)
       change = files.first()                 # the whole project, as one patch that adds one root
       accepted = core.accept(Origin::Files, change.base, change.patch, &mut change.fragment)
       files.settled(core.tree, change.arriving, accepted.applied, core.journal.revision())
       return Read { core, files }
   ```

   `Files::new` (`cli/src/files.rs`) starts every map empty and collects `named_by_the_project`: every `$path` in the project tree (`files::paths_named_by`), which later writing uses to tell [pinned](README.md#pinned) paths apart. `Core::new` (`cli/src/core.rs`) starts an empty tree (only the [holder](README.md#holder)) and an empty [journal](README.md#journal) at revision 0.

4. **Describe the project.** `Files::first` calls `Reader::whole` (`cli/src/files/read.rs`), which is `Reader::node(project.name, project.tree, parent: none)`. The root instance is named after the project, whatever the tree says.

   ```text
   Reader::node(name, node, parent_class):
       if node.path:
           described = entry(node.path)
               or error "<path>: `<name>` points here, but nothing tether reads is here"
           described.root.name = name
           class = node.class_name
                   ?? (is a plain directory ? inferred(name, parent_class) : none)
           if class and class != described.class:
               if the root's form != Directory:
                   error "`<name>` is given the class <class>, but <path> is a <described.class>"
               described.root.class = class
           if node.ignore_unknown == Some(true): described.open += root
       else:
           class = node.class_name ?? inferred(name, parent_class)
                   ?? error "`<name>` needs a `$className` or a `$path`"
           described = Described::of(new instance <class> named <name>,
                                     Source { form: Project, path: project.file, nested: false })
           if node.ignore_unknown != Some(false): described.open += root
       for (property, written) in node.properties:
           property = reflection::canonical_name(described.class, property)
           root[property] = json::resolved(described.class, property, written)
                            # error "`<name>`: <Class>.<property>: <why>"
       if node.attributes is not empty:
           root.Attributes = json::attributes(node.attributes)     # error "`<name>`: <why>"
       for child in node.children:
           described.take(node(child.name, child.node, described.class))
   ```

   - A plain directory is a root whose [form](README.md#form) is `Directory` and whose class is still `Folder` (no `init` file, no `className` in its `init.meta.json`). Only that can take an [inferred class](README.md#inferred-class); `$className` can re-class any `Directory`, but a script or model file keeps the class its file gives.
   - `inferred(name, parent)` gives `name` as the class when the parent is `DataModel` and `name` is a class the reflection database tags `Service`, or when the parent is `StarterPlayer` and `name` is `StarterPlayerScripts` or `StarterCharacterScripts`. Otherwise none.
   - A node without `$path` is an [open node](README.md#open-node) unless it says `"$ignoreUnknownInstances": false`; a node with `$path` is one only when it says `true` (or its meta file does, step 7).
   - `$properties` and `$attributes` are applied after the `$path` was read, so they override what the files gave. `Attributes` is replaced whole, not merged: `$attributes` replaces attributes from an `init.meta.json` or from `$properties.Attributes`.
   - `Described::take` adds the child's root under this root and appends the child's `sources`, `unknown`, `open`, `lost` and `seen` to this one's.

5. **Read one path.** `Reader::entry` turns one file or folder into a described subtree, or `None` when nothing tether reads is there.

   ```text
   Reader::entry(path):
       name = file name of path
       if name starts with "." or project.is_ignored(path): return None
       if path cannot be stat'ed: return None
       if path is a directory: return directory(path)
       named = forms::named(name)            # stem and kind from the ending
       if named is none:          return None
       if named.stem == "init":   return None            # belongs to its folder (step 6)
       bytes = read path                                 # error "<path>: <io error>"
       match named.kind:
           Meta   -> return None                         # read with its instance, by with_meta
           Script -> described = Described::of(script::read(kind, stem, bytes, emit_legacy_scripts),
                                               Source { Script(kind), path, nested: false })
                     described.seen += (path, hash(bytes))
                     return with_meta(described, <stem>.meta.json beside path, may_set_class: false)
           Model  -> model = model::read(bytes, stem)    # error "<path>: <why>"
                     described = Described::of(model.root, Source { Model, path, nested: false })
                     described.unknown = model.unknown
                     described.lost    = model.lost, each paired with path
                     described.seen   += (path, hash(bytes))
                     return described                    # a meta file beside a model is not read
   ```

6. **Read one folder.** `Reader::directory` decides what the folder itself is, applies its meta file, then reads its entries.

   ```text
   Reader::directory(path):
       entries = list path, sorted (see below)           # error "<path>: <io error>"
       inits   = entries whose stem is "init", kind is not Meta, and which are files
       if 2 or more: error "<path>: holds more than one init file; <second> is the second"
       match the one init:
           Script file -> described = script::read(kind, folder name, bytes, ...)
                          source = Source { Script(kind), path: folder, nested: true }
                          seen += (init file, hash)
           Model file  -> described = model::read(bytes, folder name)   # error "<init file>: <why>"
                          source = Source { Model, path: folder, nested: true }
                          unknown, lost (paired with the init file), seen += (init file, hash)
           none        -> described = Folder named <folder name>
                          source = Source { Directory, path: folder, nested: false }
       described = with_meta(described, path/init.meta.json, may_set_class: no init file)
       children = entries.par_iter().map(entry)          # in parallel, results kept in sorted order
       for child in children:                            # the first Err in sorted order is returned
           if child is Some: described.take(child)
   ```

   An [init file](README.md#init-file) turns its folder into that instance: the folder's entries become its children. The init file and `init.meta.json` are skipped when the folder's entries are read (step 5 returns `None` for stem `init`). Entries are sorted by `names::in_numbered_order` on their [stems](README.md#stem) (a folder's whole name is its stem), then by full path: by stem without its `~N`, the stem without a number first and the numbered ones by number. So children read from a folder come in file-name order, except that `Part~2` comes before `Part~10`: siblings that share a name are read in the order the writer numbered them, which is the order a comparison pairs them in ([accepting-a-patch.md](accepting-a-patch.md)).

7. **Apply a meta file.** `Reader::with_meta(described, path, may_set_class)` reads the [meta file](README.md#meta-file) for the root, if there is one.

   ```text
   with_meta(described, path, may_set_class):
       bytes = read path, or return described unchanged when it cannot be read
       described.seen += (path, hash(bytes))
       meta = meta::read(bytes)                           # errors prefixed "<path>: "
       if meta.class_name:
           if not may_set_class:
               error "<path>: `className` only belongs in the init.meta.json of a directory without an init file"
           described.root.class = meta.class_name
       described.root = meta::apply(meta, described.root, described.class)
       if meta.ignore_unknown == Some(true): described.open += root
   ```

   `meta::read` (`cli/src/files/forms/meta.rs`) accepts `className` (string), `name` (string), `properties` (object), `attributes` (object), `ignoreUnknownInstances` (bool), and ignores `id`. A known key with the wrong type is "`<key>` has the wrong kind of value", any other key "`<key>` is not a meta file setting", a non-object "a meta file is an object". `meta::apply` sets each property under its canonical name through `json::resolved`, replaces `Attributes` when `attributes` is not empty, then sets the name.

8. **Make a script.** `script::read` (`cli/src/files/forms/script.rs`) builds an instance of the class the [kind](README.md#kind) and `emitLegacyScripts` give (table below), named after the [stem](README.md#stem), with `Source` set to `script::text(bytes)`: the bytes as UTF-8 with invalid sequences replaced, a leading byte order mark removed, and every CRLF turned into LF. `RunContext` is added only when the table gives one.

9. **Make a model.** `model::read` (`cli/src/files/forms/model.rs`) calls `binary::read` (see [Model files the reader cannot fully decode](#model-files-the-reader-cannot-fully-decode)), then:

   ```text
   model::read(bytes, stem):
       read  = binary::read(bytes)
       roots = children of read.dom's root
       if roots.len != 1: error "holds <n> top-level instances; a model file holds one"
       unreadable = class -> [property] from read.lost
       root = built(root)          # copies each instance into a builder, keeping its referent,
                                   # so Ref properties inside the file still point at the right instance;
                                   # each instance whose class is in unreadable gets
                                   # unknown += (referent, unreadable[class])
       if names::stem(stored name) != names::unnumbered(stem): root.name = stem
       return Model { root, class, unknown, lost: read.lost }
   ```

   The model's root gets the only [source](README.md#source); the instances inside the file have none. The name rule is in [Names](#names-and-stems).

10. **Turn the description into a [fragment](README.md#fragment).** `Files::first` calls `Files::taken(described, tree: none)`:

    ```text
    Files::taken(described, tree):
        fragment = Fragment::empty()                   # a WeakDom whose root is a holder Folder
        root = fragment.add(described.root)            # referents from the builders are kept
        links = links::resolved(fragment.dom, elsewhere: id -> tree?.referent(linked[id]))
        fragment.unknown = described.unknown           # referent -> [property]
        fragment.open    = described.open              # referents
        self.seen  += described.seen
        self.lost  -= entries whose file is in described.lost
        self.lost  += described.lost
        return Taken { fragment, root, arriving: Arriving { sources: described.sources, links } }
    ```

    On the first read `tree` is none, so `elsewhere` finds nothing and every [link](README.md#link) resolves inside the project or stays an attribute (see [Links](#links)).

11. **Wrap it as a change.** `Files::first` returns a [change](README.md#change):

    ```text
    Change {
        base:     0,
        patch:    Patch { added: [Added { parent: HOLDER, root }] },
        fragment: taken.fragment,
        arriving: taken.arriving,          # (referent, Source) pairs and links, waiting for ids
    }
    ```

12. **Accept it.** `Core::accept` is owned by [accepting-a-patch.md](accepting-a-patch.md). On this first call nothing can conflict: the patch has no `updated`, `moved` or `removed`, and the one `added` entry is kept because the tree holds `HOLDER`, so the authority plays no part. `Tree::apply` → `Tree::add` (`cli/src/core/tree.rs`):

    ```text
    Tree::add(Added { parent: HOLDER, root }, fragment):
        move root's subtree from fragment.dom into tree.dom under the holder   # referents unchanged
        walk the subtree depth first, parents before children, children in order:
            id = next; next += 1                     # the root gets 1
            ids[referent] = id; referents[id] = referent
            move fragment.unknown[referent] -> tree.unknown[id]
            move fragment.open[referent]    -> tree.open[id]
        return the root's id
    ```

    The [applied](README.md#applied) result is `added: [1]`. It is not empty, so the journal records it as [journal entry](README.md#journal-entry) 1 with [origin](README.md#origin) `Files`; the [accepted](README.md#accepted) result carries revision `Some(1)` and no rejections.

13. **Record where each instance came from.** `Files::settled` ([settled](README.md#settled)) is how the files view learns the [id](README.md#id) of everything it described; it runs after every accepted change from files, and here for the first time.

    ```text
    Files::settled(tree, arriving, applied, revision = 1):
        for each removed id in applied: forget its source and link      # none on the first read
        for (referent, source) in arriving.sources:
            if id = tree.id_of(referent):
                if source.form != Project: by_path[source.path] = id
                sources[id] = source
                in_step_at[id] = revision
        for link in arriving.links:
            if id = tree.id_of(link.node): linked[link.id] = id; link_of[id] = link.id
        root = tree.root()
    ```

    [Arriving](README.md#arriving) exists because a fragment knows instances by [referent](README.md#referent) and the files view keys everything by id, which only the tree assigns.

## What each file becomes

`forms::named` matches a file name against these [endings](README.md#ending) in this order and takes the first whose stem (the name without the ending) is not empty. A name that matches none is skipped.

| Ending | Kind | Class, `emitLegacyScripts: true` (default) | Class, `false` |
| --- | --- | --- | --- |
| `.server.luau`, `.server.lua` | `Script::Server` | `Script` | `Script`, `RunContext = Server` |
| `.client.luau`, `.client.lua` | `Script::Client` | `LocalScript` | `Script`, `RunContext = Client` |
| `.plugin.luau`, `.plugin.lua` | `Script::Plugin` | `Script`, `RunContext = Plugin` | `Script`, `RunContext = Plugin` |
| `.local.luau`, `.local.lua` | `Script::Local` | `LocalScript` | `LocalScript` |
| `.legacy.luau`, `.legacy.lua` | `Script::Legacy` | `Script` | `Script` |
| `.luau`, `.lua` | `Script::Module` | `ModuleScript` | `ModuleScript` |
| `.meta.json` | `Meta` | read with its instance | |
| `.project.json` | `Project` | the nested project's tree | |
| `.json` | `Json` | `ModuleScript`, `Source = json_module::source(data)` | `ModuleScript` |
| `.rbxm` | `Model` | the class stored in the file | |
| `.gitkeep` | `Meta` | nothing | |

What is skipped, in the order `Reader::entry` checks:

1. A name starting with `.`, which covers `.gitkeep` (kept in a folder only so it exists), hidden files and hidden folders.
2. A path matching `globIgnorePaths`.
3. A path that vanished between listing and reading.
4. A name with no known ending (`README.md`, `.rbxmx`, `.txt`), or one ending in `.model.json` (`NOT_READ`).
5. A file whose stem is `init` (its folder reads it).
6. A meta file (read by `with_meta` for its instance).

| On disk | Instance | Source |
| --- | --- | --- |
| `Name.<script ending>` | the script, `Source` from the file | `Script(kind)`, path = the file, not nested |
| `Name.rbxm` | the file's one top-level instance and everything under it | `Model`, path = the file, not nested |
| `Name/` with `init.<script ending>` | that script, with the folder's entries as children | `Script(kind)`, path = the folder, nested |
| `Name/` with `init.rbxm` | the model's instance (and its own children), with the folder's entries added as more children | `Model`, path = the folder, nested |
| `Name/` with no init file | a `Folder`, or the class in `init.meta.json`'s `className` | `Directory`, path = the folder |
| `Name/` holding `default.project.json` | that project's tree, named by its `name`; nothing else in the folder is read | as each of its nodes reads |
| `Name.project.json` | that project's tree, named by its `name`, or by the node that points at it | as each of its nodes reads |
| `Name.json` | a `ModuleScript` returning the file's data, as Rojo writes it: tab-indented tables, keys in file order, bare keys where they are Luau identifiers | `Json`, path = the file |
| `Name.meta.json` beside a script | changes to that script | none of its own |
| `init.meta.json` in a folder | changes to the folder's instance | none of its own |
| a project node without `$path` | an instance of its `$className` or inferred class | `Project`, path = the project file |

A nested project (`Reader::nested`) is read by a `Reader` for that project, so its own `globIgnorePaths` and `emitLegacyScripts` apply. It leaves a `Nested { root, entry, file, named }` in the description. When it arrives, `Files::settled` adds `named` to the paths named by the project (pinned), adds `file` to the project files whose change asks for a restart, and maps `entry`, the folder or file that holds the project, to the root's id, so that rereading the folder rereads the project rather than adding it again. A change under one of its `$path` targets is reread as the whole nested project (`reread_as`).

`Source::meta()` gives the meta file a source would use: `<folder>/init.meta.json` for a nested source or a `Directory`, otherwise `<stem>.meta.json` beside the file.

## Names and stems

Where an instance's name comes from, later steps winning:

1. A script file: its stem. A file inside a folder with an init file: the same. A folder or init file: the folder's name. A model file: the stored name or the stem (below).
2. The meta file's `name`, applied by `meta::apply`.
3. For a `$path` root or a node without `$path`: the node's key in the project file. For the tree's root: the project's `name`.

A model file keeps the name stored inside it when `names::stem(stored name) == names::unnumbered(file stem)`, and otherwise takes the file stem. The writer names files with `names::stem` and numbers clashes with `~N`, so a file whose stem is only the safe, possibly numbered, spelling of the stored name keeps the real name (`a/b` stored in `a_b~2.rbxm` stays `a/b`), while a file renamed on disk renames its instance.

`names::stem(name)` (`cli/src/files/names.rs`):

1. Each of `< > : " / \ | ? *` and each control character becomes `_`.
2. If the result ends with `.server`, `.client`, `.plugin`, `.local`, `.legacy`, `.meta`, `.model` or `.project`, or is `init`, starts with `init.`, or starts with `.`, every `.` becomes `_`.
3. Every `~` becomes `_`.
4. If the part before the first `.` is a Windows reserved name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, any case), or the result is empty, is `init`, or ends with `.` or a space, `_` is appended.

`names::unnumbered(stem)` removes a final `~` followed by one or more digits, and nothing else. `names::in_numbered_order` compares two stems by that and then by the number, a stem without one first.

## Property values from JSON

`json::resolved(class, property, written)` (`cli/src/files/json.rs`) turns a `$properties` or meta `properties` value into a typed value. The property name is first replaced by its canonical name (`reflection::canonical_name`: a saved alias such as `Color3uint8` becomes `Color`).

1. An object, unless the property is `Attributes`: the explicit typed form rbx-dom's serde uses, as in `{ "Vector3": [1, 2, 3] }`. A serde error is "`<Class>.<property>: <error>`".
2. A property the reflection database does not know: `true`/`false` → `Bool`, a number → `Float64`, a string → `String`; anything else is "`<Class>.<property>: tether does not know this property, so its value needs its type, as in { "Vector3": [1, 2, 3] }`".
3. A known property: the short form for its stored type, the type the file format holds (`reflection::stored_type`; `Part.Color` is stored as `Color3uint8`):
   - `Enum`: the item's name as a string.
   - `Vector2`, `Vector3`: an array of 2 or 3 numbers.
   - `Color3`, `Color3uint8`: an array of 3 numbers from 0 to 1, converted to bytes by clamping, multiplying by 255 and rounding.
   - `CFrame`: 12 numbers, position then the rotation matrix row by row.
   - `Tags`: an array of strings.
   - `Attributes`: an object, read as below.
   - Anything else: the plain value converted by `values::coerced` (a whole number to `Int32`/`Int64`/`Enum`/`BrickColor`, any number to `Float32`/`Float64`, a string to `ContentId`/`Content`/`BinaryString`).

   A value that fits none is "`<Class>.<property>: <value> is not a <StoredType>`".

`json::attributes` reads each attribute: an object is the explicit typed form; `true`/`false`, a number (as `Float64`) and a string are taken as they are; anything else is "`attribute <name> needs its type, as in { "Vector3": [1, 2, 3] }`".

## Model files the reader cannot fully decode

A Studio newer than tether's rbx-dom can save properties of types, or in shapes, that rbx-dom refuses. `binary::read` (`cli/src/binary.rs`) reads the rest of the file anyway and returns the [lost](README.md#lost) properties beside the instances.

```text
binary::read(bytes):
    file = chunks::parse(bytes)          # header and chunks, each decompressed (LZ4 or zstd)
    lost = for each PROP chunk whose type id is not in TYPES_RBX_BINARY_KNOWS:
               Lost { class, canonical property name, why: UnknownType(type id) }
    current = without(file, REMEMBERED.stripped, lost) ?? bytes
    repeat at most MOST_READS_OF_ONE_FILE (64) times:
        attempt = rbx_binary deserialize current with database()
        if Ok(dom):
            read_attribute_text_as_text(dom)
            return Read { dom, lost }
        named = Class.Property from "Type mismatch: Property <Class>.<Property> should be ..."
        if the refusal has another wording: return it as the error
        if forget(named): continue                        # first refusal of this property
        if not strip(named): return the refusal           # already stripped once
        current = without(parse(current), [named], lost)
                  or return the refusal                   # nothing matched to remove
    error "the file kept being refused, one property after another"
```

- **Unknown type ids.** `TYPES_RBX_BINARY_KNOWS` lists the 31 type ids rbx-binary decodes (`0x01`–`0x0e`, `0x10`, `0x12`–`0x1c`, `0x1e`–`0x22`). A chunk of any other type is recorded as lost and left in the bytes; the deserializer reads the rest without it (the unit test `a_property_of_an_unknown_type_is_lost_by_name_and_the_rest_is_read`).
- **Refusals.** rbx-binary refuses a property saved as a type other than the one its reflection database expects, with an error whose wording `named_in` parses. The two remedies are tried in order:
  1. [Forget](README.md#forgotten) it: `forget` adds the property to `REMEMBERED.forgotten` and drops the cached database. `database()` then builds a copy of the reflection database without that property (on its class and every superclass, and any alias that points at it), leaks it to get a `'static` reference, and caches it until the next forget. Read without a database entry, the value keeps the type it was saved as, so nothing is lost (the unit test `a_property_saved_as_another_type_keeps_its_value_in_that_type`).
  2. [Strip](README.md#stripped) it, when the same property is refused again after being forgotten: `strip` adds it to `REMEMBERED.stripped`, and `without` rebuilds the file uncompressed without the PROP chunk of that class and property (matched by stored or canonical name), recording `Lost { why: Refused }` for each chunk removed. Every other chunk is kept.
- **Process-wide memory.** `REMEMBERED` is a static `Mutex`. Every later read in the same process, including the other files of the same read running in parallel and every reread while serving, starts with the forgotten database and strips the stripped properties before the first attempt, recording them as lost for each file that holds them.
- **Attribute text.** `read_attribute_text_as_text` turns each attribute held as `BinaryString` into `String` when its bytes are valid UTF-8; other bytes stay `BinaryString`.
- **What is recorded.** Each `Lost { class, property, why }` reaches `Files::lost` paired with the file it came from; `Lost::says` words it as `<Class>.<property> is saved as type 0x<id>, which this tether cannot read` or `<Class>.<property> is saved in a form this tether cannot read`. `model::read` also marks every instance of that class with the property as one of its [unknown properties](README.md#unknown-properties); the tree keeps that list by id and never sets those properties from a patch (`Tree::update`). `build` prints the lost list and `--strict` fails on it ([build.md](build.md)).

Other failures are plain errors: "not a Roblox binary file" (wrong magic or shorter than the 32-byte header), "the file ends inside a chunk", "<chunk name> chunk: <decompression error>", "a property belongs to a class the file never lists".

## Links

Rojo stores a reference that crosses files as attributes: the target carries `Rojo_Id = "<id>"`, the pointing instance carries `Rojo_Target_<Property> = "<id>"`. `links::resolved(dom, elsewhere)` (`cli/src/files/links.rs`) turns them back into references inside the fragment:

```text
links::resolved(dom, elsewhere):
    for each instance with Attributes:
        if Attributes.Rojo_Id is text: links += Link { node: instance, id }
        for each attribute "Rojo_Target_<Property>" with text: pointing += (instance, Property, id)
    holding = id -> [node], from links
    for (instance, Property, id) in pointing:
        nearest = nearest(instance, holding[id])
        target = one node in nearest ? it : none in nearest ? elsewhere(id) : none
        if target: instance.Property = Ref(target); remove that attribute
        else: unresolved += Unresolved { node: instance, property: Property, holders: nearest.len }
    for link in links: remove Rojo_Id from link.node
    an Attributes left empty is removed
    return Resolved { links, unresolved }

nearest(from, holders):
    one holder or none: holders
    otherwise: for ancestor in from, its parent, ... up to the root:
        within = the holders that are ancestor or below it
        if within is not empty: return within
```

An id that several instances carry comes from copying: a model copied in Studio under a tool that leaves the attributes there, or a folder copied on disk. `nearest` gives each pointer the holder in the smallest subtree around it, so a copy's references stay inside the copy, as a duplicate made in Studio keeps them. When that subtree holds more than one holder, nothing says which was meant: the reference is left unresolved and `elsewhere` is not asked.

Text is a `String`, or a `BinaryString` that is valid UTF-8. A reference left unresolved keeps its `Rojo_Target_` attribute; `Files::taken` does nothing more with `unresolved`, and `unpack` removes those attributes ([unpack.md](unpack.md), step 3). Because the whole project is one fragment, a reference between any two files of the project resolves on the first read. The returned links travel in `arriving` and `Files::settled` records them, so a later reread of one file can resolve `elsewhere` through `linked` and the tree.

## Failures

Every failure ends the stage with one `Err(String)`; nothing is partly read.

| Where | Message |
| --- | --- |
| `Project::load` | `<file>: <io error>` |
| `Project::parse` | `<file>: <JSON error>` or one of the messages in step 2 |
| `Reader::node` | `` <path>: `<name>` points here, but nothing tether reads is here `` |
| `Reader::node` | `` `<name>` needs a `$className` or a `$path` `` |
| `Reader::node` | `` `<name>` is given the class <class>, but <path> is a <class read> `` |
| `Reader::node` | `` `<name>`: <Class>.<property>: <why> `` |
| `Reader::directory` | `<folder>: holds more than one init file; <file> is the second` |
| `Reader::entry`, `directory` | `<path>: <io error>` |
| `model::read` via `entry` | `<file>: holds <n> top-level instances; a model file holds one`, or a `binary::read` error |
| `with_meta` | `<meta file>: <JSON error>`, a `meta::read` refusal, the `className` refusal, or `<Class>.<property>: <why>` |

## State when the stage returns

`Core`:

| Field | Holds |
| --- | --- |
| `tree.dom` | The holder `Folder`, with the project's root as its only child, and everything under it. Referents are the ones the builders and model files had. |
| `tree.ids`, `tree.referents` | Referent ↔ id for every instance; the holder is id `HOLDER` (0), the root is 1, the rest count up depth first. |
| `tree.unknown` | Id → properties a model file held but could not be read, for each instance that has any. |
| `tree.open` | The ids of open nodes. |
| `tree.next` | One past the last id given. |
| `journal` | Revision 1; one entry, origin `Files`, applied `added: [1]`. |
| `authority` | What the command passed. |

`Files`:

| Field | Holds |
| --- | --- |
| `sources` | Id → `Source` for every instance that came from a file or a project node. Instances inside a model file, other than its root, have none. |
| `by_path` | Source path → id, for every source except `Project` ones (those all share the project file's path). |
| `seen` | [Seen](README.md#seen): path → hash (`read::hash`, the standard library's `DefaultHasher`) of every file read: scripts, init files, model files and meta files. |
| `in_step_at` | Id → 1 for every id in `sources`. |
| `root` | `Some(1)`. |
| `named_by_the_project` | Every `$path` in the project file. |
| `linked`, `link_of` | Link id ↔ id, for every `Rojo_Id` found. |
| `lost` | `(file, Lost)` for every property a model file held that was not read. |
| `queue`, `newly_linked` | Empty: the write [queue](README.md#queue), and the targets a write gives a new link id to, whose files must be rewritten to carry it; used by writing ([serve-studio-to-files.md](serve-studio-to-files.md)). |

`Files::paths`, which [sourcemap.md](sourcemap.md) reads, and `Files::watched`, which `serve` and `sourcemap --watch` watch, are computed from `sources`, `seen` and `root`.

## Data shapes

`Project` (`cli/src/project.rs`): `name`; `file` (the canonical path of the project file); `folder` (its parent); `tree` (the root `Node`); `emit_legacy_scripts`; `warnings`; `ignored` (the glob set).

`Node`: `class_name`, `path` (absolute, normalized), `properties` and `attributes` (JSON maps in file order), `ignore_unknown` (`None` when not given), `children` (`Child { name, node }` in file order).

`Described` (`cli/src/files/read.rs`): what reading one path or node produced, before it has ids.

| Field | Meaning |
| --- | --- |
| `root` | The instance builder of the subtree's root, with its children. |
| `class` | The root's class, kept beside the builder so rules can test it. |
| `sources` | `(referent, Source)` for each instance in the subtree that has a source; `sources[0]` is the root's. |
| `unknown` | `(referent, [property])` from model files. |
| `open` | Referents of open nodes. |
| `lost` | `(file, Lost)` from model files. |
| `seen` | `(path, hash)` of every file read. |

`Source` (`cli/src/files/forms.rs`): `form` (`Project`, `Directory`, `Script(kind)`, `Model`), `path` (the file, or the folder when [nested](README.md#nested) or a directory, or the project file), `nested` (the instance is a folder with an init file). `Source::file()` gives the file holding the instance itself (none for `Project` and `Directory`), `Source::folder()` the folder holding its children (when nested or a directory).

`Change` (`cli/src/files.rs`): `base` (the [base](README.md#base) revision the change was read against; 0 here), `patch`, `fragment`, `arriving` (`sources: [(referent, Source)]`, `links: [Link]`).

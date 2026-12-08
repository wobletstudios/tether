# How tether works

tether, explained for someone about to read or change its code: first the systems it is made of, from the top down, then each command followed through the code in the order things run, across module boundaries and across the wire to the Studio plugin. The repo's `README.md` is the overview for someone using tether.

## How to read this

- **Three parts.** [Part 1](#part-1-the-systems) explains the systems every command is built from. [Part 2](#part-2-the-commands) follows each command step by step and leans on Part 1. [Part 3](#part-3-terms) defines every term of art once; a term is linked from its first use in each section.
- **Each section has the same shape.** It opens with what it is for, then "in and out" (what it reads, writes and leaves behind), then a walkthrough in numbered steps, then reference material. "Step 8" of a section means step 8 of its walkthrough.
- **Folded blocks.** Fenced blocks are pseudo code. They use the code's own names, so a name found there can be searched for. A block of twelve lines or more is folded under its first line; click the line to open it.
- **Names.** Rust is named `module::function` and lives under `cli/src`. Luau is named `Module.function` and lives under `plugin/`.
- **What is observed.** The notes describe what the code does. The plugin has not yet been run inside Studio (see Status in the repo's `README.md`), so nothing here about the Studio side is an observation.

## Contents

- [Part 1: The systems](#part-1-the-systems)
  - [The whole picture](#the-whole-picture)
  - [Reading the project](#reading-the-project)
  - [Accepting a patch](#accepting-a-patch)
  - [Writing files](#writing-files)
  - [Patching a model in place](#patching-a-model-in-place)
  - [Syncing the terrain](#syncing-the-terrain)
- [Part 2: The commands](#part-2-the-commands)
  - [`tether build`](#tether-build)
  - [`tether sourcemap`](#tether-sourcemap)
  - [`tether plugin`](#tether-plugin)
  - [`tether serve`](#tether-serve)
  - [`tether serve`: the first sync](#tether-serve-the-first-sync)
  - [`tether serve`: a saved file reaches Studio](#tether-serve-a-saved-file-reaches-studio)
  - [`tether serve`: an edit in Studio reaches the files](#tether-serve-an-edit-in-studio-reaches-the-files)
  - [`tether unpack`](#tether-unpack)
- [Part 3: Terms](#part-3-terms)
  - [Terms: the project and its files](#terms-the-project-and-its-files)
  - [Terms: model files](#terms-model-files)
  - [Terms: the tree](#terms-the-tree)
  - [Terms: writing files](#terms-writing-files)
  - [Terms: the server and the wire](#terms-the-server-and-the-wire)
  - [Terms: the first sync](#terms-the-first-sync)
  - [Terms: in Studio](#terms-in-studio)
  - [Terms: outputs](#terms-outputs)

## Part 1: The systems

What tether is made of. The first section is the whole picture; the ones after it each take one system apart. Every command in [Part 2](#part-2-the-commands) is some of these systems running in a fixed order.

### The whole picture

tether is one process, the CLI, holding one copy of the project's instances: the [tree](#tree). Everything else is a [view](#view) of that tree.

- The [files view](#files-view) is the project file and the folders it names, as the CLI last read or wrote them.
- Each [window](#window) is one Studio place whose plugin holds a socket to `tether serve`.

Views never talk to each other. A view that sees a change describes it as a [patch](#patch) and proposes it to the [core](#core). `Core::accept` checks the patch against what other views changed since the patch's [base](#base), applies what it can, records that in the [journal](#journal), and returns what was [applied](#applied) and what was [rejected](#rejected). The command's loop passes the applied part to every other view, and the view that proposed the patch puts its own side back where a step was rejected.

#### The layers

| Layer                 | Code                                                                                  | What it owns                                                                                                                                                                | Taken apart in                                                               |
| --------------------- | ------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| Core                  | `cli/src/core.rs`, `cli/src/core/`                                                    | The tree, the journal and the [authority](#authority). `Core::accept` is the only way anything changes. The comparison that turns two states into a patch lives here too.   | [Accepting a patch](#accepting-a-patch)                                      |
| Files view            | `cli/src/files.rs`, `cli/src/files/`                                                  | What is on disk: reading the project into instances, the name each instance takes as a file, [links](#link) between files, the layout and the writes, and the file watcher. | [Reading the project](#reading-the-project), [Writing files](#writing-files) |
| Model and place files | `cli/src/binary.rs`, `cli/src/binary/`                                                | Reading and writing Roblox binary files, and replacing values inside one without rewriting the rest.                                                                        | [Patching a model in place](#patching-a-model-in-place)                      |
| Server                | `cli/src/server.rs`, `cli/src/server/`, `cli/src/wire.rs`                             | The [endpoint](#endpoint) Studio connects to, one [client](#client) per window, and the [frames](#frame) that cross the wire.                                               | [`tether serve`](#tether-serve)                                              |
| Plugin                | `plugin/`                                                                             | The Studio side of a window: the [binding](#binding) between ids and instances, [capture](#capture) of edits made in Studio, and applying patches from the CLI.             | The three `tether serve` sections after the first                            |
| Commands              | `cli/src/main.rs`, `cli/src/arguments.rs`, `cli/src/commands.rs`, `cli/src/commands/` | Each command's order of steps, and the `serve` loop that passes results between views.                                                                                      | [Part 2](#part-2-the-commands)                                               |

#### How a change travels

1. **Start-up.** Every command but `tether plugin` begins by [reading the project](#reading-the-project): the project file and its folders become the tree, and the files view records which file each instance came from.
2. **A file is saved.** The watcher reports the path, the files view rereads it and compares the result with the tree, and the difference is proposed as a patch from the files. What is applied goes to every live window ([Files to Studio](#tether-serve-a-saved-file-reaches-studio)).
3. **Something is edited in Studio.** The plugin's capture sends a [change message](#change-message), the CLI fits it to what the files can hold and proposes it as a patch from that window. What is applied goes to the other windows at once and to the files a moment later ([Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files), then [Writing files](#writing-files)).
4. **A window connects.** Its place and the tree usually differ, so one side wins a [first sync](#tether-serve-the-first-sync): the difference becomes a patch toward the tree or a patch toward Studio. `tether unpack` is the same thing with a place file standing in for Studio.

#### Who wins

- Each patch names its [origin](#origin) (the files, or one window) and its base, the [revision](#revision) it was written against. A step conflicts when another origin changed the same thing after that base.
- The side with authority (`--auth`, Studio by default) wins a conflict; the other side's step is rejected and put back.
- Properties of services and of nodes declared in the project file go from the files to Studio only. `tether unpack --services-only` brings them from a saved place into the files.
- tether deletes or overwrites only files it has [seen](#seen): ones it read or wrote during this run.

#### What each command runs

| Command | Reads the project | Core | Writes | Studio side |
| --- | --- | --- | --- | --- |
| [`tether build`](#tether-build) | Yes | Holds the tree; nothing is proposed. | One place or model file. | None |
| [`tether sourcemap`](#tether-sourcemap) | Yes | With `--watch`, the `serve` loop with no Studio side. | The sourcemap. | None |
| [`tether plugin`](#tether-plugin) | No | Not used. | The packed plugin, into Studio's plugins folder. | None |
| [`tether serve`](#tether-serve) | Yes | Every change from either side is accepted here. | The project's files, the launch place, the sourcemap. | The plugin, one window per place. |
| [`tether unpack`](#tether-unpack) | Yes | One patch, from the place file. | The project's files. | None; a place file stands in. |

### Reading the project

The stage `build`, `sourcemap`, `serve` and `unpack` all begin with. It loads the [project](#project) file, reads every file the project points at into one [described](#described) subtree, and makes that the first [patch](#patch) of an empty [tree](#tree). It leaves behind a [core](#core) whose tree holds the whole project at [revision](#revision) 1, and a [files view](#files-view) that knows which [instance](#instance) came from which file.

#### Reading the project: in and out

- In: the `--project` path (a project file, or a folder holding `default.project.json`; `default.project.json` in the current folder when not given), and the [authority](#authority) the command passes: `Authority::Files` for `build` and `sourcemap`, the `--auth` value for `serve`.
- Read: the project file; every file and folder under each `$path`, except those skipped (see [What each file becomes](#what-each-file-becomes)).
- Written: nothing. Warnings go to stderr.
- Ends: with `commands::Read { core, files }`, or an `Err(String)` naming the file and the problem, which `main` prints as `error: <problem>` and exits with failure (see [Failures](#failures)).

#### Reading the project: walkthrough

1. **Load the project file.** `commands::loaded` (`cli/src/commands.rs`) calls `Project::load` (`cli/src/project.rs`), then prints each of the project's warnings as `warning: <project file>: <warning>` on stderr.

   ```text
   Project::load(path):
       file = path is a directory ? path/default.project.json : path
       text = read file as UTF-8                    # error "<file>: <io error>"
       file = canonicalize(file)                    # absolute; every later path is built from it
       Project::parse(text, file)                   # errors prefixed "<file>: "
   ```

2. **Validate it.** `Project::parse` strips comments, parses JSON and refuses anything it does not know by name, so a typo fails loudly instead of being ignored.

   <details>
   <summary><code>Project::parse(text, file):</code></summary>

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
           "syncbackRules"     + object -> for (rule, value) in it:
               "models" + array         -> project.models = GlobSet of each entry, `*` kept within one name
                                           # a non-string entry: "syncbackRules.models holds text"
               "models", other type     -> error "`syncbackRules.models` has the wrong kind of value"
               any other rule           -> warning "`syncbackRules.<rule>` is a Rojo setting tether does not use"
           key in READ_BUT_UNUSED       -> warning "`<key>` is a Rojo setting tether does not use"
           one of the five, other type  -> error "`<key>` has the wrong kind of value"
           anything else                -> error "`<key>` is not a project setting"
       no "tree"          -> error "a project file needs a `tree`"
       name missing/empty -> name = file name of folder
   ```

   </details>

   `READ_BUT_UNUSED` is `servePort`, `serveAddress`, `placeId`, `gameId`, `servePlaceIds`, `blockedPlaceIds`, `syncRules`. Both glob sets are built by `glob_set`; `Project::is_ignored(path)` and `Project::is_one_model(instance path)` ask them.

   Each object in the tree becomes a [node](#node) (`project::node`):

   <details>
   <summary><code>node(fields, named):</code></summary>

   ```text
   node(fields, named):
       for (key, value) in fields, in file order:
           "$className"              + string -> class_name
           "$path"                   + string -> path = normalized(folder / value)
           "$path"   + { "optional": string } -> path = normalized(folder / it); optional = true
           "$properties"             + object -> properties
           "$attributes"             + object -> attributes
           "$ignoreUnknownInstances" + bool   -> ignore_unknown
           "$id"                              -> warning "`$id` in `<named>` is a Rojo setting tether does not use"
           one of the five, other type        -> error "`<key>` in `<named>` has the wrong kind of value"
           any other "$" key                  -> error "`<key>` in `<named>` is not a project setting"
           any other key + object             -> child { name: key, node: node(value, key) }
           any other key, other type          -> error "`<key>` in `<named>` has the wrong kind of value"
   ```

   </details>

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

   `Files::new` (`cli/src/files.rs`) starts every map empty and collects `named_by_the_project`: every `$path` in the project tree (`files::paths_named_by`), which later writing uses to tell [pinned](#pinned) paths apart. `Core::new` (`cli/src/core.rs`) starts an empty tree (only the [holder](#holder)) and an empty [journal](#journal) at revision 0.

4. **Describe the project.** `Files::first` calls `Reader::whole` (`cli/src/files/read.rs`), which is `Reader::node(project.name, project.tree, parent: none)`. The root instance is named after the project, whatever the tree says.

   <details>
   <summary><code>Reader::node(name, node, parent_class):</code></summary>

   ```text
   Reader::node(name, node, parent_class):
       if node.path:
           described = entry(node.path)
               or, when node.optional, return nothing    # the node is left out, and so is all it holds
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
                                     Source { form: Project, path: project.file, init: None })
           if node.ignore_unknown != Some(false): described.open += root
       for (property, written) in node.properties:
           property = reflection::canonical_name(described.class, property)
           root[property] = json::resolved(described.class, property, written)
                            # error "`<name>`: <Class>.<property>: <why>"
       if node.attributes is not empty:
           root.Attributes = json::attributes(node.attributes)     # error "`<name>`: <why>"
       for child in node.children:
           described.take(node(child.name, child.node, described.class))
       if the root's form is Directory: described.provide()
   ```

   </details>

   - A plain directory is a root whose [form](#form) is `Directory` and whose class is still `Folder` (no `init` file, no `className` in its `init.meta.json`). Only that can take an [inferred class](#inferred-class); `$className` can re-class any `Directory`, but a script or model file keeps the class its file gives.
   - `inferred(name, parent)` gives `name` as the class when the parent is `DataModel` and `name` is a class the reflection database tags `Service`, or when `name` is a class [provided](#provided) under the parent's class. Otherwise none.
   - `Described::provide` adds, under a node read from a folder, each child [provided](#provided) under its class that neither the folder nor the project gave it, as an instance of that class named for it with no source. It is [unrecorded](#unrecorded) until something is written to it. Only services have provided children, and a service is always a project node, so `entry` does not need to provide.
   - A node without `$path` is an [open node](#open-node) unless it says `"$ignoreUnknownInstances": false`; a node with `$path` is one only when it says `true` (or its meta file does, step 7).
   - `$properties` and `$attributes` are applied after the `$path` was read, so they override what the files gave. `Attributes` is replaced whole, not merged: `$attributes` replaces attributes from an `init.meta.json` or from `$properties.Attributes`.
   - `Described::take` adds the child's root under this root, records its class among this root's `children`, and appends the child's `sources`, `unknown`, `open`, `lost` and `seen` to this one's.

5. **Read one path.** `Reader::entry` turns one file or folder into a described subtree, or `None` when nothing tether reads is there.

   <details>
   <summary><code>Reader::entry(path):</code></summary>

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
                                               Source { Script(kind), path, init: None })
                     described.seen += (path, hash(bytes))
                     return with_meta(described, <stem>.meta.json beside path, may_set_class: false)
           Model  -> model = model::read(bytes, stem)    # error "<path>: <why>"
                     described = Described::of(model.root, Source { Model, path, init: None })
                     described.unknown = model.unknown
                     described.lost    = model.lost, each paired with path
                     described.seen   += (path, hash(bytes))
                     return described                    # a meta file beside a model is not read
   ```

   </details>

6. **Read one folder.** `Reader::directory` decides what the folder itself is, applies its meta file, then reads its entries.

   <details>
   <summary><code>Reader::directory(path):</code></summary>

   ```text
   Reader::directory(path):
       entries = list path, sorted (see below)           # error "<path>: <io error>"
       inits   = entries whose stem is "init", kind is not Meta, and which are files
       if 2 or more: error "<path>: holds more than one init file; <second> is the second"
       match the one init:
           Script file -> described = script::read(kind, folder name, bytes, ...)
                          source = Source { Script(kind), path: folder, init: the init file's name }
                          seen += (init file, hash)
           Model file  -> described = model::read(bytes, folder name)   # error "<init file>: <why>"
                          source = Source { Model, path: folder, init: the init file's name }
                          unknown, lost (paired with the init file), seen += (init file, hash)
           none        -> described = Folder named <folder name>
                          source = Source { Directory, path: folder, init: None }
       described = with_meta(described, path/init.meta.json, may_set_class: no init file)
       seen += (path/.gitkeep, hash), when there is one     # so the stale sweep may delete it
       children = entries.par_iter().map(entry)          # in parallel, results kept in sorted order
       for child in children:                            # the first Err in sorted order is returned
           if child is Some: described.take(child)
   ```

   </details>

   An [init file](#init-file) turns its folder into that instance: the folder's entries become its children. The init file and `init.meta.json` are skipped when the folder's entries are read (step 5 returns `None` for stem `init`). Entries are sorted by `names::in_numbered_order` on their [stems](#stem) (a folder's whole name is its stem), then by full path: by stem without its `.__N`, the stem without a number first and the numbered ones by number. So children read from a folder come in file-name order, except that `Part.__2` comes before `Part.__10`: siblings that share a name are read in the order the writer numbered them, which is the order a comparison pairs them in ([Accepting a patch](#accepting-a-patch)).

7. **Apply a meta file.** `Reader::with_meta(described, path, may_set_class)` reads the [meta file](#meta-file) for the root, if there is one.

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

8. **Make a script.** `script::read` (`cli/src/files/forms/script.rs`) builds an instance of the class the [kind](#kind) and `emitLegacyScripts` give (table below), named after the [stem](#stem), with `Source` set to `script::text(bytes)`: the bytes as UTF-8 with invalid sequences replaced, a leading byte order mark removed, and every CRLF turned into LF. `RunContext` is added only when the table gives one.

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

   The model's root gets the only [source](#source); the instances inside the file have none. The name rule is in [Names](#names-and-stems).

10. **Turn the description into a [fragment](#fragment).** `Files::first` calls `Files::taken(described, standing: none)` and adds `taken.seen` to `seen`:

    ```text
    Files::taken(described, standing):                 # standing: none, or Standing { tree, under }
        fragment = Fragment::empty()                   # a WeakDom whose root is a holder Folder
        root = fragment.add(described.root)            # referents from the builders are kept
        each script's Source = requires::with_game_paths(...)?    # see "Require aliases"
        links = links::resolved(fragment.dom, elsewhere: id -> standing?.tree.referent(linked[id]))
        fragment.unknown = described.unknown           # referent -> [property]
        fragment.open    = described.open              # referents
        self.lost  -= entries whose file is in described.lost
        self.lost  += described.lost
        return Taken { fragment, root, seen: described.seen,
                       arriving: Arriving { sources: described.sources, links } }
    ```

    On the first read `standing` is none, so `elsewhere` finds nothing and every [link](#link) resolves inside the project or stays an attribute (see [Links](#links)).

11. **Wrap it as a change.** `Files::first` returns a [change](#change):

    ```text
    Change {
        base:     0,
        patch:    Patch { added: [Added { parent: HOLDER, root }] },
        fragment: taken.fragment,
        arriving: taken.arriving,          # (referent, Source) pairs and links, waiting for ids
    }
    ```

12. **Accept it.** `Core::accept` is owned by [Accepting a patch](#accepting-a-patch). On this first call nothing can conflict: the patch has no `updated`, `moved` or `removed`, and the one `added` entry is kept because the tree holds `HOLDER`, so the authority plays no part. `Tree::apply` → `Tree::add` (`cli/src/core/tree.rs`):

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

    The [applied](#applied) result is `added: [1]`. It is not empty, so the journal records it as [journal entry](#journal-entry) 1 with [origin](#origin) `Files`; the [accepted](#accepted) result carries revision `Some(1)` and no rejections.

13. **Record where each instance came from.** `Files::settled` ([settled](#settled)) is how the files view learns the [id](#id) of everything it described; it runs after every accepted change from files, and here for the first time.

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

    [Arriving](#arriving) exists because a fragment knows instances by [referent](#referent) and the files view keys everything by id, which only the tree assigns.

#### What each file becomes

`forms::named` matches a file name against these [endings](#ending) in this order and takes the first whose stem (the name without the ending) is not empty. A name that matches none is skipped.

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
| `.txt` | `Text` | `StringValue`, `Value` = the file's text with `CRLF` read as `LF` | `StringValue` |
| `.gitkeep` | `Meta` | nothing | |

What is skipped, in the order `Reader::entry` checks:

1. A name starting with `.`, which covers `.gitkeep` (kept in a folder only so it exists), hidden files and hidden folders.
2. A path matching `globIgnorePaths`.
3. A path that vanished between listing and reading.
4. A name with no known ending (`README.md`, `.rbxmx`, `.csv`), or one ending in `.model.json` (`NOT_READ`).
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
| `Name.txt` | a `StringValue` whose `Value` is the file's text | `Text`, path = the file |
| `Name.json` | a `ModuleScript` returning the file's data, as Rojo writes it: tab-indented tables, keys in file order, bare keys where they are Luau identifiers | `Json`, path = the file |
| `Name.meta.json` beside a script | changes to that script | none of its own |
| `init.meta.json` in a folder | changes to the folder's instance | none of its own |
| a project node without `$path` | an instance of its `$className` or inferred class | `Project`, path = the project file |

A nested project (`Reader::nested`) is read by a `Reader` for that project, so its own `globIgnorePaths` and `emitLegacyScripts` apply. It leaves a `Nested { root, entry, file, named }` in the description. When it arrives, `Files::settled` adds `named` to the paths named by the project (pinned), adds `file` to the project files whose change asks for a restart, and maps `entry`, the folder or file that holds the project, to the root's id, so that rereading the folder rereads the project rather than adding it again. A change under one of its `$path` targets is reread as the whole nested project (`reread_as`).

`Source::meta()` gives the meta file a source would use: `<folder>/init.meta.json` for a nested source or a `Directory`, otherwise `<stem>.meta.json` beside the file.

#### Names and stems

Where an instance's name comes from, later steps winning:

1. A script file: its stem. A file inside a folder with an init file: the same. A folder or init file: the folder's name. A model file: the stored name or the stem (below).
2. The meta file's `name`, applied by `meta::apply`.
3. For a `$path` root or a node without `$path`: the node's key in the project file. For the tree's root: the project's `name`.

A model file keeps the name stored inside it when `names::stem(stored name) == names::unnumbered(file stem)`, and otherwise takes the file stem. The writer names files with `names::stem` and numbers clashes with `.__N`, so a file whose stem is only the safe, possibly numbered, spelling of the stored name keeps the real name (`a/b` stored in `a_b.__2.rbxm` stays `a/b`), while a file renamed on disk renames its instance.

`names::stem(name)` (`cli/src/files/names.rs`):

1. Each of `< > : " / \ | ? *` and each control character becomes `_`.
2. If the result ends with `.server`, `.client`, `.plugin`, `.local`, `.legacy`, `.meta`, `.model` or `.project`, or is `init`, starts with `init.`, or starts with `.`, every `.` becomes `_`.
3. If the result ends with `.__` and digits, that `.` becomes `_`, so a real name never reads as numbered.
4. If the part before the first `.` is a Windows reserved name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, any case), or the result is empty, is `init`, or ends with `.` or a space, `_` is appended.

`names::unnumbered(stem)` removes a final `.__` followed by one or more digits, and nothing else. `names::in_numbered_order` compares two stems by that and then by the number, a stem without one first.

#### Property values from JSON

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

#### Model files the reader cannot fully decode

A Studio newer than tether's rbx-dom can save properties of types, or in shapes, that rbx-dom refuses. `binary::read` (`cli/src/binary.rs`) reads the rest of the file anyway and returns the [lost](#lost) properties beside the instances.

<details>
<summary><code>binary::read(bytes):</code></summary>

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

</details>

- **Unknown type ids.** `TYPES_RBX_BINARY_KNOWS` lists the 31 type ids rbx-binary decodes (`0x01`–`0x0e`, `0x10`, `0x12`–`0x1c`, `0x1e`–`0x22`). A chunk of any other type is recorded as lost and left in the bytes; the deserializer reads the rest without it (the unit test `a_property_of_an_unknown_type_is_lost_by_name_and_the_rest_is_read`).
- **Refusals.** rbx-binary refuses a property saved as a type other than the one its reflection database expects, with an error whose wording `named_in` parses. The two remedies are tried in order:
  1. [Forget](#forgotten) it: `forget` adds the property to `REMEMBERED.forgotten` and drops the cached database. `database()` then builds a copy of the reflection database without that property (on its class and every superclass, and any alias that points at it), leaks it to get a `'static` reference, and caches it until the next forget. Read without a database entry, the value keeps the type it was saved as, so nothing is lost (the unit test `a_property_saved_as_another_type_keeps_its_value_in_that_type`).
  2. [Strip](#stripped) it, when the same property is refused again after being forgotten: `strip` adds it to `REMEMBERED.stripped`, and `without` rebuilds the file uncompressed without the PROP chunk of that class and property (matched by stored or canonical name), recording `Lost { why: Refused }` for each chunk removed. Every other chunk is kept.
- **Process-wide memory.** `REMEMBERED` is a static `Mutex`. Every later read in the same process, including the other files of the same read running in parallel and every reread while serving, starts with the forgotten database and strips the stripped properties before the first attempt, recording them as lost for each file that holds them.
- **Attribute text.** `read_attribute_text_as_text` turns each attribute held as `BinaryString` into `String` when its bytes are valid UTF-8; other bytes stay `BinaryString`.
- **What is recorded.** Each `Lost { class, property, why }` reaches `Files::lost` paired with the file it came from; `Lost::says` words it as `<Class>.<property> is saved as type 0x<id>, which this tether cannot read` or `<Class>.<property> is saved in a form this tether cannot read`. `model::read` also marks every instance of that class with the property as one of its [unknown properties](#unknown-properties); the tree keeps that list by id and never sets those properties from a patch (`Tree::update`). `build` prints the lost list and `--strict` fails on it ([`tether build`](#tether-build)).

Other failures are plain errors: "not a Roblox binary file" (wrong magic or shorter than the 32-byte header), "the file ends inside a chunk", "<chunk name> chunk: <decompression error>", "a property belongs to a class the file never lists".

#### Links

Rojo stores a reference that crosses files as attributes: the target carries `Rojo_Id = "<id>"`, the pointing instance carries `Rojo_Target_<Property> = "<id>"`. `links::resolved(dom, elsewhere)` (`cli/src/files/links.rs`) turns them back into references inside the fragment:

<details>
<summary><code>links::resolved(dom, elsewhere):</code></summary>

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

</details>

An id that several instances carry comes from copying: a model copied in Studio under a tool that leaves the attributes there, or a folder copied on disk. `nearest` gives each pointer the holder in the smallest subtree around it, so a copy's references stay inside the copy, as a duplicate made in Studio keeps them. When that subtree holds more than one holder, nothing says which was meant: the reference is left unresolved and `elsewhere` is not asked.

Text is a `String`, or a `BinaryString` that is valid UTF-8. A reference left unresolved keeps its `Rojo_Target_` attribute; `Files::taken` does nothing more with `unresolved`, and `unpack` removes those attributes ([`tether unpack`](#tether-unpack), step 3). Because the whole project is one fragment, a reference between any two files of the project resolves on the first read. The returned links travel in `arriving` and `Files::settled` records them, so a later reread of one file can resolve `elsewhere` through `linked` and the tree.

#### Require aliases

Studio resolves `@game` and `@self` in a string require and no alias a project defines, so a script file's `require("@packages/Signal")` cannot run there as written. The files view (`cli/src/files/requires.rs`) respells such a require each time a script crosses between a file and the [tree](#tree): the tree, every window and a built place hold `@game` paths, and script files hold [aliases](#alias). Scripts inside a model file are not files, so they keep `@game` paths.

<details>
<summary><code>Files::taken, for each (referent, source) in described.sources whose form is Script:</code></summary>

```text
Files::taken, for each (referent, source) in described.sources whose form is Script:
    aliases = self.aliases.in_game(source.file(), game_path)   # a .luaurc that is not JSON: Err "<file>: <problem>"
    Source  = requires::with_game_paths(Source, aliases), when that changes it

Aliases::in_game(file, game_path):
    for alias in seen_from(the folder of file):                # nearest .luaurc first, each name once
        kept as InGame { name, path: game_path(alias.folder) } when there is a path

Aliases::seen_from(folder):                                    # remembered per folder
    own = the "aliases" of folder/.luaurc, each Alias { name, folder: normalized(folder/value) },
          without `game` and `self`; the file is added to Aliases.files
    return own + seen_from(the parent of folder), leaving out names own already has (case ignored)

game_path(folder), while reading:
    folder is a source or a nested project's entry in this read ->
        the names from that instance up to the fragment's root
        the fragment is the whole place: without the root's own name
        otherwise: the names below the root of the instance it goes under, then these
    else, when there is a tree -> tree.names_below_root(by_path[folder])
    requires::game_path joins the names with "/"; none when there are no names or a name holds "/"

requires::with_game_paths(source, aliases):
    for each require of "@name" or "@name/rest" whose name is an alias's (case ignored):
        the text becomes "@game/<alias.path>" or "@game/<alias.path>/rest"

requires::with_aliases(source, aliases):
    for each require of "@game/<path>":
        alias = the alias whose path is <path> or a prefix of it that ends at a "/":
                the longest, and of equals the nearest
        the text becomes "@<alias.name>" and what follows the prefix
```

</details>

- **Which requires.** `requires::required` reads the source as tokens, skipping comments, quoted text, long brackets and the text of an interpolated string, and takes a `require` that is not a field or a method (`loader.require`, `loader:require`), followed by one quoted string with no escapes, alone in its parentheses or with no parentheses. Anything else, such as `require("@packages/" .. name)`, is left as written.
- **Which alias.** Luau reads the nearest `.luaurc` that defines the name, so a Wally package whose own `.luaurc` sets `packages` to `./` has `@packages/Promise` respelled to the package's own folder in `_Index`. Only what follows `@name` is copied, name for name, so it is right wherever file names are instance names: not below a name written with `_` or `.__2` (see [Names and stems](#names-and-stems)).
- **Left alone.** `./` and `../` requires and `@self`, which mean the same on both sides; an alias whose folder is not in the tree (`@lune`); a `@game` path no alias covers.
- **Writing.** `Files::wanted` passes a script's `Source` through `requires::with_aliases` with the aliases seen from its file, each placed by `tree.names_below_root(by_path[alias.folder])`. A `@game` path a person typed into a file is therefore written back as the alias once the script is written, and a path two aliases cover is written with the deeper one. Reading that file again gives the same `Source`.
- **A changed `.luaurc`.** The aliases are read once per folder and kept. `Files::changed` answers a `.luaurc` path with the note `<path> changed; restart tether to use it`, and `Files::watched` adds every `.luaurc` that was read to the watched paths.

#### Failures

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

#### State when the stage returns

`Core`:

| Field | Holds |
| --- | --- |
| `tree.dom` | The holder `Folder`, with the project's root as its only child, and everything under it. Referents are the ones the builders and model files had. |
| `tree.ids`, `tree.referents` | Referent ↔ id for every instance; the holder is id `HOLDER` (0), the root is 1, the rest count up depth first. |
| `tree.unknown` | Id → properties a model file held but could not be read, for each instance that has any. |
| `tree.open` | The ids of open nodes. |
| `tree.referrers` | Target referent → the referents and properties that refer to it. |
| `tree.next` | One past the last id given. |
| `journal` | Revision 1; one entry, origin `Files`, applied `added: [1]`. |
| `authority` | What the command passed. |

`Files`:

| Field | Holds |
| --- | --- |
| `sources` | Id → `Source` for every instance that came from a file or a project node. Instances inside a model file, other than its root, have none. |
| `by_path` | Source path → id, for every source except `Project` ones (those all share the project file's path). |
| `seen` | [Seen](#seen): path → hash (`read::hash`, the standard library's `DefaultHasher`) of every file read: scripts, init files, model files and meta files. |
| `in_step_at` | Id → 1 for every id in `sources`. |
| `root` | `Some(1)`. |
| `named_by_the_project` | Every `$path` in the project file. |
| `linked`, `link_of` | Link id ↔ id, for every `Rojo_Id` found. |
| `lost` | `(file, Lost)` for every property a model file held that was not read. |
| `queue`, `newly_linked` | Empty: the write [queue](#queue), and the targets a write gives a new link id to, whose files must be rewritten to carry it; used by writing ([Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files)). |

`Files::paths`, which [`tether sourcemap`](#tether-sourcemap) reads, and `Files::watched`, which `serve` and `sourcemap --watch` watch, are computed from `sources`, `seen` and `root`.

#### Reading the project: data shapes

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

`Source` (`cli/src/files/forms.rs`): `form` (`Project`, `Directory`, `Script(kind)`, `Model`, `Json`, `Text`), `path` (the file, or the folder when [nested](#nested) or a directory, or the project file), `init` (the init file's name as read, when the instance is a folder with an init file). `Source::file()` gives the file holding the instance itself (none for `Project` and `Directory`; `path/init` when nested), `Source::folder()` the folder holding its children (when nested or a directory).

`Change` (`cli/src/files.rs`): `base` (the [base](#base) revision the change was read against; 0 here), `patch`, `fragment`, `arriving` (`sources: [(referent, Source)]`, `links: [Link]`).

### Accepting a patch

Every change to the [tree](#tree), whatever its [origin](#origin), arrives as a [patch](#patch) written against a [base](#base) [revision](#revision), and goes through one function: `Core::accept(origin, base, patch, &mut fragment)`. It drops the steps that lost a conflict, applies the rest to the tree, records what changed in the [journal](#journal), and then [rejects](#rejected) by name every step whose outcome the tree does not show. It leaves behind a changed tree, at most one new journal entry, and an [accepted](#accepted) result whose two lists, [applied](#applied) and rejected, tell the caller what to forward and what to put back.

#### Accepting a patch: in and out

| | |
| --- | --- |
| Arguments | `origin`: `Origin::Files` or `Origin::Client(n)`, where `n` is the [window](#window)'s [client](#client) number. `base`: the revision the patch was written against. `patch`: the steps. `fragment`: the [fragment](#fragment) holding every [instance](#instance) the patch adds. |
| Reads | The tree, the journal entries newer than `base`, and the [core](#core)'s [authority](#authority). |
| Writes | The tree (instances, [ids](#id), [unknown properties](#unknown-properties), [open nodes](#open-node)); one journal entry when anything changed. Added subtrees are moved out of the fragment into the tree. |
| Returns | `Accepted { revision, applied, rejected }`. `revision` is `Some` only when `applied` is not empty. |
| Ends | Never fails and prints nothing. A step whose outcome the tree does not show afterwards is a `Rejected` value, whatever refused it (see [Steps that are not rejected](#steps-that-are-not-rejected) for the exceptions). |

Callers, each of which acts on the result in its own way:

| Caller | Origin | Base | Owned by |
| --- | --- | --- | --- |
| `commands::read`, at start-up | `Files` | `0` | [Reading the project](#reading-the-project) |
| `Session::files_changed` (serve.rs), for each reread file | `Files` | the [entry](#entry)'s `in_step_at`, or the current revision | [Files to Studio](#tether-serve-a-saved-file-reaches-studio) |
| `Session::heard` (serve.rs), for a Studio-wins first sync | `Client(n)` | the revision when the upload arrived | [First sync](#tether-serve-the-first-sync) |
| `Session::heard`, for a `change` from a live window | `Client(n)` | the `base` the plugin sent | [Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files) |

#### Accepting a patch: walkthrough

1. **`Core::accept`** (core.rs). Drops what lost a conflict, applies the rest, names what did not happen, records what did.

   ```text
   accept(origin, base, patch, fragment):
       allowed  = allowed(origin, base, &patch)       # a copy without the steps that lost a conflict
       applied  = tree.apply(allowed, fragment)
       rejected = unmet(&patch, &applied, fragment)   # every step of the original the tree does not show
       revision = if applied.is_empty(): None
                  else: Some(journal.record(origin, applied.clone()))
       return Accepted { revision, applied, rejected }
   ```

   A patch that changes nothing (every value already equal, every step dropped) takes no revision, so the journal holds only real changes. Rejections are found in one place, by looking at the tree afterwards, so a step refused anywhere (a lost conflict, a missing parent, a move that stays blocked) is always reported, and a step whose outcome was already true never is.

2. **`Core::wins`** (core.rs). Decides once per patch whether its origin overrides conflicts.

   ```text
   wins(origin):
       Origin::Files     -> authority == Authority::Files
       Origin::Client(_) -> authority == Authority::Studio
   ```

   Under `Studio` authority every window wins, including against another window, so of two windows that set one property the later arrival stands. When an origin wins, no journal lookup is made for its updates or removals.

3. **`Core::allowed`** (core.rs). Copies the patch and, unless the origin wins, removes the steps another origin overrode since `base`. The journal queries it calls are in step 4.

   ```text
   allowed(origin, base, patch):
       allowed = patch.clone()
       if wins(origin): return allowed
       for updated in allowed.updated:
           if updated.name is Some and journal.renamed_since(base, origin, id): updated.name = None
           drop each set for which journal.set_since(base, origin, id, set.property)
           keep updated only if it still carries a name, a set, an `unknown` list or an `open` flag
       drop each removal for which journal.touched_since(base, origin, tree, id)
       return allowed
   ```

   Moves and additions are never checked against the journal. A step on an instance that is gone, an addition under a parent that is gone, and a move under a parent that is gone are left in: `Tree::apply` does nothing for them, and `unmet` (step 6) names them. `Updated.unknown` and `Updated.open` are never checked.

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

5. **`Tree::apply`** (core/tree.rs). Applies the allowed steps in passes. Each pass runs every waiting step in a fixed order: all additions, then all moves, then all removals, then all updates. The order lets a move name a parent added by the same patch, lets a move carry an instance out of a subtree before that subtree is removed, and lets an updated reference point at an instance added by the same patch.

   ```text
   apply(patch, fragment):
       waiting = patch
       loop:
           pass = pass(&mut waiting, fragment)       # each step once; keeps only the steps that did nothing
           if pass is empty: return applied
           applied += pass                           # each list extended, kind by kind

   pass(waiting, fragment):
       for added in waiting.added:     add(added, fragment)  is Some(id) -> applied.added += id;  drop it
       for moved in waiting.moved:     relocate(moved)       is Some(r)  -> applied.moved += r;   drop it
       for id in waiting.removed:      remove(id)            is Some(r)  -> applied.removed += r; drop it
       for updated in waiting.updated: update(&updated)      is Some(c)  -> applied.updated += c; drop it
   ```

   Each helper returns `None` when it does nothing, and nothing is then reported for that step.

   Steps are tried again because a patch can describe an end state rather than a sequence: a window's capture sends where each instance ended up, one move per instance, in the order of a hash table. A step can then fail only because another step of the same patch has not happened yet (a child and its parent swapped: the parent cannot go under the child until the child is out). Every step is retried, not only moves, so a step of any kind that waits on another lands as soon as it can. A step that does nothing is tried once more and then left; each pass that changes something removes at least one step, so there are at most as many passes as steps.

   When the moves describe a tree without a loop, every one lands, whatever the order: if every waiting move were blocked, walking up from a blocked move's new parent to the instance would always meet another waiting instance strictly below, and a finite tree has no endless descent. A move still waiting at the end would close a loop, which only happens when another origin moved something since the patch's base; it stays where it is and `unmet` rejects it. `applied` lists each kind in the order it landed. A window replays `applied` kind by kind, which is valid because a later pass only ever lands moves: an addition, a removal or an update that does nothing in one pass cannot start doing something because of a later step. Steps that land in the first pass, the usual case, cost one more pass over whatever was a no-op; the worst case, a chain turned upside down in the worst order, takes one pass per move.

   <details>
   <summary><code>add(added, fragment):</code></summary>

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
           record each reference the instance holds in referrers
       return Some(first)

   relocate(moved):
       to   = Known(id) -> id;  Added(referent) -> id_of(referent), else None
       from = parent of moved.id, else None
       if from == to or `to` lies within moved.id: None                         # no-op, or into itself
       move the instance under `to`; return Relocated { id, from, to }

   remove(id):
       parent = parent of id, else None                                         # also None for an id already gone
       ids = subtree(id)                                                        # id first, depth first
       forget every id in ids: referent mapping, unknown list, open flag,
           the references it holds, and the references to it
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
           if the old or new value is a reference, move its entry in referrers
           changed properties += set.property
       None if nothing was renamed and no property changed
       return Changed { id, renamed_from, properties }
   ```

   </details>

   An `Updated` that only changes `unknown` or `open` returns `None`: those changes reach the tree but are not reported in `applied` and alone do not take a revision.

6. **`Core::unmet`** (core.rs). Compares each step of the original patch with the tree as it is after `apply`, and names the ones whose outcome is not there.

   ```text
   unmet(patch, applied, fragment):
       removed_here = every id in applied.removed
       missing(id)  = Missing { id }, unless id is in removed_here
       for added in patch.added:   if tree.id_of(added.root) is none:
                                       rejected += Addition { root, name: the fragment node's name }
       for moved in patch.moved:   if tree has no instance moved.id: rejected += missing(id)
                                   elif tree.parent(id) != the move's parent: rejected += Move { id }
       for id in patch.removed:    if id != HOLDER and tree.holds(id): rejected += Removal { id }
       for updated in patch.updated:
           if tree has no instance id: rejected += missing(id); continue
           if updated.name is Some and differs from the instance's name: rejected += Rename { id }
           for set in updated.properties, skipping the instance's unknown properties:
               Some(value): shown when the stored value is values::same as value
               None:        shown when nothing is stored
               if not shown: rejected += Set { id, property }
       return rejected
   ```

7. **`Journal::record`** (core/journal.rs). Increments the revision and appends an entry `{ revision, origin, applied }`. When more than `MOST_ENTRIES_KEPT` (16,384) entries are held, the oldest is dropped. The new revision is returned as `Accepted.revision`.

#### Accepting a patch: data shapes

##### Patch and fragment

A patch names existing instances by id and new instances by their referent in the fragment. The fragment is a separate `WeakDom` whose root is a `Folder` [holder](#holder); each child of that holder is the root of one subtree to add.

| `Patch` field | Element | Meaning |
| --- | --- | --- |
| `added` | `Added { parent: Id, root: Ref }` | Put the fragment subtree at `root` under the tree instance `parent`. |
| `moved` | `Moved { id, parent: Parent }` | Reparent `id`. `Parent::Known(id)` is an instance already in the tree; `Parent::Added(ref)` is a fragment node added by this same patch. |
| `removed` | `Id` | Remove this instance and everything below it. |
| `updated` | `Updated { id, name, properties, unknown, open }` | `name: Some` renames. `properties` is a list of `Set { property, value }`: `Some(value)` stores, `None` removes the property. `unknown: Some(list)` replaces the instance's unknown-property list. `open: Some(flag)` sets whether it is an open node. |

| `Fragment` field | Meaning |
| --- | --- |
| `dom` | The instances to add, under the holder. |
| `unknown` | Per fragment [referent](#referent), the property names its reader could not read. |
| `open` | The fragment referents that are open nodes, when the fragment was read from the files. `None` for a fragment from Studio or a place file, which have no way to mark one, so comparing with it never changes the tree's open marks. |

A `Variant::Ref` value inside a `Set` or inside an added instance may hold either a tree referent or a fragment referent. Both stay valid after `apply`, because `WeakDom::transfer` keeps referents, and the tree maps each referent to an id (`Tree::id_of`).

##### The tree's own state

| `Tree` field | Meaning |
| --- | --- |
| `dom` | A `WeakDom` whose root is the holder, a `Folder` with id `HOLDER` (`0`). The project root is the holder's first child (`Tree::root`). `Tree::instance(HOLDER)` returns `None`, so no step can update or remove the holder. |
| `ids`, `referents` | The two directions of the id-to-referent map. |
| `unknown` | Per id, the property names that could not be read. |
| `open` | The set of ids that are open nodes. |
| `referrers` | Per target referent, each referent and property that refers to it, so that `Tree::referrers` answers without walking the tree. A reference left pointing at a removed instance is dropped from it, since nothing can be added with that referent again. |
| `next` | The next id to mint. Starts at `HOLDER + 1` (`1`). |

##### Ids

Ids are minted only by `Tree::add`, one per instance, counting up from `next` in depth-first order, parent before children, children in their stored order. A subtree added in one step therefore holds the consecutive ids `first ..= first + size - 1`, in the same order `Tree::subtree` lists them, which is what lets [Files to Studio](#the-patch-message) send a whole subtree's ids as one run. An id is never reused: a removed instance's id stays unknown forever, and a move keeps the instance's id. A change of class is a removal and an addition (see [Comparing the tree with a fragment](#comparing-the-tree-with-a-fragment)), so it gives the instance new ids.

##### Accepting a patch: `Applied`

`Applied` is what actually changed, in the order `apply` ran. It is stored in the journal entry and handed to the views.

| Field | Element | Meaning |
| --- | --- | --- |
| `added` | `Id` | The root id of each added subtree. The rest of the subtree follows in consecutive ids. |
| `moved` | `Relocated { id, from, to }` | The instance and its old and new parent ids. |
| `removed` | `Removed { id, parent, ids }` | The removed root, its former parent, and every id that went, root first. |
| `updated` | `Changed { id, renamed_from, properties }` | `renamed_from` is the old name when the name changed. `properties` lists only the properties whose stored value really changed. |

##### The journal

`Journal { entries, revision }`. `revision` starts at `0` (the empty tree) and only grows. Each entry is `Entry { revision, origin, applied }`, called a journal entry below. At most 16,384 entries are kept; older ones are dropped from the front. Two consequences:

1. `by_others_since` treats a base older than the oldest kept entry as conflicting with everything, so a patch from an origin without authority, written against history the journal no longer holds, loses every update and removal it carries.
2. `Journal::since(base)` returns `None` in the same case. It is the catch-up list a built place is replayed from ([First sync](#tether-serve-the-first-sync)); `Journal::latest` is what `Session::forward` hands to each window ([Files to Studio](#tether-serve-a-saved-file-reaches-studio)).

##### Unknown properties and open nodes

Unknown properties are recorded per instance so that what a reader could not read is never overwritten or compared. `Tree::update` skips any `Set` naming one; `compare` skips them on either side. The list arrives with an added instance (from `Fragment.unknown`) and is replaced only by an `Updated.unknown`. Where the lists come from is owned by [Reading the project](#reading-the-project) for files, and by [First sync](#tether-serve-the-first-sync) and [Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files) for what a window sends.

An open node is an instance whose unknown children are left alone (from `ignoreUnknownInstances`, see [Reading the project](#reading-the-project)). The tree only stores the flag: it arrives with an added instance and changes through `Updated.open`. `Tree::is_open` is read by the [files view](#files-view) and by the first sync, not by `accept`.

#### What each rejection means

`Rejected` names a step that did not happen, so that the origin can put its own side back to match the tree. The core does not put anything back itself.

| Variant | Made by | Means | From files: `Files::restore` | From a window: `Client::settled` |
| --- | --- | --- | --- | --- |
| `Set { id, property }` | `unmet`, when the stored value is not the requested one (a lost `set_since`); `Files::fitted`, for any property of an instance whose source is the project file | The property keeps the tree's value. | Rewrites that property in the owner's files. | Sends the tree's current value back in a `patch`. |
| `Rename { id }` | `unmet`, when the name is not the requested one (a lost `renamed_since`); `Files::fitted`, for a [pinned](#pinned) instance | The instance keeps the tree's name. | Rewrites the files that carry the name. | Sends the current name back. |
| `Removal { id }` | `unmet`, when the tree still holds it (a lost `touched_since`); `Files::fitted`, for a pinned instance | The instance stays, with whatever another origin did inside it. | Lays the subtree out again as if it had just arrived. | Sends the subtree back as an addition with its existing ids. |
| `Move { id }` | `unmet`, when the instance is not under the requested parent (the parent is gone, or the move would close a loop); `Files::fitted` | The instance stays where it is. | Nothing; the files view never proposes a move, since a move on disk is read as a removal and an addition. | Sends a move back to its current parent. |
| `Addition { root, name }` | `unmet`, when the added subtree is not in the tree (its parent is gone) | Nothing was added. | Nothing; a new file under a parent that is gone stays on disk unread, and tether never deletes a file it has not [seen](#seen). | Destroys the instance by its provisional id, and says so in a notice. |
| `Missing { id }` | `unmet`: an update or a move naming an id that is gone, unless the same patch removed it | The target no longer exists, so there is nothing to put back. | Nothing. | Nothing. |

The files column is detailed in [Files to Studio](#putting-a-rejected-file-change-back); the window column is detailed in [Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files), and the message it sends is the `patch` described in [Files to Studio](#the-patch-message).

##### Steps that are not rejected

`unmet` passes these, because the tree already shows the outcome the origin wanted, or because there is nothing to put back:

1. A removal of an id that is gone, or of the holder.
2. A move to the parent the instance already has.
3. A `Set` naming one of the instance's unknown properties, a `Set` to a value `values::same` finds already stored (including one that lost a conflict to the same value), and a removal of a property that is not stored.
4. A rename to the name the instance already has.
5. An update or a move of an instance the same patch removed.

#### Comparing the tree with a fragment

Rereading a file, the Studio-wins first sync and a live Studio change all hold a fresh description of instances the tree already has. `core/compare.rs` turns the difference between the two into a patch, which then goes through `accept` like any other.

##### Entry points

| Function | Pairs | Used by |
| --- | --- | --- |
| `compare(tree, id, fragment, node)` | One tree instance with one fragment node, then everything below both. | `Files::reread` ([Files to Studio](#tether-serve-a-saved-file-reaches-studio)) |
| `compare_anchors(tree, fragment, anchored)` | Pairs the children of each instance whose children Studio sent, then compares every pair's properties at once, with its loose children and the roots Studio sent for them: a [wire anchor](#wire-anchor), or an instance whose children differ from the tree's ([Binding by shape](#binding-by-shape)). Extras under an open node are taken out and returned as `left_alone`. | `Client::fetched`, the first sync ([First sync](#tether-serve-the-first-sync)); `tether unpack` ([`tether unpack`](#tether-unpack)) |
| `compare_alone(tree, pairs, fragment)` | Nothing: takes the pairs as given and compares only their own names and properties. | `change::proposal`, a live change ([Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files)) |

Each returns a `Difference`:

| Field | Element | Meaning |
| --- | --- | --- |
| `pairs` | `Pair { id, node }` | A tree instance and the fragment node that describes it, in breadth-first order. |
| `missing` | `Id` | Tree instances with no counterpart: to be removed. |
| `extra` | `Extra { parent, root }` | Fragment nodes with no counterpart, and the tree id to add them under. |
| `differing` | `Differing { id, node, name, properties }` | A pair whose name differs (`name`), or whose listed properties differ, sorted by name. |

##### How instances are paired

<details>
<summary><code>compare(tree, id, fragment, node):</code></summary>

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

</details>

Pairing is by name and class, never by position, so reordering siblings is not a difference. Siblings sharing a name and class pair in the order they appear on each side. A renamed instance therefore does not pair below the compared root: it shows up as one missing and one extra. Only the root of `compare`, and the pairs handed to `compare_alone`, can differ by name.

##### Which properties are compared

For each pair, the property names are those stored on the tree instance followed by those stored only on the fragment node. A name in the unknown list of either side is skipped. References are compared here; every other value goes to `values::agree`, the one place that knows how Studio's report of a property can differ from the files' without either changing.

```text
same(ours, theirs):
    (Ref a, Ref b)                    -> same when both point nowhere, or both point at the same tree id
    (Ref r, None) or (None, Ref r)    -> same when r points at nothing in the tree or the fragment
    otherwise                         -> values::agree(class, property, ours, theirs)

agree(class, property, ours, theirs):                       # core/values.rs
    never compared (the class is_a the listed one)          -> same
        Instance: ScriptGuid, SerializedOverrides, ExplorerIconContent, UniqueId, HistoryId
        MaterialVariant: TexturePackContent                 # Studio regenerates it
    (value, value)                    -> values::same
    one side absent                   -> same when the property is filled by the engine
                                         (WorldPivotData on a Model), when the present value is
                                         values::same as the class default, or, with no default in
                                         the reflection database, when it is its type's zero
    (None, None)                      -> same
```

A type's zero: `false`, `0` of any number type or `Enum`, empty text, bytes, shared string, content id, tags or attributes, and no content. Studio reports a property newer than a file at that value (`Atmosphere.StartDistance`, `Actor.SlimNormalizationData`, `Texture.TexturePackContent`), so the file's silence is not a difference. A meta file still writes such a value ([meta files](#writing-files-meta-files)), since a place built from it would otherwise take the engine's default, which need not be zero.

Where a fragment reference points (`target`): a fragment node that was paired counts as its tree id; a tree referent counts as its id; an unpaired fragment node (an instance that will be added) never equals anything; anything else is nothing. So a reference is compared by what it points at, not by referent.

`values::same` (core/values.rs): each value is first put in the form Studio reports it in (`settled`): an empty URI `Content` becomes no content, and a `WorldPivotData` never set (`OptionalCFrame(None)`) becomes the identity. Equal variants are the same. Otherwise the second value is coerced to the first one's type (`values::coerced`: `Color3` and `Color3uint8`, the number types when nothing is lost, numbers to `Enum` and `BrickColor`, text to `ContentId`, `Content` and `BinaryString` and back); if no coercion exists they differ. The two are then serialized to JSON and compared number by number with a relative tolerance of `1e-6` (`CLOSE_ENOUGH`, scaled by the larger magnitude, at least 1). NaN serializes as `null`, so NaN is the same as NaN.

##### `Difference::toward_tree`

Builds the patch that makes the tree match the fragment. It mutates the fragment so that the added instances refer to the tree where they should.

<details>
<summary><code>toward_tree(tree, fragment):</code></summary>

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
        if the fragment has open marks (it came from the files)
           and the tree's open flag differs from the fragment node's:  Updated.open = the fragment's flag
    patch.updated = the Updated values, in pair order
```

</details>

A reference to an unpaired fragment node is left as a fragment referent; it becomes valid in the tree when that node is added by the same patch. No `moved` step is ever produced by a comparison.

#### Invariants other steps rely on

1. Ids are stable for an instance's lifetime and never reused, so a window's [binding](#binding) and the files view's maps can key on them.
2. `Applied.added` holds subtree roots only; the ids below follow consecutively in `Tree::subtree` order.
3. `Applied.removed[*].ids` lists every id that left the tree, so views can forget them without walking a tree that no longer holds them.
4. A revision is taken only when something changed, and `Journal::latest` after a non-empty `accept` is the entry of that accept.
5. A `Set` reported in `Applied` changed the stored value; setting a value to itself is never forwarded or written.

### Writing files

How the [files view](#files-view) turns what the core [applied](#applied) into bytes on disk. `Files::reflect` marks what changed in the [queue](#queue) and writes nothing; `Files::write` later lays out what the queue names, writes each file and deletes what is no longer wanted. `tether serve` reaches it when a change from Studio is accepted ([Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files), steps 14 to 17), and `tether unpack` reaches it once ([`tether unpack`](#tether-unpack), step 7).

#### Marking what to write

`Files::reflect(tree, applied, now)` (write.rs) translates an [applied](#applied) result into the [queue](#queue). It returns at once when `applied` is empty. The [files view](#files-view)'s state it reads: `sources` (id → [source](#source)), `named_by_the_project` (every `$path` in the project file), `link_of`.

<details>
<summary><code>reflect(tree, applied, now):</code></summary>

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
renamed(id):     if id has a source: queue.renamed += id; queue.touched += id; queue.set[id] += Edited { id, "Name" }; arrived(id)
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

</details>

`forget(id)` removes the source and its `by_path` entry. A directory whose children change is queued alone because its `.gitkeep` depends on whether it has children.

##### The queue

`write::Queue` (write.rs), held in `Files.queue` until `write` takes it:

| Field | Holds | Means |
| --- | --- | --- |
| `whole` | ids | [Whole anchors](#whole-anchor): instances whose whole subtree must be laid out again, because an instance arrived, moved, was renamed or changed shape below them. |
| `alone` | ids | [Alone owners](#alone-owner): instances whose own files must be rewritten without re-laying out their subtree (a property change, a directory whose children changed). |
| `touched` | ids | Owners whose contents changed. During a whole re-layout an instance that keeps its path is rewritten only when [touched](#touched). |
| `renamed` | ids | Instances with a source whose name changed; their stem is not kept. |
| `reshaped` | ids | Owners whose model file gained, lost or moved instances, so it cannot be patched in place. |
| `set` | owner → `[Edited { id, property }]` | Every property edit inside an owner's file, for the [in-place patch](#in-place-patch). `"Name"` stands for a rename inside a model. |
| `doomed` | sources | [Doomed](#doomed) sources: files of removed or moved instances, deleted at the next write unless laid out again. |
| `first`, `last` | instants | The first and latest `reflect` since the last write; they give `next_write`. |

#### `Files::write`

<details>
<summary><code>write(tree, revision):</code></summary>

```text
write(tree, revision):
    queue = take(self.queue)
    wanted = {}; folders = {}; stale = queue.doomed

    anchors = [id in queue.whole if tree.holds(id)], sorted by id
    outermost = [a in anchors if no other anchor contains a]
    for anchor in outermost:
        placed = layout(tree, queue.renamed).standing(anchor)
                 or note "<path> has no folder to be saved in"; continue
        respelled(placed, stale)                               # see "A new name that is the old one respelled"
        before = [(id, sources[id]) for id in tree.subtree(anchor) if it has a source]
        same = { p.id for p in placed if sources[p.id] == p.source }
        was = before as a map from id to source
        for (id, source) in before: forget(id); stale += source
        for p in placed: claim(p.source); record(p.id, p.source, revision)
        for p in placed:                                       # layout order: parent before children
            if p.id in same and p.id not in queue.touched: continue      # file already right
            if p.id not in queue.touched and p.id not in queue.renamed
               and carry(was[p.id], p.source): continue                  # only its path changed
            put(tree, p, queue.edits_alone(p.id, p.id in same))
                or (a file tether does not know is in the way):
                   forget(p.id); claim(was[p.id]); record(p.id, was[p.id], revision)   # keeps its old files

    for id in queue.alone:                                     # set order: unspecified
        if id is an outermost anchor or inside one, or tree lacks id: continue
        source = layout(tree, queue.renamed).alone(id) or continue
        was = forget(id)
        edits = queue.edits_alone(id, was == source)
        stale += was; claim(source); record(id, source, revision)
        put(tree, Placed { id, source }, edits)
            or (a file tether does not know is in the way): forget(id); claim(was); record(id, was, revision)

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

</details>

- `claim(source)` adds `owned(source)` to `wanted` and the source's folder to `folders`. `owned(source)`: nothing for `Form::Project`; otherwise its file (if any), its [meta file](#meta-file), and `<folder>/.gitkeep` when it has a folder.
- `record(id, source, revision)` stores the source, its `by_path` entry and `in_step_at[id] = revision`.
- `queue.edits_alone(id, same)` is `Some(queue.set[id] or [])` when the instance keeps its file and is not reshaped, else `None`. `Some` allows the in-place patch.
- `carry(was, now)` moves an instance's files on disk when only their path changed: same [form](#form) and init, a different path, every existing file it owns (`owned`) known to `seen`, and nothing already at any new path. Each file is renamed, its `seen` hash and any `lost` entry follow it, and the move is reported as a deletion plus a write. Otherwise it moves nothing and `put` writes the file. This keeps a model file's [lost](#lost) properties when a folder above it is renamed or moved.
- A file that moved and was not carried (renamed, re-formed, touched) is written at its new path, and its old path, now stale and not wanted, is deleted after all writes.

##### A new name that is the old one respelled

On a filesystem that ignores case, `Maths.luau` and `maths.luau` are one file. Writing the new path and deleting the old one would delete it, so `respelled` runs first and renames on disk instead.

<details>
<summary><code>respelled(placed, stale):                                  # layout order: a folder before what it holds</code></summary>

```text
respelled(placed, stale):                                  # layout order: a folder before what it holds
    for p in placed with a recorded source r = sources[p.id]:
        respell(r.path, p.source.path)
        if neither r nor p.source has a folder: respell(r.meta(), p.source.meta())

respell(old, new):
    if old == new: return
    if fs::canonicalize(old) != fs::canonicalize(new), or either fails: return   # is_one_entry
    if fs::rename(old, new) fails: return
    in seen, by_path, sources, lost and stale: replace the prefix `old` with `new` in every path at or under it
    written.respelled += new
```

</details>

- `fs::canonicalize` gives a path as the folders on the way store it, so two spellings are one entry exactly when both resolve to the same result. On a filesystem that tells case apart the new spelling does not exist, the check fails, and the rename goes the ordinary way.
- Renaming a folder carries everything in it, and the records of everything below follow by prefix. By the time the loop reaches those instances their recorded sources equal their placed ones, so they count as being in the same file and are not written.
- The renamed instance itself was marked [touched](#touched) with a `Name` edit by `Files::renamed`, so `put` still runs for it. That refreshes a name kept outside the file name: the `name` in a [meta file](#meta-file), or the name stored in a model file, which goes through the [in-place patch](#in-place-patch) when the model holds [unknown properties](#unknown-properties).

##### `put`

`Files::put(tree, placed, edits, written)` writes what `wanted` returns, one path at a time:

<details>
<summary><code>put(placed, edits):</code></summary>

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

</details>

`wanted` errors that become the `"<source path>: <problem>"` note: `a script without a file`, `a model without a file`, `an instance left the tree`, `a model could not be copied`, or the binary writer's error.

#### The layout

`Layout { tree, recorded: sources, named_by_the_project, renamed, project }` (cli/src/files/layout.rs) is the [layout](#layout): it decides each instance's [form](#form), path and [stem](#stem). Its output is a list of [placed](#placed) instances, `Placed { id, source }`.

##### Forms

`Layout::own(id, folder, stem)` chooses the source for one instance, first match wins:

| Instance | Form | Path | Nested |
| --- | --- | --- | --- |
| A `ModuleScript` recorded as `Json` | `Json` | `folder/stem.json` | no |
| An instance the project's `models` rule names (`Layout::is_one_model`) | `Model` | `folder/stem.rbxm` | no |
| A script (`Script::of` gives a kind) with children | `Script(kind)` | `folder/stem` (file `init<ending>` inside) | yes |
| A script without children | `Script(kind)` | `folder/stem<ending>` | no |
| A `Folder`, or an instance already recorded as `Directory` | `Directory` | `folder/stem` | no |
| A `StringValue` without children | `Text` | `folder/stem.txt` | no |
| Anything else with a script anywhere below it | `Model` | `folder/stem` (file `init.rbxm` inside) | yes |
| Anything else | `Model` | `folder/stem.rbxm` | no |

The script kind and its ending follow `Script::of(class, RunContext, emitLegacyScripts)` (cli/src/files/forms/script.rs): `ModuleScript` → `.luau`; `LocalScript` → `.client.luau` with legacy scripts emitted, else `.local.luau`; `Script` with `RunContext` `Plugin` → `.plugin.luau`; with legacy scripts emitted, any other `Script` → `.server.luau`; without, `RunContext` `Client` → `.client.luau`, `Server` → `.server.luau`, anything else → `.legacy.luau`. The reading direction is in [Reading the project](#what-each-file-becomes).

A form flips when the rule's input changes, and the flip always comes through a whole re-layout or an alone rewrite:

1. A script gains its first child or loses its last: file ↔ nested folder.
2. A non-folder instance gains its first script anywhere below or loses its last: `Name.rbxm` ↔ `Name/init.rbxm` with the children laid out beside it.
3. A script's `RunContext` changes: its ending changes (`.server.luau` ↔ `.client.luau` and so on).
4. A `StringValue` gains its first child or loses its last: `Name.txt` ↔ `Name.rbxm`.

The stem is kept through every flip. An instance recorded as `Directory` stays a directory whatever its class, unless the `models` rule names it. A pinned instance keeps its recorded form and path, whatever its shape: `Layout::kept` never re-forms it.

A source read from disk can name a `.lua` file: a script `Name.lua`, or an init file `init.lua`. `own` only gives `.luau` names, and `as_written` does the same for the init file of a pinned source. The placed source then differs from the recorded one, so the script is written at the `.luau` path and the `.lua` file leaves with the stale sweep. A `.lua` file the project file names directly with `$path` is the exception: its path is pinned.

`Layout::is_one_model(id)` joins the names of the instance and its ancestors below the root with `/` (`ServerStorage/Cutscenes/Intro/FX`) and asks `Project::is_one_model`, which matches that path against the globs of `syncbackRules.models`. `*` matches within one name and `**` across any number of them. A match gives a model file that is not [nested](#nested), so the whole subtree is written into it, scripts included, and a script added below it later does not turn it into a folder. The rule exists for subtrees deep enough that a folder per instance makes paths too long for Windows.

The rule is asked only when an instance is laid out. Editing the rule changes no file by itself: a subtree on disk as folders becomes one file the next time it is laid out whole (something arrives, moves or is renamed below its anchor), and a model file that no longer matches becomes folders the same way. A property edit does not convert either: `Layout::alone` rewrites one instance's own file and leaves its children's files alone, so it keeps the recorded source whenever the newly chosen one would move the children into the file or out of it.

##### Placing a subtree

<details>
<summary><code>standing(id):                                  # a whole anchor</code></summary>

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

</details>

##### Stems

- `stem_of(source)`: the folder name for a source with a folder; otherwise the file name without its ending (`forms::named`), or the whole file name when no ending matches.
- A kept stem: an instance keeps its recorded stem when its recorded source is not `Form::Project`, lies directly in the folder being laid out, is not in `queue.renamed`, and is not pinned. So a file keeps its name until its instance is renamed or moves to another folder, even if its name would now give another stem.
- A new stem is `names::stem(name)` (the stand-in rules, in [Reading the project](#names-and-stems): characters a filesystem refuses become `_`, names that would read as an ending or as `init` have their dots replaced, Windows reserved names and trailing dots get `_` appended), then numbered by `names::among(stem, taken)` (cli/src/files/names.rs): the stem itself if no taken stem equals it ignoring ASCII case, otherwise the first of `stem.__2`, `stem.__3`, … that is free. `names::stem` turns a final `.__N` in a name into `___N`, so a `.__N` suffix only ever comes from numbering.
- Kept stems are claimed first, so a new sibling never takes an existing file's name.
- A renamed instance whose new name gives the same stem keeps the same source. `Files::renamed` marks it [touched](#touched) with a `Name` edit, so its files are still written: the new name reaches a meta file's `name` and a model file's stored name.

#### What each form writes

`Files::wanted(tree, placed, edits, notes)` (write.rs) returns `(path, Some(bytes) | None)` pairs; `None` means the file should not exist. Common inputs:

- `pinned` = the source's path is a `$path`; `node` = that project node (`read::rooted_at`).
- `left_out`: properties the project node sets (canonical names), plus `Attributes` when the node has `$attributes`. They stay in the project file.
- `name_in_meta` = the instance's name when it is not pinned and its stem differs from it (a stand-in or a number).
- `kept_in_meta` = the instance's properties, with `Attributes` replaced by `links::marked(Attributes, link)` (the attributes plus `Rojo_Id = <link>`) when the instance is the target of a [link](#link).
- `opened_here` = the instance is an [open node](#open-node) and the project node does not already say `$ignoreUnknownInstances: true`.

| Form | Writes |
| --- | --- |
| `Project` | Nothing. |
| `Directory` | Its meta file `folder/init.meta.json`, with `className` unless the class is `Folder` or the project node gives a `$className` (a service the project only gives a `$path` has its class written, although reading could infer it from the name); and `folder/.gitkeep` (empty) only when there is no meta file and the instance has no children, else `None` for it. |
| `Script(kind)` | The file, from `Source` (empty when absent) with its `@game` requires written as aliases (see [Require aliases](#require-aliases)), through `script::written`: if the file on disk has any `\r\n`, every line ending is written as `\r\n`, else the text as it is. And the meta file, leaving out `Source`, and `RunContext` when it equals what the ending implies. |
| `Model` | The model file, and for a nested model a meta file. See [Model files](#writing-files-model-files). |

##### Writing files: meta files

`meta::written(kept, properties)` (cli/src/files/forms/meta.rs) returns `None` when there is nothing to record, so a meta file that is no longer needed is deleted (if tether owns it). Otherwise pretty-printed JSON plus a newline, with fields in this order:

1. `className`, when given.
2. `name`, when `name_in_meta`.
3. `ignoreUnknownInstances: true`, when `opened_here`.
4. `properties`, sorted by name, each written by `json::written` in its short form when that reads back as the same value, else the explicit typed form (`{ "Vector3": [...] }`).
5. `attributes`, sorted by name: `Bool`, finite `Float64` and `String` written plainly, every other type in the explicit typed form.

A property is left out when it is in `left_out`, is never compared (`values::is_compared`), is not saved (`DoesNotSerialize` in the reflection database), is a reference, or goes without saying: equal to the class default, or, for a property with no default, an empty `Tags`, `BinaryString` or `String`. References of scripts and directories are therefore never written. An empty `Attributes` is left out.

##### Writing files: model files

A model file holds the instance and its whole subtree when not [nested](#nested), the instance alone (no children) when nested (`folder/init.rbxm`). A nested model also gets `folder/init.meta.json`, holding only `ignoreUnknownInstances` when `opened_here`.

<details>
<summary><code>model part of wanted(placed, edits):</code></summary>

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

</details>

- `model::written` serializes one root with LZ4 compression (`Packing::Compressed`).
- `links::point` removes the reference property and adds the attribute `Rojo_Target_<Property> = <link>`; `links::mark` adds `Rojo_Id = <link>`. Reading turns both back into a reference and removes them ([Reading the project](#links)).
- `link_for(target)` returns the target's existing link, or makes one from the target's tree referent as text, records it, and pushes the target to `newly_linked`, so that the end of `write` rewrites the target's owner with its `Rojo_Id`.
- A nested model's references to its own children leave its file (it holds the instance alone), so they always become links.
- The in-place path and how its edits are built are in [Patching a model in place](#patching-a-model-in-place). It is tried only for a model that holds unknown properties; any other model is rewritten from the tree.
- The rewrite note goes to the terminal and to every live window (see [Notes](#studio-to-files-notes)). `why` is one of the two texts above or the refusal from the in-place patch.

#### What tether will not delete or overwrite

1. It deletes a file only when the path is in `seen`: a file it read or wrote during this run. Both `put` (for a `None`) and the stale sweep check this, and remove the path from `seen` as they go.
2. It never deletes a path another placed source claims in the same write.
3. It removes a folder only with `remove_dir`, which fails on a folder that is not empty, and only when no placed source claims that folder.
4. It never overwrites an existing file absent from `seen`; it notes `<path> is not a file tether reads, so it was left as it is` and moves on (silently for a `.gitkeep`). `put` then answers false, and `write` gives the instance back the files it had, so they are not deleted as stale (the unit test `a_rename_onto_a_file_tether_does_not_read_keeps_the_old_file`). A file excluded by `globIgnorePaths` is never read, so it is never in `seen` (the unit test `a_file_tether_does_not_read_is_never_overwritten`).
5. It does not rewrite a file whose new bytes hash to what `seen` holds for it.

Every write, rename and deletion goes through `patiently`, which tries the step again while another program holds the file: on Windows an editor, antivirus or the search indexer opening a file makes these fail for a moment. It waits 25 ms, then twice as long each time, giving up after about 0.8 s; a step that still fails, or fails for any other reason, is noted as before. A held file is `PermissionDenied` or `ResourceBusy`, and on Windows also a sharing or lock violation (OS errors 32 and 33).

### Patching a model in place

`binary::patch::patched(original, edits)` (cli/src/binary/patch.rs) is the [in-place patch](#in-place-patch): it changes some property values inside an existing `.rbxm` by replacing only the property chunks those values live in, keeping every other chunk byte for byte. It exists for model files that hold [unknown properties](#unknown-properties): rewriting such a file from the [tree](#tree) would drop what tether could not read, while patching leaves those bytes where they were. It leaves behind nothing but the returned bytes, which the caller writes; on any doubt it refuses with a reason, and the caller rewrites the file instead and says so.

#### Patching a model in place: in and out

| | |
| --- | --- |
| Called by | `in_place` in cli/src/files/write.rs, from `Files::wanted`, during `Files::write` ([Studio to files](#writing-files-model-files)). Nothing else calls it outside tests. |
| Arguments | `original`: the model file's bytes as they are on disk. `edits`: `[Edit { at, property, value }]`. |
| `Edit.at` | Child indexes from the file's top-level [instance](#instance) down to the edited instance; `[]` is the top-level instance itself. |
| `Edit.property` | The property's name as the tree holds it (canonical), or `"Name"` for the instance's name. |
| `Edit.value` | The new value. |
| Reads | Nothing but its arguments, the reflection database (defaults, canonical names) and the process-wide memory of `binary::read`. |
| Returns | `Ok(bytes)`: the patched file. `Err(reason)`: a sentence the caller puts in its note. |
| Side effects | None. It writes no file and prints nothing. |

#### Patching a model in place: walkthrough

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

   "Holds or receives a link" means a held instance has a reference to an instance outside the file, or is itself the target of a [link](#link): either needs link attributes written into the file, which a patch does not do.

2. **`Queue::edits_alone(id, is_in_the_same_file)`** (write.rs). Supplies `edits`.

   ```text
   edits_alone(id, same) = Some(queue.set[id] or [])   if same and id not in queue.reshaped
                           None                        otherwise
   ```

   - `same` is true when the instance's newly laid out [source](#source) equals its recorded one (same form, path and nesting): the file is the one on disk. In the whole re-layout loop of `Files::write` only [touched](#touched) instances that keep their file get this far; in the alone loop `same` compares the recorded source with `Layout::alone`'s.
   - `queue.reshaped` holds owners whose file gained, lost or moved instances (`Files::reshaped`), and gives `None`. A renamed instance with its own source is laid out again with a new stem; when that stem differs, the path differs and `same` is false, giving `None`.
   - `queue.set[owner]` gathers, since the last write, one `Edited { id, property }` per property in each [applied](#applied) update inside the owner's file (`Files::rewrite`), and `Edited { id, "Name" }` for each instance inside a model file that was renamed (`Files::renamed`). Repeats are kept; they carry the same current value.
   - `Some([])` is possible (an owner touched with no property). Patching with no edits returns the original bytes, which `put` then finds already written.

3. **`in_place(tree, model, file, edits)`** (write.rs). Builds the `Edit`s from the tree as it is at write time and calls `patched`.

   <details>
   <summary><code>in_place(tree, model, file, edits):</code></summary>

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

   </details>

   The path uses the tree's child order. It matches the file's because the tree's children of a model come from reading that file, and any change to the set or order of instances inside it makes the owner reshaped. A nested model's file holds the instance alone and its children have their own files, so its edits always have `at = []`.

4. **`chunks::stored(original)`** (cli/src/binary/chunks.rs). Splits the file into its header and chunks, decompressing each, and keeps every chunk's raw bytes and compression. See [The file layout](#the-file-layout).

5. **`chunks::classes(&stored.file)`**. Reads every `INST` chunk into `Class { index, name, instances }`, keyed by class index.

6. **`expected = binary::read(original)`** (cli/src/binary.rs). Reads the file the way every other reader does, giving the instances and the [lost](#lost) properties ([Reading the project](#model-files-the-reader-cannot-fully-decode)). `expected.dom` is what the patched file must read back as; each replacement updates it.

7. **`paired(dom, file, classes)`**. Pairs each instance of `expected.dom` with its referent in the file, so that a path of child indexes can be turned into a referent and a column's referents into instances.

   <details>
   <summary><code>paired(dom, file, classes):</code></summary>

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

   </details>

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

   <details>
   <summary><code>replacement(column):</code></summary>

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

   </details>

   `patched` refuses a second replacement with the same class and stored name: "two edited properties are both stored as `<name>`".

10. **`written(class, property, values)`**. Encodes a column by letting rbx-binary write it, so tether never encodes a value type itself.

    <details>
    <summary><code>written(Class, property, values):</code></summary>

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

    </details>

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

#### The file layout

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

#### `Name`

`Name` is a column like any other in the file (a `PROP` chunk named `Name`), but rbx-dom keeps it as the instance's name rather than a property. The code handles it in four places: `held` reads `instance.name` and `hold` sets it (a non-String is "Name takes a String"); `written` puts the values in the scratch instances' names and picks the `Name` chunk; `in_place` sends the tree's name for an `Edited { property: "Name" }`. Renaming an instance inside a model file is therefore patched like a property edit.

#### Values `patched` will not write

`refuse_written_against_other_chunks` refuses a value whose type is one of `WRITTEN_AGAINST_OTHER_CHUNKS`: `Ref`, `SharedString`, `NetAssetRef`, `Content`. The message is "`<property>` holds a `<Type>`, which is written against other chunks of the file". It is checked for each edit and again for every value of the column after defaults are filled in. An edit to a reference inside a model with unknown properties is therefore always rewritten instead.

#### Every refusal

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
| `binary::read` | Its own refusals ([Reading the project](#model-files-the-reader-cannot-fully-decode)) |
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

#### Guarantees

1. Every chunk not named by a replacement keeps its raw bytes, including its compression; so does the header and anything after `END` (the unit tests `an_edit_to_one_instance_among_several_changes_only_its_value_and_its_chunk`, `a_compressed_original_stays_compressed_and_keeps_its_untouched_bytes`, `a_chunk_of_an_unknown_type_is_kept_byte_for_byte_and_still_lost`).
2. A property chunk of a type tether cannot read is never edited (`could not be read`) and stays in the file, still lost on reading.
3. An edit that keeps every value of a plain-stored file gives back the original bytes (the unit test `an_edit_that_keeps_the_value_gives_back_the_same_bytes`). A compressed replaced chunk is compressed again by tether, so its bytes need not match the original's.
4. A property with no chunk yet gets a new chunk placed after the class's last `INST` or `PROP` chunk, with the class default for every other instance (the unit test `an_edit_to_a_property_with_no_chunk_adds_one_and_gives_the_rest_their_default`).
5. Every value in a replaced column other than the edited ones is re-encoded, and the replacement is refused unless re-encoding the unedited column reproduces the stored bytes exactly.
6. The result is returned only after it reads back as the original dom with the edits applied and with the same losses.

### Syncing the terrain

The terrain is synced whenever the tree holds a `Terrain` under an anchor. A `Workspace` read from a folder always holds one: the folder's `Terrain.rbxm` when there is one, else a [provided](#provided) one that is [unrecorded](#unrecorded) until Studio's is first written. A `Terrain.rbxm` that appears beside it while serving becomes that terrain (`Files::provided_in_its_place`), since Studio holds only one. A project may also name it, as `"Terrain": { "$path": "Workspace/Terrain.rbxm" }`. A `Workspace` declared without `$path` holds none, so its terrain stays [never synced](#never-synced): it is not walked, written or touched in Studio. The wire anchor's `terrain` flag carries the choice to the plugin's walk and to `tether unpack`'s. The terrain is otherwise an ordinary [loose child](#loose-child) of its anchor: it gets an id, is compared property by property, and conflicts per property like any instance. Voxels are not merged.

| Part | Where | What it does |
| --- | --- | --- |
| Stored | its model file | The properties Studio serializes (`SmoothGrid`, `PhysicsGrid`, `Materials`, `MaterialColors`, `WaterColor` and the rest), as rbx_binary reads and writes them. |
| Studio to files | `Terrain.changed`, called from `Capture.flush` | Serializes the bound terrain and compares the bytes with the last ones. `Capture.go` and the end of each `Terrain.load` take the terrain as it is as the baseline, so only a later edit reports a change. A change marks the terrain dirty, and `copy` serializes the terrain itself, since a copy is not known to keep its voxels. |
| Files to Studio | `outgoing::patch`, then `Terrain.load`, called from `Apply` | Voxel properties cannot be written by a script, so the update gets `replace` and a [carrier](#carrier). Studio cannot make or reparent a terrain, so `Apply` loads the carrier into the live terrain instead of swapping it, then sets the update's `values` and `carried` as usual. `Apply` destroys no carrier, since Studio refuses to destroy a terrain; a carrier left out of the place is dropped with the patch. |

Voxel edits and material colours raise no signal, which is why the terrain is compared by its bytes. Checks are spaced by the larger of 1 s and 20 times the last serialize, so checking takes at most about 5% of the time.

`load(live, copy)`: `CopyRegion(copy.MaxExtents)` on the carrier, `Clear` on the live terrain, `PasteRegion(region, copy.MaxExtents.Min, true)`, then each material colour copied with `GetMaterialColor` and `SetMaterialColor`. Properties a plugin can set, `Decoration` among them, travel as `values` instead. After a load the next check sees new bytes and sends the terrain back once; the CLI finds it equal to the tree, or records what the load did not reproduce.

What the experiments found (Studio 0.749, 2026-12-05 and 06, `harness run terrain` and `harness run voxels` in `experiments/`, on a generated terrain 512 studs wide, 308,436 cells):

- It serialized to 9,659 bytes, the same bytes on each of five runs, in 26.6 ms on average and 57.9 ms at most. Comparing two serializations took under 0.1 ms.
- A voxel edit raises neither `Terrain.Changed` nor `game.ItemChanged`. Setting `WaterColor` raises both. `SetMaterialColor` raises neither. All three change the bytes.
- `DeserializeInstancesAsync` returns a `Terrain`; parenting it fails with "Cannot change Parent of type Terrain".
- The load route reproduced the terrain byte for byte, taking 2 ms to copy and 2 ms to paste.
- `Destroy` on a deserialized terrain fails with "Cannot Destroy() Terrain". Setting `Decoration` from a plugin works (2026-12-07). With both handled, AnimeExpeditions's `Terrain.rbxm` loaded into an emptied terrain, at a join with `--auth files` and as a file added while serving, and the file stayed byte for byte as it was.
- rbx_binary warns that `Terrain.VoxelGridAssetContentMap` has unknown type `0x23` and reads the rest. What it writes back loads by the same route to the same terrain.

Not known:

- What serializing AnimeExpeditions's terrain costs. Measure it on its `tether` branch.
- Whether `VoxelGridAssetContentMap` is ever filled in. It is [lost](#lost): the carrier and `tether build` drop it, `build --strict` fails on it, and a model file keeps it only while it is patched in place. If it matters, send the terrain file's bytes as they are instead of building them from the tree.
- Whether properties other than `WaterColor`, such as `WaterReflectance` or `Decoration`, raise signals. The byte check catches them either way.
- Whether a project can start syncing a terrain it has no file for yet: a `$path` that leads nowhere is a read error.

## Part 2: The commands

Each command, followed through the code in the order things run. `tether serve` takes four sections: the command itself, then one for each thing that happens while it runs.

### `tether build`

Builds the [project](#project) into one Roblox binary file: a place (`.rbxl`) when the project's root is a `DataModel`, a model (`.rbxm`) otherwise. It reads the files, never Studio, and leaves behind only the output file.

#### `tether build`: in and out

- Arguments: `--output FILE` (required), `--project FILE` (default `default.project.json` in the current folder), `--strict`.
- Read: the project file and everything it points at ([Reading the project](#reading-the-project)).
- Written: `FILE`, and any missing folders above it.
- Ends:
  - Success: `Built <FILE>` on stdout, exit code 0.
  - Failure: `error: <problem>` on stderr, exit code 1. Warnings (`warning: ...`) go to stderr either way.

#### `tether build`: walkthrough

1. **Parse the arguments.** `main` (`cli/src/main.rs`) passes everything after the program name to `arguments::parse` (`cli/src/arguments.rs`).

   ```text
   parse(["build", rest...]):
       allowed = ["--project", "--output", "--strict"]
       for option in rest, in any order:
           option not in allowed -> error "`<option>` is not an option of `tether build`"
           "--project" | "--output" -> take the next word as its value
                                       # none left: error "`<option>` needs a value"
           "--strict" -> strict = true
       project = --project ?? "default.project.json"
       output  = --output  ?? error "`tether build` needs --output FILE"
       return Command::Build(Build { project, output, strict })
   ```

   A repeated option keeps its last value. A parse error is printed by `main` as `error: <problem>`, a blank line, and the whole help text, then exit code 1.

2. **Read the project.** `commands::build` (`cli/src/commands.rs`) calls `commands::loaded`, then `commands::read(project, Authority::Files)`: the whole stage in [Reading the project](#reading-the-project). It returns the [core](#core), whose [tree](#tree) holds the project, and the [files view](#files-view). The [authority](#authority) does not matter here: the single accept has nothing to conflict with.

3. **Report what was [lost](#lost).** `commands::warn_of_what_was_lost` prints, for each `(file, Lost)` in `files.lost`:

   ```text
   warning: <file relative to the project folder>: <Lost::says()>
   ```

   and, when there was at least one, a closing line:

   ```text
   warning: the properties above were not read, because this tether is older than the Studio that saved them. Update tether.
   ```

   It returns whether anything was lost. A file outside the project folder is shown with its full path (`commands::shown`). The wording of each loss and why a property is lost are in [Reading the project, Model files the reader cannot fully decode](#model-files-the-reader-cannot-fully-decode).

4. **Apply `--strict`.** When something was lost and `--strict` was given, the build stops with `some model files were not fully read, and --strict was given`, after the warnings. Without `--strict` it goes on, and the lost properties are absent from the output.

5. **Check the output's ending.** `place::ending` (`cli/src/place.rs`) gives `rbxl` when the tree's root is a `DataModel` and `rbxm` otherwise. The output's extension must be exactly that string (the comparison is case-sensitive, and a name without an extension fails):

   ```text
   this project builds a .<ending> file; give --output a name ending in .<ending>
   ```

   The check exists because the two endings hold different things (next step). The ending is taken from the tree, so a wrong one is reported after the whole project has been read and the lost-property warnings printed.

6. **Produce the bytes.** `place::built(tree)`:

   ```text
   place::built(tree):
       root = tree.root()             or error "the project describes no instances"
       instance = tree.instance(root) or error "the project's root is missing"
       roots = instance.class == "DataModel" ? instance's children : [instance]
       return binary::write(tree.dom(), roots, Packing::Compressed)
   ```

   A place file has no `DataModel` instance in it: its top-level instances are the services (and anything else the project put directly under the root), so those are written as the roots. A model file holds the root itself. `binary::write` (`cli/src/binary.rs`) serializes with rbx-binary using LZ4 compression. What is written is the [instance](#instance) data in the tree as it is: every property read from files and from the project file, and `Ref` properties (including those turned back from [links](#link)). The tree's [unknown properties](#unknown-properties) lists and [open node](#open-node) marks are not part of the file. Both error messages are unreachable after a successful read, which always adds a root.

7. **Write the file.** `commands::written(output, bytes)` creates the output's parent folders (`fs::create_dir_all`, skipped when the path has no parent folder), then writes the bytes, replacing any file there. Errors are `<folder>: <io error>` or `<file>: <io error>`.

8. **Report.** `Built <output>` on stdout, as the path was given. `main` returns exit code 0.

#### The launch build is not this

`serve --open` builds the place through `place::built_to_launch`, which differs from `place::built`: it adds a [launch key](#launch-key) attribute to `ServerStorage` and writes to the [cached place](#cached-place). That is described in [`tether serve`](#tether-serve).

### `tether sourcemap`

Writes a [sourcemap](#sourcemap): the [project](#project)'s [tree](#tree) as JSON, each [instance](#instance) with its name, class and the files it came from, for tools such as `luau-lsp` to map instances to files. By default it lists only scripts and the instances that hold them, as Rojo does; `--include-non-scripts` lists every instance. Without `--watch` it writes once and exits; with `--watch` it keeps the file current until the process is stopped.

#### `tether sourcemap`: in and out

- Arguments: `--project FILE` (default `default.project.json` in the current folder), `--output FILE`, `--watch`, `--include-non-scripts`. `--watch` needs `--output`.
- Read: the project and its files ([Reading the project](#reading-the-project)); with `--watch`, every file that changes under the watched roots afterwards.
- Written: `FILE` (and missing folders above it), or stdout when `--output` is not given.
- Ends:
  - One-shot: exit code 0 after writing, or `error: <problem>` on stderr and exit code 1.
  - `--watch`: prints `Keeping <FILE> up to date. Press Ctrl+C to stop.` and runs until the process is killed. There is no signal handling. It returns (exit code 0) only if the watcher's channel closes. Errors before the loop starts end it with `error: <problem>` and exit code 1.

#### Walkthrough: one-shot

1. **Parse the arguments.** `arguments::parse` (`cli/src/arguments.rs`) allows `--project`, `--output`, `--watch` and `--include-non-scripts` after `sourcemap`; any other word is "`<option>` is not an option of `tether sourcemap`". Without `--watch` the result is `Command::Sourcemap(Sourcemap { project, output, listed })`, `output` optional, `listed` `Listed::Everything` with `--include-non-scripts` and `Listed::Scripts` without. A parse error is printed with the help text and exits 1.

2. **Read the project.** `commands::sourcemap` (`cli/src/commands.rs`) calls `commands::loaded` and `commands::read(project, Authority::Files)` ([Reading the project](#reading-the-project)). Lost properties are not reported: neither form of `sourcemap` calls `warn_of_what_was_lost`.

3. **Make the text.** `sourcemap::written(tree, project.folder, paths_of: id -> files.paths(id), listed).text` (`cli/src/sourcemap.rs`), described in [What the sourcemap holds](#what-the-sourcemap-holds).

4. **Write it.** With `--output`, `commands::written` creates the missing parent folders and writes the text with no trailing newline (errors `<folder>: <io error>` or `<file>: <io error>`). Without, `println!` prints it to stdout followed by a newline. Nothing else is printed on success.

#### Walkthrough: `--watch`

1. **Parse.** With `--watch`, `arguments::parse` returns `Command::KeepSourcemap(Watched { project, output, listed })`; a missing `--output` is "`tether sourcemap --watch` needs --output FILE". `main` calls `commands::serve::keep_a_sourcemap` (`cli/src/commands/serve.rs`), which borrows `serve`'s `Session` with no Studio side.

2. **Read the project**, as in the one-shot form, with `Authority::Files`.

3. **Start watching.** `watch::start(files.watched(), report)` (`cli/src/files/watch.rs`) starts the file watcher; each [batch](#batch) it reports is sent down an `mpsc` channel that the loop reads.

   ```text
   Files::watched():
       roots = [project.file] + every .luaurc that was read
               + the path of every source whose form is not Project
       return watch::covering(roots)        # sorted, without duplicates,
                                            # dropping any path inside another kept path
   ```

   Every file and folder read lies under some `$path`, so the [covering](#covering) roots come down to the project file and each `$path` that is not inside another. A root that is a folder is watched recursively, a file non-recursively. A watcher error is `<root>: <error>`.

4. **Make the session.** `Session { core, files, clients: none, built: none, mode: Mode::Files, agrees_to_everything: false, sourcemap: Some(Kept::at(output, listed)) }`. `Kept` holds the output path, which instances to list, the last map written (`sourcemap::Map`: its text, and the ids and file paths it lists; empty at first), and `is_stale` (true at first).

5. **Write the first sourcemap.** `Session::keep_the_sourcemap`, then the `Keeping ... up to date` line.

6. **Loop.**

   ```text
   for paths in channel:                    # blocks until the watcher reports a batch
       session.files_changed(paths)
       session.keep_the_sourcemap()
   ```

   `Session::files_changed`:

   ```text
   files_changed(paths):
       changes = files.changed(paths, core.tree, core.journal.revision())   # Files to Studio
       for note in changes.notes: say("warn", note)                         # stderr "warn: <note>"
       for change in changes.changes:
           accepted = core.accept(Origin::Files, change.base, change.patch, &mut change.fragment)
                                                                            # Accepting a patch
           files.settled(core.tree, change.arriving, accepted.applied, core.journal.revision())
           files.restore(core.tree, accepted.rejected, now)
           forward(accepted.applied)
   ```

   - `Files::changed`, which rereads each changed path into a [change](#change), is described in [Files to Studio](#tether-serve-a-saved-file-reaches-studio). One of its notes matters here: an edit to the project file gives `warn: the project file changed; restart tether to use it`, and the sourcemap keeps the old project's shape.
   - `Core::accept` is described in [Accepting a patch](#accepting-a-patch). With `Authority::Files` and [origin](#origin) `Files` the files always win, so the only rejections possible are `Missing` ones, which `Files::restore` skips, so `restore` changes nothing in this mode. The loop has no writing step: `write_what_is_due` is never called.
   - `Files::settled` records the [sources](#source) and [links](#link) of what arrived, as on the first read ([Reading the project](#reading-the-project), step 13).
   - `Session::forward` with no clients only decides staleness, as in [Forwarding](#forwarding).

   `Session::keep_the_sourcemap`:

   ```text
   keep_the_sourcemap():
       if not kept.is_stale: return
       kept.is_stale = false
       map = sourcemap::written(core.tree, project.folder, id -> files.paths(id), kept.listed)
       if map.text == kept.map.text: kept.map = map; return   # unchanged; the file is not touched
       written(kept.path, map.text)
           ok    -> kept.map = map
           error -> stderr "warning: <problem>"  # retried only when the map next goes stale
   ```

#### What the sourcemap holds

`sourcemap::written` walks the tree from its root (`tree.root()`; an empty tree gives `{}`) and serializes each instance as compact JSON (`serde_json::to_string`). With `Listed::Scripts` an instance is listed only when it is the root, a script (`reflection::is_script`), or holds a listed child, so the inside of model files and folders of parts are left out. On AnimeExpeditions that is about 8,300 of 300,000 instances. The returned `Map` also holds the ids and file paths it listed, which the session uses to decide when the map goes stale.

| Field | Value | Left out when |
| --- | --- | --- |
| `name` | the instance's name | never |
| `className` | its class | never |
| `filePaths` | its files, from `paths_of(id)` | empty |
| `children` | the same, for each child in tree order | empty |

Children come in tree order: project nodes in the project file's order, a folder's entries in file-name order, a model's instances in the order the model file stores them.

Each path is made relative to the project folder (`strip_prefix(project.folder)`) and its components joined with `/`, so the separator is `/` on every system. A path outside the project folder (from a `$path` with `..`) is not stripped and is written with all its components, see [Edge cases](#tether-sourcemap-edge-cases).

##### Which files a node lists

`Files::paths(id)` (`cli/src/files.rs`), in order:

1. No [source](#source) for this id: `[]`. These are the instances inside a model file, other than its root.
2. A `Project` [form](#form) source: the project file when the id is the tree's root, `[]` for every other project node. A service declared in the project file has no file of its own.
3. Otherwise `Source::file()`, then the [meta file](#meta-file) when it is one of the files [seen](#seen):

| Source | `Source::file()` | Meta file listed when seen |
| --- | --- | --- |
| `Script(kind)`, not [nested](#nested) | the script file | `<stem>.meta.json` beside it |
| `Model`, not nested | the `.rbxm` file | (never read, so never listed) |
| `Text` | the `.txt` file | `<stem>.meta.json` beside it |
| `Script(kind)`, nested | `<folder>/<init>`, the init file as it was read (`init.lua` for a folder that has one) | `<folder>/init.meta.json` |
| `Model`, nested | `<folder>/init.rbxm` | `<folder>/init.meta.json` |
| `Directory` | none | `<folder>/init.meta.json` |

A folder without an `init.meta.json` therefore lists no files.

#### Watching

`watch::start(roots, report)`:

<details>
<summary><code>watch::start(roots, report):</code></summary>

```text
watch::start(roots, report):
    watcher = notify's recommended watcher
              on each event that is not an access: send each of its paths to `events`
    for root in roots: watch root, recursive when it is a folder
    spawn a thread:
        loop:
            first = events.recv()                      # wait for the first path
            batch = [first]; started = now
            while now - started < LONGEST_BATCH (250 ms):
                next = events.recv_timeout(QUIET_FOR (30 ms))
                    path    -> batch += path
                    timeout -> stop collecting
            report(batch sorted, duplicates removed)
```

</details>

A batch closes after 30 ms without a new path, or once 250 ms have passed since its first path (checked between receives, so the last wait can end up to 30 ms later). Saving several files at once therefore arrives as one batch and one sourcemap rewrite. The returned `Watch` owns the watcher; `keep_a_sourcemap` holds it in `_watch` for as long as the loop runs.

#### `tether sourcemap`: edge cases

- A change that only sets properties (an edited script, a changed meta file) does not make the sourcemap stale, because `forward` looks only at added, removed, moved and renamed instances. A meta file created beside an existing script, or deleted, changes what `Files::paths` lists for that script, but unless it also renames the script the sourcemap is not rewritten until some other change makes it stale.
- A path outside the project folder keeps its root component, and joining the components with `/` doubles the leading separator on Unix (`/work/shared/x.luau` becomes `//work/shared/x.luau`).
- When `$path` names a single file, only that file is watched, so a meta file beside it is not.

### `tether plugin`

Puts the Studio plugin where Studio loads plugins from, or takes it away. The plugin is not downloaded or found on disk: the `plugin/` folder is packed into a `.rbxm` when the CLI is compiled and embedded in the binary, so `install` always writes the plugin that matches the CLI. `install` leaves `TetherManagedPlugin.rbxm` in the [plugins folder](#plugins-folder), or writes it to `--output FILE` for a tool that places plugins itself; `uninstall` removes it.

#### `tether plugin`: in and out

- Arguments: exactly one of `install`, `install --output FILE` or `uninstall`.
- Read: with `--output`, nothing. Otherwise the environment variable `HOME` (macOS) or `LOCALAPPDATA` (Windows). Nothing else; the plugin's bytes are inside the binary.
- Written: `install` creates the plugins folder if needed and writes `<plugins folder>/TetherManagedPlugin.rbxm`, replacing any file there. `install --output FILE` creates FILE's folders and writes FILE. `uninstall` deletes `<plugins folder>/TetherManagedPlugin.rbxm`.
- Ends:
  - `install`: `Installed the Studio plugin at <file>. Restart Studio to load it.` on stdout, exit code 0.
  - `install --output FILE`: `Wrote the Studio plugin to <FILE>.` on stdout, exit code 0.
  - `uninstall`: `Removed <file>.` or `The Studio plugin was not installed.` on stdout, exit code 0.
  - Failure: `error: <problem>` on stderr, exit code 1.

#### Walkthrough: compile time

This half runs when `cargo` builds the CLI, not when `tether` runs.

1. **Run the build script.** `cli/build.rs` `main` tells cargo to rerun it when `../plugin` or `build.rs` changes (`cargo:rerun-if-changed`), then calls `write_packed_plugin`. On failure it prints `couldn't pack the Studio plugin: <problem>` and exits with failure, which fails the compile.

2. **Pack the folder.** `pack::packed(Path::new("../plugin"))` (`cli/src/plugin/pack.rs`, which `build.rs` includes with `#[path]`). The path is relative to the `cli` crate, where cargo runs build scripts. `pack.rs` uses only the build-dependencies (`rbx_binary`, `rbx_dom_weak`) and none of the CLI's modules, so its rules are its own, not the file reader's.

   ```text
   packed(folder):
       root  = folder_instance(folder, name: "Tether", left_out: ["tests"])
       dom   = WeakDom with root as its root
       bytes = rbx_binary::to_writer(dom, [root])       # error "<folder>: <error>"
   ```

   <details>
   <summary><code>folder_instance(folder, name, left_out):</code></summary>

   ```text
   folder_instance(folder, name, left_out):
       init = first of INIT_RULES_BY_PRECEDENCE that is a file in folder:
                  1. init.server.luau -> Script
                  2. init.luau        -> ModuleScript
       instance = init ? <its class> with Source = source(init file) : Folder
       for entry in entries(folder):                  # sorted by file name
           skip when: entry is the chosen init file
                      or its name starts with "."
                      or its name is in left_out
           a folder -> child folder_instance(entry, its name, left_out: [])
           a file   -> file_instance(entry), skipped when no rule matches
       return instance named <name> with those children
   ```

   </details>

   ```text
   file_instance(entry):
       first of FILE_RULES_LONGEST_ENDING_FIRST whose ending the name has:
           ".server.luau" -> Script
           ".client.luau" -> LocalScript
           ".luau"        -> ModuleScript
       name = file name without that ending
       Source = source(file)
   ```

   ```text
   source(file):
       text = read file as UTF-8                    # error "<file>: <io error>", also for invalid UTF-8
       remove a leading byte order mark (U+FEFF)
       replace every CRLF with LF
   ```

   `entries` lists the folder (error `<folder>: <io error>`), requires every name to be UTF-8 (`<path>: the name isn't valid UTF-8`), and sorts by file name as a string, so the order is byte order (`Z` before `a`) and children come out the same on every system. Packing the same folder twice gives the same bytes (the unit test `packing_twice_gives_the_same_bytes`).

3. **Store it.** `write_packed_plugin` writes the bytes to `$OUT_DIR/Tether.rbxm` (`OUT_DIR isn't set` when cargo did not set it).

4. **Embed it.** `cli/src/plugin.rs` holds the file as `PACKED_PLUGIN`, through `include_bytes!(concat!(env!("OUT_DIR"), "/Tether.rbxm"))`. This is the [packed plugin](#packed-plugin). `plugin.rs` declares `mod pack` only under `#[cfg(test)]`: the binary never packs at run time, and the test `the_embedded_plugin_is_the_plugin_folder_packed` checks that the embedded bytes equal a fresh pack of `plugin/`.

##### What `plugin/` packs into

| On disk | In the packed plugin |
| --- | --- |
| `plugin/init.server.luau` | the root: `Script` named `Tether`, its `Source` |
| `<Name>.luau`, in any folder | `ModuleScript <Name>` under that folder's instance |
| `<Name>.server.luau` | `Script <Name>` |
| `<Name>.client.luau` | `LocalScript <Name>` |
| `<Folder>/` with `init.server.luau` | `Script <Folder>`, the folder's entries as its children |
| `<Folder>/` with `init.luau` (and no `init.server.luau`) | `ModuleScript <Folder>`, the folder's entries as its children (`Widget/`, `Packages/Flux/`) |
| `<Folder>/` with neither | `Folder <Folder>` (`Packages/`) |
| `plugin/tests/` | left out (only at the top: a `tests` folder deeper down is kept) |
| names starting with `.` | left out, files and folders |
| any other file (`.md`, `.lua`, `.json`, …) | left out |
| `init.luau` beside `init.server.luau` | `ModuleScript` named `init`, a child, since only the server script became the folder's instance |

The rules differ from the CLI's file reader ([Reading the project](#what-each-file-becomes)): only `.luau` is read, there are no `.local`, `.legacy` or `.plugin` endings (`X.local.luau` would become a `ModuleScript` named `X.local`), no meta files and no model files.

#### Walkthrough: `tether plugin install` and `uninstall`

1. **Parse.** `arguments::parse` (`cli/src/arguments.rs`) takes `plugin` followed by exactly one word: `install` gives `Command::Plugin(Plugin::Install)`, `uninstall` gives `Command::Plugin(Plugin::Uninstall)`. Anything else, including nothing or a second word, is "`tether plugin` takes `install` or `uninstall`", printed by `main` with the help text, exit code 1.

2. **Find the plugins folder.** `commands::plugin` (`cli/src/commands.rs`) first calls `studio::plugins_folder` (`cli/src/studio.rs`), for both actions:

   ```text
   plugins_folder():
       system = macOS / Windows / other, fixed when the binary was compiled
       macOS   -> $HOME/Documents/Roblox/Plugins            # HOME unset or empty: "HOME is not set"
       Windows -> %LOCALAPPDATA%\Roblox\Plugins             # unset or empty: "LOCALAPPDATA is not set"
       other   -> error "Roblox Studio does not run on this system"
   ```

   The folder is not checked for existence here. On a system other than macOS or Windows both actions fail with that message.

3. **Install.** `plugin::install(folder)` (`cli/src/plugin.rs`):

   ```text
   install(folder):
       create folder and its parents                       # error "<folder>: <io error>"
       write PACKED_PLUGIN to folder/TetherManagedPlugin.rbxm           # replaces an older file; error "<file>: <io error>"
       return folder/TetherManagedPlugin.rbxm
   ```

   `commands::plugin` prints `Installed the Studio plugin at <file>. Restart Studio to load it.`

4. **Uninstall.** `plugin::uninstall(folder)`:

   ```text
   uninstall(folder):
       delete folder/TetherManagedPlugin.rbxm
           ok        -> Some(file)      # prints "Removed <file>."
           not found -> None            # prints "The Studio plugin was not installed."
           other     -> error "<file>: <io error>"
   ```

   Only `TetherManagedPlugin.rbxm` is touched; the plugins folder stays, even if it is left empty.

`serve --open` uses the same folder and file name to warn when the plugin is missing ([`tether serve`](#tether-serve)).

### `tether serve`

`tether serve` keeps a [project](#project)'s files and every connected Studio [window](#window) in step until the process is stopped. One thread owns the [core](#core) and the [files view](#files-view); the file watcher and every [socket](#socket) only post [events](#event) to it. What it leaves behind: the files as last written, the [sourcemap](#sourcemap) file when `--sourcemap` is given, and the [cached place](#cached-place) when `--open` is given.

#### `tether serve`: in and out

| | |
| --- | --- |
| Arguments | `--project FILE`, `--mode MODE`, `--auth SIDE`, `--open`, `--sourcemap FILE`, `--yes`, `--until-stdin-closes` (see step 2) |
| Reads | The project file and every file it names, once at start-up. File-system events under the watched roots. HTTP requests and WebSocket messages on `127.0.0.1`, one port in 34900–34915. Standard input, only to ask the first-sync question. |
| Writes | Project files (queued writes and deletions), the sourcemap file, the cached place, messages to each window, lines on stdout and stderr. |
| Ends | Never on its own. Ctrl+C or a termination signal, or standard input closing under `--until-stdin-closes`, writes every queued file, prints `Stopped.` and exits with success. A failure during start-up prints `error: <problem>` on stderr and exits with `ExitCode::FAILURE`. |

Lines `serve` itself prints (the first-sync lines are in [First sync](#the-confirmation-in-the-terminal); loading warnings are in [Reading the project](#reading-the-project)):

| Stream | Text | When |
| --- | --- | --- |
| stdout | `Serving {name} on port {port} ({mode} sync). Press Ctrl+C to stop.` | The endpoint is listening. `{mode}` is `two-way`, `files` or `studio`. |
| stdout | `Studio already has {place} open, so it was left as it is.` | `--open`, and the cached place is held open. |
| stdout | `The Studio plugin is not installed. Run `tether plugin install`, then restart Studio.` | `--open`, and `TetherManagedPlugin.rbxm` is not in the [plugins folder](#plugins-folder). Serving goes on. |
| stdout | `Opened {place} in Studio.` | `--open` started Studio. |
| stdout | `Studio connected.` | A window became live. |
| stdout | `Studio disconnected.` | A live window's socket closed. |
| stderr | `warn: {note}` | A note from reading or writing files; also sent to every live window as a [notice](#notice). |
| stderr | `error: Studio: {problem}` | A window's message could not be handled; that window is dropped. |
| stderr | `warning: {problem}` | The sourcemap file could not be written. |

#### `tether serve`: walkthrough

1. **`main::main`** (`main.rs`) collects the words after the program name and calls `arguments::parse`. `Command::Serve(serve)` goes to `commands::serve::serve`. An `Err` from either prints `error: {problem}` on stderr and returns `ExitCode::FAILURE`; a parse error has the whole help text appended.

2. **`arguments::parse`** (`arguments.rs`) reads the options in any order. A repeated option keeps its last value.

   <details>
   <summary><code>parse(["serve", rest...]):</code></summary>

   ```text
   parse(["serve", rest...]):
       allowed = --project --mode --auth --open --sourcemap --yes
       for option in rest:
           if option not in allowed: fail "`{option}` is not an option of `tether serve`"
           --project, --mode, --auth, --sourcemap take the next word; none left: fail "`{option}` needs a value"
           --open, --yes are flags
       project   = given or "default.project.json"        # Project::load turns a folder into FOLDER/default.project.json
       mode      = none | "two-way" -> Mode::TwoWay
                   "files"          -> Mode::Files
                   "studio"         -> Mode::Studio
                   other            -> fail "`--mode {other}` is not a mode; use two-way, files or studio"
       authority = none | "studio"  -> Authority::Studio
                   "files"          -> Authority::Files
                   other            -> fail "`--auth {other}` is not a side; use studio or files"
       return Serve { project, mode, authority, open, sourcemap, yes }
   ```

   </details>

   `authority` is the [authority](#authority) the core is built with. `mode` and `authority` both decide the first sync; see [First sync](#which-side-wins).

3. **`commands::serve::serve`** (`commands/serve.rs`) starts everything in this order. The watcher starts before `--open` builds the place, and its events wait in the channel until the loop runs, so a save made after the build is journaled after `Built.revision` and reaches the window that claims the place. The endpoint starts after Studio is launched; the plugin sweeps for servers every three seconds, so it finds the port once it listens.

   <details>
   <summary><code>serve(arguments):</code></summary>

   ```text
   serve(arguments):
       project = loaded(arguments.project)                    # Reading the project; prints the project's warnings
       if not project.is_a_place():                           # the tree's $className is not "DataModel"
           fail "`tether serve` needs a project whose tree is a place (`\"$className\": \"DataModel\"`)"
       { core, files } = read(project, arguments.authority)   # Reading the project
       warn_of_what_was_lost(project, files)                  # Reading the project

       (report, inbox) = channel of Happened
       on Ctrl+C or a termination signal: report.send(Happened::Stop)    # the ctrlc crate
       if arguments.until_stdin_closes:
           thread: read standard input to its end; report.send(Happened::Stop)
       _watch = if mode == Studio: none
                else watch::start(files.watched(), paths -> report.send(Happened::Files(paths)))
       built  = if arguments.open: opened(project, core)      # step 4; may be none
       endpoint = endpoint::start(
           Identity { project: project.name, key: project.key(), launch: built?.key },
           event -> report.send(Happened::Studio(event)))      # step 5
       print "Serving {name} on port {endpoint.port} ({mode.name()} sync). Press Ctrl+C to stop."

       session = Session { project, core, files, clients: {}, built, mode,
                           agrees_to_everything: arguments.yes,
                           sourcemap: arguments.sourcemap.map(Kept::at) }
       session.keep_the_sourcemap()                           # writes it once before any event
       loop                                                   # step 6
   ```

   </details>

   `files.watched()` is the project file, every `.luaurc` that was read, and the path of every [source](#source) whose [form](#form) is not `Project`, reduced by `watch::covering` to the paths no other listed path contains. Directories are watched recursively. The roots are fixed here; `files_changed` never adds one. `watch::start` gathers raw events (ignoring access events) into batches: a batch closes after 30 ms without a new path or 250 ms after its first path, and is sorted and de-duplicated before it is posted. Any error from `watch::start` ends start-up.

4. **`commands::serve::opened`** builds the place with a [launch key](#launch-key) and opens it in Studio, so that the window it opens connects by itself and can skip the upload ([binding by shape](#binding-by-shape)).

   <details>
   <summary><code>opened(project, core):</code></summary>

   ```text
   opened(project, core):
       place = studio::cached_place(project.key(), project.name)
       if studio::holds_open(place):
           print "Studio already has {place} open, so it was left as it is."
           return none                                     # no launch key: the window there reconnects by project key
       key = "{process id as hex}-{nanoseconds since the Unix epoch as hex}"
       written(place, place::built_to_launch(core.tree, key))   # creates the folder; an existing file is replaced
       if not exists(studio::plugins_folder() / "TetherManagedPlugin.rbxm"):
           print "The Studio plugin is not installed. Run `tether plugin install`, then restart Studio."
       studio::open(place)
       print "Opened {place} in Studio."
       return Built { key, revision: core.journal.revision(), claimed: false }
   ```

   </details>

   - **Where the place goes.** `studio::cached_place` is `{cache}/{project key as 16 lower-case hex digits}/{stem of the project name}.rbxl`, where `{cache}` is `$HOME/Library/Caches/tether` on macOS, `%LOCALAPPDATA%\tether\cache` on Windows, and `$XDG_CACHE_HOME/tether` (else `$HOME/.cache/tether`) elsewhere. The [project key](#project-key) keeps two projects with the same name apart. The [stem](#stem) is `files::names::stem`, which replaces characters an operating system refuses.
   - **When opening is skipped.** `studio::holds_open` reads the [lock file](#lock-file) `{place}.lock` beside the place. It holds the place open when the file exists, its first run of decimal digits is a non-zero number, and a process with that number is running (`ps -p {pid}` succeeds; on Windows, `tasklist /NH /FO CSV /FI "PID eq {pid}"` lists `"{pid}"`). Rewriting a place Studio has open would fight Studio's own copy, so `opened` returns without a [built](#built) place.
   - **The launch key.** `place::built_to_launch` (`place.rs`) clones the [tree](#tree) root's children into a new `DataModel`, finds the first `ServerStorage` among them or adds one, and sets the attribute `TetherLaunch` to the key in its `Attributes`, keeping any attributes already there. It writes the result compressed. The tree itself never holds the attribute. The plugin reads it back in `Session.start` ([First sync](#first-sync-walkthrough), step 1).
   - **How Studio is found and started.** `studio::open` looks for Studio at `/Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio` on macOS (`Roblox Studio is not at …` if it is not a file) and, on Windows, at `RobloxStudioBeta.exe` in the most recently modified folder under `%LOCALAPPDATA%\Roblox\Versions` that holds one (`Roblox Studio is in no folder under {versions}`). Elsewhere it fails with `Roblox Studio does not run on this system`; on such a system `studio::plugins_folder` has already failed with the same text. It spawns `{studio} --task EditFile --localPlaceFile {place}` with standard input, output and error closed, and does not wait for it.
   - `Built.revision` is the [revision](#revision) the place was built from; the window that claims the key is later sent every [journal entry](#journal-entry) after it. Any error in `opened` ends start-up, possibly after the place was written.

5. **`server::endpoint::start`** (`server/endpoint.rs`) binds a port and starts the thread that accepts connections. See [The endpoint](#the-endpoint).

6. **The loop** in `serve` waits for the next event or for the next file write to fall due, whichever comes first, and then always runs the two upkeep steps.

   ```text
   loop:
       wait = session.files.next_write() - now, or IDLE (3600 s) when nothing is queued
       match inbox.recv_timeout(wait):
           Happened::Files(paths)  -> session.files_changed(paths)
           Happened::Studio(event) -> session.studio(event)
           Happened::Stop          -> session.write_what_is_waiting()     # due or not
                                      session.keep_the_sourcemap(); print "Stopped."; return
           timeout                 -> nothing
           disconnected            -> fail "tether stopped listening"
       session.write_what_is_due()
       session.keep_the_sourcemap()
   ```

   Every event is handled to the end before the next is taken, so nothing else in `serve` touches the tree concurrently. The one place the loop blocks on something other than the channel is the first-sync question in the terminal ([First sync](#the-confirmation-in-the-terminal)): while it waits for an answer, no file event, window message or write is handled.

#### The endpoint

The endpoint is the HTTP server the plugin finds and talks to. It answers only on the loopback address and only to requests that cannot have come from a web page.

##### Choosing a port

```text
start(identity, report):
    preferred = identity.key % 16
    for offset in 0..16:
        port = 34900 + (preferred + offset) % 16
        if TcpListener::bind(127.0.0.1:port) succeeds: use it
    none free: fail "every port from 34900 to 34915 is taken; is tether already serving 16 projects?"
```

Starting from the project key's slot means a project usually gets the same port on every run, and two projects usually get different ones. The plugin does not rely on either: it sweeps all sixteen.

##### Threads

| Thread | Started by | Does |
| --- | --- | --- |
| Accept | `endpoint::start` | Numbers every accepted TCP connection 1, 2, 3, … (a `u32`) and spawns a connection thread for it. Accept errors are skipped. `/hello` requests use numbers too, so the [client](#client) numbers of windows are not consecutive. |
| Connection (reader) | the accept thread | `endpoint::answer`: reads the request head, answers it, and for `/socket` becomes the reader of that socket. |
| Writer | `endpoint::converse` | Writes each message from the socket's [outbox](#outbox) as one WebSocket message; ends when the outbox closes or a write fails, then shuts the TCP stream down both ways. |

##### Answering a request

```text
answer(stream, port, hello, client, report):
    stream.read_timeout = 5 s                               # HEAD_MUST_ARRIVE_WITHIN
    request = head(stream)                                  # reads at most 16 KiB (LONGEST_REQUEST_HEAD)
    none -> 400 "not a request"
    if not is_from_this_machine(request, port) -> 403 "tether answers only its own plugin"
    match (method, path):
        ("GET", "/hello")  -> 200 application/json, the hello text
        ("GET", "/socket") -> no Sec-WebSocket-Key: 400 "not a socket request"
                              else: 101 Switching Protocols, read timeout off, converse(stream, client, report)
        anything else      -> 404 "nothing here"
```

- `head` takes the request line `METHOD PATH HTTP/…` (the query string is cut off the path) and, from the header lines, only `Host`, `Origin` and `Sec-WebSocket-Key` (names compared case-insensitively). A line without `:`, a missing request line, end of stream before the blank line, or a timeout gives no request.
- `is_from_this_machine` requires `Host` to equal `127.0.0.1:{port}` or `localhost:{port}` (case-insensitively) and no `Origin` header at all. A browser adds `Origin` to a page's requests, and a page that rebinds its own domain to `127.0.0.1` still sends its own name as `Host`; either way the request is refused.
- Every non-upgrade answer carries `Content-Type`, `Content-Length` and `Connection: close`, and the stream is dropped after it.
- The upgrade checks only the method, the path and the presence of `Sec-WebSocket-Key`. `Sec-WebSocket-Accept` is `socket::accept_key(key)`: base64 of SHA-1 of the key followed by `258EAFA5-E914-47DA-95CA-C5AB0DC85B11`.

##### What `/hello` answers

The [hello](#hello) text is built once in `endpoint::start` and is the same for every request:

```text
{ "tether": "<crate version>", "protocol": 2, "project": "<project name>",
  "key": "<project key, 16 lower-case hex digits>", "launch": "<launch key>" or null }
```

The plugin uses it to list servers and to decide whether to connect by itself ([First sync](#first-sync-walkthrough), step 2).

##### The socket

```text
converse(stream, client, report):
    (outbox, outgoing) = channel of byte strings
    spawn writer: for message in outgoing: socket::write_message(message) or stop
                  shutdown the stream
    report(Event::Opened { client, outbox })
    while socket::read_message(stream) gives Some(bytes):
        report(Event::Message { client, bytes })
    report(Event::Closed { client })
```

`socket::read_message` (`server/socket.rs`) joins WebSocket frames into one message: text, binary and continuation frames all append their payload (text is taken as raw bytes), and the message ends at a frame with the final bit. A ping is answered with a pong carrying the same payload. A close frame is answered with an empty close frame and ends the messages. Other opcodes are ignored. Masked frames are unmasked; unmasked frames are accepted too. A frame or message longer than 256 MiB (`LARGEST_MESSAGE`), a stream that ends inside a frame, or any read error ends the reader with an error, which `converse` treats like a close. `socket::write_message` always sends one unmasked binary frame with the final bit set, with a 7-bit, 16-bit or 64-bit length as the size needs.

Each message in either direction is one [frame](#frame) of the wire format (`wire.rs`): a 4-byte little-endian length, that many bytes of JSON [header](#header), then the [payload](#payload) bytes.

A socket closes from the CLI's side when its `Client` is dropped from `Session.clients`: dropping the client drops the outbox's only sender, the writer drains what was already queued, then shuts the stream down, and the reader's next read fails, which posts `Event::Closed`. Removing a client is therefore enough to disconnect its window, after any [notice](#notice) sent just before.

#### The session

The [session](#session), `Session` (`commands/serve.rs`), is everything the loop owns between events.

| Field | Meaning |
| --- | --- |
| `project` | The loaded project. |
| `core` | The tree, the [journal](#journal) and the authority. |
| `files` | The files view: what each file holds, the write [queue](#queue). |
| `clients` | One `Client` per open socket, keyed by its connection number. See [First sync](#state-when-live) for what a client holds. |
| `built` | The place `--open` built: its launch key, the revision it was built from, and whether a window has claimed it. `None` without `--open` or when opening was skipped. |
| `mode` | `--mode`. |
| `agrees_to_everything` | `--yes`. |
| `sourcemap` | `Kept { path, listed, map, is_stale }` when `--sourcemap` was given. |

##### Events and where they are handled

| Event | Handled in | What happens here | Continues in |
| --- | --- | --- | --- |
| `Happened::Files(paths)` | `Session::files_changed` | See [Files changed](#files-changed). | [Files to Studio](#tether-serve-a-saved-file-reaches-studio) |
| `Event::Opened { client, outbox }` | `Session::studio` | `clients.insert(client, Client::new(client, outbox))`; the client starts in [state](#state) `Greeting`. | [First sync](#tether-serve-the-first-sync) |
| `Event::Message { client, bytes }` | `Session::heard` | See [A message from a window](#a-message-from-a-window). | by message type, below |
| `Event::Closed { client }` | `Session::studio` | See [A window leaving](#a-window-leaving). | |
| timeout | the loop | Nothing beyond the two upkeep steps. | |
| channel disconnected | the loop | `serve` returns `Err("tether stopped listening")`. | |

##### Files changed

```text
files_changed(paths):
    changes = files.changed(paths, core.tree, core.journal.revision())
    for note in changes.notes: say("warn", note)
    for change in changes.changes:
        accepted = core.accept(Origin::Files, change.base, change.patch, change.fragment)
        files.settled(core.tree, change.arriving, accepted.applied, core.journal.revision())
        files.restore(core.tree, accepted.rejected, now)     # queues the losing files to be written back
        forward(accepted.applied)
```

How a saved file becomes a [change](#change), and how the [patch](#patch) reaches each window, is [Files to Studio](#tether-serve-a-saved-file-reaches-studio). `Core::accept` and what it rejects is [Accepting a patch](#accepting-a-patch). A change to the project file itself is not read; it gives the note `the project file changed; restart tether to use it`.

##### A message from a window

<details>
<summary><code>heard(number, bytes):</code></summary>

```text
heard(number, bytes):
    another_is_live = some other client is live
    client = clients[number], or return                    # a client already dropped
    was_live = client.is_live()
    setting = Setting { project: project.name, mode, authority: core.authority,
                        built: built (mutable), another_is_live }
    proposal = client.received(bytes, core.tree, core.journal, setting)
    on Err(problem):
        eprint "error: Studio: {problem}"
        client.notice("error", problem)
        clients.remove(number)                              # closes the socket after the notice
        return
    if proposal:
        fitted = files.fitted(core.tree, proposal.patch)
        if proposal.receipt is First and not agrees_to_everything
                and not commands::agrees_to(files.at_stake(tree, proposal.patch), ...):
            clients.remove(number).notice("error",
                "The first sync was declined in the terminal, so nothing was changed.")
            return
        accepted = core.accept(client.origin(), proposal.base, proposal.patch, proposal.fragment)
        client.settled(proposal.receipt, core.tree, accepted.rejected + fitted.rejected, core.journal.revision())
        for note in fitted.notes: client.notice("warn", note)
        files.reflect(core.tree, accepted.applied, now)     # queues file writes
        forward(accepted.applied)
    if client is now live and was_live is false: print "Studio connected."
```

</details>

`Client::received` (`server/client.rs`) decodes the frame and dispatches on the header's `type`. It returns a [proposal](#proposal) when Studio's place should change the tree, `None` when the message needed only a reply, or an error that drops the window.

| Message from the plugin | Accepted in state | Handled by | Owned by |
| --- | --- | --- | --- |
| `hello` | any | `Client::received` | [First sync](#tether-serve-the-first-sync) |
| `tree` | `Walking`; any other state is the error `the plugin sent a tree nobody asked for` | `Client::walked` | [First sync](#tether-serve-the-first-sync) |
| `fetched` | `Fetching`; any other state is the error `the plugin sent instances nobody asked for` | `Client::fetched` | [First sync](#tether-serve-the-first-sync) |
| `change` | `Live` or `Resuming`, and the mode is not `files`; otherwise dropped without a reply | `change::proposal` | [Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files) |
| `ready` | `Resuming`; any other state is the error `the plugin said it was ready without resuming` | `Client::received` | [A window resuming](#a-window-resuming) |
| `applied` | any | ignored | [Files to Studio](#tether-serve-a-saved-file-reaches-studio) |

A header that does not decode, or names no known type, is an error and drops the window. The [receipt](#receipt) decides what `Client::settled` replies: `Receipt::First` is the first sync ([First sync](#which-side-wins)), `Receipt::Live` a live change ([Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files)). `files.fitted` and `files.reflect` are owned by those two files as well. Every change put back is said to the window that sent the proposal and printed in the terminal as `warn: <note>`: the notes `fitted` returns, then one per step `Core::accept` rejected (`unkept`; a step on an instance that is gone says nothing).

##### Forwarding

```text
forward(applied):
    if applied is empty: return
    entry = core.journal.latest()                           # the entry just recorded for applied
    for client in clients: client.entry(entry, core.tree)   # sends a patch to each live client but the entry's origin
    if applied changes the map: sourcemap.is_stale = true
```

`applied` changes the map when it adds a subtree, removes, moves or renames an instance, and, with `Listed::Scripts`, only when the added subtree holds a script (`sourcemap::holds_a_script`) or the removed, moved or renamed instance is one the last map listed. An instance the map leaves out holds no script, so changing it cannot change the map.

The [origin](#origin) check in `Client::entry` keeps a window from being sent its own edit back. What the patch holds is [Files to Studio](#tether-serve-a-saved-file-reaches-studio).

##### Scheduling the next file write

File writes are delayed so that a burst of edits from Studio becomes one write of the final state. `Files::next_write` (`files/write.rs`) is the earlier of the last queued edit plus 1 s (`QUIET_FOR`) and the first queued edit plus 5 s (`LONGEST_WAIT`), or nothing when the queue is empty. The loop sleeps until that moment, so no timer thread is needed.

```text
write_what_is_due():
    due = files.next_write()
    if due is none or due > now: return
    written = files.write(core.tree, core.journal.revision())
    for note in written.notes: say("warn", note)
    if a written, deleted or respelled path is in the map: sourcemap.is_stale = true
```

What `Files::write` does is [Writing files](#writing-files).

##### Keeping the sourcemap

```text
keep_the_sourcemap():
    kept = sourcemap, or return                             # no --sourcemap
    if not kept.is_stale: return
    kept.is_stale = false
    map = sourcemap::written(core.tree, project.folder, id -> files.paths(id), kept.listed)
    if map.text == kept.map.text: kept.map = map; return
    written(kept.path, map.text)                            # creates the parent folder
        ok    -> kept.map = map
        error -> eprint "warning: {problem}"                # kept.map stays old
```

`Kept::at` starts stale with empty text, so the file is written before the first event. It goes stale only when what it lists can have changed: see `forward` above, and a written, deleted or respelled path that the map lists or that holds an instance the map lists (`Files::held_at`); with `--include-non-scripts`, any such path. A property change alone does not regenerate it. A failed write is not retried until the next time it goes stale. The format is [`tether sourcemap`](#tether-sourcemap). `tether sourcemap --watch` reuses `Session` with no clients, `Mode::Files` and a kept sourcemap (`commands::serve::keep_a_sourcemap`); it is [`tether sourcemap`](#tether-sourcemap) as well.

##### Saying something

`Session::say(level, text)` prints `{level}: {text}` on stderr and sends the same text as a notice to every live window. It carries the notes from `files.changed` and `files.write`.

#### Modes

The [mode](#mode) turns off one direction, on the side where that direction starts.

| | `two-way` | `files` | `studio` |
| --- | --- | --- | --- |
| File watcher (CLI, `serve`) | on | on | not started |
| `change` messages (CLI, `Client::received`) | accepted when live | dropped | accepted when live |
| Capture of Studio edits (plugin, `handlers.welcome` and `handlers.bind`) | armed | not armed | armed |
| First sync | decided by built place, other live windows and `--auth` | files win | Studio wins |

The plugin learns the mode from `welcome.mode`. In `files` mode the CLI also drops any `change` that arrives. The first-sync rule is in [First sync](#which-side-wins).

#### Several windows

Any number of Studio windows can connect; each socket is one `Client`, keyed by its connection number, and each has its own [origin](#origin), `Origin::Client(number)`. What a window does affects the others in four places:

1. A first sync in `two-way` mode lets files win when another window is already live, so a second window never overwrites what the first one made ([First sync](#which-side-wins)). In `studio` mode it does not: a second window's place wins and is forwarded to the first.
2. Every accepted patch, whatever its origin, is forwarded to every live window except the one it came from.
3. `say` sends file notes to every live window.
4. The launch key is claimed by the first window whose `hello` carries it (`Built.claimed`); any later window with the same key gets a full upload.

`Studio connected.` and `Studio disconnected.` are printed once per window.

#### A window leaving

```text
studio(Event::Closed { client }):
    removed = clients.remove(client)
    if removed was live: print "Studio disconnected."
    resumable.keep(removed)          # only when it had joined: state Live or Resuming
```

Nothing else is undone: the tree keeps what the window's changes made, queued writes stay queued, a claimed launch key stays claimed, and nothing is sent to other windows. A window that closes during its first sync prints nothing and is not kept. A window the CLI dropped itself (an error, or a declined first sync) has already been removed, so its later `Closed` event finds nothing.

`Resumable` (server/resume.rs) keeps, for each window that had joined, its number and the frames that answered its latest change (`Answered`), keyed by its session: `<serving>.<number>`, where `serving` names this `serve` by process id and start time. Nothing is dropped from it but what a window resumes.

On the plugin's side, a socket that closes after the window joined is held (`Session.hold`): capture is paused (`Capture.pause`: changes keep collecting, nothing is sent, and a change sent without an answer stays in flight), and the [binding](#binding), anchors, `refs`, the session and the [revision](#revision) are kept. A socket that closes during a join, an error, Disconnect and an undone join clear everything (`Session.forget`). Either way the plugin reconnects by itself the next time it finds a server with the same project key, unless the window was told of an error or the user pressed Disconnect ([First sync](#first-sync-walkthrough), step 2).

#### A window resuming

A held window that reconnects to a server with the same key sends its session in `hello`, and when this `serve` kept that session and the [journal](#journal) still reaches back to the window's revision, nothing is walked or uploaded:

```text
plugin hello { ..., resume: { session, revision, awaiting } }  # awaiting: the seq of the change in flight

Client::received(hello with resume):
    dropped = resumable.dropped.remove(session), else a first sync
    journal.since(revision) must be some, else a first sync
    number = dropped.number                     # the window keeps its origin
    state  = Resuming { since: revision }
    send welcome { ..., resumed: { resend: awaiting is some and is not dropped.answered.seq } }
    if awaiting == dropped.answered.seq: send dropped.answered.frames again   # the answer the socket lost

plugin handlers.welcome(resumed):
    Capture.resume(resend, allSettled):
        if resend: send the change in flight again          # tether never received it
        live = true                                         # the flush loop sends what collected
        allSettled, once a flush finds nothing to send and nothing is awaited: send ready

Client::received(ready) in Resuming { since }:
    for entry in journal.since(since) not made by this window: forward it as a patch
    joined()                                    # state Live; send joined
```

Studio's changes go first so that a conflict with the files is settled by the [authority](#authority), with the window's old revision as the [base](#base), exactly as for a live change; forwarding the files' entries first would overwrite in Studio what the window changed before capture sent it. A forwarded entry carries the tree's current values, so an entry Studio's change overrode sends what Studio set.

Measured on AnimeExpeditions, a held window resumed in 0.1 to 0.5 s where a first sync takes about 9.5 s; a Folder added and a script edited in Studio while it was away reached the files, and a file edited meanwhile reached Studio.

A restarted `serve` has a new `serving`, so its windows find no session and join from the start. A window whose new socket says `hello` before the CLI has handled its old socket's `Closed` finds no session either and joins from the start.

#### How the command ends

- `serve` has no successful return. The loop ends only if the channel disconnects, which needs every sender dropped; the endpoint's accept thread holds one for as long as the process lives.
- The code installs no Ctrl+C handler, so the operating system's default ends the process. Writes still in the queue (not yet due) are not written, the sockets are not closed with a close frame, and the cached place is left where it is.
- Every error before the loop (loading or reading the project, the watcher, `--open`, no free port) returns `Err`, and `main` prints `error: {problem}` and exits with failure.

### `tether serve`: the first sync

The first sync takes one Studio [window](#window) from finding a `tether serve` to being live: both sides agree on which Studio [instance](#instance) is which [id](#id) of the [tree](#tree), and Studio's place and the files hold the same thing. One side wins where they differ. Afterwards every bound instance in Studio carries its id in the plugin's [binding](#binding), and the window receives and sends [patches](#patch) ([Files to Studio](#tether-serve-a-saved-file-reaches-studio), [Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files)).

#### First sync: in and out

| | |
| --- | --- |
| Starts | The plugin's [sweep](#sweep) finds the server and connects by itself, or the user presses Connect. |
| Reads | Studio: the children of every [wire anchor](#wire-anchor) and their descendants. CLI: the tree, the [journal](#journal), the [mode](#mode), the [authority](#authority), the [built](#built) place, whether another window is live, and the terminal's answer when asked. |
| Writes | Files win: Studio instances are destroyed, added and updated; the tree is not changed. Studio wins: the tree changes, file writes and deletions are [queued](#queue), other live windows are sent the change, and Studio is sent only what the [files view](#files-view) or the [core](#core) rejected and the anchors' own properties. |
| Ends | The CLI's [client](#client) is in [state](#state) `Live`, the terminal shows `Studio connected.`, and the plugin's status is `live`. Or the window is dropped with an error [notice](#notice) (see [Failure paths](#failure-paths)). |

##### The messages, in the order they cross

| # | Direction | Message | Carries |
| --- | --- | --- | --- |
| 1 | plugin → CLI | `GET /hello` (HTTP, all 16 ports) | nothing; the answer carries `tether`, `protocol`, `project`, `key`, `launch` |
| 2 | plugin → CLI | `GET /socket` upgrade | `Sec-WebSocket-Key` |
| 3 | plugin → CLI | [`hello`](#hello) | `protocol`, `launch`, `place`, and `resume` from a held window |
| 4 | CLI → plugin | [`welcome`](#welcome) | `protocol`, `project`, `session`, `mode`, `refs`, `ignored`, and `resumed` when the window resumes ([A window resuming](#a-window-resuming)) |
| 5 | CLI → plugin | [`pull`](#pull) | `anchors` |
| 6 | plugin → CLI | `tree` | `anchors` (id, found, roots with name, class, [shape](#shape)) |
| 7 | CLI → plugin | [`fetch`](#fetch) (only when the walk does not bind whole) | `wanted`: [spans](#span) of the plugin's walks |
| 8 | plugin → CLI | `fetched` | `refs`: [outward references](#outward-reference); `across`: references between sent instances no segment carried; `segments`, `pieces`: how the payload was cut; [payload](#payload): the instances in the spans |
| 9 | CLI → plugin | [`bind`](#bind) | `revision`, `anchors` (id, roots as [runs](#runs)) |
| 10 | CLI → plugin | `patch` (zero or more) | see [Files to Studio](#tether-serve-a-saved-file-reaches-studio) |
| 11 | CLI → plugin | `notice` (zero or more) | `level`, `text` |
| 12 | CLI → plugin | [`joined`](#joined) | nothing: the join is over |
| 13 | plugin → CLI | `applied`, one per `patch` | `revision`; the CLI ignores it |

Messages 3 to 13 are each one wire [frame](#frame): a JSON [header](#header) whose `type` names the message, then the payload.

#### First sync: walkthrough

1. **`init.server.luau`, `Session.start`** (`plugin/Session.luau`). The plugin runs only when `RunService:IsEdit()` is true, so a play test does not connect. `Session.start` reads the attribute `TetherLaunch` on `ServerStorage` into `launchKey` (empty when absent or not a string), then removes the attribute, so that no join sees it as an attribute of the place that differs from the files; a place `serve --open` built carries one ([`tether serve`](#tether-serve-walkthrough), step 4). It mounts the widget, which is shown a `View` (`status`, `project`, `mode`, `bound`, `servers`, `notices`) and may call two `Actions`: `connect(port)` and `disconnect()`. Then it starts two loops: every 3 s (`SECONDS_BETWEEN_SWEEPS`), `look()` when there is no connection; every 0.5 s, the bound count is refreshed in the view while live.

2. **`Session.look`, `Bridge.sweep`** (`plugin/Bridge.luau`). The sweep asks every port at once for the `/hello` answer, so the plugin needs no setting for which port a project uses.

   <details>
   <summary><code>sweep():</code></summary>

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

   </details>

   The plugin connects by itself to the first server, by port, that meets either rule:
   1. The place was built by `serve --open` and this server announced the same [launch key](#launch-key). After any automatic connection the launch key is spent, and a plugin loaded again finds none.
   2. This server has the [project key](#project-key) of the server the plugin last connected to, and that connection did not end by an error notice, a handler failure or Disconnect (each sets `reconnectTo = nil`). This is how a window reconnects after `serve` is restarted.

   Otherwise the servers are only listed. `Actions.connect(port)` sweeps again and connects to the server on that port, or notes `No Tether server answers on port {port} any more`.

3. **`Session.connect`, `Bridge.connect`.** `connect` first calls `leave()`, which closes any current connection and bumps `generation`; every callback of the new connection checks it still has the current [generation](#generation), so a late message from an old [socket](#socket) is ignored. It sets `reconnectTo = server.key`, status `connecting`, and opens a WebSocket to `ws://127.0.0.1:{port}/socket` with `HttpService:CreateWebStreamClient`. On the CLI, the upgrade posts `Event::Opened`, and `Session::studio` adds a `Client` in state `Greeting` ([`tether serve`](#the-endpoint)).

4. **`hello`.** When the socket opens, the plugin sends `{ type: "hello", protocol: 2, launch: launchKey, place: game.Name }`. `launch` is sent even when empty or spent. The CLI reads `place` but does nothing with it.

   Incoming messages are queued in `inbox` and handled one at a time, in order. A handler that throws, or a message that cannot be decoded, notes `Tether stopped at "{type}": {problem}` (or `Tether stopped at a message it could not read: {problem}`) as an error, clears `reconnectTo` and leaves. A message whose `type` has no handler is ignored.

5. **`Client::received`, `hello`** (`cli/src/server/client.rs`).

   ```text
   on hello { protocol, launch }:
       if protocol != wire::PROTOCOL (7):
           fail "the plugin speaks protocol {protocol} and this tether speaks 7; run `tether plugin install`, then restart Studio"
       if resume names a session resumable kept: resume it ([A window resuming](#a-window-resuming)); return
       send welcome { protocol: 7, project: setting.project, session: resumable.session(self.number),
                      mode: setting.mode.name(), refs: reflection::classes_with_references(),
                      ignored: reflection::changes_to_ignore() }
       built_at = if launch == setting.built.key and not setting.built.claimed:
                      setting.built.claimed = true
                      setting.built.revision
                  else none
       pull(tree)
   ```

   - `welcome` carries the project name for the window's header, the session, which names this `serve` and the client's connection number, the mode's name, and `refs`: every class in the reflection database that has a reference property scripts can read, mapped to those property names (`Parent` excluded); and `ignored` (`reflection::changes_to_ignore`): each class mapped to the properties it declares whose changes capture skips, those Studio never saves (`DoesNotSerialize`) and only the engine can set ([quirk](quirks.md#studio-changes-some-properties-on-its-own-after-a-load)). The plugin does not check `welcome.protocol`; the check is the CLI's alone.
   - The launch key is claimed at most once per `serve`, by the first window whose `hello` carries it. That window is the place `--open` just built from the tree, so what matches the tree's [shape](#shape) is bound without being read ([Binding by shape](#binding-by-shape)).
   - `hello` is not tied to a state: a second `hello` on the same socket starts the first sync again.

6. **Plugin, `handlers.welcome`.** Keeps `refs` for [`fetch`](#fetch), hands `ignored` to `Ignored.learn`, shows the project and mode, sets status `syncing`, and, unless the mode is `files`, arms [capture](#capture) with `refs`, `send` and the plugin's current [revision](#revision). Armed capture records edits from now on but sends nothing until `bind` ([Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files)).

7. **`Client::pull`, `join::anchors`.** The pull tells the plugin which parts of the place to walk. Only instances [fixed in place](#fixed-in-place) can be found by a path that means the same in every place, so each of them becomes a wire anchor and the plugin walks the anchor's other children.

   <details>
   <summary><code>anchors(tree):</code></summary>

   ```text
   anchors(tree):
       waiting = [(root, path [])] if the root is fixed in place, else []
       while (id, path) = waiting.pop():                        # depth first, in child order
           names = []; terrain = false
           for child in tree.children(id):
               if child is fixed in place: waiting.push((child, path + [{ name, class }]))
               else: names.push(child.name); terrain |= child.class == "Terrain"
           anchors.push(Anchor { id, path, open: tree.is_open(id), names, terrain })

   pull(tree):
       asked = [anchor.id for anchor in anchors(tree)]
       state = Walking
       send pull { anchors }
   ```

   </details>

   A class is fixed in place when the reflection database tags it a service, or it is `DataModel`, `StarterPlayerScripts` or `StarterCharacterScripts`. The root `DataModel` is the anchor with the empty path; each service in the tree is an anchor whose path is one step. `names` lists the anchor's [loose children](#loose-child). `open` is whether the anchor is an [open node](#open-node). `terrain` is whether one of them is a `Terrain`, which is the only way a terrain is walked ([Syncing the terrain](#syncing-the-terrain)); a `Workspace` read from a folder always has one.

8. **Plugin, `handlers.pull`, `Upload.pull`** (`plugin/Upload.luau`, `Walk.luau`, `NeverSynced.luau`).

   <details>
   <summary><code>pull(asked):</code></summary>

   ```text
   pull(asked):
       for anchor in asked.anchors:
           instance = resolved(anchor.path)
           if instance:
               binding.bind(anchor.id, instance)                  # anchors are bound now, before bind
               for child in instance:GetChildren():
                   isSyncedTerrain = anchor.terrain and child:IsA("Terrain")
                   leftOut = (neverSynced.is(child) and not isSyncedTerrain)
                             or neverSynced.isService(child)
                             or (anchor.open and child.Name not in anchor.names)
                   if not leftOut:
                       below = walk.of(child, neverSynced.is)
                       listed += { name: child.Name, class: child.ClassName, shape: below.shape }
                       walks[anchor.id] += [below.instances]
           anchors_out += { id: anchor.id, found: instance != nil, roots: listed }
       send tree { anchors: anchors_out }
   ```

   </details>

   - `resolved(path)` starts at `game`. Directly under `game` a step is `game:GetService(class)`, falling back to `game:FindFirstChild(name)` if that call fails; below that it is `FindFirstChildOfClass(class)`, else `FindFirstChild(name)`. Any step that finds nothing gives `found: false`.
   - [Never synced](#never-synced): an instance whose `Archivable` is false, whose class is `Terrain`, `StarterPlayerScripts`, `StarterCharacterScripts` or `TouchTransmitter`, or that is `workspace.CurrentCamera`. A never-synced instance is left out with everything below it, except the terrain of an anchor whose `terrain` is true. A service is never walked as a child; the services the tree holds are anchors of their own.
   - Under an open anchor, a child the tree does not name is not walked, sent or touched at all.
   - `Walk.of` lists the root and its kept descendants depth first, parent before children, in `GetChildren` order. The shape is, in that same order, the number of kept children of each instance. The plugin keeps each walk's instance list in `walks`, keyed by anchor id; `bind` will address instances by their position in it.
   - The walk calls the [scheduler](#scheduler)'s `breathe` after each instance, so on a large place it spreads across frames instead of running past Studio's script timeout. An edit that changes the place's structure while the walk yields makes the walk disagree with the payload; the CLI then refuses the upload with `Studio serialized …` (step 10) and the plugin disconnects, so it is never bound to the wrong instances.

9. **CLI, a `tree` while `Walking`: `Client::walked`.** Matches the walk with the tree, and binds it when nothing differs; otherwise asks for the parts that do.

   ```text
   walked(anchors, tree, journal):
       fail "the plugin sent a part of the place nobody asked for" if an anchor id is not in asked
       for anchor not found: notice("warn", "{path} is not in this place, so it is not synced")
       caught_up = journal.since(built_at) if built_at, else none
       matching = shape::matched(tree, asked, anchors) if caught_up, else shape::unmatched(asked, anchors)
       if matching.differing is empty:
           send bind { revision: journal.revision(), anchors: bound(placed(matching), tree, LEAVE_ALONE) }
           for entry in caught_up: forward(entry)   # one patch per entry, at its own revision
           joined()                                # state = Live; send joined
           return
       if caught_up holds entries: matching = shape::unmatched(asked, anchors)
       send fetch { wanted: [{ anchor, root, from, to } for each span of each differing] }
       state = Fetching { matching, uploaded: anchors, revision: journal.revision() }
   ```

   A place tether did not build, or one whose build is older than the journal holds, is left [unmatched](#binding-by-shape): every root of every found anchor is wanted, which is the whole place. So is a built place the files changed since, when its shape differs anywhere: the entries since the build would then also touch what Studio sends.

10. **Plugin, `handlers.fetch`, `Upload.fetch`.** Serializes the instances at the wanted places of its walks. `Segments.pack` (plugin/Segments.luau) cuts and groups them into segments, `Upload` lists the references the segments do not carry, and `Segments.serialize` makes one call per segment.

    ```text
    fetch(asked, walks, refs):
        sent = [walks[wanted.anchor][wanted.root][from .. to) for wanted in asked.wanted]   # in order
        roots = [instance in sent whose parent is not in sent]
        whole = every sent instance a sent JointInstance or Constraint refers to
        pieces = cut(roots, whole)     # a root over MOST_INSTANCES (8,000) and not in whole: a
                                       # Shallow.copy alone, then its children cut the same way
        groups = pieces joined into one wherever a joint in one refers to an instance in another
        segments = groups packed in order of their first piece, at most 8,000 instances each
                   unless one group holds more
        outward, across = [], []
        for at, instance in sent:
            for property in refs[instance.ClassName]:
                target = instance[property]
                if target is sent:
                    unless instance and target are in whole pieces of one segment:
                        across += { at, property, to: target's position in sent }
                elif target is an instance at a place in walks:
                    outward += { at, property, anchor, root, place of target }
        for segment in segments:                    # one call each, breathing between
            payload += SerializationService:SerializeInstancesAsync(its pieces' instances or copies)
        send fetched { refs: outward, across, segments: byte lengths,
                       pieces: { at: position in sent, under: its parent's position or -1 } per piece }, payload
    ```

    - A reference survives serialization only when its target is serialized in the same call, so one that a segment does not carry is sent apart. A reference to an instance that was walked but not sent is an [outward reference](#outward-reference), sent by its place; the place map is built only when the first one is found. A reference to another sent instance goes in `across`, by position. Serializing AnimeExpeditions's place in one call held a frame for 621 ms; segments bound each call as they do for [the files' patches](#segments). A root whose copy fails (`Instance.fromExisting` refuses its class) goes whole. A joint goes in the segment of what it joins, because Studio leaves out a joint whose parts are not in the call ([quirk](quirks.md#a-joint-is-left-out-when-what-it-joins-is-not-serialized-with-it)); that can take a piece out of walk order, which is why each piece carries its position.
    - A wanted span covers whole subtrees, so a root is exactly an instance whose parent is not sent, and the payload's roots come in walk order.

11. **CLI, `fetched` while `Fetching`: `Client::fetched`.** Reads what Studio sent into a [fragment](#fragment), pairs it with the tree's children of each differing instance, and either answers itself (files win) or returns a [proposal](#proposal) (Studio wins).

    <details>
    <summary><code>fetched(fetching, upload, payload, tree, journal, setting):</code></summary>

    ```text
    fetched(fetching, upload, payload, tree, journal, setting):
        if journal.revision() != fetching.revision: pull(tree); return none   # the files changed meanwhile
        fragment = empty, or binary::fragment(segments::stitched(payload, segments, pieces))
                   # reads each segment, then, in order of position, moves each piece
                   # under the piece alone at its parent's position, or to the top
        nodes = fragment.roots()                                  # in the order sent
        for differing in matching.differing:
            roots = []
            for span in differing.spans:
                for walked in shape::subtrees(Studio's shape of span.root, span):   # one per subtree
                    node = nodes.next() or fail "the plugin sent fewer instances than it was asked for"
                    walk = fragment.subtree(node)
                    if shape of walk != walked: fail "Studio serialized {path}.{where}"
                    the places of the span, in turn, read walk's nodes
                    roots.push(node)
            anchored.push(Anchored { id: differing.id, roots })
        fail "the plugin sent more instances than it was asked for" if nodes remain
        for across in upload.across: the sent node at across.at gets property = the sent node at across.to
        for outward in upload.refs: the sent node at outward.at gets property = the tree referent matched at its place
        walked = Walked { anchors: placed(matching, read), ... }     # each place Matched(id) or Read(node)
        { difference, left_alone } = compare::compare_anchors(tree, fragment, anchored)
        walked.left_alone = fragment.subtree(root) for root in left_alone
        walked.paired = { pair.node -> pair.id for pair in difference.pairs }
        if files_win(setting, self.built_at): send bind and patch, state = Live, return none   # step 12
        return Proposal { base: journal.revision(), patch: difference.toward_tree(tree, fragment),
                          fragment, receipt: Receipt::First(walked) }               # step 13
    ```

    </details>

    - Restarting when the files changed keeps the two halves of the walk consistent: places matched by shape were matched against the tree as it stood at `fetch`, and what Studio sent is compared with the tree as it stands now.
    - `binary::fragment` takes the `(class, property)` pairs `binary::read` could not decode ([lost](#lost)) and lists those property names as [unknown properties](#unknown-properties) of every fragment instance of that class, so the comparison skips them.
    - The shape check guards the plugin's positional `walks`: `bind` addresses Studio's instances by position in the plugin's walk, and the CLI computes positions in the deserialized fragment, so the two must have the same structure.
    - An anchor Studio lacks was warned about in step 9 and is skipped: it is not compared, not bound, and nothing under it in the tree is removed.
    - [`walked`](#walked) is the [receipt](#receipt) of the walk: per anchor, each place in walk order, matched or read; which read node is paired with which id; which nodes to leave alone. The rules of `compare_anchors` are in [Pairing Studio with the tree](#pairing-studio-with-the-tree).

12. **Files win** (still in `Client::fetched`). The tree is not changed; Studio is made to match it.

    ```text
    send bind { revision: journal.revision(), anchors: bound(walked, tree, unplaced = DESTROY) }
    patch(Sent { added: difference.missing,
                 updated: of_anchors(tree, asked) + [{ id, renamed: name, properties } for differing] },
          journal.revision(), tree)
    joined()                                                   # state = Live; send joined
    ```

    First `unrecorded_part` takes out of the difference what lies at or below an [unrecorded](#unrecorded) instance (`Setting::unrecorded`, from `Files::is_unrecorded`): the missing instances inside one, the extras whose parent is inside one, and the differing pairs inside one. Studio holds the only copy of those, so the files never win them. With `--mode files`, which never writes files, the extras are [left alone](#leave-alone) and the rest is dropped. Otherwise, when the part is not empty, the files' side is kept in `walked.then_the_files` and the part goes to step 12 as a Studio-wins proposal; `settled` then binds with `unplaced = DESTROY` and sends `then_the_files` after the anchors' properties.

    Every Studio node that is neither paired nor left alone is told to be destroyed; every tree instance Studio lacks is sent as an addition with its whole subtree and its own ids; every pair that differs is sent the tree's values. The walk never uploads an anchor's own properties; `of_anchors` sends Studio all of the tree's, for every asked anchor that has any. How `patch` turns this into a message is [Files to Studio](#tether-serve-a-saved-file-reaches-studio). `Session::heard` gets `None` back and only prints `Studio connected.`.

13. **Studio wins** (`Session::heard`, `commands/serve.rs`). The proposal goes through the same steps as a live change, plus the terminal question.

    ```text
    fitted = files.fitted(tree, proposal.patch)
    if not agrees_to_everything and not commands::agrees_to(at_stake(proposal.patch), ...): decline   # see The confirmation in the terminal
    accepted = core.accept(Origin::Client(number), proposal.base, proposal.patch, proposal.fragment)
    client.settled(Receipt::First(walked), tree, accepted.rejected + fitted.rejected, journal.revision())
    for note in fitted.notes: client.notice("warn", note)
    files.reflect(tree, accepted.applied, now)                 # Writing files
    forward(accepted.applied)                                  # other live windows; tether serve
    ```

    - `Files::fitted` (`files/write.rs`) takes out of the patch what the files cannot hold, before anything is asked or applied ([fitted](#fitted)). In a first sync the patch has no moves, so three rules apply:
      1. An addition under a parent that takes no children is dropped with the note `{path} takes no new instances from Studio, so what was added to it is not saved`. A parent takes no children when it is an open node, when its [source](#source)'s [form](#form) is `Project`, or when its path is named by the project file and it is neither laid out as a directory nor a model.
      2. A removal of a [pinned](#pinned) instance (form `Project`, or a path the project file names) becomes `Rejected::Removal` with the note `{path} is named by the project file, so it was put back`.
      3. An update of a pinned instance loses its rename (`Rejected::Rename`, note `{path} is named by the project file, so its name was put back`), and an update of a `Project`-form instance loses every property (`Rejected::Set` each, no note).
    - `Core::accept` applies the rest with the window's [origin](#origin) at [base](#base) = the revision at upload; see [Accepting a patch](#accepting-a-patch).
    - `Client::settled` with `Receipt::First`:

      ```text
      restored = Sent from rejected:
          Set { id, property } -> updated (id, that property)
          Rename { id }        -> updated (id, renamed)
          Removal { id }       -> added id
          Move { id }          -> moved (id, its parent in the tree)
          Missing              -> nothing
      send bind { revision: now, anchors: bound(walked, tree, unplaced = LEAVE_ALONE) }
      restored.updated += of_anchors(tree, asked)
      patch(restored, now, tree)                               # sent only when not empty
      joined()                                                 # state = Live; send joined
      ```

      After `accept`, the instances added from the fragment live in the tree under their old [referents](#referent), so `bound` finds their new ids with `tree.id_of(node)`. A node that is in neither the pairing nor the tree (for example, its addition was dropped by `fitted`) is left alone, so Studio keeps it, unbound, and no Studio instance is destroyed by `bind`. What `fitted` or the core rejected is put back in Studio by the patch; an addition `fitted` dropped is not.
    - The fitted notes go to this window only; the terminal does not print them.

14. **Plugin, `handlers.bind`, `Upload.bind`.** `History.beginJoin` opens the join's recording first; see step 15.

    <details>
    <summary><code>bind(message, walks):</code></summary>

    ```text
    bind(message, walks):
        for anchor in message.anchors:
            for index, folded in anchor.roots:
                instances = walks[anchor.id][index]
                ids = Runs.expand(folded)
                for position, id in ids:
                    instance = instances[position], or skip
                    id > 0       -> binding.bind(id, instance)
                    id == 0      -> instance.Parent = nil under pcall, so undo can put it back      # destroy
                    id == -1     -> binding.leaveAlone(instance)                                  # leave alone
                for position, id in ids where id > 0: binding.settle(instances[position])          # records the parent's id
        walks = {}
        revision = message.revision
        view.bound = binding.count()                    # the status stays "syncing" until joined
    ```

    </details>

    `bind` breathes after each instance in both loops, like the walk.

    `binding.bind` keeps one instance per id and one id per instance, unbinding whichever was bound before. `binding.settle` records the id of the instance's current parent, which capture later compares against to detect moves. The anchors were bound during `pull`.

15. **The patches after `bind`, then `joined`.** The plugin applies each patch, sets its revision to the patch's, and answers `applied`, which `Client::received` ignores. See [Files to Studio](#tether-serve-a-saved-file-reaches-studio). `joined` ends the join: `History.endJoin` commits one recording named `tether join {n}`, shown as "Sync with Tether", holding everything `bind` and the patches changed; unless the mode is `"files"`, `Capture.go` starts capture; the status turns `live`; and the plugin prints its timing summary. The status stays `syncing` until then, since the patches after `bind` can take seconds to apply across frames. Capture waits for `joined` because the join's patches carry the revision `bind` gave: a change flushed before they land would be accepted as newer than them, and the patch would then write the files' value over it in Studio alone. See [Undoing a join](#undoing-a-join).

16. **`Studio connected.`** `Session::heard` prints it once the client is live and was not before this message.

#### Undoing a join

Cmd+Z on the join's step undoes everything the join changed in Studio and disconnects the window, so the undone changes never reach the files. The pieces, all in the plugin (`plugin/History.luau`, `Session.luau`):

1. **One recording.** `bind` opens a recording and `joined` commits it. `History.recorded` applies a patch inside the open join instead of recording it as its own `tether` step, because Studio refuses a recording begun while another is open. Studio folds a change made outside any recording into the next recording, so before opening the join's, `History.beginJoin` commits an empty one, "Before syncing with Tether", which takes what Studio and other plugins changed while the place loaded. An empty recording with nothing pending makes no step.
2. **Undoable removals.** `bind`'s destroy and a patch's removals set `Parent = nil` rather than calling `Destroy`, which Studio cannot undo. So does `replace` for the instance it replaces.
3. **Sources.** Studio's undo history does not hold script sources: neither a `Source` write nor `UpdateSourceAsync` makes an undo step. `Apply.patch` reports each source it overwrote with what it held before; while joining, `History.overwrote` keeps them, and undoing the join writes back each one the user has not edited since.
4. **Leaving.** `ChangeHistoryService.OnUndo` passes the undone step's name. When it is the latest join's, the session clears `reconnectTo`, so the sweep does not join again, leaves, and notes `You undid the sync with Tether, so Tether disconnected. Connect again to sync.` `OnUndo` fires after the undone changes and before capture's next flush, so leaving clears them before they are sent.

Redo after that puts the join's instance changes back in a window that is no longer synced, without its sources; connecting again joins afresh. A join whose files lost (Studio wins) changed the files, not Studio, and undoing it in Studio does not change the files back. `Apply` writes a property only when its value differs, so a join that changes nothing leaves no step.

#### Which side wins

`Client::fetched` decides once per first sync, in this order:

```text
files_win = match setting.mode:
    Files  -> true
    Studio -> false
    TwoWay -> self.built_at is some               # this window holds the place --open just built
              or setting.another_is_live          # another window is already live
              or setting.authority == Files       # --auth files
```

1. The mode overrides everything: `--mode files` never takes Studio's place into the tree, and `--mode studio` always does, even when another window is live.
2. In `two-way` mode, the files win for the window that claimed the built place, which `place::built_to_launch` made from the tree. This path is reached only when [binding by shape](#binding-by-shape) left something unmatched.
3. A window joining while another is live is given the tree as it stands, so it does not overwrite what the live window made.
4. Otherwise `--auth` decides; the default, `studio`, lets Studio win.

#### Pairing Studio with the tree

`core::compare::compare_anchors` (`core/compare.rs`) produces a [difference](#difference): `pairs`, `missing` (tree ids Studio lacks), `extra` (Studio roots the tree lacks, each with the tree parent it is under) and `differing` (pairs whose name or properties differ).

<details>
<summary><code>compare_anchors(tree, fragment, anchored):</code></summary>

```text
compare_anchors(tree, fragment, anchored):
    for each anchor and the root nodes Studio sent for it:
        pair_siblings(anchor, loose children of anchor, root nodes)   # queues pairs
        pair_below(queued pairs)
    compare_properties(all pairs of every anchor)               # after all pairing, so a reference
                                                                # into another anchor finds its pair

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

</details>

- A [pair](#pair) is a tree id and a fragment node taken to be the same instance. Order among siblings is ignored except between siblings with the same name and class, which pair in the order they appear.
- A Studio instance with the same name as a tree instance but another class is one missing and one extra.
- An extra's whole subtree is unpaired; nothing below it is compared.

`compare_properties` checks each pair:

<details>
<summary><code>name differs = tree name != Studio name                      # never true for a pair made by...</code></summary>

```text
name differs = tree name != Studio name                      # never true for a pair made by name
for property in tree's property names, then Studio's names the tree lacks:
    skip if unknown on either side (tree.unknown(id) or fragment.unknown[node])
    same when:
        both references: both point at nothing, or at the same tree id, where Studio's target is
            mapped through the pairs (a target that is an unpaired fragment instance is never the same)
        one reference, other missing: the reference points at nothing on either side
        otherwise: values::agree(class, property, ours, theirs)
    differing += property when not same                      # sorted by name
```

</details>

`Difference::toward_tree` turns a difference into the patch that makes the tree match Studio (Studio wins only):

| Difference | Patch |
| --- | --- |
| `missing` | `removed` |
| `extra` | `added { parent, root }`; references inside the extra's subtree that point at a paired node are repointed to the tree's referent |
| `differing` | `updated`: Studio's name when it differs, and `Set` for each differing property with Studio's value (missing → removed), references repointed the same way |
| each pair whose unknown list differs | `updated.unknown = Studio's list` |
| open flags | never changed: Studio's upload carries no open marks (`fragment.open` is `None`) |

The `updated` entries come out in pair order.

#### The confirmation in the terminal

`commands::agrees_to` (`commands.rs`) runs only for a Studio-wins first sync, on the patch as `fitted` left it, and only without `--yes`. Its purpose is that tether never deletes a file or rewrites a model file to match a place without the user seeing which ones. `tether unpack` asks with it too ([`tether unpack`](#tether-unpack)), with its own `why` and `otherwise`.

<details>
<summary><code>agrees_to(project, at_stake = files.at_stake(tree, patch), why, otherwise):</code></summary>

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

</details>

[At stake](#at-stake) (`Files::at_stake`, `files/write.rs`):

- `deleted`: for each removed id, the file of every instance in its subtree that has a source with a file. A directory, the project file and meta files are not listed; a script or model laid out as a directory is listed by its `init` file.
- `overwritten`: the model file that holds a changed instance. For a removed id that has no source of its own, an updated id, and the parent of each added root, the owner is found: the instance itself or its nearest ancestor that has a source. If that source is a model, its file is listed.
- Both lists are sorted; `overwritten` is de-duplicated.

`list` prints a heading only when its list is not empty, then up to 12 paths (`MOST_PATHS_LISTED`), each indented two spaces and relative to the project folder, then `  and {n} more` when there are more. An empty answer, end of input, or anything but `y`/`yes` declines.

The loop is blocked while it waits for the answer: no file event, other window or write is handled.

**Declining.** `Session::heard` removes the client and sends it the error notice `The first sync was declined in the terminal, so nothing was changed.` Nothing was applied: the tree, the files and Studio's instances are as before. The plugin notes the error and clears `reconnectTo`, so it does not reconnect by itself; the CLI closing the socket then makes the plugin clear its binding and capture and show `offline`. Capture had been armed and the anchors bound, but no `bind` arrived, so nothing was sent.

#### First sync: bind

`bind` tells the plugin, for every Studio instance it walked, which id it is, or what to do with it. `join::bound` builds it from [`walked`](#walked), whose places were each matched with the tree by shape or read from what Studio sent.

```text
bound(walked, tree, unplaced):
    for anchor in walked.anchors:
        for walk in anchor.roots:                              # places in walk order
            ids = [ id                          for Matched(id)
                    LEAVE_ALONE (-1)            for Read(node) with node in walked.left_alone
                    walked.paired[node]         for Read(node) when paired
                    tree.id_of(node)            for Read(node) now in the tree (Studio won, added)
                    unplaced                    otherwise ]
            roots.push(wire::runs(ids))
        Bound { id: anchor.id, roots }
```

| Sentinel | Value | Plugin does | Used for |
| --- | --- | --- | --- |
| [destroy](#destroy) | `0` (`wire::DESTROY`) | sets its `Parent` to nil, so undoing the join puts it back | unplaced nodes when files win |
| [leave alone](#leave-alone) | `-1` (`wire::LEAVE_ALONE`) | marks it left alone and does not bind it | extras under an open node (both paths); unplaced nodes when Studio wins |

`wire::runs` folds the list into pairs `[start, count]`: a positive start counts up (`[5, 3]` is 5, 6, 7), and a sentinel repeats (`[0, 3]` is 0, 0, 0). Ids from one subtree are consecutive because the tree numbers a new subtree depth first as it adds it, so a root that matches usually folds to one pair. `Runs.expand` in the plugin unfolds it. The plugin applies the ids by position in its own walk, which is why the CLI checked shapes.

#### Binding by shape

A place `serve --open` built holds the tree as of `Built.revision`, so most of it can be bound without being read: each Studio instance takes the id at the same position in the tree. Studio changes some of a place as it loads it, though (it adds a `Weld` to a rig's `Torso` and drops it seconds later, and rebuilds rigs from their `HumanoidDescription`), so a walk rarely has exactly the tree's shape. `server/shape.rs` matches what it can and names only what differs, and the window sends just that.

<details>
<summary><code>shape::matched(tree, asked, uploaded):</code></summary>

```text
matched(tree, asked, uploaded):
    matching = unmatched(asked, uploaded)                 # every found anchor wanted whole
    for each found anchor:
        children = for each root Studio listed, the first unclaimed loose child with its name and class
        if Studio's roots and the tree's differ in number, or one is not found:
            keep the anchor wanted whole; continue
        for (root, child) in children:
            align(tree.subtree(child), the tree's shape of it, listed.shape)
    return matching

align(t, s):                                              # tree place t, Studio place s
    places[s] = ids[t]
    if tree[t] != studio[s]:                              # its children number differently
        differing += (ids[t], Span { root, from: s + 1, to: end of s's subtree })
        return past both subtrees
    for each of the studio[s] children: align the next places
```

</details>

- Roots are matched by name and class; below a root, only the shape is compared, and the n-th instance of Studio's walk is bound to the n-th id of the tree's subtree.
- An instance whose children number differently is still matched, by its position; what lies below it is not. Its span is the places of all its descendants in Studio's walk, which Studio sends ([`fetch`](#fetch)) and the CLI pairs with the tree's children of that instance by name and class, as for a whole anchor ([Pairing Studio with the tree](#pairing-studio-with-the-tree)). Only the smallest differing subtree is read: on AnimeExpeditions, where the shape differs only at `Rukia_Bankai.Torso`, that is 21 instances of 300,000, and the join takes 1.2 s rather than 3.8 s.
- `shape::unmatched` leaves every place unmatched and wants every root of every found anchor, including an anchor with no roots, so the tree's children of it are compared with nothing.
- Binding by position trusts that the place keeps the order it was built in. Sibling order is not compared ([Pairing Studio with the tree](#pairing-studio-with-the-tree)); a built place that reordered siblings with different child counts would be matched wrongly below them.
- The journal keeps the last 16,384 [entries](#journal-entry) (`MOST_ENTRIES_KEPT`); `since` gives none when `built_at` is older than that. When the walk binds whole, the entries since the build are sent as patches marked `joining`, so a file saved while Studio was starting arrives after `bind`.

#### State when live

**CLI, `Client`** (`server/client.rs`):

| Field | Value |
| --- | --- |
| `number` | The connection number; the window's origin is `Origin::Client(number)`. |
| `outbox` | The sender to this socket's writer thread. |
| `state` | `Live`. The states run `Greeting` → `Walking` → `Live` when the walk binds whole, or `Walking` → `Fetching` → `Live` (files win) or `Settling` → `Live` (Studio wins, until `Client::settled`); a window that resumes runs `Greeting` → `Resuming` → `Live`. |
| `asked` | The anchor ids of the last `pull`. |
| `built_at` | The built revision when this window claimed the launch key, else `None`. |

From now on `Client::entry` forwards every journal entry from another origin, and `change` messages are accepted unless the mode is `files`.

**Plugin** (`Session.luau`, `Binding.luau`):

- `binding` maps each anchor and each bound walked instance to its id and back, with each bound instance's parent id; left-alone instances are marked.
- `revision` is the last `bind` or `patch` revision; capture sends it as the `base` of each change.
- `walks` is empty; `anchors` holds the anchor instances, which capture watches (unless the mode is `files`).
- The view shows status `live`, the project, the mode and the bound count.

#### Failure paths

Every failure below drops the window: the CLI prints `error: Studio: {problem}` on stderr, sends `{problem}` as an error notice, and removes the client, which closes the socket.

| Problem | Raised in |
| --- | --- |
| `the plugin speaks protocol {n} and this tether speaks 4; run `tether plugin install`, then restart Studio` | `hello` |
| `the plugin sent a tree nobody asked for` | `tree` in any state but `Walking` |
| `the plugin sent a part of the place nobody asked for` | `walked`: an anchor id not in the last pull |
| `the plugin sent a walk that is not whole` | `walked`: a root's shape ends before its last subtree does |
| `the plugin sent instances nobody asked for` | `fetched` in any state but `Fetching` |
| `the plugin sent fewer instances than it was asked for` | `fetched`: the payload ran out before the spans were filled |
| `the plugin sent more instances than it was asked for` | `fetched`: roots left after the spans were filled |
| `Studio serialized {path}.{where} with {n} children where the plugin walked {m}. It serialized: {children}` | `fetched`: a sent subtree's shape differs from the walk, usually because the place changed while the walk yielded |
| a `binary::read` error | `fetched`: the payload does not decode |
| a frame or JSON error | `wire::decoded`: the message is cut short or its header does not parse |

An error notice also makes the plugin clear `reconnectTo`. On the plugin's side, a handler that throws leaves with `Tether stopped at "{type}": {problem}`; a socket error leaves with the warning `Lost the Tether server: {why}`.

### `tether serve`: a saved file reaches Studio

While `tether serve` runs, a file saved under the project is reread, turned into a [patch](#patch) against the [tree](#tree), accepted, and forwarded as a `patch` message to every live [window](#window), whose plugin applies it to the place. It leaves behind a changed tree and [journal](#journal), updated maps in the [files view](#files-view), each live window made to match, and, when part of the file's change lost a conflict, the losing files queued to be rewritten from the tree.

#### Files to Studio: in and out

| | |
| --- | --- |
| Trigger | A filesystem event under a watched root while `serve` runs in `two-way` or `files` [mode](#mode). In `studio` mode no watcher is started and this flow never runs. |
| Read | The changed files and the files around them, the tree, the journal. |
| Written | The tree and journal (through `Core::accept`); the files view's maps; when part of the change is [rejected](#rejected), files queued for the next write; one `patch` message per live window; in Studio, the [instances](#instance) the patch names. |
| Messages | On stderr and as a `warn` [notice](#notice) to every live window: `the project file changed; restart tether to use it`, and any read error as `<path>: <problem>`. In the plugin's widget, one `Studio would not take <what>` warning per write Studio refused. |
| Reply | The plugin answers each `patch` with `applied`; the CLI ignores it. |

#### Files to Studio: walkthrough

1. **`watch::start`** (files/watch.rs). Started once by `serve` (see [`tether serve`](#tether-serve)) with the roots `Files::watched` returns, and a callback that posts `Happened::Files(paths)` to the event loop.

   `Files::watched` (files.rs) lists the project file and the path of every recorded [source](#source) whose [form](#form) is not `Project`, then keeps only the outermost of them (`watch::covering`). The roots are fixed at start-up. A root that is a directory is watched recursively, a file non-recursively.

   <details>
   <summary><code>notify callback(event):</code></summary>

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

   </details>

   A batch closes 30 ms after its last event, or once 250 ms have passed since its first.

2. **`Session::files_changed`** (commands/serve.rs). Called by the loop for each batch ([`tether serve`](#tether-serve) owns the loop). All rereads of the batch are computed first, against the tree as it stands; then each [change](#change) is accepted in turn.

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

3. **`Files::changed`** (files.rs). Filters the batch down to paths that really changed, maps each to the [entry](#entry) that must be reread, and rereads each entry once.

   <details>
   <summary><code>changed(paths, tree, revision):</code></summary>

   ```text
   changed(paths, tree, revision):
       entries = []
       for path in paths:
           path = as_spelled_on_disk(path)
           if path is named .luaurc:
               notes += "<path> changed; restart tether to use it", once; skip
           now = hash of the file's bytes, or None when it cannot be read (gone, a directory)
                 or when it is respelled: it opens, but its folder lists it in another spelling
           was = seen[path]
           if path is a file and now == was: skip              # contents unchanged
           if path does not exist and was is None and by_path has no path: skip
           if now is None: gone += path
           if path == project file:
               notes += "the project file changed; restart tether to use it"; skip
           entries += entry_of(path), when it maps to one
       for entry in watch::covering(entries):                  # outermost entries only
           match reread(entry, tree, revision):
               Ok(Some(change)) -> changes += change
               Ok(None)         -> nothing
               Err(problem)     -> notes += problem
       forget seen[path] for each path in gone      # after the rereads, which compare against it
   ```

   </details>

   `as_spelled_on_disk(path)` exists for filesystems that ignore case. After a file is renamed from `Maths.luau` to `maths.luau`, the watcher reports both spellings, and both still open the file. A reported path that is neither in `seen` nor in `by_path` is passed through `fs::canonicalize`, which gives the name as the folder stores it; when that name is one tether knows, it is used in place of the reported one. Without this the old spelling would read as a new file beside the renamed one.

   A rename made by hand in Finder or an editor goes the other way: the old spelling is the one tether knows, and it still opens. `is_respelled` compares the path's last part with its folder's listing (`Listings`, read once per folder per batch); a known path spelled differently there is treated as gone, here and in `reread`, so the old instance is removed and the new spelling is read as a new file. A path the project file names is exempt, since the project may spell it differently from the disk.

   [Seen](#seen) holds the hash of each file as tether last read or wrote it. Because the writer stores the hash of every file it writes ([Writing files](#writing-files)), tether's own writes arrive here with `now == was` and are dropped, so they do not [echo](#echo) back as file changes.

4. **`Files::entry_of`** (files.rs). Maps a changed path to the file or folder whose reading produces the instance it belongs to, and climbs to the outermost path the files view does not yet know.

   <details>
   <summary><code>entry_of(path):</code></summary>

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

   </details>

   `by_path` maps each recorded source path to its [id](#id). A new file deep inside new folders maps to the topmost new folder, so the whole new branch is read as one subtree. `watch::covering` then drops any entry inside another entry of the same batch.

5. **`Files::reread`** (files.rs). Reads the entry again with `Reader::at` (files/read.rs) and turns what it finds into one change. `Reader::at` reads a path the project file names as that project node, and any other path as a file or directory entry, in the same way the project was read at start-up; [Reading the project](#reading-the-project) owns every file form. It returns `None` when nothing tether reads is there (missing, hidden, ignored, an unrecognised ending, an `init` file or a meta file on its own), and an error for a file it cannot parse.

   The [base](#base) is the [revision](#revision) at which the entry's files were last known to agree with the tree (`in_step_at`), or the current revision for an entry the files view does not know.

   <details>
   <summary><code>reread(entry, tree, revision):</code></summary>

   ```text
   reread(entry, tree, revision):
       known     = by_path[entry]
       described = Reader::at(entry)?              # an error becomes a note; the tree keeps what it had
       base      = in_step_at[known] if known has one, else revision

       (None, None)        -> Ok(None)
       (Some(id), None)    -> Change { base, patch: removed = [id] }
       (None, Some(d))     ->
           parent = by_path[parent folder of entry], else Ok(None)
           taken  = taken(d, Standing { tree, under: parent })?
           seen += taken.seen
           Change { base, patch: added = [{ parent, root: taken.root }], taken.fragment, taken.arriving }
       (Some(id), Some(d)) ->
           taken = taken(d, Standing { tree, under: the parent of id, none when id is the root })?
           difference = compare(tree, id, taken.fragment, taken.root)
           keep_what_the_disk_changed(difference)         # before taken.seen joins seen
           seen += taken.seen
           for (referent, source) in taken.arriving.sources:
               paired node -> record(its id, source, base)     # already in the tree: record now
               otherwise   -> still_arriving.sources += it
           for link in taken.arriving.links:
               paired node -> link(its id, link.id)
               otherwise   -> still_arriving.links += it
           Change { base, patch: difference.toward_tree(tree, &mut fragment), fragment, still_arriving }
   ```

   </details>

   `Files::taken` puts the [described](#described) root into a fresh [fragment](#fragment), resolves cross-file [links](#link) against the fragment first and the tree second (`links::resolved`, with `linked` mapping a link id to a tree id), copies the [unknown properties](#unknown-properties) and [open nodes](#open-node) into the fragment, returns the read files' hashes for the caller to add to `seen`, and replaces the [lost](#lost) entries of every file it reread. Its sources and links are the [arriving](#arriving) ones: they name fragment [referents](#referent), because the new instances have no ids until the patch is applied.

   `keep_what_the_disk_changed` drops what the disk only lags behind on. The tree runs ahead of the disk for every Studio change still waiting to be written ([Writing files](#writing-files)), so comparing a reread folder with the tree finds those changes too; under `files` authority they would win and be undone. Each part of the difference is judged by the files that hold it: an instance's own file and meta file, or the model file it sits inside. A file changed when its hash in the reread differs from `seen`, which still holds what tether last read or wrote.

   ```text
   keep_what_the_disk_changed(difference):
       missing id:   its own source   -> keep if the reread found no source, or another one, at its path,
                                         or its files changed
                     inside a model   -> keep if the model's files changed
                     no file yet      -> drop                     # Studio added it; not written yet
       differing:    keep if the files holding the fragment node changed
       extra:        keep if the files holding the fragment node changed   # a new file always has
   ```

   The unit test `rereading_a_folder_leaves_alone_what_studio_changed_and_tether_has_yet_to_write` holds an addition, a rename and an edit from Studio unwritten while a sibling file changes, under `files` authority. When a file and a waiting Studio change touch the same instance, the file changed and its whole content is compared, so that conflict still goes to the authority.

   A paired instance keeps `base` as its `in_step_at`, not the new revision. The file still reflects nothing another [origin](#origin) did after `base`, so the next reread must still see those later changes as conflicts.

   The comparison and `toward_tree` are described in [Accepting a patch](#comparing-the-tree-with-a-fragment). Two consequences for files:

   1. An entry whose class changes (adding `init.luau` to a plain folder turns a `Folder` into a `ModuleScript`) is one removal and one addition: the whole subtree gets new ids.
   2. Renaming a file on disk arrives as two paths: the old one rereads to `(Some, None)`, a removal, and the new one to `(None, Some)`, an addition.

6. **`Core::accept`** with `Origin::Files`. See [Accepting a patch](#accepting-a-patch). A file change wins every conflict when the [authority](#authority) is `files`; under `studio` authority, a step that another origin changed after `base` is rejected.

7. **`Files::settled`** (files.rs). Brings the files view's maps up to date with what was [applied](#applied).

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
       if applied adds, removes, moves or renames anything: mark the kept sourcemap stale   # tether serve
   ```

10. **`Client::entry`** and **`Client::forward`** (server/client.rs). A [client](#client) takes the journal entry only when its [state](#state) is `Live` and the journal entry's origin is not its own. A file change has origin `Files`, so every live window takes it; a window that is still greeting, walking or uploading takes nothing here ([First sync](#tether-serve-the-first-sync) covers how it catches up). `forward` reduces `Applied` to what must be sent, `Sent`:

    | `Sent` field | From `Applied` |
    | --- | --- |
    | `added` | `applied.added` (root ids) |
    | `removed` | each `Removed.id` (root ids only) |
    | `moved` | each `(Relocated.id, Relocated.to)` |
    | `updated` | each `Changed` as `SentUpdate { id, renamed: renamed_from is Some, properties }` |

    `Client::patch` passes it to `outgoing::patch` with the journal entry's revision, and puts the bytes, if any, in the client's outbox; the socket sends them ([`tether serve`](#tether-serve)). The client remembers nothing about what it sent.

11. **`outgoing::patch`** (server/client.rs). Builds one `patch` [frame](#frame) from `Sent`, reading every value from the tree as it is now. The message is described in [The patch message](#the-patch-message); how each property is sent is in [How a property travels](#how-a-property-travels).

    <details>
    <summary><code>outgoing(sent, revision, tree):</code></summary>

    ```text
    outgoing(sent, revision, tree):
        patch.revision = revision
        patch.removed  = sent.removed
        patch.moved    = sent.moved where the tree still holds both ids
        added = sent.added where the tree still holds the instance
        cut = segments::cut(tree, added, MOST_INSTANCES)          # see Segments
        within = every id the pieces of cut hold
        for piece in each segment of cut, in order:
            ids = [piece.id] if piece.alone, else tree.subtree(piece.id)
            patch.added += { parent: tree.parent(piece.id), ids: runs(ids) }
        for every instance in within, for every Ref property pointing at a tree id:
            unless the instance and its target are both in whole pieces of one segment:
                patch.refs += (id, property, target)
        sort patch.refs
        parts = one part per segment: its whole pieces cloned in one call, a piece alone copied
                without children or references, in piece order
        for update in sent.updated:
            skip if the instance is gone, or its id is in within      # an added piece already carries it
            out = UpdatedOut { id, name: the current name if update.renamed }
            for property in update.properties: route it (see How a property travels)
            if out.replace or out.carried is not empty:
                out.carrier = len(patch.added) + carriers so far; the last part += a carrier copy
            if out.replace: patch.refs += every Ref property of the instance that points at a tree id
            patch.updated += out
        if removed, added, moved, updated and refs are all empty: send nothing
        for part in parts that hold any root:
            written = binary::write(part, Packing::Plain); patch.segments += len(written); payload += written
        return wire::encoded(ToPlugin::Patch(patch), payload)
    ```

    </details>

12. **The plugin's message queue** (plugin/Session.luau). The WebSocket client in `Bridge.luau` calls `handlers.message` with each message. Messages are handled one at a time, in arrival order, even when a handler yields:

    <details>
    <summary><code>message(text):</code></summary>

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
        stoppedAt = "a message it could not read"
        ok, problem = pcall:
            frame  = Frame.decode(text)           # header and payload, see The patch message
            header = HttpService:JSONDecode(frame.header)
            stoppedAt = `"<type>"`
            handler = handlers[header.type]; if none: ignore the message
            handler(header, frame.payload)
        if not ok and the connection is still current:
            reconnectTo = nil
            note("error", `Tether stopped at <stoppedAt>: <problem>`)
            leave()                                # closes the connection; no automatic reconnect
    ```

    </details>

13. **`handlers.patch`** (plugin/Session.luau).

    ```text
    patch(header, payload):
        if live: status = "syncing"; render the widget   # a large patch applies across frames
        outcome  = Apply.patch(header, payload)
        revision = header.revision                # the base of the next change Capture sends
        send({ type = "applied", revision = header.revision })
        for failed in outcome.failed: note("warn", `Studio would not take <failed>`)
        view.bound = Binding.count()
        if not joining and status is still "syncing": status = "live"
        render the widget
    ```

14. **`Apply.patch`** (plugin/Apply.luau). Makes the place match the patch, adding each added instance to the window's [binding](#binding) under its id. The steps run in this order:

    <details>
    <summary><code>Apply.patch(header, payload):</code></summary>

    ```text
    Apply.patch(header, payload):
        Scheduler.begin()
        for length in header.segments:              # one call per segment, breathing between
            roots += SerializationService:DeserializeInstancesAsync(the next `length` bytes of payload)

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
            if updated.replace and carrier:
                if instance and carrier are both Terrain: Terrain.load(instance, carrier)   # then go on below
                else: replace(instance, carrier, updated.id); continue
            if updated.name:        set(instance, "Name", updated.name)
            for property, tagged in updated.values:
                decoded = Values.decode(tagged)
                if decoded.known: set(instance, property, decoded.value)
                else: failed += `<full name>.<property>`
            if carrier:
                for property in updated.carried:
                    if property == "Attributes": replaceAttributes(instance, carrier:GetAttributes())
                    else: read carrier[property]; set(instance, property, it), or failed += `<full name>.<property>`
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
            if bound: unbind it and everything below it; instance.Parent = nil under pcall
            Scheduler.breathe()

        for root in roots: if root has no parent and no binding: root:Destroy()   # unused carriers, orphaned additions
        return { failed, sources }                             # sources: each script's source before and after
    ```

    </details>

    `Session` runs `Apply.patch` inside `History.recorded`, which records it as one `tether` step, or as part of the join while one is open ([Undoing a join](#undoing-a-join)). Removals set `Parent = nil` so that Cmd+Z can put them back.

    Binding first means a move into an instance added by the same patch finds its new parent, and every reference target exists before references are set. Each added subtree is bound before it is parented, so [capture](#capture) sees known instances arrive rather than new ones (see [Keeping tether's own writes out of capture](#keeping-tethers-own-writes-out-of-capture)). Moves run before removals, as in the tree, so an instance moved out of a removed subtree survives. Updates can run before the additions are parented because `outgoing` never sends an update for an instance inside an added subtree.

    The writing helpers:

    | Helper | What it does |
    | --- | --- |
    | `set(instance, property, value, failed)` | Writes inside `pcall`; on failure adds `<full name>.<property>` to `failed`. On success reads the property back and records an [expectation](#expectation) of the value read (or the value written when it cannot be read). |
    | `setSource(instance, source, failed)` | Records the expectation first, then calls `ScriptEditorService:UpdateSourceAsync` with a function returning `source`; when that fails, falls back to `set(instance, "Source", source)`. |
    | `setTags(instance, tags)` | Adds each listed tag the instance lacks, then removes every tag the list does not hold. |
    | `setAttributes(instance, attributes, failed)` | Decodes each listed attribute (an unknown tag adds `<full name> attribute <name>` and keeps the instance's current value), then calls `replaceAttributes`. |
    | `replaceAttributes(instance, wanted, failed)` | Sets each wanted attribute (`SetAttribute` in `pcall`; a refusal adds `<full name> attribute <name>`), then sets to `nil` every attribute the instance has that `wanted` does not list. |
    | `replace(old, new, id)` | For each child of `old`: records an expectation that its `Parent` becomes `new`, then reparents it. Binds `id` to `new` (which unbinds `old`), parents `new` where `old` was, settles it, and destroys `old`. |

    `Binding.settle(instance)` records the id of the instance's current parent; Capture compares it with the live parent to detect moves. `Binding.bind(id, instance)` unbinds whatever held that id or that instance before.

    The [scheduler](#scheduler) (plugin/Scheduler.luau) spreads a long patch across frames: `begin` notes the clock, and `breathe` yields with `task.wait()` once more than `SECONDS_OF_WORK_A_FRAME` (0.004 s) have passed since the last resume. It is called after each update, each parented addition and each removal, not after moves or references. While a patch yields, later messages wait in the inbox (step 12).

15. **The `applied` reply.** `{ "type": "applied", "revision": <the patch's revision> }`, with no payload. The CLI decodes it as `FromPlugin::Applied { revision }`, and `Client::received` returns `Ok(None)` for it without looking at the revision. Nothing else happens.

#### The patch message

Every `patch` the CLI sends is built by `outgoing::patch` (server/outgoing.rs): a forwarded journal entry (this flow, and the catch-up after a `bind`, see [First sync](#tether-serve-the-first-sync)), the files-win first sync ([First sync](#tether-serve-the-first-sync)), and the restoration sent to a window after its change was rejected ([Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files)).

The frame is a 4-byte little-endian header length, the JSON [header](#header), then the [payload](#payload) bytes (`wire::encoded`, mirrored by `Frame.luau`). The header (`ToPlugin::Patch(wire::Patch)`):

| Field | Type | Meaning |
| --- | --- | --- |
| `type` | `"patch"` | |
| `revision` | number | The revision the window is at after applying it. |
| `removed` | `[id]` | Instances to destroy with everything below them. A negative id is a provisional one, in a restoration only: an instance the window added that the tree could not take. |
| `added` | `[{ parent, ids }]` | One per added piece (see [Segments](#segments)), in payload order. `parent` is the id to parent it under, which may be a piece earlier in the list. `ids` is the piece's ids in depth-first order, folded into [runs](#runs) (`wire::runs`: `[start, count, ...]`, where positive starts count up). |
| `moved` | `[[id, parent]]` | Reparent `id` under `parent`. |
| `updated` | `[UpdatedOut]` | See below. |
| `refs` | `[[id, property, target]]` | Set reference `property` of `id` to `target`; `0` means nil. Sorted. |
| `segments` | `[length]` | The byte length of each separately serialized part of the payload, in order. |

The top-level lists are always present, empty or not. Each `UpdatedOut` holds `id` and only the fields that are set:

| Field | Meaning |
| --- | --- |
| `name` | The new name. |
| `values` | Property name to tagged value, `{ "<Type>": <value> }`. |
| `source` | A script's `Source`. |
| `tags` | The full list of tags. |
| `attributes` | The full map of attributes, as tagged values. |
| `carried` | Property names whose values are read from the [carrier](#carrier). |
| `carrier` | 0-based index of this update's carrier among the payload's roots. |
| `replace` | `true`: replace the instance with the carrier. |

The payload is a run of uncompressed `.rbxm` files (`binary::write` with `Packing::Plain`), one per segment, whose top-level instances are, in order: one per `added` entry, then one carrier per update that has one, all carriers in the last file. It is empty when there are neither.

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

#### How a property travels

For each property of an update, `outgoing` takes the tree's value, or the class default when the tree no longer stores it (`reflection::default_of`); with neither, the property is not sent. The value then takes the first route that matches:

| Order | When | Sent as |
| --- | --- | --- |
| 1 | `Source`, a `String`, on a script class | `source` |
| 2 | `Tags`, a `Tags` value | `tags` |
| 3 | `Attributes`, an `Attributes` value | `carried`, when one of them is a value `is_tagged_plainly` refuses (a `NumberSequence`, `ColorSequence`, `Font` or enum item) and the class is not fixed in place, so the window takes them all from the carrier; otherwise `attributes`, keeping only values `is_tagged_plainly` accepts |
| 4 | any `Ref` | a `refs` entry; a target outside the tree becomes `0` |
| 5 | a property the reflection database knows, that a plugin cannot write (`plugin_can_write` false: the database says scripts cannot, and `WRITABLE_FROM_A_PLUGIN`, which `harness run writable` in `experiments/` fills from Studio, does not list it), on a class that is not [fixed in place](#fixed-in-place) (`reflection::is_fixed_in_place`: services, `DataModel`, `StarterPlayerScripts`, `StarterCharacterScripts`) | `replace = true` |
| 6 | a value `is_tagged_plainly` accepts | `values[property]` |
| 7 | anything else, on a class not fixed in place | `carried` |
| 8 | anything else, on a class fixed in place | nothing |

A carrier is added when `replace` is set or `carried` is not empty: a new instance of the same class and name holding every property of the tree instance except references. With `replace`, every reference of the instance is also sent in `refs`, because the carrier holds none. Every reference in the tree to an instance with `replace` is sent too (`Tree::referrers`), because the window swaps in the carrier and those would still point at the instance it took out. A reference from outside the synced tree is not known to the CLI and keeps pointing at the old instance. Instances of a fixed-in-place class never get a carrier.

#### Segments

Studio deserializes a payload and parents an added root each in one call that holds the frame: on AnimeExpeditions's place, 157 MB took 752 ms to deserialize, and parenting a root of 157,175 instances took 718 ms. `segments::cut` (server/segments.rs) bounds both. It splits each added root whose subtree holds more than `MOST_INSTANCES` (8,000) into a piece alone (the instance without its children) followed by its children split the same way, then packs the pieces in order into segments of at most 8,000 instances. `Apply.patch` deserializes one segment per call and parents one piece at a time, breathing between, so a piece alone is in the place before its children are parented into it, and each parenting adds at most 8,000 instances.

Each call takes at least a frame, however little it holds: an upload of AnimeExpeditions's place in segments of 1,000 made 354 calls that took 16.7 ms each, one frame apiece, 5.9 s in all, where one call took 0.6 s. Segments of 8,000 hold a frame for tens of milliseconds and take an eighth as many frames. Neither call can leave the main thread ([quirk](quirks.md#studio-serializes-and-deserializes-on-the-main-thread-only)).

The patch stays one message with one revision, so a window applies it as one step of its undo history and capture's conflicts work as for any patch; a change the user makes between two segments is sent with the revision from before the patch, and the core judges it against the patch like any other.

A reference survives only between instances deserialized in the same call, and a piece alone is copied without references. A reference travels in the `.rbxm` only when the instance and its target are both in whole pieces of one segment; every other one is listed in `refs`, which `Apply` sets after everything is parented.

#### Keeping tether's own writes out of capture

Capture ([Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files)) watches the place for edits. Without help it would see every write `Apply` makes and send it back as a change. `Expect.luau` holds the help.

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
| a removal | the subtree is unbound before its `Parent` is set to nil, and Capture ignores unbound instances leaving |
| `setTags`, `setAttributes` | nothing |

#### Putting a rejected file change back

Under `studio` authority, a file change that conflicts with a later change from a window loses. The tree keeps the window's value, so the file now disagrees with the tree. `Files::restore` (files/write.rs) queues the file to be rewritten from the tree; nothing is sent to any window, since they already hold the winning value.

<details>
<summary><code>restore(tree, rejected, now):</code></summary>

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

</details>

`rewrite` finds the owner (the nearest instance at or above `id` that has a source), marks it [touched](#touched) and an [alone owner](#alone-owner), and records the edited property against it. `arrived` queues the instance to be laid out again whole: under a project node or a directory it becomes a [whole anchor](#whole-anchor) itself (and the directory is rewritten alone); elsewhere its parent's owner is reshaped and the topmost instance that must be re-laid-out is queued. When the write happens, how files are laid out, and the delay `wait` starts are owned by [Studio to files](#tether-serve-an-edit-in-studio-reaches-the-files).

#### Files to Studio: edge cases

1. A file that cannot be parsed leaves the tree as it was and produces one `warn` note; the next save retries it.
2. `Files.lost` is updated by a reread, but `files_changed` never prints it: a property that becomes unreadable while serving is not reported until the next start-up.
3. A change to a file under the project that tether does not read (`README.md`, `x.txt`) maps to no entry and is dropped.
4. A file rename, and a change of class, are a removal plus an addition, so the instance gets new ids. They are accepted as one patch for a class change and as two for a rename, but in both cases each step is settled on its own: under `studio` authority, when a window touched the old instance after `base`, the removal is rejected and restored while the addition is applied, and the tree then holds both instances.
5. An `UpdatedOut` whose properties were all skipped (no value and no default) is still sent as `{ "id": n }`, and the plugin does nothing with it.
6. A reference whose target id is not bound in the window is set to nil by step 5 of `Apply.patch`.
7. If a handler raises partway through `Apply.patch`, the recording `History.recorded` began is not finished, and the connection is dropped (step 12).
8. Capture keeps flushing while `Apply.patch` yields; a change flushed then carries the previous patch's revision as its base.
9. An expectation that no event consumes (a write that left the value as it was) stays until the instance is collected or an event on that property consumes it; a later user edit that sets exactly the expected value is then not captured.
10. If `binary::write` fails on the payload, `outgoing` returns `None` and the window is sent nothing for that journal entry, without a note.
11. The CLI keeps no record of what it sent a window and reads nothing from `applied`, so a patch a window failed to apply in part (`outcome.failed`) is only reported in that window's widget.

### `tether serve`: an edit in Studio reaches the files

One edit made in a live Studio [window](#window): the plugin notices it, sends it as a [change message](#change-message), the CLI turns it into a [proposal](#proposal), fits it to what the project allows, accepts it into the [tree](#tree), answers the window with [settled](#settled) and puts back whatever was refused, and some time later writes the affected files. It leaves behind the edit in the tree, every other live window updated, the files on disk rewritten to match the tree, and, for each refused step, the window's instance put back.

#### Studio to files: in and out

| | |
| --- | --- |
| Trigger | A property, name, attribute or tag edit, an insertion, a deletion or a re-parenting of an [instance](#instance) in a window whose [mode](#mode) is not `files` and that is live. |
| Plugin reads | Engine signals; the [binding](#binding); the reference properties per class sent in `welcome`. |
| Wire, plugin → CLI | One `change` [frame](#frame) per flush, with a [payload](#payload) of shallow [copies](#copy). |
| Wire, CLI → plugin | A `patch` when a step was refused; then one `settled`; then one [notice](#notice) per refusal note; later, `notice`s for write problems. |
| CLI writes | The tree and one [journal](#journal) [entry](#entry); files under the project folder (`.luau`, `.rbxm`, `.meta.json`, `.gitkeep`) and empty folders removed. |
| Terminal | `warn: <note>` on stderr for each write note. `error: Studio: <problem>` when the change cannot be read, after which the [client](#client) is dropped. |
| Ends | The flow has no exit; the loop goes on. |

#### Studio to files: walkthrough

##### In the plugin

1. **`Capture.arm(setting)`** (plugin/Capture.luau), called by `handlers.welcome` in plugin/Session.luau unless the welcome's mode is `"files"`. It starts [capture](#capture): connects four signals that fill sets between flushes, and a loop that flushes every `SECONDS_BETWEEN_FLUSHES` = 0.2 s. `setting` holds `refs` (class → reference property names, from `welcome.refs`, built by `reflection::classes_with_references`: every canonical, script-readable `Ref` property of the class or its superclasses except `Parent`), `send` (Session's framer) and `revision` (a function returning the last revision Session got from `bind` or `patch`).

   <details>
   <summary><code>arm(setting):</code></summary>

   ```text
   arm(setting):
       stop()                                   # disconnect, clear every set, forget the terrain's bytes, generation += 1
       generation += 1; armed = generation
       game.ItemChanged(instance, property):
           if ignored.change(instance, property): ignore        # plugin/Ignored.luau, from welcome.ignored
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

   </details>

   What each signal is for:

   | Signal | Catches | Why it is needed |
   | --- | --- | --- |
   | `game.ItemChanged` | Any property or `Name` set on any instance in the place. | The one place-wide report of property edits. `Parent` is skipped because the two descendant signals handle re-parenting. |
   | `game.DescendantAdded` | An unbound instance entering the place (insert, paste, duplicate), and a bound instance entering a new parent. | New instances become `fresh`; a bound instance arriving somewhere is a move candidate. |
   | `game.DescendantRemoving` | A bound instance leaving its parent. | Puts it in both `leaving` and `arriving`, so that the flush can tell a deletion (no synced parent any more) from a re-parenting (it arrived under a bound parent). |
   | `Selection.SelectionChanged` → `watchSelection` | The selection. | Attributes and tags are captured only for selected instances: each selected bound instance gets an `AttributeChanged` connection that marks it dirty, and its tags (joined with `"\0"`) are remembered and compared at every flush. `ItemChanged` is not relied on for them; the repo README says Studio does not announce them as it does properties. Instances leaving the selection are disconnected. |

   Writes the plugin made itself (applying a `patch`) are recognised in two ways, so they are not sent back as an [echo](#echo):

   1. An [expectation](#expectation): `Apply` calls `expect.wrote(instance, property, value)` for each property, `Source` and `Parent` it sets (plugin/Expect.luau). `expect.explains(instance, property, value)` consumes the one expectation held for that pair and answers whether the current value equals it (`nil` is stored as a frozen sentinel `NOTHING`). Only the latest write per pair is held; the table is weak-keyed.
   2. A settled parent: `binding.settle(instance)` records the id of the instance's current parent (`binding.parentId`). `Apply` settles every instance it places, so when such an instance shows up in `arriving` its recorded parent equals its current one and it is not a move.

2. **`Capture.go(fixed)`** (Capture.luau), called by `handlers.joined` unless the mode is `"files"`. Stores the [wire anchors](#wire-anchor) resolved during the pull in `anchors`, takes the bound terrain's bytes as the baseline of `Terrain.changed` (`Terrain.remember`), sets `live = true`, and calls `watchSelection()`. From arming until `go`, the sets fill but `flush` returns at once.

3. **`flush()`** (Capture.luau), every 0.2 s. Turns the sets into one `change`. It does nothing while not live or while `awaiting` holds the sequence number of a change not yet answered by `settled`, so a window has at most one change in flight and everything that happens meanwhile accumulates.

   <details>
   <summary><code>flush():</code></summary>

   ```text
   flush():
       if setting == nil or not live or awaiting != nil: return
       if workspace.Terrain is bound and Terrain.changed(it):  # serializes, at most once per interval
           return if capture was stopped meanwhile
           dirty[workspace.Terrain] = true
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

   </details>

   - `isSynced(i)`: `i` has a parent, the parent is bound, and `i` is a descendant of `game`.
   - `takesRoot(i, taken)`: false when `i` is [never synced](#never-synced) (`neverSynced.is`: `Archivable` off, class `Terrain`, `StarterPlayerScripts`, `StarterCharacterScripts` or `TouchTransmitter`, or `Workspace.CurrentCamera`) or [left alone](#leave-alone); false when it has no parent or is outside `game`; when its parent is bound, true unless the parent is left alone; otherwise true only if the parent was taken earlier in this flush. The repeat loop exists because `fresh` is a set with no order: a child can be visited before its parent is taken.
   - A fresh instance not taken in the flush it arrived in is dropped from `fresh` and never sent.
   - Removals list only the topmost removed instance of each removed subtree; the CLI removes the subtree.
   - A wire anchor is never removed, moved or copied, so property edits to services and other wire anchors never leave Studio.
   - Each new instance gets a [provisional id](#provisional-id): negative, counting down from -1 for the life of the plugin, bound at once so that its children, its references and later moves can name it. Its children's `parent` is therefore the parent's provisional id.
   - `scheduler.breathe()` (plugin/Scheduler.luau, the [scheduler](#scheduler)) yields a frame (`task.wait()`) whenever more than `SECONDS_OF_WORK_A_FRAME` = 0.004 s have passed since `scheduler.begin()` or the last yield. It is called after each copy.

4. **`copy(instance, parentId)`** inside `copyChanged`, a step of `flush`. Makes one shallow copy and lists it.

   <details>
   <summary><code>copy(instance, parentId):</code></summary>

   ```text
   copy(instance, parentId):
       copied = instance if it is a Terrain             # serialized as it is, children and all
                else shallowCopy(instance) or return   # a failed copy is skipped without a word
       copies += copied                                # only shallow copies are destroyed after sending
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

   </details>

   A copy carries the instance's own properties, name, `Source`, attributes and tags, never its children (the terrain, serialized as it is, carries them too, and the CLI ignores them): `Source`, attributes and tags are set on it by hand after `Instance.fromExisting`. References are sent beside it as ids, because each copy is serialized without the instances it points at; `0` means "points at nothing, or at something unbound".

5. **`send(header, payload)`** (Session.luau) encodes the frame with `frame.encode` (plugin/Frame.luau): a 4-byte little-endian length of the JSON header, the header from `HttpService:JSONEncode`, then the payload bytes. The fields are listed in [The `change` message](#the-change-message).

##### In the CLI

6. **`Session::studio` → `Session::heard`** (cli/src/commands/serve.rs). The endpoint posts the frame as `Event::Message { client, bytes }`; how it gets there is [`tether serve`](#tether-serve). `heard` builds a `Setting` (project name, mode, [authority](#authority), built place, whether another window is live) and calls `Client::received`. An `Err` prints `error: Studio: <problem>` to stderr, sends `notice { level: "error", text: <problem> }` and removes the client.

7. **`Client::received`, `FromPlugin::Change`** (cli/src/server/client.rs). Ignores the change (`Ok(None)`, and no `settled` is sent) when the client is not `Live` or the serve mode is `Mode::Files`; the plugin never arms capture in files mode. Otherwise calls `change::proposal`.

8. **`change::proposal(change, payload, tree)`** (server/change.rs). Builds the [proposal](#proposal): a [patch](#patch) against the plugin's [base](#base), the [fragment](#fragment) holding the copies, and a [receipt](#receipt) of the provisional ids.

   <details>
   <summary><code>changed(change, payload, tree):</code></summary>

   ```text
   changed(change, payload, tree):
       fragment = Fragment::empty() if payload is empty
                  else binary::fragment(binary::read(payload)?)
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

   </details>

   - `binary::read` errors (a payload that is not a binary model) end `received` with that error; its losses are owned by [Reading the project](#model-files-the-reader-cannot-fully-decode). `mark_unknown` gives every fragment instance of a class with a [lost](#lost) property that property as one of its [unknown properties](#unknown-properties).
   - A new instance under another new instance is moved under its parent's node inside the fragment, so each new subtree is one `Added` whose root's parent is a real id.
   - A copy of an existing instance is compared alone, without children: `compare_alone` and `toward_tree` are owned by [Accepting a patch](#comparing-the-tree-with-a-fragment). Only the `updated` steps of their patch are kept: a name that differs becomes `Updated.name`, each differing property a `Set`.

9. **`Files::fitted(tree, &mut patch)`** (cli/src/files/write.rs), called by `heard` before acceptance. Removes from the patch what the files cannot hold, and returns `Fitted { rejected, notes }`: the [rejected](#rejected) steps to put back and the notes for the window. The rules are in [What Studio may not change](#what-studio-may-not-change).

10. **`Core::accept(client.origin(), proposal.base, proposal.patch, &mut proposal.fragment)`**. Owned by [Accepting a patch](#accepting-a-patch). The [origin](#origin) is `Origin::Client(n)`. `heard` appends `fitted.rejected` to the [accepted](#accepted) result's `rejected`.

11. **`Client::settled(receipt, tree, rejected, now)`** (client.rs), `Receipt::Live` half. Answers the change and puts back every refused step.

    ```text
    settled(Receipt::Live(proposed), tree, rejected, now):
        restored = Sent::default()
        for r in rejected:
            Set { id, property } -> restored.updated += SentUpdate { id, renamed: false, properties: [property] }
            Rename { id }        -> restored.updated += SentUpdate { id, renamed: true, properties: [] }
            Removal { id }       -> restored.added += id
            Move { id }          -> restored.moved += (id, tree.parent(id))   if it has one
            Addition { root, name } -> restored.destroyed += the provisional id whose node is root
                                       gone += name
            Missing { .. }       -> nothing
        patch(restored, now, tree)                     # one `patch` message, or none when it is empty
        send settled { seq: proposed.seq,
                       ids: [(provisional, tree.id_of(node) or 0) for (provisional, node) in proposed.ids] }
        for name in gone: notice warn "<name> was added under an instance that is gone, so it was removed"
    ```

    The restoration goes before `settled` because the window finds what it added by provisional id only until `settled` unbinds it: `outgoing` lists `destroyed` after the real ids in the patch's `removed`, and `Apply` destroys it as it destroys any removed instance. Since `Apply` moves before it removes, an existing instance moved into a destroyed addition is moved back out first (its `Move` was rejected too, its new parent having never entered the tree).

    A new instance gets its real id when acceptance added its node to the tree (nodes keep their referents when moved into the tree). It gets `0` when its step was dropped by `fitted` or by `accept`. The restoration is sent as an ordinary `patch` at revision `now`: a restored property carries the tree's value (or the class default when the tree has none, and is skipped when there is neither), a restored rename carries the tree's name, a restored removal re-sends the whole subtree with its existing ids, a restored move names the tree's parent. How `outgoing` encodes them, including [carriers](#carrier), and how the plugin applies them is [Files to Studio](#the-patch-message).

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

    An instance answered with `0` that the restoration did not destroy (one `fitted` dropped) stays in Studio, unbound: later edits to it are not captured, and instances added under it are not taken.

13. **Notes to the window.** `heard` sends each `fitted` note to the same client as `notice { level: "warn", text }`, after the restoration `patch` and `settled`. They reach neither the terminal nor other windows.

14. **`Files::reflect(tree, &accepted.applied, Instant::now())`** (write.rs). Marks what must be rewritten; writes nothing. See [Marking what to write](#marking-what-to-write).

15. **`Session::forward(&accepted.applied)`** (serve.rs). Sends the new journal entry to every other live window and marks the [sourcemap](#sourcemap) stale when an instance was added, removed, moved or renamed. Forwarding is [Files to Studio](#tether-serve-a-saved-file-reaches-studio); the window that made the change is skipped because `Client::entry` ignores entries of its own origin.

##### The write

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

17. **`Files::write(tree, revision)`** (write.rs). Lays out what the [queue](#queue) names, writes each file through `put`, then deletes what is no longer wanted. Step by step in [Files::write](#fileswrite).

18. **Echo from the watcher.** The file watcher reports tether's own writes like any other change. `Files::changed` (cli/src/files.rs) drops a report of an existing file whose content hash equals the hash `put` recorded in [seen](#seen), and a report of a path that no longer exists, is not in `seen` and belongs to no source (which is what a file or folder `write` deleted looks like). Anything else reported, such as a folder `write` created, is reread as described in [Files to Studio](#tether-serve-a-saved-file-reaches-studio). In `Mode::Studio` there is no watcher at all.

#### The `change` message

Header (JSON), as `FromPlugin::Change(wire::Change)` (cli/src/wire.rs):

| Field | Type | Meaning |
| --- | --- | --- |
| `type` | `"change"` | |
| `base` | [revision](#revision) | The last revision the plugin got from `bind` or `patch`. `settled` carries no revision, so the base does not move on the plugin's own accepted changes. Used by `Core::accept` to find what other origins changed since. |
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

#### What Studio may not change

`Files::fitted(tree, patch)` (write.rs) applies these rules in this order. A [pinned](#pinned) instance (`Files::is_pinned`) is one whose recorded [source](#source) has `Form::Project` (a [node](#node) declared in the [project](#project) file without `$path`) or whose path is a `$path` of the project file.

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
| `updated.properties` | the source is not `Form::Project` | every `Set` drained | `Set { id, property }` per property | `<path> is declared in the project file, so its properties were put back` |

An `updated` with no source of its own (an instance inside a model file) is kept as it is. An `updated` left empty is dropped. Consecutive equal notes are collapsed (`Vec::dedup`).

Consequences: an instance added directly under a service or any other node declared in the project file without `$path` is never saved, since that node's source has `Form::Project`. It stays in Studio and is answered with id `0`. A dropped addition is not put back in Studio; a refused move, removal, rename or property edit is.

#### Studio to files: notes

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

### `tether unpack`

Writes a place file into the [project](#project)'s files. It is a Studio-wins first sync ([First sync](#tether-serve-the-first-sync)) in which the place file stands in for Studio: the same anchors, the same instances left out, the same comparison, the same `fitted` rules and the same question in the terminal. No Studio and no plugin are involved. It differs in one way: it also takes the anchors' own properties and attributes, which a first sync never uploads, because the plugin cannot copy a service and a third of service properties cannot be read by script. A place file holds them all.

Its uses are moving a project to tether from files tether cannot read, such as a Rojo fork's format (build the place with the old tool, delete the files under the project's `$path` folders, and unpack), and bringing service properties edited in Studio into the files (save the place to a file and unpack it with `--services-only`).

#### `tether unpack`: in and out

- Arguments: `--input FILE` (required), `--project FILE` (default `default.project.json` in the current folder), `--yes`, `--services-only`.
- Read: the project file and everything it points at ([Reading the project](#reading-the-project)), and `FILE`.
- Written: the project's files, through the files view's write path ([Writing files](#writing-files)). `FILE` is not changed.
- Ends:
  - Success: `Unpacked <FILE>: <n> files written, <m> deleted.` on stdout, exit code 0.
  - Failure: `error: <problem>` on stderr, exit code 1. Declining the question ends with `error: nothing was unpacked`, with no file changed.

#### `tether unpack`: walkthrough

1. **Parse the arguments.** As for `build` ([`tether build`](#tether-build), step 1), with `allowed = ["--project", "--input", "--yes", "--services-only"]`. A missing `--input` is `` `tether unpack` needs --input FILE ``.

2. **Read the project.** `commands::unpack::unpack` (`cli/src/commands/unpack.rs`) loads the project and refuses one whose root is not a `DataModel`, with the same wording as `serve`. Then `commands::read(project, Authority::Studio)` and `warn_of_what_was_lost`, as in `build`. A project with files tether cannot read stops here; that is why a migration deletes them first.

3. **Read the place.** `binary::read`, then each [lost](#lost) property is printed as `warning: <FILE>: <Lost::says()>`, then `binary::fragment` makes the [fragment](#fragment) and marks those properties [unknown](#unknown-properties) on every instance of their class, as an upload from Studio is.

   A place built by Rojo can carry Rojo's [link](#link) attributes, which tether keeps out of Studio. `without_links` turns them into references with `links::resolved(place, elsewhere: none)` ([Reading the project, Links](#links)), which also removes every `Rojo_Id`, and then removes the `Rojo_Target_<Property>` attribute of each reference left unresolved (`links::unpoint`). Unless that property already holds a reference, it prints one of:

   - `warning: <FILE>: <path>.<Property> points at an instance that is not in the place, so it is left unset`
   - `warning: <FILE>: <path>.<Property> points at an id that <n> instances share, so it is left unset`

   The files then carry link attributes only where a reference crosses files, with ids the writer gives.

4. **Walk the place.** `place::walk(tree, fragment)` (`cli/src/place.rs`) does in Rust what the plugin's `Upload.pull` does in Studio ([First sync](#tether-serve-the-first-sync), step 8):

   <details>
   <summary><code>walk(tree, place):</code></summary>

   ```text
   walk(tree, place):
       camera = the Ref in the place's Workspace's CurrentCamera, if any
       for anchor in join::anchors(tree):             # the anchors a pull asks for
           found = resolved(place, anchor.path), or: absent += anchor.id; continue
           roots = children of found, without:
               a service, when found is the place's root
               a child whose name anchor.names lacks, when anchor.open
               a never-synced child, unless it is a Terrain and anchor.terrain
           bound += Pair { id: anchor.id, node: found }
           prune(root) for each root                         # destroys never-synced descendants
           anchored += Anchored { id: anchor.id, roots }

   resolved(place, path):
       at = the place's root
       for step in path: at = the first child of at whose class is step.class,
                              else the first whose name is step.name, else none

   never synced: Archivable is false, the class is Terrain, StarterPlayerScripts,
                 StarterCharacterScripts or TouchTransmitter
                 (CLASSES_NEVER_SYNCED_LUAU_LEAVES_OUT), or it is the camera
   ```

   </details>

   - `resolved` uses one rule at every level. In Studio, a step directly under `game` is `GetService`, which finds a service even when the place never saved it; in a file, a service is there only if it was saved.
   - Every anchor in `absent` is printed as `warning: <tree path> is not in <FILE>, so its files are left as they are`. Nothing under it is compared or removed.
   - The list of never-synced classes must match `CLASSES_LEFT_OUT` in `plugin/NeverSynced.luau`. A place saved by Studio holds no instance with `Archivable` off, so that rule only matters for files written by other tools.

5. **Compare.** `compare::compare_anchors(tree, fragment, walk.anchored)` ([Accepting a patch](#accepting-a-patch)) compares what is below the anchors; with `--services-only` it is skipped, so every other file stays as it is. Then `own_properties(tree, fragment, walk.bound)` compares the anchors themselves with `compare::compare_alone`, keeping only property differences: an anchor's name is the project's, and a reference property is dropped, since a meta file cannot hold one. Both go into one difference, and `difference.toward_tree(tree, fragment)` makes the patch. Extras under an open node are dropped, as in a first sync.

   An anchor stored as a directory takes its properties into its `init.meta.json` ([Writing files](#writing-files)), where defaults are left out. An anchor declared in the project file without `$path` has no file to take them, so `fitted` refuses them in step 6 and the project file is left as it is.

6. **Fit and ask.** `files.fitted(tree, patch)` takes out what the files cannot hold; each note is printed as `warning: <note>`. The notes say "from Studio", because `fitted` is worded for `serve`. Unless `--yes` was given, `commands::agrees_to` lists the files at stake and asks, with the lead `<FILE> differs from the files, and the place wins.` and, when nobody can be asked, `Pass --yes to allow it.` ([First sync, The confirmation in the terminal](#the-confirmation-in-the-terminal)).

7. **Apply and write.** `core.accept(Origin::Client(0), revision, patch, fragment)`. The origin is `THE_PLACE_FILE`; the core's authority is Studio and the base is the current revision, so nothing is rejected. Then `files.reflect` queues the writes and `files.write` performs them at once, without the quiet period `serve` waits for. Each write note is printed as `warning: <note>`.

#### What it shares, and where it differs from serve

| | `serve`, Studio wins | `unpack` |
| --- | --- | --- |
| Which instances | The plugin walks Studio. | `place::walk` walks the file, by the same rules. |
| The anchors' own properties | Files to Studio only. | Taken from the file. |
| An anchor the place lacks | Warned in the Tether window. | Warned on stderr. |
| Rejections | Put back in Studio. | Nothing to put back; the notes are printed. |
| Afterwards | Live sync. | Exits. |

## Part 3: Terms

Every term of art, defined once and grouped by the system it belongs to.

### Terms: the project and its files

#### project

The parsed project file (`project.rs` `Project`): its `name` (the folder's name when missing or empty), the canonical path of the `file`, its `folder`, the root `tree` of [nodes](#node), `emit_legacy_scripts` (true unless the file says otherwise), the ignore globs, the `models` globs from `syncbackRules`, and the warnings collected while parsing.

#### node

One object in the project file's `tree` (`project.rs` `Node`): `$className`, `$path` (made absolute), `$properties`, `$attributes`, `$ignoreUnknownInstances`, and its child nodes in file order.

#### project key

The FNV-1a 64-bit hash of the canonical project file path (`Project::key`). It picks the port the [endpoint](#endpoint) tries first, names the folder of the [cached place](#cached-place), and is what the plugin reconnects by.

#### inferred class

The class a [node](#node) takes from its own name when it has no `$className`: under `DataModel`, a name the reflection database tags as a service; under `StarterPlayer`, `StarterPlayerScripts` or `StarterCharacterScripts`. Only a node without `$path`, or whose `$path` is a plain directory, can get one (`files/read.rs` `inferred`).

#### view

One of the things kept in step with the [tree](#tree): the [files view](#files-view) and each [window](#window). A view proposes [patches](#patch) to the [core](#core) and is told what was [applied](#applied). Views never call each other; the serve loop passes results between them. Unrelated to `widget.View`, the table of status fields the plugin's window is shown.

#### files view

`Files` (`files.rs`): everything the CLI remembers about the disk. `sources` maps each [id](#id) to its [source](#source), `by_path` maps back, `seen` is described under [seen](#seen), `in_step_at` holds for each id the [revision](#revision) at which its files last agreed with the tree, and beside those sit the `$path`s the project names, the write [queue](#queue), the [links](#link) and the [lost](#lost) properties.

#### source

`forms::Source { form, path, init }`: where one instance lives on disk. Only an instance with files of its own has one; the instances inside a model file do not, and are reached through the nearest ancestor that has one.

#### form

How an instance is stored (`forms::Form`): `Project` (declared in the project file, no file of its own), `Directory`, `Script(kind)`, `Model`, `Json` or `Text`.

#### nested

A source whose `init` is set: the instance is a folder holding an [init file](#init-file). The source's `path` is the folder, and `init` is that file's name. A source read from disk names the file found there (`init.lua` stays `init.lua`); a source the [layout](#layout) produces names it `init` plus the form's own ending (`Form::init`), which for a script is always a `.luau` one.

#### kind

What a file's name says the file is (`forms::Kind`): `Script(script kind)`, `Model` or `Meta`. Decided by its [ending](#ending). Not the same as [form](#form), which belongs to an instance.

#### ending

The suffix of a file name that decides its [kind](#kind). `forms::named` tries the 15 entries of `ENDINGS` in order, longest rules first (`.server.luau` before `.luau`), and takes the first that leaves a non-empty [stem](#stem).

#### init file

A file whose [stem](#stem) is `init` and whose [kind](#kind) is a script or a model. It turns the folder holding it into that instance; the folder's other entries become the instance's children. Two in one folder is an error.

#### stem

A file name without its [ending](#ending); for a [nested](#nested) instance, the folder's name. Reading takes the instance's name from the stem unless a [meta file](#meta-file) gives a `name`. Writing goes the other way: `names::stem` turns a name into a stem every filesystem accepts.

#### alias

A name a `.luaurc` file gives a folder under `aliases`, used in a string require as `@name/...`. `requires::Aliases` reads them; an alias whose folder is in the tree is an `InGame { name, path }`, the path being the instance's names below the root joined with `/`. See [Require aliases](#require-aliases).

#### meta file

`<stem>.meta.json` beside a script, or `init.meta.json` inside a folder. Fields: `className` (only for a folder with no init file), `name`, `properties`, `attributes`, `ignoreUnknownInstances`. A meta file beside a `.rbxm` is not read.

#### pinned

`Files::is_pinned`: the instance's [source](#source) has the `Project` form, or its path is a `$path` in the project file. A pinned instance keeps its recorded form and path when files are written, and Studio may not remove, move or rename it.

#### open node

An [id](#id) in `Tree.open`. A project node without `$path` is open unless it says `"$ignoreUnknownInstances": false`; a `$path` node or a meta file makes its instance open only with `true`. Under an open node the first sync leaves Studio's extra instances alone instead of destroying them, and the files take no new children from Studio.

#### entry

A path whose reading produces one instance and everything below it: a script file, a model file, or a directory. `Files::entry_of` maps a changed path to the entry that must be reread, and `Reader::at` reads it. Not a [journal entry](#journal-entry).

#### seen

`Files.seen`: path to the hash of the bytes tether last read from or wrote to that path. It is tether's test of ownership: a watcher report whose hash is unchanged is dropped (see [echo](#echo)), only seen paths are ever deleted, and an existing file that is not seen is never overwritten.

#### echo

A write reported back to the one who made it. On the CLI, the watcher reporting a file tether just wrote, recognised through [seen](#seen). In the plugin, an engine signal for a write the plugin itself made, recognised through an [expectation](#expectation) or the parent recorded in the [binding](#binding).

#### described

`read::Described`: the result of reading an [entry](#entry) or a [node](#node) before ids exist. It holds the `root` as an instance builder, the [sources](#source) keyed by [referent](#referent), the [unknown properties](#unknown-properties), the open marks, the [lost](#lost) properties, and the hashes to record as [seen](#seen).

#### arriving

`files::Arriving`: the [sources](#source) and [links](#link) of instances a [change](#change) adds, keyed by [referent](#referent) because the instances have no [id](#id) until the patch is accepted. `Files::settled` turns them into records by id.

#### change

`files::Change { base, patch, fragment, arriving }`: what the files view proposes after reading. The first read gives one whose patch adds the whole project; each reread gives one for its [entry](#entry). Not the [change message](#change-message) a window sends.

#### covering

`watch::covering`: a list of paths, sorted and de-duplicated, with every path inside another kept path dropped. It gives the folders to watch and the entries to reread.

#### batch

The sorted, de-duplicated list of paths the watcher thread reports at once. A batch closes 30 ms after the last path (`QUIET_FOR`) or 250 ms after the first (`LONGEST_BATCH`), whichever comes sooner (`files/watch.rs`).

#### link

A reference between instances that live in different files, stored as attributes: `Rojo_Id` on the target, `Rojo_Target_<Property>` on the instance that points. Reading turns the pair back into a reference and removes the attributes (`links::resolved`), taking the nearest holder when several instances carry the id; writing adds them (`links::mark`, `links::point`). The id tether gives a new link is the target's tree [referent](#referent) as text.

### Terms: model files

#### lost

`binary::Lost { class, property, why }`: a property a model file holds that the reader could not decode. `why` is `UnknownType(type id)` for a value type the reader does not know, or `Refused` for a property that had to be [stripped](#stripped). `Files.lost` pairs each with its file.

#### unknown properties

For one instance, the names of properties that exist in its file or in Studio but could not be read. Kept as `Tree.unknown` by [id](#id) and `Fragment.unknown` by [referent](#referent). They are never compared and never set by an update, so they cannot by themselves cause a write.

#### forgotten

A property rbx-binary refused once because its saved type did not match the reflection database. `binary.rs` removes it from a private copy of the database, after which a file's value is kept in the type it was saved as. The list lasts for the process.

#### stripped

A property still refused after being [forgotten](#forgotten). Its property chunk is cut out of the bytes before they are deserialized, and it is recorded as [lost](#lost) with `Refused`. The list lasts for the process and is applied to every later read.

#### in-place patch

`binary::patch::patched(original, edits)`: replaces only the property chunks whose values were edited and keeps every other chunk byte for byte. Used only for a model file that holds [unknown properties](#unknown-properties), where a full rewrite would drop them.

### Terms: the tree

#### core

`Core { tree, journal, authority }` (`core.rs`): the one owner of the instances. Every change, from any [origin](#origin), goes through `Core::accept`.

#### tree

`core::tree::Tree`: an rbx-dom `WeakDom` whose root is the [holder](#holder), with maps between [ids](#id) and [referents](#referent), the [unknown properties](#unknown-properties) by id, the set of [open](#open-node) ids, and the next id to give out.

#### instance

One Roblox instance in the tree or in a [fragment](#fragment): a name, a class, properties and children (rbx-dom's `Instance`).

#### id

A `u64` the tree gives an instance when it is added (`Tree::add`). Ids count up from 1, parent before children and depth first, so an added subtree holds consecutive ids. An id is never reused, and a move keeps it.

#### holder

The `Folder` at the root of the tree's dom, with id `HOLDER` = 0. It is never returned as an instance; the project's root is its first child. Every [fragment](#fragment) has its own holder, whose children are the subtrees to add.

#### referent

rbx-dom's `Ref`, the identity of an instance inside one dom. A referent survives the move from a [fragment](#fragment) into the tree, which is how instances a patch adds are matched to their new [ids](#id) afterwards.

#### fragment

`Fragment { dom, unknown, open }`: the instances a [patch](#patch) adds, as a dom under its own [holder](#holder), with their [unknown properties](#unknown-properties) and open marks keyed by [referent](#referent).

#### patch

`Patch { added, moved, removed, updated }`: a proposed change to the tree. `added` names a parent [id](#id) and a root in the [fragment](#fragment). `moved` names an id and its new parent, which may itself be one of the added roots. `removed` is a list of ids. `updated` names an id with a new name, property values to set or clear, and replacements for its [unknown properties](#unknown-properties) and open mark.

#### applied

`Applied { added, moved, removed, updated }`: what `Tree::apply` really changed. `added` holds the root ids, `moved` each id with its old and new parent, `removed` each root with its parent and every id that left with it, `updated` each id with its old name if it was renamed and the properties whose values differ from before.

#### accepted

`Accepted { revision, applied, rejected }`: the result of `Core::accept`. `revision` is set only when something was [applied](#applied).

#### rejected

`Rejected::{Set, Rename, Removal, Move, Addition, Missing}`: one step of a patch that did not happen. The [origin](#origin) is expected to put its side back. `Core::accept` names every step whose outcome the tree does not show afterwards; [fitted](#fitted) adds the steps the files cannot hold.

#### revision

A `u64` that starts at 0 and goes up by one each time the [journal](#journal) records an accept that changed something.

#### journal

`Journal` (`core/journal.rs`): the last 16,384 [journal entries](#journal-entry) and the current [revision](#revision). `Core::accept` consults it to find what other origins changed since a patch's [base](#base).

#### journal entry

`Entry { revision, origin, applied }`: one accept that changed something. Not a files [entry](#entry).

#### base

The [revision](#revision) a [patch](#patch) was written against. A conflict is a [journal entry](#journal-entry) from another [origin](#origin) with a later revision that touched the same thing. A base older than the oldest kept entry conflicts with everything.

#### origin

`Origin::Files` or `Origin::Client(number)`: who proposed a patch. Each [window](#window) is its own origin. An origin's own journal entries never conflict with it, and are not sent back to it.

#### authority

`Authority::Studio` or `Authority::Files`, from `--auth`. A patch from the side with authority skips the conflict checks on updates and removals (`Core::wins`); every window counts as the Studio side. It also decides a two-way first sync.

#### difference

`compare::Difference { pairs, missing, extra, differing }`: the result of comparing part of the tree with a [fragment](#fragment). `missing` are tree ids with no counterpart, `extra` are fragment subtrees the tree lacks, `differing` are [pairs](#pair) whose name or properties differ. `toward_tree` turns it into a [patch](#patch).

#### pair

`Pair { id, node }`: a tree [id](#id) and a fragment node taken to be the same instance. Siblings are paired by name and class, in order of appearance.

### Terms: writing files

#### queue

`write::Queue`: what `Files::reflect` marks for rewriting between one write and the next. It holds the [whole anchors](#whole-anchor), the [alone owners](#alone-owner), the [touched](#touched) owners, renamed instances, owners whose file gained or lost instances, the property edits by owner, the [doomed](#doomed) sources, and the times of the first and last mark.

#### whole anchor

An id in `Queue.whole`: the topmost instance whose [form](#form) may change because of an edit below it, so its whole subtree is laid out again. `Files::anchor` climbs from the edited instance until it reaches a [pinned](#pinned) instance, the root, or an instance whose parent is stored as a directory or declared in the project file. Not a [wire anchor](#wire-anchor).

#### alone owner

An id in `Queue.alone`: an instance whose own files are rewritten without laying out its subtree again. Property edits mark the nearest ancestor that has a [source](#source).

#### touched

`Queue.touched`: owners whose contents changed. When a subtree is laid out again, an instance that keeps the same file is rewritten only if it is touched.

#### doomed

`Queue.doomed`: the [sources](#source) of removed or moved instances. Their paths are deleted at the next write unless that write places something there.

#### layout

`layout::Layout`: the rules that decide each instance's [form](#form), path and [stem](#stem) from the tree, the recorded sources, the project's `$path`s and the renames. `standing` lays out a [whole anchor](#whole-anchor)'s subtree; `alone` gives one instance's own source.

#### placed

`layout::Placed { id, source }`: one instance and the [source](#source) the [layout](#layout) has just given it.

#### fitted

`Fitted { rejected, notes }`, from `Files::fitted`: what was taken out of a window's patch because the files cannot hold it. That is additions under a parent that takes no children, removals, moves and renames of [pinned](#pinned) instances, and property sets on instances declared in the project file.

#### at stake

`AtStake { deleted, overwritten }`, from `Files::at_stake`: the files a Studio-wins first sync would delete and the model files it would rewrite. The lists shown before the terminal asks `Go ahead? [y/N]`.

### Terms: the server and the wire

#### endpoint

The HTTP server on `127.0.0.1` (`server/endpoint.rs`). Its port is the first free one of the 16 from 34900, starting at `34900 + key % 16`. It answers `GET /hello` and upgrades `GET /socket`, and refuses any request with an `Origin` or with a `Host` that is not this machine and port.

#### hello

Two things. The `/hello` answer is the JSON the [endpoint](#endpoint) gives a [sweep](#sweep): `{ tether, protocol, project, key, launch }`. The `hello` message is the first [frame](#frame) a plugin sends on its [socket](#socket): `{ protocol, launch, place, resume }`, where a held window's `resume` is `{ session, revision, awaiting }` ([A window resuming](#a-window-resuming)).

#### sweep

The plugin asking `GET /hello` on all 16 ports at once and keeping the answers that are tether's, sorted by port (`Bridge.sweep`). Repeated every 3 seconds while not connected.

#### socket

The WebSocket on `/socket` (`server/socket.rs`). A reader thread turns its messages into [events](#event); a writer thread drains the [outbox](#outbox). A message may be at most 256 MiB.

#### event

What reaches the serve loop's one inbox. From a connection thread: `Opened { client, outbox }`, `Message { client, bytes }` or `Closed { client }`. From the watcher: a [batch](#batch) of paths.

#### outbox

The channel whose messages a [socket](#socket)'s writer thread sends. The [client](#client) holds the only sender, so dropping the client closes the socket once what is queued has gone out.

#### frame

One message on the socket: a 4-byte little-endian length, a [header](#header) of that length, then the [payload](#payload) (`wire.rs`, `Frame.luau`). Not a WebSocket frame.

#### header

The JSON object at the start of a [frame](#frame). Its `type` names the message; the other fields are that message's.

#### payload

The bytes after the [header](#header): instances in Roblox's binary model format, which the header's fields refer to by position. Empty when the message carries no instances.

#### client

`server::client::Client`: the CLI's half of one [window](#window). It holds the connection number, the [outbox](#outbox), the [state](#state), and what it asked the window to walk. Its [origin](#origin) is `Origin::Client(number)`.

#### window

One Studio place whose plugin holds a [socket](#socket) to `serve`.

#### session

In the CLI, `commands::serve::Session`: everything the serve loop owns, which is the project, the [core](#core), the [files view](#files-view), the [clients](#client), the [built](#built) place, the [mode](#mode) and the kept sourcemap. The plugin's `Session.luau` is the other end's lifecycle, and `welcome.session` is only the connection number.

#### state

`Client.state`: `Greeting` (nothing heard yet), `Walking` (asked for [shapes](#shape)), `Fetching` (asked for [spans](#span), holding the matching), `Settling` (Studio's place proposed to the core), `Resuming` (a dropped window's session taken over, waiting for `ready`) or `Live`.

#### setting

`Setting { project, mode, authority, built, another_is_live }`: what the serve loop tells a [client](#client) about the session with each message it hands over.

#### mode

`Mode::TwoWay`, `Files` or `Studio`, from `--mode`. `Studio` does not start the file watcher. `Files` makes the CLI drop [change messages](#change-message) and the plugin not arm [capture](#capture). `Files` and `Studio` also decide the first sync's winner themselves.

#### notice

`{ type: "notice", level, text }`: a line for the plugin's window, level `warn` or `error`. The window keeps the latest 20. An `error` also stops the plugin from reconnecting by itself.

### Terms: the first sync

#### welcome

The CLI's answer to the `hello` message: `{ protocol, project, session, mode, refs, ignored, resumed }`, where `session` names this `serve` and the window, `resumed` (`{ resend }`) is present only when the window resumed a session, `refs` maps each class to its reference properties, so the plugin knows which properties to send as ids, and `ignored` maps each class to the properties whose changes capture skips. A class's lists hold what it declares; `Ignored.change` adds what a class inherits by asking `IsA` of each listed class, once per class name.

#### pull

The CLI asking a window to walk its place: the [wire anchors](#wire-anchor) to walk under. The window answers with the [shapes](#shape) of what it walked, never with bytes.

#### joined

`{ type: "joined" }`: the CLI telling a window its join is over, after `bind` and every patch the join sent. The plugin commits the join's undo step ([Undoing a join](#undoing-a-join)). The CLI's client is `Live` from then on.

#### fetch

`{ type: "fetch", wanted: [{ anchor, root, from, to }] }`: the CLI asking a joining window to send the instances at some [spans](#span) of its walks. The window answers `fetched`, whose payload holds them and whose `refs` lists their [outward references](#outward-reference).

#### span

The places `from` up to `to` in the plugin's walk of one root under a [wire anchor](#wire-anchor), counted from 0 (`shape::Span`). A span always covers whole subtrees: every root of an anchor, or everything below one instance.

#### outward reference

A reference from an instance a window sent in `fetched` to one it walked but did not send, which the serialized bytes cannot hold: `{ at, property, anchor, root, place }`, where `at` counts the instances sent. The CLI sets the property to the tree instance matched at that place.

#### wire anchor

`wire::Anchor { id, path, open, names }`: an instance that is [fixed in place](#fixed-in-place), named to the plugin by its path of names and classes from the place's root. The plugin binds it during `pull` and walks its [loose children](#loose-child). The plugin never removes, moves or copies one. Not a [whole anchor](#whole-anchor).

#### fixed in place

A class that is a service, or `DataModel`, `StarterPlayerScripts` or `StarterCharacterScripts` (`reflection::is_fixed_in_place`). Such an instance exists once, where the engine puts it, so it is matched by path and never created, replaced or destroyed.

#### provided

A child Studio always makes under an instance of a class, named for its class, which nothing can create or remove: `StarterPlayerScripts` and `StarterCharacterScripts` under `StarterPlayer`, and `Terrain` under `Workspace` (`reflection::provided_under`). A node read from a folder holds its provided children even when the files lack them ([Reading the project](#reading-the-project), step 4).

#### unrecorded

A tree instance with no source whose parent is stored as a directory (`Files::is_unrecorded`): a [provided](#provided) child nothing has been written to yet. A property edit to it lays it out whole, as an arrival does, so it gets files of its own. A first sync never lets the files win what lies at or below one ([First sync](#tether-serve-the-first-sync), step 12).

#### loose child

A child of a [wire anchor](#wire-anchor) that is not itself [fixed in place](#fixed-in-place). Loose children and everything below them are what a first sync walks, uploads and pairs.

#### walked

`Walked { anchors, paired, left_alone, then_the_files }`: what the CLI keeps of a window's walk until it is bound. For each anchor it holds each place in walk order, as `Place::Matched(id)` (bound by [shape](#shape)) or `Place::Read(node)` (a fragment node Studio sent), with which read nodes were [paired](#pair) with which ids and which are to be left alone.

#### shape

For one walked root, the number of kept children of each instance, in depth-first walk order (`Walk.of`). Two subtrees with the same shape can be matched instance for instance by position.

#### proposal

`Proposal { base, patch, fragment, receipt }`: a window's upload or [change message](#change-message), turned into something the [core](#core) can accept.

#### receipt

What `Client::settled` needs to answer its window once the proposal has been accepted: `Receipt::First(Walked)` for a first sync, `Receipt::Live(Proposed { seq, ids })` for a change.

#### bind

`{ type: "bind", revision, anchors: [{ id, roots }] }`: for every instance the window walked, by position, its [id](#id) or a sentinel ([destroy](#destroy), [leave alone](#leave-alone)), packed as [runs](#runs). After it the window is live.

#### runs

A list of ids packed as `[start, count, start, count, ...]` (`wire::runs`, `Runs.expand`). A positive start counts up for `count` ids; a start of 0 or -1 repeats.

#### destroy

The sentinel `0` in a [bind](#bind): the plugin removes that instance, setting its `Parent` to nil so that undoing the join puts it back. Sent for Studio instances the tree does not have when files win.

#### leave alone

The sentinel `-1` in a [bind](#bind): the plugin neither binds nor destroys that instance, and ignores it from then on. Sent for extras under an [open node](#open-node), and for anything unplaced when Studio wins.

#### launch key

A string unique to one `serve --open` run. It is written as the `TetherLaunch` attribute on `ServerStorage` in the [built](#built) place only, announced in the `/hello` answer, and sent back in the `hello` message, so the window tether just opened connects by itself and is recognised.

#### built

`Built { key, revision, claimed }`: the place `--open` wrote, the [revision](#revision) it was built from, and whether a window has claimed its [launch key](#launch-key). A window that claims it is bound by [shape](#shape), without uploading.

#### cached place

Where `--open` writes the place: `<cache>/<project key as 16 hex digits>/<project name>.rbxl`. `<cache>` is `~/Library/Caches/tether` on macOS and `%LOCALAPPDATA%\tether\cache` on Windows (`studio::cached_place`).

#### lock file

`<place>.lock` beside a place file. `studio::holds_open` reads the first number in it as a process id; if that process is running, Studio is taken to have the place open and `--open` does not open it again. The file's format is an assumption.

### Terms: in Studio

#### binding

`Binding.luau`: the plugin's map between [ids](#id) and Studio instances, with each bound instance's parent id as last agreed with the CLI and the set of instances to [leave alone](#leave-alone).

#### never synced

What `NeverSynced.is` excludes on the Studio side: an instance with `Archivable` off, `Terrain`, `StarterPlayerScripts`, `StarterCharacterScripts`, `TouchTransmitter`, and `Workspace.CurrentCamera`. A `TouchTransmitter` is the `TouchInterest` Studio creates under the handle of a tool or an accessory; `GetChildren` lists it and `SerializeInstancesAsync` leaves it out, so walking it would make the [shape](#shape) of the walk differ from the bytes. A never-synced instance is not walked, uploaded or captured. The one exception is a terrain the tree holds under an anchor ([Syncing the terrain](#syncing-the-terrain)). `StarterPlayerScripts` and `StarterCharacterScripts` are left out only as children: they are [fixed in place](#fixed-in-place), so when the tree holds them, as it does under a `StarterPlayer` read from a folder, they are anchors of their own.

#### capture

`Capture.luau`: the plugin's recording of edits made in Studio. Engine signals fill sets of changed, new and departed instances, and a flush every 0.2 s turns them into at most one [change message](#change-message).

#### copy

A childless copy of one changed instance, made with `Instance.fromExisting` and then given its `Source`, attributes and tags by hand. Copies are the [payload](#payload) of a [change message](#change-message); references travel beside them as ids.

#### provisional id

A negative id the plugin gives a new instance until the CLI answers. The [settled](#settled) message replaces it with the real id, or with 0 when the instance was not taken.

#### change message

`{ type: "change", base, seq, removed, moved, copies }`: one flush of [capture](#capture). `copies` lists, for each instance in the payload, its id (or [provisional id](#provisional-id)), its parent if it is new or moved, and its references. Not a files [change](#change).

#### settled

The step after an accept in which each party learns the outcome. `Files::settled` records sources and links by id. `Client::settled` answers its window: after a first sync with [bind](#bind), after a change with the `settled` message `{ seq, ids }`, which pairs each [provisional id](#provisional-id) with its real id or 0, followed by a patch that puts back whatever was [rejected](#rejected).

#### expectation

A value the plugin is about to write, recorded by `Expect.wrote(instance, property, value)`. When the engine reports that property changing, `Expect.explains` consumes the record and says whether the reported value is the one written, so the plugin's own writes are not captured as edits.

#### scheduler

`Scheduler.luau`: `breathe` yields for a frame once more than 0.004 s of work has passed since `begin` or the last yield, so walking, binding or patching a large place neither freezes Studio nor runs past its script timeout.

#### carrier

An extra top-level instance in a patch's [payload](#payload): a copy of the tree's instance holding the properties that cannot be sent as JSON values. The plugin copies the listed properties from it, or swaps it in for the old instance when the update says `replace`.

#### generation

A counter in the plugin that goes up each time a connection is left or closed. A callback acts only while the generation it captured is still current, so a dead connection's late callbacks do nothing. `Capture.luau` has its own counter of the same name for its flush loop.

### Terms: outputs

#### sourcemap

The JSON `luau-lsp` reads to map files to instances: nested `{ name, className, filePaths?, children? }`. Paths are relative to the project folder and come from `Files::paths` (`sourcemap.rs`).

#### packed plugin

`plugin/` turned into one binary model by `cli/build.rs` with `pack::packed`, written to the build's output folder as `Tether.rbxm` and embedded in the binary. `tether plugin install` writes those bytes out.

#### plugins folder

Where Studio loads local plugins from: `~/Documents/Roblox/Plugins` on macOS, `%LOCALAPPDATA%\Roblox\Plugins` on Windows (`studio::plugins_folder`). Any other system is an error.

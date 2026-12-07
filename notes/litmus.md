# Testing the plugin inside Studio with litmus (not now)

The plugin's specs run under Lune (`lune run plugin/tests/Run.luau`) and cover three of its modules: `Frame`, `Runs` and `Expect`. The rest have no specs, including every module that calls the engine: `Apply`, `Capture`, `Upload`, `Bridge`, `Session` and `NeverSynced`. The plugin has never run inside Studio.

[litmus](https://github.com/wobletstudios/litmus) is a Luau test runner with three backends: `--standalone` (a local runtime such as Lune), `--plugin` (specs run in an open Studio place through litmus's own plugin) and `--cloud` (specs run in Roblox's cloud, in a place `litmus.toml` names, with an Open Cloud API key). AnimeExpeditions already uses its standalone backend. The plugin and cloud backends could cover the engine-facing modules.

Not now: the plugin first has to be run by hand in Studio once, so that a failing spec can be told apart from a plugin that does not work at all.

What it could cover, by module:

- `Apply`: a patch message applied to a place gives the expected instances and properties, including references and a whole-instance replacement.
- `Capture`: property changes, additions, removals, moves and renames made by a spec produce the expected change messages, and edits that `Apply` made are not echoed back.
- `Upload`, `Walk` and `NeverSynced`: the walk of a built place gives the shapes and payload the CLI expects, and terrain, the current camera and non-archivable instances are left out. `place::walk` in the CLI applies the same rules to a place file, so one fixture place could check both sides.
- `SerializationService` round trips: what `SerializeInstancesAsync` writes, `rbx_binary` reads, and the reverse. The `experiments/` harness measured this once by hand.

What is not known:

- Whether specs can reach plugin-only APIs. A spec runs as code in the place, and `Bridge` uses `HttpService:CreateWebStreamClient`, which may not be available outside a plugin.
- How litmus builds the place: it reads a Rojo project, and tether's `default.project.json` exists only for `luau-lsp`. The plugin's modules and their specs would need a project that places them.
- Whether litmus's plugin and tether's plugin work in the same Studio session without getting in each other's way.
- Whether `--cloud` can run anything that needs a socket to a local CLI. If it cannot, cloud runs can cover `Apply`, `Capture` and the walk, but not `Bridge` or `Session`.

Revisit once the plugin has run by hand in Studio.

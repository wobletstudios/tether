# Testing the plugin inside Studio with litmus (not now)

The plugin's specs run under Lune (`lune run plugin/tests/Run.luau`, also in CI) and cover its pure modules: `Frame`, `Runs` and `Expect`. Every module that calls the engine has been checked only by hand in Studio, on AnimeExpeditions.

[litmus](https://github.com/wobletstudios/litmus) is a Luau test runner with three backends: `--standalone` (a local runtime such as Lune), `--plugin` (specs run in an open Studio place through litmus's own plugin) and `--cloud` (specs run in Roblox's cloud, in a place `litmus.toml` names, with an Open Cloud API key). AnimeExpeditions already uses its standalone backend. The plugin and cloud backends could cover the engine-facing modules:

- `Apply`: a patch applied to a place gives the expected instances and properties, including references and a whole-instance replacement.
- `Capture`: changes a spec makes produce the expected change messages, and edits `Apply` made are not echoed back.
- `Upload`, `Segments`, `Walk` and `NeverSynced`: the walk of a built place gives the shapes and payload the CLI expects. `place::walk` in the CLI applies the same rules to a place file, so one fixture place could check both sides.
- `SerializationService` round trips: what `SerializeInstancesAsync` writes, `rbx_binary` reads, and the reverse.

Not known:

- Whether specs can reach plugin-only APIs. `Bridge` uses `HttpService:CreateWebStreamClient`, which may not be available outside a plugin.
- How litmus builds the place: it reads a Rojo project, and tether's `default.project.json` exists only for `luau-lsp`.
- Whether litmus's plugin and tether's work in the same Studio session.
- Whether `--cloud` can run anything that needs a socket to a local CLI. If not, cloud runs can cover `Apply`, `Capture` and the walk, but not `Bridge` or `Session`.

Revisit when a plugin change breaks something the hand checks missed.

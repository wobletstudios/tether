# Removing the derived caches from model files on disk (not now)

tether leaves the physics caches in `reflection::DERIVED` out of everything it reads, so they are never compared, built or written again. The bytes already on disk keep them: a model file nobody edits is never rewritten, and a file patched in place (`patch::spliced`) copies every chunk it does not edit, the caches' included. AnimeExpeditions holds them in 4,746 model files.

Emptying the folders and unpacking a build would remove them, but it also rewrites what is not stable across a rewrite from nothing (open problems 17 to 21). The caches can be removed without rebuilding anything, because each is a chunk of its own:

1. **`binary::without_derived_chunks(bytes)`.** Parse with `chunks::stored`, then write the header and every chunk's raw bytes except the `PROP` chunks whose class and property `reflection::is_derived` names, and whatever follows `END`. `None` when the file holds none. Every other chunk keeps its bytes and its compression, so `UniqueId`s, links and pivots stay as they are. The header counts only classes and instances, so it needs no change. Unlike `binary::without`, which writes every chunk uncompressed, the file gets smaller.
2. **The same in `patch::spliced`.** A raw chunk that is a derived `PROP` is skipped instead of copied. `confirmed` still holds, since the expected read already lacks the caches.
3. **`tether tidy [--project FILE]`.** Reads the project, takes each model file it read (a new `Files::model_files`, leaving out files whose instance is in a tree `syncbackRules.ignoreTrees` lists), applies step 1, and replaces the file only when it reads back as the same instances with the same lost properties (`patch::same_instances`, made visible to the crate). Prints how many files it tidied.

Tests: step 1 keeps every other chunk byte for byte, compression included, and gives `None` for a file without caches; a patched file loses its caches and keeps the rest; `tidy` changes only files holding caches, leaves ignored trees alone, and refuses a file that would not read back the same.

Not now: the caches cause no sync, write or difference, and a file loses them when it is next rewritten whole.

Revisit when the caches get in the way, such as making model files much larger, or when a project wants its files without them.

# tether

## Commands Claude may run

- `cargo` commands, inside the Rust crates: `spikes/` now, `cli/` once it exists.

## Comments in Rust code

An exception to the global comments rule:

- Start each Rust file with a short comment that says what the file is responsible for (`//!`).
- Give each function a short comment that says what it is supposed to do (`///`).

Inside a function body the global rule still holds.

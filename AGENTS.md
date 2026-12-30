# Beaver: rules for agents

- Rust workspace. The `beaver` crate is in `crates/beaver`: a library (`src/lib.rs`) with a thin CLI (`src/main.rs`).
- One module per concern: `config`, `slug`, `git`, `context`, `agent`, `checks`, `compress`, `runlog`, `run`.
- Every change keeps `cargo fmt --check`, `cargo build`, `cargo clippy --all-targets -- -D warnings` and `cargo test` green.
- Add a unit test next to the code you change. End-to-end behavior is covered in `crates/beaver/tests/`.
- Shell out to `git` and the agent CLI; do not add crates for things a short function does.
- Never read, store or forward the user's Claude credentials. beaver only starts the `claude` CLI the user logged into.
- Do not commit: beaver commits after the checks pass.

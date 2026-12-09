# AGENTS.md

Guidance for coding agents working in `Wicked-Sick-Ltd/kumomta`.

## Fork & Branching Policy

- This repository is a **maintained fork** of `KumoCorp/kumomta`.
- The working integration branch is **`wicked-main`**, **not** upstream `main`.
- Always branch from `wicked-main` and open pull requests against `Wicked-Sick-Ltd/kumomta` base **`wicked-main`**. Never open PRs against upstream `KumoCorp/kumomta` or target `main` in this fork.
- Do not copy upstream-only release or mirror instructions that target `main`.

## Build, Format & Test Commands

Rust workspace (`Cargo.toml`, `Makefile`, `DEVELOPERS.md`):

```bash
# Quick compile check across the workspace
cargo check

# Build core binaries (kumod, tsa-daemon, kcli, spool-util, tailer, etc.)
make build

# Run targeted crate unit tests (fast feedback)
cargo test -p config -p dir-probe -p mod-filesystem -p mod-serde -p kumo-jsonl -p maildir --lib

# Run Lua policy tests
make test-lua

# Run full test suite (requires cargo-nextest)
make test

# Formatting checks (matches .github/workflows/fmt.yml and .rustfmt.toml)
cargo +nightly fmt --all -- --check
stylua --check --config-path stylua.toml .
```

## Security & CI Context on `wicked-main`

- **Path validation**: Request- or policy-supplied filesystem paths must reject `..` components and NUL bytes before opening or reading directories. Reuse `config::sanitize_untrusted_path` (which rejects both `..` components and NUL bytes) as established in PR #3; in crates that do not depend on `config`, `dir_probe::reject_parent_dir` rejects `..` components only, so callers must still reject NUL bytes separately.
- **Workflow secrets & hardening**: Build workflow secrets were narrowed to explicit GPG signing secrets (removing `secrets: inherit`) in PR #3, and active fork workflows (`builder-images.yml`, `cargo-cooldown.yml`, `mirror.yml`) were hardened with SHA-pinned actions and minimal token permissions in PR #6. Upstream workflows that trigger only on `main` are intentionally left aligned with upstream unless explicitly scoped.
- **Cloud metadata endpoints**: IMDS HTTP handling in `crates/kumo-machine-info/src/lib.rs` was addressed in PR #5.

## Pull Request Conventions

- One focused change per PR; open PRs ready for review (not draft) targeting `wicked-main`.
- Do not edit `Cargo.toml` / `Cargo.lock` dependency versions unless the task is explicitly a dependency update.
- Never commit secrets, keys, IPs, or private hostnames.
- Wait for all CI checks (including CodeQL and Semgrep) and reviewer bots to complete, fix or answer every review comment, and resolve all threads.
- Never merge PRs yourself; leave them open for review.

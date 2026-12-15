---
name: rust-architecture
description: Trait-fronted, constructor-injected Rust workspace architecture, the Rust counterpart of dart-architecture - a `pub trait` in front of every module with an edge behind it, IO (clock, sleep/timers, randomness, files, network, env, stdout, FFI/hardware) confined to thin edge crates, pure domain/policy crates in a Cargo workspace that cannot touch the OS or network, one composition root, no global mutable singletons or service locators, `clippy.toml` disallowed-methods + an architecture test that turns the IO rule into a failing `cargo test`, and happy plus bad-case unit tests that run in memory against fakes. Use whenever you structure, scaffold, refactor, or review Rust code, create a Cargo workspace or crate, add a feature, service, repository, FFI bridge, or edge adapter, or decide where logic, state, or IO should live.
---

# Interface-fronted Rust architecture

This skill is **reference information**, not a script. It describes one consistent way to structure
Rust code, and is the Rust counterpart of the `dart-architecture` skill: same principles, Rust
mechanisms. Load it, then decide what to do with it: scaffold, refactor toward it, or review against
it.

The goal it optimises for is **testability without IO**: every piece of domain and policy logic can
run under `cargo test` in memory, with no wall clock, no sleep, no environment variables, no files,
no sockets, and no hardware or FFI devices, because the few places that touch the outside world sit
behind `pub trait` interfaces and are injected in.

---

## 1. Principles

1. **A `pub trait` in front of every module with an edge behind it.** Consumers depend on a
   `pub trait` (`Clock`, `VideoPipeline`, `SettingsStore`, `Backend`) received through the
   constructor (`Arc<dyn Trait>` or generic `T: Trait`). Pure modules with no edge behind them need
   no trait: their functions and types are the interface.
2. **Core crates are free from IO.** Only designated *edge* crates touch the outside world.
   Everything else takes values in and returns values out (or `Result<T, E>` / streams of values
   computed from what it was given).
3. **Everything is constructor-injected.** No module builds its own collaborators or reads a global.
   No `OnceLock`/`LazyLock` service locators, no `static mut` or global `Mutex<Option<...>>`
   singletons, no ambient thread-local state. Top-level `const` tables are fine: they are data, not
   mutable state.
4. **Clippy and the tests do the checking.** `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo fmt --check`, `clippy.toml` `disallowed-methods`, and an `architecture_test.rs` in every
   pure crate that fails `cargo test` on IO imports and IO calls (section 4).
5. **Testing is a design goal.** Pure modules get unit tests (happy path *and* bad cases); the whole
   core loop runs in memory against hand-written fakes.
6. **Frontends and FFI bridges are thin.** A CLI parses args and prints; an FFI crate (`cdylib`/
   `staticlib`) translates C ABI types to/from Rust values and delegates to the facade. No business
   logic in any of them.
7. **Interfaces and implementations are separated by crate boundaries.** Pure code lives in pure
   crates of a Cargo workspace (`crates/<app>_types`, `crates/<app>_core`). A crate whose
   `Cargo.toml` does not list `tokio`, `reqwest`, `ort`, `libloading`, or `rusqlite` cannot import
   them, and `clippy.toml` + `tests/architecture_test.rs` block `std::fs`, `std::net`, `std::env`,
   `std::time::SystemTime::now`, `std::time::Instant::now`, `std::thread::sleep`, and `println!`.
8. **One concept per file.** The file name says what is in it (`clock.rs`, `ab_loop.rs`). A trait
   with its small data/error types, or a struct with its private helpers, belong together. A file that
   mixes policy, edge calls, and globals gets split.

---

## 2. Layout

```
Cargo.toml                     # workspace root: `[workspace] members = ["crates/*"]`, shared deps
clippy.toml                    # workspace-wide disallowed-methods / lint config
crates/
  <app>_types/                 # pure Rust: constants, enums, plain value types, shared error types
  <app>_core/                  # pure Rust: trait interfaces, policy modules, the Engine facade
    src/
      lib.rs                   # `pub use` surface; `#[cfg(feature = "testing")] pub mod testing;`
      <edge>.rs                # one trait + its data/error types (clock.rs, store.rs)
      <policy>.rs              # pure functions and structs on plain data
      engine.rs                # the single facade
    tests/
      architecture_test.rs     # fails if src/ uses std IO, clocks, env, sleep, or println!
      engine_test.rs           # facade tests against in-memory fakes
  <app>_<edge>/                # edge crate(s): OS, files, network, libVLC, ONNX, zip, etc.
  <app>_ffi/                   # (when embedded, e.g. Flutter) thin C ABI cdylib/staticlib + composition root
  <app>_cli/                   # (optional) thin binary: composition root + arg parsing + output
```

Workspace `Cargo.toml` pins shared dependency versions under `[workspace.dependencies]` and
shared lints under `[workspace.lints.rust]` / `[workspace.lints.clippy]`. Each member inherits
them with `version.workspace = true` and `[lints] workspace = true`.

**Dependency direction, strictly one way:**

```
composition root (main.rs or ffi init) -> frontends / ffi -> pure core -> traits + data types
                                          edge crates ------------------> traits + data types
```

Pure crates never depend on an edge crate, the FFI crate, or the CLI. Check by reading their
`Cargo.toml` (allowed: other pure crates, `thiserror`, `log` or `tracing`, `serde` derive when
crossing a wire/storage boundary; `dev-dependencies` for tests) and by running `architecture_test.rs`.

Edge implementations live in dedicated edge crates (`crates/<app>_edges/` or split per heavy
dependency like `<app>_vlc`, `<app>_onnx`, `<app>_storage`) so pure crates never pull in native C
toolboxes or async runtimes.

---

## 3. Naming

- Traits are the **plain noun**: `Clock`, `Backend`, `VideoPipeline`, `SettingsStore`,
  `CensorSetStore`. No `I` prefix, no `Interface` / `Trait` / `Service` suffix, no `Impl` on
  implementations.
- Implementations carry a **qualifying prefix**: `SystemClock`, `FsSettingsStore`, `VlcPipeline`,
  `OnnxDetector`, and in tests `ManualClock`, `MemorySettingsStore`, `ScriptedBackend`.
- Files and crates are `snake_case` named after the concept.
- Keep internal modules private (`mod policy;`) and re-export the public API from `lib.rs` with
  `pub use`. Callers import `use <app>_core::{Clock, Engine};`, not deep internal paths.

---

## 4. Edge modules

An edge module's whole job is to talk to something outside the pure core:

| Edge | Typical implementation | Why |
|---|---|---|
| clock | `SystemClock` (`Instant::now` for monotonic, `SystemTime::now` for wall) | non-deterministic |
| waiting / timers | `tokio::time::sleep`, `std::thread::sleep`, timers | waits on wall time |
| randomness | `OsRng` / `rand::thread_rng()`, UUID/ID generation | non-deterministic |
| config | `std::env::var`, CLI flags, `--dart-define` passed over FFI | process input |
| storage | `std::fs`, `zip`, `sqlite`, `directories` | real files |
| network | `reqwest`, `tokio-tungstenite`, `std::net` | remote calls, latency, failure |
| media / ML / OS | `libvlc`, `ort` (ONNX Runtime), platform textures, audio | hardware, C ABI, OS |
| threads / async runtime | `std::thread::spawn`, `tokio::runtime::Runtime` | concurrency outside pure policy |
| log sink | `tracing_subscriber` / `env_logger` installed in composition root | writes to stdout/stderr/files |

**The clock is the one people forget.** `SystemTime::now()` or `Instant::now()` inside a policy
makes it untestable; so does `thread::sleep`. Time arrives through `Clock::now()` (or as a
`Duration` argument such as playback position); waiting happens in an edge. Pull the *decision* out
as a pure function ("given elapsed, the loop bounds, and current position: seek or continue?") and
let the edge execute it.

**The rule, enforced.** Every pure crate enforces the IO boundary in two ways:

1. **Workspace `clippy.toml`** (for pure crates, or checked in CI) listing `disallowed-methods`:
   `std::time::SystemTime::now`, `std::time::Instant::now`, `std::thread::sleep`, `std::env::var`,
   `std::env::vars`, `std::fs::read`, `std::fs::write`, `std::fs::File::open`, etc.
2. **`tests/architecture_test.rs`**, copied from `assets/architecture_test.rs` in this skill. It
   scans `src/` for forbidden imports (`std::fs`, `std::net`, `std::env`, `std::process`, `tokio`,
   `reqwest`, etc.) and calls (`SystemTime::now`, `Instant::now`, `thread::sleep`, `println!`,
   `eprintln!`, `dbg!`), ignoring comments and `#[cfg(test)]` blocks if desired (or keeping tests
   clean too), and fails `cargo test` with `file:line: what -> what to do instead`.

Edge crates and the FFI/CLI crates do not get `architecture_test.rs`; that is where IO and `unsafe`
FFI are allowed. Edge implementations stay thin: they translate and delegate. Any logic worth
testing (retry backoff, scene-change hysteresis, A-B loop clamping, PNG validation) lives in a pure
crate that receives the edge through its trait.

`log` or `tracing` macros (`tracing::info!`, `log::debug!`) are fine everywhere: the crate is
already the logging facade, and the subscriber/logger (the real output edge) is installed only once
in the composition root. `println!`, `eprintln!`, and `dbg!` are disallowed in pure crates.

---

## 5. Data types and errors

- **Plain value structs:** `#[derive(Debug, Clone, PartialEq, Eq)]` (plus `Hash` or `Serialize`/
  `Deserialize` only where needed). Prefer owned fields (`String`, `Vec<T>`) or `Arc<[T]>` at
  boundaries; keep fields private with constructors/validators when invariants must hold, or `pub`
  fields on plain DTOs.
- **Sum types:** `pub enum` consumed with exhaustive `match` (never `_ =>` when exhaustiveness
  catches new variants).
- **Errors:** expected failures are typed values (`Result<T, DomainError>`) using `thiserror`
  enums at trait boundaries. Edge implementations catch OS/IO/C-ABI errors and map them into the
  trait's error enum. Never `.unwrap()` or `.expect()` in production code paths (reserve for
  infallible invariants or tests; enable `clippy::unwrap_used` if desired).
- **Settings:** every env var or config knob becomes a field on `Settings` with defaults. Parse via
  a pure lookup function `Settings::from_vars<'a>(lookup: impl Fn(&str) -> Option<&'a str>) ->
  Result<Settings, SettingsError>`, so config parsing is 100% pure and unit-tested without
  touching `std::env`. The composition root passes `|k| std::env::var(k).ok()` (or FFI-provided
  values) once at startup.

---

## 6. The facade

One struct — conventionally `Engine` — is the single entry point to the core: constructed with its
edges (`Arc<dyn Clock>`, `Arc<dyn VideoPipeline>`, etc.), exposing one method per use case and a
snapshot/state query or callback/channel for state updates. Frontends (CLI, FFI bridge) translate
inputs, call the facade, and map outputs. A new capability becomes a facade method first; the
frontend only learns how to invoke it.

Lifetimes are explicit via RAII (`Drop`) and/or an explicit `shutdown(&self)` method when the
facade or an edge owns background threads or native handles that must join cleanly before process
exit or FFI teardown.

---

## 7. Dependency injection

Manual constructor injection; no DI container, no global `OnceLock` service locator:

```rust
pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_tracing(); // the only log subscriber
    let settings = Settings::from_vars(|name| std::env::var(name).ok().as_deref().map(str::to_owned))?;
    let clock = Arc::new(SystemClock);
    let store = Arc::new(FsSettingsStore::new(&settings.data_dir));
    let pipeline = Arc::new(VlcPipeline::new(&settings)?);
    let engine = Engine::new(clock, store, pipeline);
    run_app(engine)
}
```

- **Exactly one composition root.** Nothing else constructs a system edge, reads process config, or
  installs a log subscriber. In an FFI-embedded core, `engine_create(...)` in the FFI crate is that
  single composition root, returning an opaque handle (`*mut EngineHandle`) whose lifetime is
  explicitly managed by `engine_destroy(handle)`.
- Group multiple edges for one consumer into an `EngineEdges` struct rather than a long parameter
  list.
- **Tests never use production wiring.** They construct `Engine::new(Arc::new(ManualClock::new()),
  Arc::new(MemorySettingsStore::new()), Arc::new(FakePipeline::new()))`.

---

## 8. Testing

- **Unit tests** live alongside pure modules (`#[cfg(test)] mod tests`) and cover both **happy
  path** and **bad cases**: empty or out-of-range inputs, invalid PNG/zip bytes, missing keys,
  edge errors, boundary timestamps. A pure module is done when both kinds are in place.
- **Facade integration tests** live in `crates/<app>_core/tests/` and exercise the full `Engine`
  against in-memory fakes.
- **Fakes over mocks.** Hand-write fakes (`ManualClock`, `MemorySettingsStore`, `ScriptedDetector`,
  `RecordingPipeline`) implementing the core traits. Avoid mock frameworks that only assert call
  counts. Expose fakes behind `#[cfg(feature = "testing")]` (or `#[cfg(test)]`) so downstream
  crates and FFI tests can reuse them without polluting release builds.
- Because time and randomness are injected, assertions are deterministic — no `thread::sleep` in
  core tests, no timing flakiness.

---

## 9. Tooling

```sh
cargo test --workspace                                   # all pure unit, architecture, and facade tests
cargo clippy --workspace --all-targets -- -D warnings    # strict lints across every crate
cargo fmt --check                                        # formatting check
```

Recommended workspace `[workspace.lints]` in root `Cargo.toml`:

```toml
[workspace.lints.rust]
unsafe_code = "warn" # override with #[allow(unsafe_code)] only in FFI / native edge crates

[workspace.lints.clippy]
all = { level = "warn", priority = -1 }
unwrap_used = "warn"
expect_used = "warn"
print_stdout = "warn"
print_stderr = "warn"
dbg_macro = "warn"
```

---

## 10. Checklist for adding a feature

1. Is it policy or IO? Policy goes into a pure crate (`_types` / `_core`) as functions and structs on
   plain data; IO goes into an edge crate.
2. New edge? Add the `pub trait` (plain noun) with its data and error types in `_core`, the system
   implementation in an edge crate, and a fake in `testing`.
3. New setting? Add a field on `Settings` with its default, parse it in `from_vars`, and add a unit
   test; pass the env/define in the composition root.
4. Wire it in the composition root only.
5. Expose it as a method on `Engine`; the FFI/CLI layer only marshals arguments/results.
6. Write happy and bad-case unit tests for the pure logic and a facade test if `Engine` behavior
   changed.
7. Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and
   `cargo fmt --check`.

---

## 11. When not to use this

The indirection costs a trait, a production implementation, a wiring line, and a fake per edge. It
pays off for cores that grow, get tested, and outlive their author; not for a throwaway script.

Do not push trait objects into hot per-pixel or per-frame inner loops: keep the trait boundary at
the coarse edge (e.g., `Detector::detect(&self, frame)` or `VideoPipeline`), while pixel-buffer
blurring/alpha-blending functions operate directly on `&mut [u8]` slices with zero virtual dispatch.

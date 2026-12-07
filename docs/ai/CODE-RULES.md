# Rust code rules

The owner's rules for engine code (decision 0104), written for an agent changing it. Rules 1
and 2 are enforced everywhere; the clone and `Box<dyn>` cleanup of older code is tracked in
STATE.md.

## Rules

1. **No `unsafe` without the owner's review.** Only calls into C libraries or the OS may use
   it, in the files listed in `UNSAFE_ALLOWED` in `crates/engine-cli/tests/repo_hygiene.rs`,
   every block with a `// SAFETY:` comment. Every other crate denies `unsafe_code` through
   `[workspace.lints]` (`[lints] workspace = true` in its `Cargo.toml`). If a change seems to
   need `unsafe`, stop and bring the owner the exact code, why safe code cannot do it, the
   measured gain and the invariants.
2. **No `.unwrap()`, `.expect()` or `panic!` outside tests.** Every crate root carries
   `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]` (a hygiene test checks
   it; `clippy.toml` allows them in `#[test]` code). Return `Result<T, Errors>` (or the
   crate's error type) and use `?`. A value that truly cannot be missing still gets a
   fallback or an error, not a panic: `let Some(x) = .. else { continue }`,
   `get_or_insert_with` instead of insert-then-expect, `Option::next_if` instead of
   peek-then-expect. Serializing a `serde_json::Value` or a struct of plain fields cannot
   fail, so `.unwrap_or_default()` is fine there; anything else that serializes returns an
   error. A deliberate panic (a test harness injecting one) takes `#[allow(clippy::panic)]`
   and a comment.
3. **Borrow before cloning.** Pass `&T`, `&mut T`, `&[T]`, `&str`. A `.clone()` that stays
   needs a short comment saying why (ownership crosses a thread, a cheap `Arc` count, a value
   kept past the borrow). Write `Arc::clone(&x)` for reference counts so it reads as cheap
   (`#![deny(clippy::clone_on_ref_ptr)]` at every crate root).
4. **Flat and concrete.** Plain `struct`s and `enum`s and contiguous `Vec`s first. Generics,
   lifetimes and `Box<dyn Trait>` only where several real types must share one path (module
   and operation registries, provider plug-ins, audio generators).
5. **Data structures only as complex as they need to be.** In hot paths (per frame, per
   entity, per instance) prefer parallel arrays and indices over maps of maps; reuse buffers
   across frames instead of allocating.
6. **Clippy-clean** with the workspace settings: `cargo clippy --all-targets -- -D warnings`
   on the newest stable Rust (CI uses it; run `rustup toolchain install stable` first).

7. **Adding a dependency** (decision 0648). Before `cargo add`, check and say in the pull
   request: the licence (it must pass `dependency_licenses`; a new one needs an entry with a
   reason), any `unsafe` inside it that our code will reach (rule 1 still applies to the
   owner's review), that it is kept up (last release, open advisories), what it adds to the
   build time, and that its features are off by default and only the needed ones are on.
8. **Read a game's files through `engine_host::files`** (decision 0563): `read`,
   `read_to_string`, `open`, `size`, `exists`, `read_later`. Folders laid over the game folder
   and the open-file bound then apply. `loaders_use_the_file_layer` in `crates/engine-host/tests/`
   fails on a loader that opens a file itself.

## For reviewers coming from C

Pull requests explain ownership in C terms: which struct owns the heap data (`Vec` is a
`malloc`ed array with length and capacity, `Box` a single `malloc`ed object), how it is lent
(`&T` is a `const *` the compiler proves outlives its use, `&mut T` an exclusive pointer),
`Option` and `Result` as tagged unions in place of `NULL` and return codes, a `dyn Trait` as a
vtable pointer, `Arc` as a reference count, `Mutex` and `RefCell` as checked locks.

# FileExplorer: Zellij symbol explorer plugin

Handoff for the implementation agent. Read this fully before writing code.

## Goal

A Zellij plugin that works as a file explorer with a symbol view. It shows a folder tree of a TypeScript codebase. Selecting a file shows its public API: exported classes with their public methods, interfaces with their fields, functions, types, enums and consts. Classes and interfaces are collapsible. It parses source live inside the plugin, with no pre-built JSON.

## Decisions (made by the user)

1. Root directory is configurable and defaults to wherever Zellij was launched from (the `/host` mount). It must not be hardcoded to any repo.
2. "Open in editor" uses Helix.
3. Build in two phases:
   - Phase 1: tree, symbol detail, expand/collapse, keyboard navigation.
   - Phase 2: filter (`/`) and open-in-Helix at the symbol's line.

## Project location and state

- Project: `tools/zellij-symbols/` in this repo. It is untracked, nothing is committed, `target/` is gitignored.
- This repo has unrelated uncommitted edits to `README.md`, `claude-settings-global.json`, `skills-global/canvas/SKILL.md`, `skills-global/git-publish/SKILL.md`. Do not touch or stage them.
- Repo conventions (README and user's global CLAUDE.md): write almost no comments, and do not write small helper functions that are used in only one place.
- The current `src/main.rs` is a throwaway spike: it requests a permission, parses one file named by config key `file`, and prints its exported symbols. Replace it, but keep the working oxc usage below.

## Toolchain

- Zellij 0.45.1. The plugin crate must match: `zellij-tile = "0.45"` (resolves to 0.45.1; latest on crates.io is 0.46.1, do not use it).
- Rust 1.100.1 via Homebrew rustup. The shims are not on the default PATH. Prefix commands with: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`.
- Target `wasm32-wasip1` is installed. `.cargo/config.toml` sets it as the default build target, so a plain `cargo build --release` produces the plugin.
- Output: `target/wasm32-wasip1/release/zellij-symbols.wasm` (about 2.8 MB with oxc).
- The user prefers Homebrew for any extra tools.

## Dependencies and the oxc API (verified to compile for wasm32-wasip1)

`Cargo.toml` pins `oxc_allocator`, `oxc_parser`, `oxc_span`, `oxc_ast` all at `0.161`. The whole oxc stack builds for `wasm32-wasip1` as an ordinary dependency (final build about 2.5 seconds).

Working pattern from the spike:

```rust
let allocator = Allocator::default();
let source_type = SourceType::from_path(Path::new(path)).unwrap_or_default();
let parsed = Parser::new(&allocator, &source, source_type).parse();
parsed.program.body        // statements
parsed.diagnostics         // parse errors (NOT `errors`)
```

AST gotchas found in 0.161 (it differs from older oxc and from most blog posts):

- `export function foo() {}` and other inline exports are `Statement::ExportDeclaration(e)` with `e.declaration: Declaration` (not an Option). `Statement::ExportNamedDeclaration` only carries `{ a, b }` specifiers, no inline declaration.
- `Statement` inherits both `Declaration` and `ModuleDeclaration` variants.
- Declaration variants used so far: `FunctionDeclaration`, `ClassDeclaration`, `TSInterfaceDeclaration`, `TSTypeAliasDeclaration`, `TSEnumDeclaration`, `VariableDeclaration`.
- `ExportDefaultDeclaration { declaration: ExportDefaultDeclarationKind }` exists and is not handled yet.
- Source of truth for AST shapes: `~/.cargo/registry/src/index.crates.io-*/oxc_ast-0.161.0/src/ast/js.rs`. Grep it rather than guessing; the plugin API is unstable across versions.

## Zellij plugin facts

- A plugin is a Rust bin implementing `ZellijPlugin` (`load`, `update`, `render`), registered with `register_plugin!(State)`. `update` returns `true` to trigger `render`.
- Permissions: request with `request_permission(&[...])` in `load`; the result arrives as `Event::PermissionRequestResult`. Subscribe with `subscribe(&[EventType::...])`. The spike requests `ReadApplicationState` only.
- Filesystem: the plugin sees `/host` (cwd of the last focused terminal, or where Zellij started), `/tmp`, `/data`, `/cache`. `/host` can be re-pointed at runtime since Zellij 0.42.0, gated by the `FullHdAccess` permission.
- Launching the spike (works on this machine, run from the repo you want to scan):
  `zellij action launch-plugin --floating --configuration "file=/host/<path>" "file:/Users/ralamo/Workspace/AgentAlamo/tools/zellij-symbols/target/wasm32-wasip1/release/zellij-symbols.wasm"`
- Plugin pane prompts for permission on first load; the user answers `y`.
- Logging: `eprintln!` goes to Zellij's log file.

## Spike results (verified by the user)

- The plugin loaded in Zellij 0.45.1 and parsed a real file through `/host` with oxc, and the output matched expectations.
- `/host` pointed at the summa-os repo when launched from there, which matches the "wherever it's launched" requirement.

## Still unknown (measure or verify)

1. Scan time for about 700 files inside the WASM sandbox. Parse in chunks (for example a bounded number of files per `update` tick, driven by a timer event) so the pane never freezes. Measure before optimising.
2. Whether `/host` follows the focused pane's cwd when the plugin is launched from a keybinding versus a layout. Check what happens when the focused pane is outside the intended repo.
3. Which Zellij API opens a file in Helix at a line. Candidates: `open_file` / `open_file_floating` with `FileToOpen` and a line number (uses `$EDITOR`), or running `hx path:line` via `run_command` or `open_command_pane_floating`. Verify in the zellij-tile 0.45.1 docs and source. Helix accepts `file:line` on the command line, but confirm.
4. Which `zellij-tile` UI helpers exist for tree rendering (nested list components). If unhelpful, print styled text with ANSI escapes.
5. Behavior when the permission is denied.

## Reference implementation of the symbol extraction

The same feature already exists as a static HTML page, built with the TypeScript compiler API. Port its logic and data model, not its code.

- Builder: `~/Downloads/nurse-staffing-explorer/build-explorer.cjs`
- Page template: `~/Downloads/nurse-staffing-explorer/explorer-template.html`
- Output: `~/Downloads/nurse-staffing-explorer/nurse-staffing-explorer.html`

Behavior to reproduce:

- Skip `__tests__`, `migrations`, `node_modules`, and `*.test.*`, `*.spec.*`, `*.d.ts`. Folders that end up empty are omitted. Directories sort before files, then alphabetically.
- Per file, list exports only, each with its line number:
  - class: name, `extends` / `implements` text, and public methods only. Skip private, protected, `#private`, and the constructor. Each method shows its signature, an `async` tag, a `static` tag, and the first JSDoc line.
  - interface: fields with optional (`?`), `readonly`, type text, and the first JSDoc line, plus method signatures and index signatures.
  - function (declarations and exported arrow or function-expression consts): signature and `async`.
  - type, enum: name only. const: name and declared type if present.
- Classes and interfaces toggle open and closed by activating their header, with a member count; the collapsed state is remembered per symbol across file switches. Folder expand/collapse also exists, with "expand all" and "collapse all".
- Not handled yet in either implementation: default exports and `export { x } from` re-exports.

## Suggested implementation plan

Phase 1:

1. Replace the spike's single-file parse with a directory scan rooted at `/host` (or a `root` config key relative to it). Collect a tree of dirs and files with symbols.
2. Model state as: tree, selected row, expanded folders, collapsed symbols, scan progress.
3. Render a two-part view: tree on the left, symbol detail for the selected file on the right (stack vertically if the pane is narrow).
4. Keys: Up/Down move, Enter or Right expands, Left collapses or goes to the parent, Tab moves focus between tree and detail.

Phase 2:

5. `/` filter over file paths, symbol names, method names, and interface field names, auto-expanding matching folders.
6. Enter on a symbol opens Helix at its line (resolve unknown 3 first).
7. Add a keybinding example to `config/` or the zellij config, and wire installation into `setup-zellij.sh` (inspect it first to see how it links config).

Testing: unit-test the pure symbol-extraction function natively (`cargo test --target aarch64-apple-darwin`, since the default target is wasm) against small TypeScript fixtures. Then verify in a live Zellij pane with `launch-plugin`.

## References

- zellij-tile API: https://docs.rs/zellij-tile/latest/zellij_tile/ (pin the 0.45.1 page)
- Plugin lifecycle: https://zellij.dev/documentation/plugin-lifecycle
- Rust plugin tutorial: https://zellij.dev/tutorials/developing-a-rust-plugin/
- Commands: https://zellij.dev/documentation/plugin-api-commands
- Events: https://zellij.dev/documentation/plugin-api-events
- Permissions: https://zellij.dev/documentation/plugin-api-permissions
- Reading from the filesystem: https://zellij.dev/documentation/plugin-api-file-system
- Zellij 0.42.0 notes (`/host` re-pointing, `FullHdAccess`): https://zellij.dev/news/stacked-resize-pinned-panes/
- oxc: https://oxc.rs and https://github.com/oxc-project/oxc
- Example plugin scaffold using `wasm32-wasip1`: https://github.com/alunduil/zellij-claude-pair/issues/1

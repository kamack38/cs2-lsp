# cs2-lsp: plan

This project has two parts, both for Counter-Strike 2 `.cfg` files (`autoexec.cfg`, `practice.cfg`, …):

| Deliverable | Usable without the other? | Consumers |
|---|---|---|
| `tree-sitter-cs2cfg`: grammar plus queries | Yes. It provides highlighting, injections and locals. | Neovim, Helix, Zed, Emacs `treesit` |
| `cs2-lsp`: the server binary (LSP 3.17, stdio) | No. It parses with the grammar above. | Any LSP client |

Facts marked **[verify]** have not been checked in game yet.

## 1. Toolchain

- **Rust:** edition 2024, MSRV 1.88 (the code uses let-chains).
- **tree-sitter:** CLI 0.26 (ABI 15); Rust crate `tree-sitter` 0.26.
- **LSP:** `tower-lsp-server` 0.23 on `tokio`; `serde`/`serde_json` for the database.
- **Position encoding:** UTF-8 when the client offers it (tree-sitter works in bytes), otherwise UTF-16 through `pos::LineIndex`.

## 2. Layout

```
tree-sitter-cs2cfg/        # standalone grammar package
  grammar.js
  queries/{highlights,injections,locals}.scm
  test/corpus/*.txt, test/highlight/*.cfg
cs2-lsp/
  src/main.rs              # tower-lsp-server wiring, --cheat-protected and --align flags
  src/format.rs            # whole-document formatting, optional column alignment
  src/db.rs                # embedded JSON database (include_str! + OnceLock)
  src/analysis.rs          # diagnostics, hover, completion, semantic tokens
  src/pos.rs               # byte <-> UTF-16 positions
  data/
    commands.json          # GENERATED: cvarlist + removed.json + extra.json
    keys.json              # GENERATED: Bind page keys + letters, digits, punctuation, keypad
    items.json             # GENERATED: give-able entities from entity-list.md
    extra.json             # hand-written: input actions cvarlist doesn't print (+attack, buy, …)
    removed.json           # hand-written: commands gone from CS2, with replacements
xtask/                     # `cargo xtask gen-data [resources-dir]`
resources/                 # inputs to xtask, not shipped (the cvarlist log is gitignored)
```

## 3. The language

- A **statement** ends at a newline or at `;`; a `;` inside quotes does not end it.
- A **comment** runs from `//` to the end of the line; `//` inside quotes is not a comment.
- A **command** is a name followed by arguments separated by spaces or tabs. Names may start with `+`/`-` and are case-insensitive, so the server lowercases them before lookup.
- An **argument** is a quoted string (no escapes, so the next `"` closes it; an unclosed one gets a `MISSING "` node), a number, or a bare word. `bind / …` keeps `/` as a word.
- **Nested scripts:** for `alias`, `bind` and `bind_mac`, every argument after the first is cfg source. The game joins those arguments with spaces, and quotes don't nest, so `alias quk "echo "a b"; echo "c d""` runs `echo a b ; echo c d`.
  - **Server:** it takes the bytes from the second argument to the end of the command, turns quotes into spaces (byte offsets stay the same) and analyses the result recursively.
  - **Injection query:** it injects each quoted piece separately. Combined injections glue the ranges together without the gaps between them.
- **`+` release rule:** when a bound string starts with `+`, releasing the key re-runs it with only the first `+` flipped to `-`.
- **Keypad:** CS2 uses `kp_1`…`kp_9` and `kp_divide` (key code 47). `kp_0` and the other keypad operators are **[verify]**.

### Queries

| File | Contents |
|---|---|
| `highlights.scm` | Comments, strings, numbers; `command_name` as `@function`; `true`/`false` as `@boolean`; bind/alias/exec/echo/say/… as `@keyword`; the key argument of bind-type commands as `@constant`. tree-sitter 0.26 (like Neovim) lets the **last** matching pattern win, so patterns go generic → specific. |
| `injections.scm` | Quoted script pieces of `alias`/`bind`/`bind_mac` and single-word binds as `cs2cfg`; comments as `comment`. |
| `locals.scm` | `alias NAME` defines NAME; `command_name` is a reference. |

The cvar list is not in the queries (thousands of names, changes every patch); the server reports unknown names instead.

## 4. Data pipeline

`cargo xtask gen-data` merges these sources, in this order:
1. **cvarlist:** `resources/*cvarlist*.txt`, a VConsole dump (build 10955, 4386 rows). It is required, and it is gitignored because the log holds the dumper's SteamID, Steam name, paths and hardware.
   - Rows sit between `]: cvar list` and `N total convars/concommands`. Each row has the form `[   Console              ]: name : value : flags : description`, split on `" : "`.
   - Values are the dumper's settings, not defaults. Values of `a`/`user`/`per_user` cvars and machine-specific ones (`hostname`, `cl_language`, `engine_*`, `soundsystem_*`) are dropped.
2. **`removed.json`:** 266 names gone since the 2023 wiki list, marked `removed`, with replacements where one is known (e.g. `cl_crosshairsize` → `cl_crosshair_length`). xtask warns if a name comes back.
3. **`extra.json`:** input actions and commands the dump doesn't list (`+attack`, `+jump`, `buy`, `drop`, …), marked `source: "manual"`. xtask warns once a name appears in the dump.
4. `-x` is generated for every `+x`.

**Keys** come from the wiki Bind page, plus letters, digits, punctuation and keypad names. **Items** come from `resources/entity-list.md` (Poggicek/cs2-docs, MIT): `weapon_*`/`item_*` names, without the abstract bases.

**Inference:**
- **Type:** `true`/`false` means bool, a decimal value means float, and 3–4 numbers mean vector. Whole numbers say nothing: the dump prints `0` for string cvars, so int inference caused false errors.
- **Enums:** parsed from `N = label` / `N=label` / `N:'label'` descriptions.
- **Obsolescence:** `OBSOLETE` in a description means `status: "obsolete"`; `(DISABLED)` marks individual enum values.

**Refreshing:** replace the log and rerun `cargo xtask gen-data`; the JSON diff shows every change.

## 5. Server capabilities

| Capability | What it does |
|---|---|
| `didOpen/didChange/didClose` | Full sync with a full reparse (cfg files are small). |
| `publishDiagnostics` | See §6. |
| `completion` + `resolve` | Command names (outdated ones tagged deprecated and sorted last), bool/enum values, key names after bind-type commands, items after `give`, and commands inside bind/alias scripts. Docs arrive in `resolve`. |
| `hover` | Commands (description, value, type, enum, flags, removal and replacement), aliases (their body), keys, `give` items, enum values. |
| `formatting` | Whitespace only: one space between cells, `a; b` groups kept, empty statements dropped, blank-line runs collapsed, comments and CRLF kept, files with syntax errors left alone. `--align` lines up runs of single-command lines into columns, padded with spaces or tabs per the client's `FormattingOptions`. Tokens written with no space between them (`"echo "a`) stay together. |
| `semanticTokens/full` | Cvars as `property`, aliases as `macro`, removed/obsolete names with `deprecated`. Plain commands and unknown names get no token, so tree-sitter's `@keyword` on `alias`, `bind`, … survives. |

## 6. Diagnostics

| Code | Severity | Trigger |
|---|---|---|
| `syntax` | Error | tree-sitter `ERROR`/`MISSING` nodes |
| `unknown-command` | Warning (Information for `+`/`-` names) | Not in the database and not an alias in the file |
| `removed-command` | Warning + `Deprecated` | In `removed.json`; names the replacement if known |
| `obsolete` | Warning + `Deprecated` | `status: "obsolete"`, or a disabled enum value |
| `bad-value` | Warning | A bool/float cvar given a value of the wrong type |
| `cheat-protected` | Information, **only with `--cheat-protected`** | `cheat` flag |
| `unknown-key` | Warning | Bind key not in `keys.json` (e.g. `f13`) |
| `unknown-item` | Information | `give` argument not in `items.json` |

Commands inside bind/alias scripts are checked too.

## 7. Testing

- **Grammar:** `tree-sitter test` (corpus and highlight assertions).
- **Rust:** `TMPDIR=$PWD/target/tmp cargo test --workspace`. The custom TMPDIR is needed when `/tmp` is mounted `noexec`, which makes doctests fail silently.
- **Lint:** `cargo clippy --workspace --all-targets -- -D warnings`.
- **Smoke test:** Valve's `gamemode_*.cfg` produce only a few `unknown-command` warnings, for CS:GO-era names.

## 8. Open questions [verify in game]

- Does CS2 still break tokens on `{ } ( ) ' :`, as Source 1 did?
- What are the CS2 names for keypad 0, `.`, `*`, `-` and `+`?
- Do knife and skin names (`weapon_knife_karambit`) work with `give`?
- Are the hand-mapped replacements `cl_crosshairsize → cl_crosshair_length` and `cl_crosshairalpha → cl_crosshaircolor_a` exact equivalents?

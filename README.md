# cs2-lsp

Language server and tree-sitter grammar for Counter-Strike 2 `.cfg` files (`autoexec.cfg`, practice configs, …).

- `tree-sitter-cs2cfg/` is a standalone grammar with highlights, injections (bind/alias strings are highlighted as cfg) and locals. It works without the server.
- `cs2-lsp/` is the language server: diagnostics, hover and completion, backed by a database of CS2 commands and cvars.

See [PLAN.md](PLAN.md) for the design, the data sources and what is still to come.

## Flags

| Flag | Effect |
|---|---|
| `--cheat-protected` | Report commands that only work with `sv_cheats 1`. Off by default. |
| `--align` | Formatting lines up the arguments and trailing comments of consecutive commands into columns. Off by default. |


## Build

```sh
cargo build --release            # target/release/cs2-lsp (speaks LSP over stdio)
cargo test
(cd tree-sitter-cs2cfg && tree-sitter generate && tree-sitter test)
cargo xtask gen-data             # regenerate cs2-lsp/data/*.json from resources/ and the hand-written files in it
```

## Editor setup

- [Neovim](docs/neovim.md): filetype detection, language server, tree-sitter highlighting and semantic token groups.

Base highlighting (comments, strings, numbers, keywords, key names) comes from the tree-sitter grammar. The server adds semantic tokens only for what the grammar can't know (cvars, aliases, removed names), so use both for full colouring.

## Formatting

`textDocument/formatting` only changes whitespace: quotes, name casing and the text of strings and comments stay as written.

- One space between a command and its arguments; indentation and trailing spaces are removed.
- Commands grouped on one line stay together as `a; b`; empty statements (`;;`) are removed.
- Comments are kept; runs of blank lines collapse to one.
- CRLF files stay CRLF. Files with syntax errors are left alone.

With `--align`, every run of lines holding one command each is lined up into columns. Blank lines, comment-only lines and `a; b` lines end a run. The editor's tab settings decide between spaces and tabs:

```cfg
// spaces                       // tabs (tabstop=4)
volume      0.5  // loud        volume→→0.5→→// loud
sensitivity 1.25                sensitivity→1.25
fps_max     0    // off         fps_max→→0→→// off
```

## Data

`cargo xtask gen-data` builds the command list from:
- a VConsole `cvarlist` log in `resources/*cvarlist*.txt` (build 10955, 4386 entries)
- `cs2-lsp/data/removed.json`, which lists commands that are gone from the game (from the 2023 wiki list), with replacements where known
- `cs2-lsp/data/extra.json`, which holds the input actions (`+jump`, `+attack`, …) that `cvarlist` doesn't print

Bind key names come from the saved Valve wiki *Bind* page in `resources/`.

Weapon and item names for `give` (`weapon_ak47`, `item_kevlar`, …) come from `resources/entity-list.md`, the entity dump in [Poggicek/cs2-docs](https://github.com/Poggicek/cs2-docs/blob/master/docs/dumped-data/entity-list.md) (MIT, dumped 2024-11-15). To refresh it:

```sh
curl -sSfL -o resources/entity-list.md https://raw.githubusercontent.com/Poggicek/cs2-docs/master/docs/dumped-data/entity-list.md
cargo xtask gen-data
```

## License

MIT, see [LICENSE](LICENSE). `resources/entity-list.md` is from [Poggicek/cs2-docs](https://github.com/Poggicek/cs2-docs) (MIT).

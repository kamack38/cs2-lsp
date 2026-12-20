# cs2-lsp

Language server and tree-sitter grammar for Counter-Strike 2 `.cfg` files (`autoexec.cfg`, practice configs, …).

- `tree-sitter-cs2cfg/` is a standalone grammar with highlights, injections (bind/alias strings are highlighted as cfg) and locals. It works without the server.
- `cs2-lsp/` is the language server: diagnostics, hover and completion, backed by a database of CS2 commands and cvars.

See [PLAN.md](PLAN.md) for the design, the data sources and what is still to come.

## Flags

| Flag | Effect |
|---|---|
| `--cheat-protected` | Report commands that only work with `sv_cheats 1`. Off by default. |


## Build

```sh
cargo build --release            # target/release/cs2-lsp (speaks LSP over stdio)
cargo test
(cd tree-sitter-cs2cfg && tree-sitter generate && tree-sitter test)
cargo xtask gen-data             # regenerate cs2-lsp/data/*.json from resources/ and the hand-written files in it
```

## Neovim

```lua
vim.filetype.add({
  filename = { ['autoexec.cfg'] = 'cs2cfg' },
  pattern = { ['.*/csgo/cfg/.*%.cfg'] = 'cs2cfg' },
})

vim.lsp.config('cs2_lsp', {
  cmd = { '/path/to/cs2-lsp' },
  filetypes = { 'cs2cfg' },
})
vim.lsp.enable('cs2_lsp')
```

Pass flags in `cmd`, e.g. `cmd = { '/path/to/cs2-lsp', '--cheat-protected' }`.

### Highlighting

Base highlighting (comments, strings, numbers, keywords, key names) comes from the tree-sitter grammar. The language server only adds semantic tokens for what the grammar can't know, so with the server alone most of the buffer stays uncoloured.

Build the parser and install the queries:

```sh
cd tree-sitter-cs2cfg
tree-sitter build -o ~/.local/share/nvim/site/parser/cs2cfg.so
mkdir -p ~/.local/share/nvim/site/queries/cs2cfg
cp queries/*.scm ~/.local/share/nvim/site/queries/cs2cfg/
```

Then start tree-sitter highlighting for the `cs2cfg` filetype (set up by `vim.filetype.add` above):

```lua
vim.api.nvim_create_autocmd('FileType', {
  pattern = 'cs2cfg',
  callback = function() vim.treesitter.start() end,
})
```

The grammar and the server work together: tree-sitter provides the base colours, and the server provides diagnostics, hover, completion and these semantic tokens on top:

| Name | Semantic token | Neovim group |
|---|---|---|
| known cvar | `property` | `@lsp.type.property` |
| alias defined in the file | `macro` | `@lsp.type.macro` |
| removed or obsolete cvar/command | `property`/`function` + `deprecated` | `@lsp.mod.deprecated` (struck through in most themes) |
| plain command, unknown name | none (keeps the tree-sitter colour) | |

If your colour scheme doesn't style `@lsp.mod.deprecated`, add `vim.api.nvim_set_hl(0, '@lsp.mod.deprecated', { strikethrough = true })`.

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

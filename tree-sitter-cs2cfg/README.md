# tree-sitter-cs2cfg

[tree-sitter](https://tree-sitter.github.io/) grammar for Counter-Strike 2 `.cfg` files (`autoexec.cfg`, `practice.cfg`, …).

It works on its own, with no language server: highlighting, injections (bind and alias scripts are highlighted as cfg) and locals (alias definitions and references). The [cs2-lsp](https://github.com/kamack38/cs2-lsp) language server builds on it.

## Syntax

- A statement ends at a newline or `;`. A `;` inside quotes does not end it.
- `//` starts a comment that runs to the end of the line.
- A command is a name, bare (`sensitivity`) or quoted (`"sensitivity"`), followed by arguments: quoted strings (no escapes), numbers or bare words.

```cfg
// Jump-throw
alias "+jt" "+jump; -attack"
alias "-jt" "-jump"
bind space +jt
cl_crosshair_gap -1; "sensitivity" "1.5"
```

## Nodes

`source_file`, `command` (fields `name` and `argument`), `command_name`, `string`, `string_content`, `number`, `word`, `comment`.

## Neovim

```sh
tree-sitter build -o ~/.local/share/nvim/site/parser/cs2cfg.so
mkdir -p ~/.local/share/nvim/site/queries/cs2cfg
cp queries/*.scm ~/.local/share/nvim/site/queries/cs2cfg/
```

```lua
vim.filetype.add({
  filename = { ['autoexec.cfg'] = 'cs2cfg' },
  pattern = { ['.*/csgo/cfg/.*%.cfg'] = 'cs2cfg' },
})
vim.api.nvim_create_autocmd('FileType', {
  pattern = 'cs2cfg',
  callback = function() vim.treesitter.start() end,
})
```

## Rust

```toml
[dependencies]
tree-sitter = "0.26"
tree-sitter-cs2cfg = "0.1"
```

```rust
let mut parser = tree_sitter::Parser::new();
parser.set_language(&tree_sitter_cs2cfg::LANGUAGE.into())?;
let tree = parser.parse("bind space +jump\n", None).unwrap();
```

## Development

```sh
tree-sitter generate   # after editing grammar.js
tree-sitter test       # corpus and highlight tests
```

## License

MIT

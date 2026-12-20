# Neovim

## Setup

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

## Highlighting

Base highlighting (comments, strings, numbers, keywords, key names) comes from the tree-sitter grammar. The language server only adds semantic tokens for what the grammar can't know, so with the server alone most of the buffer stays uncoloured.

Build the parser and install the queries:

```sh
cd tree-sitter-cs2cfg
tree-sitter build -o ~/.local/share/nvim/site/parser/cs2cfg.so
mkdir -p ~/.local/share/nvim/site/queries/cs2cfg
cp queries/*.scm ~/.local/share/nvim/site/queries/cs2cfg/
```

Then start tree-sitter highlighting for the `cs2cfg` filetype (set up by `vim.filetype.add` in [Setup](#setup)):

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

## Formatting

`vim.lsp.buf.format()` formats the buffer. With `--align` in `cmd`, `expandtab` and `tabstop` decide whether columns are padded with spaces or tabs. See [Formatting](../README.md#formatting) for the rules.

; The script of bind/alias is itself cfg. The game joins every argument after the first with spaces
; (quotes don't nest), so each quoted piece after the first argument is injected as cfg:
;   bind x "+jump; -attack"
;   alias x "echo "a b"; echo c"   ->  `echo ` and `; echo ` are cfg; a, b, c stay plain arguments.
; shortcut: pieces are injected one by one, not joined, because combined injection ranges are glued
; without the spaces between them (`a b` would lex as `ab`). A bare word after a quoted piece
; (`alias x "echo "a" b"`) is then not known to be an argument; the language server handles it right.
(command
  name: (command_name) @_cmd
  .
  argument: (_)
  argument: (string (string_content) @injection.content)
  (#any-of? @_cmd "alias" "bind" "bind_mac")
  (#set! injection.language "cs2cfg"))

; Unquoted single-command binds: bind space +jump
(command
  name: (command_name) @_cmd
  .
  argument: (_)
  .
  argument: (word) @injection.content
  .
  (#any-of? @_cmd "alias" "bind" "bind_mac")
  (#set! injection.language "cs2cfg"))

((comment) @injection.content
  (#set! injection.language "comment"))

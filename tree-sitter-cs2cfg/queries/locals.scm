(source_file) @local.scope

; alias NAME "..." defines NAME (quoted or bare).
(command
  name: (command_name) @_cmd
  .
  argument: [(word) (string (string_content))] @local.definition
  (#eq? @_cmd "alias"))

(command_name) @local.reference

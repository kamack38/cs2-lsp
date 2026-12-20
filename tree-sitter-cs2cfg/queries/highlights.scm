; Generic patterns first: the tree-sitter 0.26 CLI and Neovim give later patterns priority.

(comment) @comment

(string) @string

(number) @number

(command_name) @function

((word) @boolean
  (#any-of? @boolean "true" "false"))

((command_name) @keyword
  (#any-of? @keyword
    "alias" "bind" "bind_mac" "bindtoggle" "BindToggle" "unbind" "unbind_mac" "unbindall"
    "exec" "execifexists" "toggle" "incrementvar" "host_writeconfig"
    "echo" "echoln" "say" "say_team"))

; First argument of key-binding commands is a key name.
(command
  name: (command_name) @keyword
  .
  argument: [(word) (string) (number)] @constant
  (#any-of? @keyword "bind" "unbind" "bind_mac" "unbind_mac" "bindtoggle" "BindToggle"))

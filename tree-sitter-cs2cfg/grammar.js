/**
 * @file Counter-Strike 2 cfg (autoexec.cfg) grammar for tree-sitter
 * @author kamack38
 * @license MIT
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

// A bare token: anything up to whitespace, `;`, `"` or `//`.
// shortcut: a token ending in a single `/` (e.g. `a/`) splits into `a` and `/`; the only real case, `bind / …`, is the lone `/` alternative.
const BARE = /([^\s;"/]|\/[^\s;"/])+|\//;

export default grammar({
  name: 'cs2cfg',

  // Newlines end statements, so they are not extras.
  extras: $ => [/[ \t\r\f\uFEFF]/, $.comment],

  rules: {
    source_file: $ => seq(
      optional($.command),
      repeat(seq($._terminator, optional($.command))),
    ),

    _terminator: _ => choice('\n', ';'),

    command: $ => seq(
      field('name', $.command_name),
      repeat(field('argument', $._argument)),
    ),

    // Source also accepts a quoted name: "sensitivity" "1.5".
    command_name: _ => token(choice(BARE, /"[^"\s;]+"/)),

    _argument: $ => choice($.string, $.number, $.word),

    // No escape sequences: the next `"` closes the string. An unclosed string
    // gets a MISSING `"` from error recovery, which the server reports.
    string: $ => seq(
      '"',
      optional($.string_content),
      token.immediate('"'),
    ),

    string_content: _ => token.immediate(prec(1, /[^"\n]+/)),

    number: _ => token(prec(1, /[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?/)),

    word: _ => BARE,

    comment: _ => token(prec(2, seq('//', /[^\n]*/))),
  },
});

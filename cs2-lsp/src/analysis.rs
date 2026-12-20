//! Diagnostics, hover and completion over a cfg document. Pure functions; `main.rs` does the LSP wiring.

use crate::db::{Command, Kind, Type, db};
use crate::pos::LineIndex;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;
use tower_lsp_server::ls_types::*;
use tree_sitter::{Node, Parser, Tree};

const BIND_KEY_CMDS: &[&str] = &["bind", "unbind", "bind_mac", "unbind_mac", "bindtoggle"];
const GIVE_CMDS: &[&str] = &["give", "give_oriented"];
/// Diagnostic code of commands that need `sv_cheats 1`; `main.rs` hides them unless `--cheat-protected` is set.
pub const CHEAT_PROTECTED: &str = "cheat-protected";
/// Commands whose second argument is itself cfg source.
const SCRIPT_CMDS: &[&str] = &["bind", "bind_mac", "alias"];

pub fn parse(src: &str) -> Tree {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_cs2cfg::LANGUAGE.into())
        .expect("grammar ABI mismatch");
    parser
        .parse(src, None)
        .expect("parse cannot fail without a timeout")
}

fn text<'a>(n: Node, src: &'a str) -> &'a str {
    &src[n.byte_range()]
}

/// An argument's value, without quotes.
fn unquote<'a>(n: Node, src: &'a str) -> &'a str {
    if n.kind() == "string" {
        n.named_child(0).map_or("", |c| text(c, src))
    } else {
        text(n, src)
    }
}

/// A command name without the quotes of `"sensitivity" 2`.
fn name_text<'a>(n: Node, src: &'a str) -> &'a str {
    text(n, src).trim_matches('"')
}

fn name_of(cmd: Node, src: &str) -> String {
    cmd.child_by_field_name("name")
        .map_or(String::new(), |n| name_text(n, src).to_lowercase())
}

fn args(cmd: Node) -> Vec<Node> {
    let mut cursor = cmd.walk();
    cmd.children_by_field_name("argument", &mut cursor)
        .collect()
}

/// Bytes of a bind/alias script: every argument after the first. The game joins them with spaces and
/// quotes don't nest, so `alias x "echo "a b"; echo c"` runs `echo a b ; echo c`.
fn script_range(cmd: Node, src: &str) -> Option<Range<usize>> {
    if !SCRIPT_CMDS.contains(&name_of(cmd, src).as_str()) {
        return None;
    }
    let a = args(cmd);
    Some(a.get(1)?.start_byte()..a.last()?.end_byte())
}

/// The script as the game runs it. Quotes become spaces, so byte offsets stay valid.
fn script_text(src: &str, r: Range<usize>) -> String {
    src[r].replace('"', " ")
}

fn commands(tree: &Tree) -> impl Iterator<Item = Node<'_>> {
    let root = tree.root_node();
    (0..root.named_child_count() as u32)
        .filter_map(move |i| root.named_child(i))
        .filter(|n| n.kind() == "command")
}

/// `alias NAME BODY` definitions: lowercase name -> body.
// shortcut: top-level aliases of this file only; index other cfg files when cross-file aliases are needed.
pub fn aliases(src: &str, tree: &Tree) -> HashMap<String, String> {
    commands(tree)
        .filter(|c| name_of(*c, src) == "alias")
        .filter_map(|c| {
            let body = script_range(c, src).map_or(String::new(), |r| {
                script_text(src, r)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            Some((unquote(*args(c).first()?, src).to_lowercase(), body))
        })
        .collect()
}

pub fn diagnostics(src: &str, idx: &LineIndex) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let tree = parse(src);
    check(src, &tree, 0, &aliases(src, &tree), idx, &mut out);
    out
}

fn check(
    src: &str,
    tree: &Tree,
    base: usize,
    aliases: &HashMap<String, String>,
    idx: &LineIndex,
    out: &mut Vec<Diagnostic>,
) {
    let mut push =
        |n: Node, severity, code: &str, message: String, tags: Option<Vec<DiagnosticTag>>| {
            out.push(Diagnostic {
                range: idx.range(base + n.start_byte()..base + n.end_byte()),
                severity: Some(severity),
                code: Some(NumberOrString::String(code.into())),
                source: Some("cs2".into()),
                message,
                tags,
                ..Default::default()
            })
        };

    for (n, msg) in syntax_errors(tree) {
        push(n, DiagnosticSeverity::ERROR, "syntax", msg, None);
    }

    let mut scripts = Vec::new();
    for cmd in commands(tree) {
        let Some(name_node) = cmd.child_by_field_name("name") else {
            continue;
        };
        let name = name_text(name_node, src);
        let lower = name.to_lowercase();
        let a = args(cmd);
        match db().command(name) {
            None if aliases.contains_key(&lower) => {}
            // `cvarlist` omits most +/- input actions, so an unknown one is only a note.
            None => push(
                name_node,
                if name.starts_with(['+', '-']) {
                    DiagnosticSeverity::INFORMATION
                } else {
                    DiagnosticSeverity::WARNING
                },
                "unknown-command",
                format!("`{name}` is not a known CS2 command, cvar or alias"),
                None,
            ),
            Some(c) => {
                if c.is_removed() {
                    let msg = format!("`{}` was removed from CS2.{}", c.name, c.use_instead());
                    push(
                        name_node,
                        DiagnosticSeverity::WARNING,
                        "removed-command",
                        msg,
                        Some(vec![DiagnosticTag::DEPRECATED]),
                    );
                }
                if c.is_obsolete() {
                    let msg = format!("`{}` is obsolete: {}", c.name, c.description);
                    push(
                        name_node,
                        DiagnosticSeverity::WARNING,
                        "obsolete",
                        msg,
                        Some(vec![DiagnosticTag::DEPRECATED]),
                    );
                }
                if c.has_flag("cheat") {
                    let msg = format!(
                        "`{}` is cheat-protected and only works with `sv_cheats 1`",
                        c.name
                    );
                    push(
                        name_node,
                        DiagnosticSeverity::INFORMATION,
                        CHEAT_PROTECTED,
                        msg,
                        None,
                    );
                }
                if let (Kind::Cvar, Some(arg)) = (c.kind, a.first()) {
                    let value = unquote(*arg, src);
                    if let Some(msg) = value_problem(c, value) {
                        push(*arg, DiagnosticSeverity::WARNING, "bad-value", msg, None);
                    } else if let Some(n) =
                        value.parse::<i64>().ok().filter(|n| c.disabled.contains(n))
                    {
                        let msg = format!(
                            "`{} {n}` ({}) is disabled in CS2",
                            c.name, c.enumeration[&n]
                        );
                        push(
                            *arg,
                            DiagnosticSeverity::WARNING,
                            "obsolete",
                            msg,
                            Some(vec![DiagnosticTag::DEPRECATED]),
                        );
                    }
                }
            }
        }
        if BIND_KEY_CMDS.contains(&lower.as_str())
            && let Some(key) = a.first()
            && db().key(unquote(*key, src)).is_none()
        {
            let msg = format!("unknown key `{}`", unquote(*key, src));
            push(*key, DiagnosticSeverity::WARNING, "unknown-key", msg, None);
        }
        // Information only: the list holds entity names, so knife and skin names may still work in game.
        if GIVE_CMDS.contains(&lower.as_str())
            && let Some(item) = a.first()
            && db().item(unquote(*item, src)).is_none()
        {
            let msg = format!(
                "`{}` is not a known weapon or item entity",
                unquote(*item, src)
            );
            push(
                *item,
                DiagnosticSeverity::INFORMATION,
                "unknown-item",
                msg,
                None,
            );
        }
        scripts.extend(script_range(cmd, src));
    }
    for r in scripts {
        let script = script_text(src, r.clone());
        check(&script, &parse(&script), base + r.start, aliases, idx, out);
    }
}

/// `ERROR` and `MISSING` nodes, with their messages. Only subtrees that contain an error are walked.
fn syntax_errors(tree: &Tree) -> Vec<(Node<'_>, String)> {
    let mut out = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(n) = stack.pop() {
        if n.is_missing() {
            out.push((n, format!("missing `{}`", n.kind())));
        } else if n.is_error() {
            out.push((n, "syntax error".into()));
        } else if n.has_error() {
            let mut cursor = n.walk();
            stack.extend(n.children(&mut cursor));
        }
    }
    out
}

fn value_problem(c: &Command, v: &str) -> Option<String> {
    let num = v.parse::<f64>().is_ok();
    let name = &c.name;
    match c.ty? {
        Type::Bool
            if !num && !v.eq_ignore_ascii_case("true") && !v.eq_ignore_ascii_case("false") =>
        {
            Some(format!("`{name}` expects true/false or 0/1, got `{v}`"))
        }
        Type::Float if !num => Some(format!("`{name}` expects a number, got `{v}`")),
        _ => None,
    }
}

/// Descends into bind/alias scripts containing `byte`. Returns the innermost script, its offset and tree.
fn innermost(src: &str, byte: usize) -> (String, usize, Tree) {
    let (mut s, mut base) = (src.to_string(), 0);
    loop {
        let tree = parse(&s);
        let b = byte - base;
        let inner = commands(&tree)
            .find(|c| c.start_byte() <= b && b <= c.end_byte())
            .and_then(|c| script_range(c, &s))
            .filter(|r| r.start <= b && b <= r.end);
        match inner {
            Some(r) => {
                base += r.start;
                s = script_text(&s, r);
            }
            None => return (s, base, tree),
        }
    }
}

const FLAG_INFO: &[(&str, &str)] = &[
    ("a", "archived: saved to the user's config"),
    ("cheat", "needs `sv_cheats 1`"),
    ("cl", "client"),
    ("sv", "server"),
    ("rep", "replicated from the server"),
    ("user", "sent to the server as user info"),
    ("per_user", "per user / split-screen slot"),
];

pub fn command_markdown(c: &Command) -> String {
    let ty = c.ty.map_or(String::new(), |t| format!(" · {t}"));
    let mut md = format!("**{}** · {}{ty}\n", c.name, c.kind);
    // `write!` into a String can't fail, so its `fmt::Result` is ignored below.
    if c.is_obsolete() {
        md.push_str("\n**Obsolete.**\n");
    }
    if c.is_removed() {
        let _ = writeln!(
            md,
            "\n**Removed from CS2** (missing from the current cvarlist).{}",
            c.use_instead()
        );
    }
    if !c.description.is_empty() {
        let _ = writeln!(md, "\n{}", c.description);
    }
    if let Some(v) = &c.value {
        let _ = writeln!(
            md,
            "\nValue in dump: `{v}` (may be the dumper's setting, not the default)"
        );
    }
    if !c.enumeration.is_empty() {
        md.push('\n');
        for (v, label) in &c.enumeration {
            let _ = if c.disabled.contains(v) {
                writeln!(md, "- ~~`{v}` {label}~~")
            } else {
                writeln!(md, "- `{v}` {label}")
            };
        }
    }
    if !c.flags.is_empty() {
        let flags: Vec<String> = c
            .flags
            .iter()
            .map(|f| match FLAG_INFO.iter().find(|(k, _)| k == f) {
                Some((_, info)) => format!("`{f}` ({info})"),
                None => format!("`{f}`"),
            })
            .collect();
        let _ = writeln!(md, "\nFlags: {}", flags.join(", "));
    }
    let source = if c.source == "manual" {
        "added by hand (not printed by `cvarlist`)"
    } else {
        c.source.as_str()
    };
    let _ = write!(md, "\n_Source: {source}_");
    md
}

pub fn hover(src: &str, idx: &LineIndex, byte: usize) -> Option<Hover> {
    let (s, base, tree) = innermost(src, byte);
    let s = s.as_str();
    let node = tree
        .root_node()
        .descendant_for_byte_range(byte - base, byte - base)?;
    let node = if node.kind() == "string_content" {
        node.parent()?
    } else {
        node
    };
    let cmd = std::iter::successors(Some(node), |n| n.parent()).find(|n| n.kind() == "command")?;
    let name = name_of(cmd, s);
    let value = if node.kind() == "command_name" {
        match db().command(&name) {
            Some(c) => command_markdown(c),
            None => format!(
                "**{name}** · alias\n\n```cs2cfg\n{}\n```",
                aliases(src, &parse(src)).get(&name)?
            ),
        }
    } else if args(cmd).first() == Some(&node) {
        let arg = unquote(node, s);
        if BIND_KEY_CMDS.contains(&name.as_str()) {
            format!("**{arg}** · key\n\n{}", db().key(arg)?)
        } else if GIVE_CMDS.contains(&name.as_str()) {
            format!("**{arg}** · weapon/item\n\n{}", db().item(arg)?)
        } else {
            let c = db().command(&name)?;
            format!(
                "`{} {arg}`: {}",
                c.name,
                c.enumeration.get(&arg.parse().ok()?)?
            )
        }
    } else {
        return None;
    };
    Some(Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: Some(idx.range(base + node.start_byte()..base + node.end_byte())),
    })
}

pub fn completion(src: &str, idx: &LineIndex, byte: usize) -> Vec<CompletionItem> {
    let line_start = src[..byte].rfind('\n').map_or(0, |i| i + 1);
    complete_in(src, line_start, byte, &aliases(src, &parse(src)), idx)
}

/// Completes the statement that runs from `from` to the cursor. Text-based, so it works on half-typed lines.
fn complete_in(
    src: &str,
    from: usize,
    byte: usize,
    aliases: &HashMap<String, String>,
    idx: &LineIndex,
) -> Vec<CompletionItem> {
    let b = src.as_bytes();
    let mut tokens: Vec<(usize, &str)> = Vec::new();
    let mut open_quote = false;
    let mut i = from;
    while i < byte {
        match b[i] {
            b';' => {
                tokens.clear();
                i += 1;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            b'/' if b.get(i + 1) == Some(&b'/') => return Vec::new(), // inside a comment
            b'"' => {
                let start = i + 1;
                match src[start..byte].find('"') {
                    Some(len) => {
                        tokens.push((start, &src[start..start + len]));
                        i = start + len + 1;
                    }
                    None => {
                        open_quote = true;
                        tokens.push((start, &src[start..byte]));
                        i = byte;
                    }
                }
            }
            _ => {
                let start = i;
                // A word ends at whitespace, `;`, `"` or `//` (where a comment starts), as in the grammar.
                while i < byte && !b" \t\r;\"".contains(&b[i]) && !b[i..].starts_with(b"//") {
                    i += 1;
                }
                tokens.push((start, &src[start..i]));
            }
        }
    }
    let in_token = open_quote || tokens.last().is_some_and(|(s, t)| s + t.len() == byte);
    let (index, partial_start) = match tokens.last() {
        Some(&(s, _)) if in_token => (tokens.len() - 1, s),
        _ => (tokens.len(), byte),
    };
    let cmd = tokens.first().map(|(_, t)| t.to_lowercase());
    let cmd = cmd.as_deref();
    // Past the first argument of bind/alias: the rest is a script. Complete it the way the game runs it,
    // with every argument joined and quotes gone, so `alias x "echo "a b"; e|` completes `e`.
    if index >= 2 && SCRIPT_CMDS.contains(&cmd.unwrap_or_default()) {
        let start = tokens.get(2).map_or(byte, |&(s, _)| s);
        let script = format!(
            "{}{}{}",
            &src[..start],
            src[start..byte].replace('"', " "),
            &src[byte..]
        );
        return complete_in(&script, start, byte, aliases, idx);
    }

    let items = match (index, cmd) {
        (0, _) => command_items(aliases, |_| true),
        (1, Some(c)) if BIND_KEY_CMDS.contains(&c) => name_items(&db().keys),
        (1, Some(c)) if GIVE_CMDS.contains(&c) => name_items(&db().items),
        (1, Some("toggle" | "incrementvar")) => {
            command_items(&HashMap::new(), |c| c.kind == Kind::Cvar)
        }
        (1, Some(c)) => db().command(c).map_or_else(Vec::new, value_items),
        _ => Vec::new(),
    };
    let range = idx.range(partial_start..byte);
    items
        .into_iter()
        .map(|mut it| {
            it.text_edit = Some(CompletionTextEdit::Edit(TextEdit {
                range,
                new_text: it.label.clone(),
            }));
            it
        })
        .collect()
}

/// Completion items for a name -> description table (keys, weapons/items).
fn name_items(table: &HashMap<String, String>) -> Vec<CompletionItem> {
    table
        .iter()
        .map(|(name, description)| CompletionItem {
            label: name.clone(),
            kind: Some(CompletionItemKind::CONSTANT),
            detail: Some(description.clone()),
            ..Default::default()
        })
        .collect()
}

fn command_items(
    aliases: &HashMap<String, String>,
    keep: impl Fn(&Command) -> bool,
) -> Vec<CompletionItem> {
    let cmds = db()
        .commands
        .values()
        .filter(|c| keep(c))
        .map(|c| CompletionItem {
            label: c.name.clone(),
            kind: Some(if c.kind == Kind::Cvar {
                CompletionItemKind::VARIABLE
            } else {
                CompletionItemKind::FUNCTION
            }),
            detail: c.value.as_ref().map(|v| {
                format!(
                    "{} = {v}",
                    c.ty.map_or_else(|| c.kind.to_string(), |t| t.to_string())
                )
            }),
            tags: c.is_outdated().then(|| vec![CompletionItemTag::DEPRECATED]),
            // Outdated names sort last.
            sort_text: Some(format!(
                "{}{}",
                u8::from(c.is_outdated()),
                c.name.to_lowercase()
            )),
            data: Some(serde_json::Value::String(c.name.clone())),
            ..Default::default()
        });
    let alias_items = aliases.iter().map(|(name, body)| CompletionItem {
        label: name.clone(),
        kind: Some(CompletionItemKind::SNIPPET),
        detail: Some(format!("alias: {body}")),
        ..Default::default()
    });
    cmds.chain(alias_items).collect()
}

fn value_items(c: &Command) -> Vec<CompletionItem> {
    if c.ty == Some(Type::Bool) {
        return ["true", "false"]
            .map(|v| CompletionItem {
                label: v.into(),
                kind: Some(CompletionItemKind::VALUE),
                ..Default::default()
            })
            .into();
    }
    c.enumeration
        .iter()
        .map(|(v, label)| CompletionItem {
            label: v.to_string(),
            kind: Some(CompletionItemKind::ENUM_MEMBER),
            detail: Some(label.clone()),
            tags: c
                .disabled
                .contains(v)
                .then(|| vec![CompletionItemTag::DEPRECATED]),
            sort_text: Some(format!("{v:>6}")),
            ..Default::default()
        })
        .collect()
}

/// Fills in documentation for a command completion item (sent lazily to keep the list small).
pub fn resolve(mut item: CompletionItem) -> CompletionItem {
    if let Some(c) = item
        .data
        .as_ref()
        .and_then(|d| d.as_str())
        .and_then(|n| db().command(n))
    {
        item.documentation = Some(Documentation::MarkupContent(MarkupContent {
            kind: MarkupKind::Markdown,
            value: command_markdown(c),
        }));
    }
    item
}

/// Indexes into `legend().token_types`.
const TOKEN_COMMAND: u32 = 0;
const TOKEN_CVAR: u32 = 1;
const TOKEN_ALIAS: u32 = 2;
/// Bit in `token_modifiers_bitset`: removed or obsolete.
const MOD_DEPRECATED: u32 = 1;

pub fn legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        // Cvars are `property`, not `variable`: themes draw @variable as plain text, which would override
        // tree-sitter's colour with no colour at all.
        token_types: vec![
            SemanticTokenType::FUNCTION,
            SemanticTokenType::PROPERTY,
            SemanticTokenType::MACRO,
        ],
        token_modifiers: vec![SemanticTokenModifier::DEPRECATED],
    }
}

/// A semantic token before LSP's relative encoding.
struct RawToken {
    bytes: Range<usize>,
    token_type: u32,
    modifiers: u32,
}

/// Only what tree-sitter can't know: whether a name is a cvar or an alias, and whether a command or cvar
/// is outdated. Unknown names get no token, so they keep their tree-sitter colour (and their diagnostic).
pub fn semantic_tokens(src: &str, idx: &LineIndex) -> Vec<SemanticToken> {
    let mut raw = Vec::new();
    let tree = parse(src);
    collect_tokens(src, &tree, 0, &aliases(src, &tree), &mut raw);
    raw.sort_by_key(|t| t.bytes.start);
    let mut prev = Position::new(0, 0);
    raw.into_iter()
        .map(|t| {
            let p = idx.position(t.bytes.start);
            let delta_line = p.line - prev.line;
            let delta_start = if delta_line == 0 {
                p.character - prev.character
            } else {
                p.character
            };
            prev = p;
            SemanticToken {
                delta_line,
                delta_start,
                // Names never span lines.
                length: idx.position(t.bytes.end).character - p.character,
                token_type: t.token_type,
                token_modifiers_bitset: t.modifiers,
            }
        })
        .collect()
}

/// A token for every command name that needs one, including those inside bind/alias scripts.
fn collect_tokens(
    src: &str,
    tree: &Tree,
    base: usize,
    aliases: &HashMap<String, String>,
    out: &mut Vec<RawToken>,
) {
    for cmd in commands(tree) {
        let Some(n) = cmd.child_by_field_name("name") else {
            continue;
        };
        let name = name_text(n, src);
        let token = match db().command(name) {
            // Tree-sitter already colours commands (and keywords like `alias`, which a token would override).
            Some(c) if c.kind == Kind::Command && !c.is_outdated() => None,
            Some(c) => Some((
                if c.kind == Kind::Cvar {
                    TOKEN_CVAR
                } else {
                    TOKEN_COMMAND
                },
                if c.is_outdated() { MOD_DEPRECATED } else { 0 },
            )),
            None if aliases.contains_key(&name.to_lowercase()) => Some((TOKEN_ALIAS, 0)),
            None => None,
        };
        if let Some((token_type, modifiers)) = token {
            out.push(RawToken {
                bytes: base + n.start_byte()..base + n.end_byte(),
                token_type,
                modifiers,
            });
        }
        if let Some(r) = script_range(cmd, src) {
            let script = script_text(src, r.clone());
            collect_tokens(&script, &parse(&script), base + r.start, aliases, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diags(src: &str) -> Vec<(String, String)> {
        diagnostics(src, &LineIndex::new(src, true))
            .into_iter()
            .map(|d| {
                let NumberOrString::String(code) = d.code.unwrap() else {
                    unreachable!()
                };
                let r = d.range;
                (
                    code,
                    src.lines().nth(r.start.line as usize).unwrap()
                        [r.start.character as usize..r.end.character as usize]
                        .to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn clean_autoexec_has_no_diagnostics() {
        let src = "// crosshair\ncl_crosshair_length 2.5; cl_crosshair_gap -1\ncl_crosshair_recoil false\n\
                   alias +jt \"+jump; -attack\"\nalias -jt \"-jump\"\nbind space +jt\nbind mouse1 \"+attack\"\n\
                   my_unknown_cmd 0\n";
        let d = diags(src);
        assert_eq!(d, vec![("unknown-command".into(), "my_unknown_cmd".into())]);
    }

    /// Whether `src` produces a diagnostic `code` on exactly `text`.
    fn reports(src: &str, code: &str, text: &str) -> bool {
        diags(src).contains(&(code.into(), text.into()))
    }

    #[test]
    fn wrong_value_type_is_a_bad_value() {
        assert!(reports("volume fast\n", "bad-value", "fast"));
    }

    #[test]
    fn removed_cvar_is_reported() {
        assert!(reports(
            "cl_crosshairsize 5\n",
            "removed-command",
            "cl_crosshairsize"
        ));
    }

    #[test]
    fn unknown_bind_key_is_reported() {
        assert!(reports("bind f13 +jump\n", "unknown-key", "f13"));
    }

    #[test]
    fn unknown_give_item_is_reported() {
        assert!(reports("give weapon_ak74\n", "unknown-item", "weapon_ak74"));
    }

    #[test]
    fn known_give_item_is_clean() {
        assert_eq!(diags("give weapon_ak47\n"), vec![]);
    }

    #[test]
    fn quoted_command_names_are_valid() {
        assert_eq!(diags("\"sensitivity\" \"1.5\"\n"), vec![]);
    }

    #[test]
    fn commands_inside_bind_strings_are_checked() {
        assert!(reports(
            "bind x \"+jump; +nope\"\n",
            "unknown-command",
            "+nope"
        ));
    }

    #[test]
    fn unterminated_string_is_a_syntax_error() {
        assert!(
            diags("say \"open\n")
                .iter()
                .any(|(code, _)| code == "syntax")
        );
    }

    #[test]
    fn semantic_tokens_classify_names() {
        let src = "cl_crosshairsize 5\nalias go \"echo hi; cl_crosshair_gap 1\"\n  go; nope\n";
        let t: Vec<_> = semantic_tokens(src, &LineIndex::new(src, false))
            .iter()
            .map(|t| {
                (
                    t.delta_line,
                    t.delta_start,
                    t.length,
                    t.token_type,
                    t.token_modifiers_bitset,
                )
            })
            .collect();
        assert_eq!(
            t,
            [
                (0, 0, 16, TOKEN_CVAR, MOD_DEPRECATED), // removed cvar
                (1, 19, 16, TOKEN_CVAR, 0), // cl_crosshair_gap inside the script; `alias`/`echo` keep tree-sitter's colour
                (1, 2, 2, TOKEN_ALIAS, 0),  // go; `nope` is unknown and gets no token
            ]
        );
    }

    #[test]
    fn script_is_every_argument_after_the_name() {
        // Quotes don't nest: the game joins all arguments, so this runs `echo …; echo …`.
        let src = "alias \"quk\" \"echo \"sdfasdf asdfsdfas\"; echo \"dafasdf asdfasd\"\"\n";
        assert_eq!(diags(src), vec![]);
        assert_eq!(
            aliases(src, &parse(src))["quk"],
            "echo sdfasdf asdfsdfas ; echo dafasdf asdfasd"
        );
        let d = diags("alias quk \"echo \"a b\"; nope \"c\"\"\nbind x +nope2\n");
        assert_eq!(
            d,
            vec![
                ("unknown-command".into(), "nope".into()),
                ("unknown-command".into(), "+nope2".into())
            ]
        );
        let idx = LineIndex::new(src, true);
        let h = hover(src, &idx, src.rfind("echo").unwrap()).unwrap();
        let HoverContents::Markup(m) = h.contents else {
            unreachable!()
        };
        assert!(m.value.starts_with("**echo**"));
    }

    #[test]
    fn commands_after_a_bind_are_still_checked() {
        let d = diags("bind x \"+jump\"\nvolume fast\n");
        assert_eq!(d, vec![("bad-value".into(), "fast".into())]);
    }

    fn labels(src: &str) -> Vec<String> {
        let byte = src.find('|').unwrap();
        let src = src.replace('|', "");
        completion(&src, &LineIndex::new(&src, true), byte)
            .into_iter()
            .map(|i| i.label)
            .collect()
    }

    fn offers(src: &str, label: &str) -> bool {
        labels(src).iter().any(|l| l == label)
    }

    #[test]
    fn completes_command_names() {
        assert!(offers("cl_crosshairs|", "cl_crosshairsize"));
    }

    #[test]
    fn completes_bind_keys() {
        assert!(offers("bind mou|", "mouse1"));
    }

    #[test]
    fn completes_give_items() {
        assert!(offers("give weapon_a|", "weapon_ak47"));
    }

    #[test]
    fn completes_give_items_inside_a_bind() {
        assert!(offers("bind x \"give it|", "item_kevlar"));
    }

    #[test]
    fn completes_bool_values() {
        assert_eq!(labels("cl_crosshair_recoil |"), ["true", "false"]);
    }

    #[test]
    fn completes_enum_values() {
        assert!(offers("cl_hud_color |", "11"));
    }

    #[test]
    fn completes_commands_after_a_semicolon_in_a_bind() {
        assert!(offers("bind x \"+jump; +att|", "+attack"));
    }

    #[test]
    fn completes_commands_as_an_unquoted_bind_script() {
        assert!(offers("bind x |", "+attack"));
    }

    #[test]
    fn completes_aliases() {
        assert!(offers("alias go \"x\"\ng|", "go"));
    }

    #[test]
    fn completes_nothing_in_a_comment() {
        assert_eq!(labels("// cl_|"), Vec::<String>::new());
    }

    #[test]
    fn completes_nothing_after_a_comment_glued_to_a_word() {
        assert_eq!(labels("volume 0.5//cl_|"), Vec::<String>::new());
    }

    #[test]
    fn completes_commands_in_the_second_quoted_piece_of_a_script() {
        // Quotes don't nest: the game runs `echo a b ; +att…`.
        assert!(offers("alias x \"echo \"a b\"; +att|", "+attack"));
    }

    #[test]
    fn completes_nothing_for_an_argument_of_echo_in_a_script() {
        assert_eq!(labels("alias x \"echo \"cl_|"), Vec::<String>::new());
    }

    #[test]
    fn hover_on_names_keys_and_values() {
        let src = "bind mouse1 \"+lookatweapon\"\ncl_hud_color 6\n";
        let idx = LineIndex::new(src, true);
        let at = |needle: &str| {
            let h = hover(src, &idx, src.find(needle).unwrap()).unwrap();
            let HoverContents::Markup(m) = h.contents else {
                unreachable!()
            };
            m.value
        };
        assert!(at("mouse1").contains("Left click"));
        assert!(at("lookatweapon").contains("+lookatweapon"));
        assert!(at("cl_hud_color").contains("pink"));
        assert!(at("6").contains("red"));
    }
}

//! Whole-document formatting. Only whitespace, empty statements and blank lines change: quotes, casing and
//! the text of strings and comments stay as written, so the game runs exactly the same commands.

use crate::analysis::parse;
use tree_sitter::Node;

/// How aligned columns are padded; from the client's `FormattingOptions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent {
    Spaces,
    Tabs(usize),
}

/// One source line: its `;`-separated statements (each a list of cells) and a trailing comment.
#[derive(Default)]
struct Line<'a> {
    statements: Vec<Vec<&'a str>>,
    comment: Option<&'a str>,
}

impl<'a> Line<'a> {
    fn is_blank(&self) -> bool {
        self.statements.is_empty() && self.comment.is_none()
    }

    /// Moves the cells collected so far into a statement; `;;` leaves nothing to move.
    fn end_statement(&mut self, statement: &mut Vec<&'a str>) {
        if !statement.is_empty() {
            self.statements.push(std::mem::take(statement));
        }
    }
}

/// The formatted document, or `None` when it has syntax errors (formatting could move text across a
/// half-typed string). `align` lines up the cells of consecutive single-command lines into columns.
pub fn format(src: &str, align: Option<Indent>) -> Option<String> {
    let tree = parse(src);
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }

    let mut lines = Vec::new();
    let mut line = Line::default();
    let mut statement = Vec::new();
    let mut cursor = root.walk();
    for node in root.children(&mut cursor) {
        match node.kind() {
            "command" => cells(node, src, &mut statement, &mut line),
            "comment" => line.comment = Some(comment(node, src)),
            ";" => line.end_statement(&mut statement),
            "\n" => {
                line.end_statement(&mut statement);
                lines.push(std::mem::take(&mut line));
            }
            _ => {}
        }
    }
    line.end_statement(&mut statement);
    lines.push(line);

    // Runs of blank lines collapse to one; none at the start or end.
    lines.dedup_by(|a, b| a.is_blank() && b.is_blank());
    if lines.first().is_some_and(Line::is_blank) {
        lines.remove(0);
    }
    if lines.last().is_some_and(Line::is_blank) {
        lines.pop();
    }

    // Consecutive single-statement lines form one alignment block; every other line is its own group.
    let single = |l: &Line| l.statements.len() == 1;
    let out: Vec<String> = lines
        .chunk_by(|a, b| single(a) && single(b))
        .flat_map(|group| match align {
            Some(indent) if single(&group[0]) => aligned(group, indent),
            _ => group.iter().map(plain).collect(),
        })
        .collect();

    let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = out.join(newline);
    if !text.is_empty() {
        text.push_str(newline);
    }
    Some(text)
}

/// A command's name and arguments as written; a comment inside the command node goes to the line.
/// Tokens written with no space between them (`"echo "a`) stay one cell, so no space is added.
fn cells<'a>(cmd: Node, src: &'a str, statement: &mut Vec<&'a str>, line: &mut Line<'a>) {
    let mut cursor = cmd.walk();
    let mut last: Option<std::ops::Range<usize>> = None;
    for child in cmd.named_children(&mut cursor) {
        if child.kind() == "comment" {
            line.comment = Some(comment(child, src));
            continue;
        }
        let r = child.byte_range();
        match last {
            Some(prev) if prev.end == r.start => {
                let cell = statement.last_mut().expect("a glued token follows a cell");
                *cell = &src[prev.start..r.end];
                last = Some(prev.start..r.end);
            }
            _ => {
                statement.push(&src[r.clone()]);
                last = Some(r);
            }
        }
    }
}

/// A comment runs to the end of the line, so in a CRLF file it ends with `\r`.
fn comment<'a>(n: Node, src: &'a str) -> &'a str {
    src[n.byte_range()].trim_end()
}

fn plain(line: &Line) -> String {
    let code = line
        .statements
        .iter()
        .map(|s| s.join(" "))
        .collect::<Vec<_>>()
        .join("; ");
    match (code.is_empty(), line.comment) {
        (_, None) => code,
        (true, Some(c)) => c.to_owned(),
        (false, Some(c)) => format!("{code} {c}"),
    }
}

/// Lines with one statement each: cell `n` starts in column `n`, comments in the column after the last cell.
fn aligned(block: &[Line], indent: Indent) -> Vec<String> {
    let rows: Vec<&[&str]> = block.iter().map(|l| l.statements[0].as_slice()).collect();
    let columns = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    // Start column of each cell, plus one more for the comment.
    let mut starts = vec![0];
    for n in 0..columns {
        let widest = rows
            .iter()
            .filter_map(|r| r.get(n))
            .map(|c| width(c))
            .max()
            .unwrap_or(0);
        starts.push(next_stop(starts[n] + widest, indent));
    }

    block
        .iter()
        .zip(&rows)
        .map(|(line, row)| {
            let mut text = String::new();
            let mut col = 0;
            for (n, cell) in row.iter().enumerate() {
                pad(&mut text, col, starts[n], indent);
                text.push_str(cell);
                col = starts[n] + width(cell);
            }
            if let Some(c) = line.comment {
                pad(&mut text, col, starts[columns], indent);
                text.push_str(c);
            }
            text
        })
        .collect()
}

// shortcut: one column per char, so wide (CJK) chars misalign; use display width if anyone aligns them.
fn width(s: &str) -> usize {
    s.chars().count()
}

/// The first column a following cell may start in: one space after `end`, or the next tab stop.
fn next_stop(end: usize, indent: Indent) -> usize {
    match indent {
        Indent::Spaces => end + 1,
        Indent::Tabs(size) => (end / size + 1) * size,
    }
}

/// Pads `text` (currently ending at column `from`) up to column `to`.
fn pad(text: &mut String, from: usize, to: usize, indent: Indent) {
    match indent {
        Indent::Spaces => text.extend(std::iter::repeat_n(' ', to - from)),
        // Each tab jumps to the next stop, so count stops between the one before `from` and `to`.
        Indent::Tabs(size) => {
            text.extend(std::iter::repeat_n('\t', (to - from / size * size) / size))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every command's name and arguments: what the game runs. Formatting must not change it.
    fn meaning(src: &str) -> Vec<Vec<String>> {
        let tree = parse(src);
        let root = tree.root_node();
        let mut cursor = root.walk();
        root.named_children(&mut cursor)
            .filter(|n| n.kind() == "command")
            .map(|cmd| {
                let mut c = cmd.walk();
                cmd.named_children(&mut c)
                    .filter(|n| n.kind() != "comment")
                    .map(|n| src[n.byte_range()].to_owned())
                    .collect()
            })
            .collect()
    }

    const MESSY: &str = "\n\n   bind \"mouse4\"   \"+jump;+right\";;\n\
        sv_cheats 1; mp_restartgame 1 \"apart of the previous\" //comment kept;;;\n\n\n\
        \t\"sensitivity\"\t\"1.5\"   \n\
        //==== Section ====\n\
        alias \"quk\" \"echo \"a b\"; echo \"c d\"\"\n\
        bot_difficulty\t\t2 // 0-3\n\
        bot_quota_mode fill\n\
        bind x \"+jump\" // jump\n\n";

    const MODES: [Option<Indent>; 3] = [None, Some(Indent::Spaces), Some(Indent::Tabs(4))];

    #[test]
    fn formatting_keeps_what_the_game_runs() {
        for mode in MODES {
            assert_eq!(
                meaning(&format(MESSY, mode).unwrap()),
                meaning(MESSY),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn formatting_twice_changes_nothing() {
        for mode in MODES {
            let once = format(MESSY, mode).unwrap();
            assert_eq!(format(&once, mode).unwrap(), once, "{mode:?}");
        }
    }

    #[test]
    fn plain_formatting_normalises_whitespace_and_keeps_comments() {
        assert_eq!(
            format(MESSY, None).unwrap(),
            "bind \"mouse4\" \"+jump;+right\"\n\
             sv_cheats 1; mp_restartgame 1 \"apart of the previous\" //comment kept;;;\n\
             \n\
             \"sensitivity\" \"1.5\"\n\
             //==== Section ====\n\
             alias \"quk\" \"echo \"a b\"; echo \"c d\"\"\n\
             bot_difficulty 2 // 0-3\n\
             bot_quota_mode fill\n\
             bind x \"+jump\" // jump\n"
        );
    }

    #[test]
    fn aligns_a_block_with_spaces() {
        // Columns start at 0, 15 (after the 14-char names), 20 (after `fill`) and 28 (comments).
        let src = "bot_difficulty 2 // 0-3\nbot_quota_mode fill\nbind x \"+jump\" // jump\n";
        assert_eq!(
            format(src, Some(Indent::Spaces)).unwrap(),
            "bot_difficulty 2            // 0-3\n\
             bot_quota_mode fill\n\
             bind           x    \"+jump\" // jump\n"
        );
    }

    #[test]
    fn aligns_a_block_with_tabs() {
        // Tab size 4: arguments start at column 12 (after `sensitivity`), comments at 20.
        let src = "volume 0.5 // loud\nsensitivity 1.25\nfps_max 0 // off\n";
        assert_eq!(
            format(src, Some(Indent::Tabs(4))).unwrap(),
            "volume\t\t0.5\t\t// loud\nsensitivity\t1.25\nfps_max\t\t0\t\t// off\n"
        );
    }

    #[test]
    fn comment_lines_and_statement_groups_end_a_block() {
        let src = "a 1\nlonger_name 2\n// note\nb 3\nc 4; d 5\nee 6\n";
        assert_eq!(
            format(src, Some(Indent::Spaces)).unwrap(),
            "a".to_owned() + &" ".repeat(11) + "1\nlonger_name 2\n// note\nb 3\nc 4; d 5\nee 6\n"
        );
    }

    #[test]
    fn keeps_crlf_line_endings() {
        assert_eq!(
            format("a  1 // x\r\nb 2\r\n", None).unwrap(),
            "a 1 // x\r\nb 2\r\n"
        );
    }

    #[test]
    fn refuses_files_with_syntax_errors() {
        assert_eq!(format("say \"open\nvolume 1\n", None), None);
    }

    #[test]
    fn empty_and_comment_only_files() {
        assert_eq!(format("\n\n", None).unwrap(), "");
        assert_eq!(
            format("// only\n", Some(Indent::Spaces)).unwrap(),
            "// only\n"
        );
    }
}

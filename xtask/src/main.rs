//! `cargo xtask gen-data [resources-dir]`: regenerates `cs2-lsp/data/*.json`.
//! See PLAN.md §4 for the sources and how cvarlist dumps plug in.

use regex::Regex;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

/// One command or cvar. Mirrors `cs2-lsp/src/db.rs`.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Command {
    name: String,
    kind: Kind,
    /// Absent when the dumped value doesn't prove a type.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    ty: Option<Type>,
    /// Value seen in the source. A dump shows the dumper's current value, not necessarily the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    flags: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    description: String,
    #[serde(rename = "enum", default, skip_serializing_if = "BTreeMap::is_empty")]
    enumeration: BTreeMap<i64, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    disabled: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replacement: Option<String>,
    #[serde(default)]
    source: String,
}

// These enums mirror `cs2-lsp/src/db.rs`, so a typo in the hand-written JSON fails here, not in the server.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Cvar,
    Command,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Type {
    Bool,
    Float,
    Vector,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Obsolete,
    Removed,
}

#[derive(Serialize)]
struct Key {
    name: String,
    description: String,
}

const KNOWN_FLAGS: &[&str] = &[
    "a",
    "cheat",
    "cl",
    "clientcmd_can_execute",
    "demo",
    "execute_per_tick",
    "linked",
    "menubar_item",
    "nf",
    "nolog",
    "norecord",
    "per_user",
    "prot",
    "release",
    "rep",
    "server_can_execute",
    "server_cant_query",
    "sv",
    "user",
    "vconsole_fuzzy",
    "vconsole_set_focus",
];

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("gen-data") {
        eprintln!("usage: cargo xtask gen-data [resources-dir]");
        process::exit(2);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let resources = args
        .get(1)
        .map_or_else(|| root.join("resources"), PathBuf::from);

    let mut commands: BTreeMap<String, Command> = BTreeMap::new();
    let Some(dump) = find_file(&resources, "cvarlist", ".txt") else {
        panic!(
            "no *cvarlist*.txt in {}: save a VConsole `cvarlist` log there (PLAN.md §4)",
            resources.display()
        )
    };
    let log = String::from_utf8_lossy(
        &fs::read(&dump).unwrap_or_else(|e| panic!("{}: {e}", dump.display())),
    )
    .into_owned();
    let build = Regex::new(r"Build: (\d+)")
        .unwrap()
        .captures(&log)
        .map(|c| c[1].to_string());
    let source = format!("cvarlist-build-{}", build.as_deref().unwrap_or("unknown"));
    let dump = cvarlist_commands(&log, &source);
    assert!(
        dump.len() >= 4000,
        "only {} rows in the cvarlist dump; is it a complete VConsole `cvarlist`?",
        dump.len()
    );
    for c in dump {
        commands.insert(c.name.to_lowercase(), c);
    }

    // Hand-maintained: commands from older lists that are gone from the game, with replacements where known.
    let removed: Vec<Command> = read_json(&root.join("cs2-lsp/data/removed.json"));
    for mut c in removed {
        let key = c.name.to_lowercase();
        if commands.contains_key(&key) {
            eprintln!(
                "warning: cs2-lsp/data/removed.json: `{}` is back in the cvarlist; remove it from removed.json",
                c.name
            );
            continue;
        }
        c.status = Some(Status::Removed);
        commands.insert(key, c);
    }

    let extra: Vec<Command> = read_json(&root.join("cs2-lsp/data/extra.json"));
    for mut c in extra {
        let key = c.name.to_lowercase();
        if commands.contains_key(&key) {
            eprintln!(
                "warning: cs2-lsp/data/extra.json: `{}` is now in a generated source; remove it from extra.json",
                c.name
            );
            continue;
        }
        c.source = "manual".into();
        commands.insert(key, c);
    }
    // Every +action has a matching -action that runs on key release.
    let releases: Vec<Command> = commands
        .values()
        .filter(|c| {
            c.name.starts_with('+')
                && !commands.contains_key(&format!("-{}", &c.name[1..]).to_lowercase())
        })
        .map(|c| Command {
            name: format!("-{}", &c.name[1..]),
            kind: Kind::Command,
            description: format!("Release of `{}`.", c.name),
            source: c.source.clone(),
            ty: None,
            value: None,
            flags: vec![],
            enumeration: BTreeMap::new(),
            disabled: vec![],
            // A removed `+x` means its `-x` is gone too.
            status: c.status,
            replacement: None,
        })
        .collect();
    for c in releases {
        commands.insert(c.name.to_lowercase(), c);
    }

    let keys = bind_keys(&find_html(&resources, "bind"));
    let entity_list = find_file(&resources, "entity-list", ".md")
        .unwrap_or_else(|| panic!("no entity-list.md in {} (see README)", resources.display()));
    let items = give_items(&read_text(&entity_list));
    assert!(
        items.len() >= 50,
        "only {} weapons/items in entity-list.md; did its format change?",
        items.len()
    );
    let out = root.join("cs2-lsp/data");
    write_lines(&out.join("commands.json"), commands.values());
    write_lines(&out.join("keys.json"), keys.iter());
    write_lines(&out.join("items.json"), items.iter());
    eprintln!(
        "wrote {} commands, {} keys, {} items to {}",
        commands.len(),
        keys.len(),
        items.len(),
        out.display()
    );
}

fn find_file(dir: &Path, needle: &str, ext: &str) -> Option<PathBuf> {
    fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .find(|p| {
            let n = p.file_name().unwrap().to_string_lossy().to_lowercase();
            n.ends_with(ext) && n.contains(needle)
        })
}

fn find_html(dir: &Path, needle: &str) -> String {
    let path = find_file(dir, needle, ".html")
        .unwrap_or_else(|| panic!("no *{needle}*.html in {}", dir.display()));
    read_text(&path)
}

fn read_text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> T {
    serde_json::from_str(&read_text(path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Rows between `cvar list` and `N total convars/concommands`, each `[ Channel ]: name : value : flags : description`.
fn cvarlist_commands(log: &str, source: &str) -> Vec<Command> {
    let marker = enum_marker();
    log.lines()
        .skip_while(|l| !l.ends_with("]: cvar list"))
        .take_while(|l| !l.contains("total convars/concommands"))
        .filter_map(|l| l.split_once("]: "))
        // Split on " : " only: values contain bare `:` (http://localhost:8080), descriptions contain ": ".
        // The trailing space lets an empty description still end in " : ".
        .map(|(_, row)| format!("{row} "))
        .filter_map(|row| {
            <[String; 4]>::try_from(
                row.splitn(4, " : ")
                    .map(|p| p.trim().to_string())
                    .collect::<Vec<_>>(),
            )
            .ok()
        })
        .map(|[name, value, flags, description]| {
            command(&marker, &name, &value, &flags, &description, source)
        })
        .collect()
}

/// Rows of every `table.standard-table`, as whitespace-normalised cell texts.
fn table_rows(html: &str) -> Vec<Vec<String>> {
    let doc = Html::parse_document(html);
    let tr = Selector::parse("table.standard-table tr").unwrap();
    let td = Selector::parse("td").unwrap();
    doc.select(&tr)
        .map(|row| {
            row.select(&td)
                .map(|c| {
                    c.text()
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect()
        })
        .filter(|cells: &Vec<String>| !cells.is_empty())
        .collect()
}

fn enum_marker() -> Regex {
    Regex::new(r"(?:^|[^\w.])(-?\d+)\s*[=:]\s*").unwrap()
}

fn command(
    marker: &Regex,
    name: &str,
    value: &str,
    flags: &str,
    description: &str,
    source: &str,
) -> Command {
    let flags: Vec<String> = flags
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .filter(|f| {
            let known = KNOWN_FLAGS.contains(f);
            if !known {
                eprintln!("warning: {name}: dropping unknown flag `{f}`");
            }
            known
        })
        .map(String::from)
        .collect();
    let is_cmd = value == "cmd";
    // Archived/user cvars show the dumper's own settings (Steam name, crosshair, …): never ship those values.
    // Some unarchived ones describe the dumper's machine (hostname = player name, CPU, OS, audio device).
    let personal = flags
        .iter()
        .any(|f| matches!(f.as_str(), "a" | "user" | "per_user"))
        || matches!(name, "hostname" | "cl_language")
        || name.starts_with("engine_")
        || name.starts_with("soundsystem_");
    let enumeration = parse_enum(marker, description);
    let disabled = enumeration
        .iter()
        .filter(|(_, l)| l.contains("(DISABLED)"))
        .map(|(v, _)| *v)
        .collect();
    Command {
        name: name.into(),
        kind: if is_cmd { Kind::Command } else { Kind::Cvar },
        ty: if is_cmd { None } else { infer_type(value) },
        value: (!is_cmd && !personal).then(|| value.into()),
        status: description.contains("OBSOLETE").then_some(Status::Obsolete),
        replacement: None,
        flags,
        enumeration,
        disabled,
        description: description.into(),
        source: source.into(),
    }
}

/// Only what the dumped value proves. The dump prints whole-number values for float and string cvars too
/// (`spec_freeze_time 2`, `mp_ct_default_primary 0`), so a whole number says nothing about the type.
fn infer_type(v: &str) -> Option<Type> {
    let num = |s: &str| s.parse::<f64>().is_ok();
    match v {
        "true" | "false" => Some(Type::Bool),
        _ if v.contains('.') && num(v) => Some(Type::Float),
        _ if (3..=4).contains(&v.split(' ').count()) && v.split(' ').all(num) => Some(Type::Vector),
        _ => None,
    }
}

/// `0 = off, 1 = on` / `1:'Desktop', 2:'Couch'` -> {0: "off", 1: "on"}. Needs two or more values.
fn parse_enum(marker: &Regex, desc: &str) -> BTreeMap<i64, String> {
    let caps: Vec<_> = marker.captures_iter(desc).collect();
    let mut out = BTreeMap::new();
    for (i, c) in caps.iter().enumerate() {
        let end = caps
            .get(i + 1)
            .map_or(desc.len(), |n| n.get(0).unwrap().start());
        let raw = &desc[c.get(0).unwrap().end()..end];
        // A label stops at the first separator; DISABLED markers keep their parentheses.
        let cut = raw
            .find([',', ';'])
            .or_else(|| raw.find(". "))
            .unwrap_or(raw.len());
        let label = raw[..cut]
            .trim()
            .trim_matches(|ch: char| "'{}.".contains(ch) || ch.is_whitespace());
        let label = if label.ends_with(')') && !label.contains('(') {
            &label[..label.len() - 1]
        } else {
            label
        };
        if let (Ok(v), false) = (c[1].parse(), label.is_empty()) {
            out.insert(v, label.to_string());
        }
    }
    if out.len() >= 2 { out } else { BTreeMap::new() }
}

fn bind_keys(html: &str) -> Vec<Key> {
    let range = Regex::new(r"^([a-z]+)(\d+)-(\d+)$").unwrap();
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    for r in table_rows(html).into_iter().filter(|r| r.len() >= 2) {
        let desc = r[1].clone();
        for name in r[0].to_lowercase().split(" / ") {
            if let Some(c) = range.captures(name) {
                let (a, b): (u32, u32) = (c[2].parse().unwrap(), c[3].parse().unwrap());
                for i in a..=b {
                    keys.insert(format!("{}{i}", &c[1]), desc.clone());
                }
            } else if !name.contains([' ', '(']) {
                keys.insert(name.to_string(), desc.clone());
            }
        }
    }
    // Not in the Bind page's tables.
    for c in ('a'..='z').chain('0'..='9') {
        keys.insert(c.to_string(), format!("{} key", c.to_ascii_uppercase()));
    }
    for c in ["`", "-", "=", "[", "]", "\\", "'", ",", ".", "/"] {
        keys.insert(c.to_string(), format!("{c} key"));
    }
    // CS2 names keypad digits kp_N (Bind page note). shortcut: kp_0 is assumed by analogy, verify in game.
    for i in 0..=9 {
        keys.insert(format!("kp_{i}"), format!("Keypad {i}"));
    }
    // Confirmed in CS2 with `button_info` (key code 47); the Bind page only lists Source 1's kp_slash.
    keys.insert("kp_divide".into(), "Keypad /".into());
    keys.into_iter()
        .map(|(name, description)| Key { name, description })
        .collect()
}

/// `give` arguments from the entity list's `| Classname | Designer name |` table: weapons and items,
/// minus abstract base classes that can't be spawned.
fn give_items(md: &str) -> Vec<Key> {
    let mut items: Vec<Key> = md
        .lines()
        .filter_map(|l| {
            let cells: Vec<&str> = l
                .trim()
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect();
            let [class, name] = cells[..] else {
                return None;
            };
            let giveable = (name.starts_with("weapon_") || name.starts_with("item_"))
                && !name.contains("base")
                && !name.starts_with("item_generic");
            giveable.then(|| Key {
                name: name.into(),
                description: format!("Entity class `{class}`"),
            })
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items
}

/// JSON array with one record per line, so regenerated data diffs cleanly.
fn write_lines<'a, T: Serialize + 'a>(path: &Path, items: impl Iterator<Item = &'a T>) {
    let lines: Vec<String> = items.map(|i| serde_json::to_string(i).unwrap()).collect();
    fs::write(path, format!("[\n{}\n]\n", lines.join(",\n")))
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_from_descriptions() {
        let m = enum_marker();
        let e = parse_enum(&m, "0 = team color, 1 = white, 11 = pink.");
        assert_eq!(e[&0], "team color");
        assert_eq!(e[&11], "pink");
        let e = parse_enum(&m, "1:'Desktop', 2:'Couch', 3:'Classic'");
        assert_eq!(e[&3], "Classic");
        let e = parse_enum(&m, "Will TK'ers be punished? {0=no, 1=yes}");
        assert_eq!(e[&1], "yes");
        let e = parse_enum(&m, "0 = DEFAULT (DISABLED), 2 = DEFAULT (accurate recoil)");
        assert_eq!(e[&0], "DEFAULT (DISABLED)");
        assert!(parse_enum(&m, "Frame rate limiter. 0=no limit.").is_empty());
    }

    #[test]
    fn cvarlist_rows() {
        let log = "[   General   ]: Steam stuff : not : a : row\r
[   Console   ]: cvar list\r
[   Console   ]: --------------\r
[   Console   ]: tv_broadcast_url      : http://localhost:8080 : release   : URL of the broadcast relay\r
[   Console   ]: name                  : someone               : a, per_user :\r
[   Console   ]: hostname              : someone               : release   : Hostname for server.\r
[   Console   ]: bot_difficulty        : 2                     : sv        : Values are: 0=easy, 1=normal\r
[   Console   ]: --------------\r
[   Console   ]: 3 total convars/concommands\r
[   Console   ]: after : the : list : ignored";
        let rows = cvarlist_commands(log, "test");
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].value.as_deref(), Some("http://localhost:8080"));
        assert_eq!(rows[1].value, None, "archived values are personal settings");
        assert_eq!(
            rows[2].value, None,
            "hostname defaults to the player's name"
        );
        assert_eq!(rows[3].description, "Values are: 0=easy, 1=normal");
        assert_eq!(rows[3].enumeration[&1], "normal");
    }

    #[test]
    fn give_items_skip_bases() {
        let md = "| Classname | Designer name |\n| --- | --- |\n| CAK47 | weapon_ak47 |\n| CWeaponBaseItem | weapon_csbase |\n\
                  | CItemKevlar | item_kevlar |\n| CItemGeneric | item_generic |\n| CChicken | chicken |\n";
        let names: Vec<_> = give_items(md).into_iter().map(|k| k.name).collect();
        assert_eq!(names, ["item_kevlar", "weapon_ak47"]);
    }

    #[test]
    fn types() {
        assert_eq!(infer_type("true"), Some(Type::Bool));
        assert_eq!(infer_type("0.022"), Some(Type::Float));
        assert_eq!(
            infer_type("-1.000000 -1.000000 -1.000000"),
            Some(Type::Vector)
        );
        assert_eq!(infer_type("-2"), None);
        assert_eq!(infer_type("competitive"), None);
    }
}

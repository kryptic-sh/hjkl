//! Splices one value into the text of a TOML document.
//!
//! `toml_edit` says where everything sits and renders the new keys and value,
//! but it never prints the document: printing drops the decor of a replaced
//! value, the byte-order mark and every CRLF ending. Only the bytes that have
//! to change are cut into the original text.

use std::ops::Range;

use toml_edit::{
    Document,
    InlineTable,
    Item,
    Key,
    Table,
    Value,
};

/// A table on the way to the key being set, in either of its two syntaxes.
#[derive(Clone, Copy)]
enum Node<'a> {
    Table(&'a Table),
    Inline(&'a InlineTable),
}

/// `text` with the value at `dotted_path` set to `value`, or `None` when that
/// value is there already.
///
/// The error is the message for [`ConfigError::Invalid`].
///
/// [`ConfigError::Invalid`]: crate::ConfigError::Invalid
pub fn set(text: &str, dotted_path: &str, value: Value) -> Result<Option<String>, String> {
    let doc =
        Document::parse(text).map_err(|e| format!("existing config is not valid TOML: {e}"))?;
    let new = value.decorated("", "").to_string();

    let segments: Vec<&str> = dotted_path.split('.').collect();
    let (last, parents) = segments
        .split_last()
        .expect("split always yields at least one segment");
    let reached = walk(doc.as_table(), parents, dotted_path)?;

    let existing = match reached.node {
        _ if reached.found < parents.len() => None,
        Node::Table(table) => table.get(last).map(Item::as_value),
        Node::Inline(table) => table.get(last).map(Some),
    };
    let edited = match existing {
        Some(old) => {
            // A table spelled with headers or dotted keys has no single run of
            // bytes to replace.
            let span = old
                .filter(|v| !v.as_inline_table().is_some_and(InlineTable::is_dotted))
                .and_then(Value::span)
                .ok_or_else(|| format!("`{dotted_path}` is a table, not a value"))?;
            if same_value(&text[span.clone()], &new) {
                return Ok(None);
            }
            splice(text, span, &new)
        }
        None => place(text, doc.as_table(), &reached, &segments, &new),
    };
    check(text, &edited, &segments, &new)?;
    Ok(Some(edited))
}

/// How far the document goes towards the key.
struct Reached<'a> {
    /// The deepest table there is on the way.
    node: Node<'a>,
    /// How many parent segments lead to `node`.
    found: usize,
    /// How many lead to the deepest table that is not written as dotted keys:
    /// a key added below it is spelled from there.
    base: usize,
}

/// Follows `parents` down from `root` for as long as they exist.
fn walk<'a>(root: &'a Table, parents: &[&str], dotted_path: &str) -> Result<Reached<'a>, String> {
    let mut reached = Reached {
        node: Node::Table(root),
        found: 0,
        base: 0,
    };
    for segment in parents {
        let child = match reached.node {
            Node::Table(table) => match table.get(segment) {
                None => break,
                Some(Item::Table(child)) => Some(Node::Table(child)),
                Some(Item::Value(Value::InlineTable(child))) => Some(Node::Inline(child)),
                Some(_) => None,
            },
            Node::Inline(table) => match table.get(segment) {
                None => break,
                Some(Value::InlineTable(child)) => Some(Node::Inline(child)),
                Some(_) => None,
            },
        };
        reached.node = child
            .ok_or_else(|| format!("`{segment}` (in `{dotted_path}`) exists but is not a table"))?;
        reached.found += 1;
        let dotted = match reached.node {
            Node::Table(table) => table.is_dotted(),
            Node::Inline(table) => table.is_dotted(),
        };
        if !dotted {
            reached.base = reached.found;
        }
    }
    Ok(reached)
}

/// `text` with the key at `segments`, which it does not have, added as `new`.
fn place(text: &str, root: &Table, reached: &Reached, segments: &[&str], new: &str) -> String {
    let line = format!("{} = {new}", key_path(&segments[reached.base..]));
    let (last, parents) = segments
        .split_last()
        .expect("split always yields at least one segment");
    match reached.node {
        Node::Inline(table) => {
            if let Some(end) = inline_values_end(table) {
                splice(text, end..end, &format!(", {line}"))
            } else {
                // Empty braces: a dotted inline table always holds a key.
                let open = table.span().expect("braced tables have spans").start + 1;
                let pad = if text[open..].starts_with('}') {
                    " "
                } else {
                    ""
                };
                splice(text, open..open, &format!(" {line}{pad}"))
            }
        }
        Node::Table(table) => {
            let has_section = reached.found == parents.len() && !table.is_implicit();
            match values_end(table) {
                Some(end) if table.is_dotted() || has_section => {
                    insert_line_after(text, end, &line)
                }
                _ if !has_section => {
                    let line = format!("{} = {new}", Key::new(*last));
                    append_table(text, &key_path(parents), &line)
                }
                _ if std::ptr::eq(table, root) => insert_top_level(text, table, &line),
                _ => {
                    let header_end = table.span().expect("parsed tables have spans").end;
                    insert_line_after(text, header_end, &line)
                }
            }
        }
    }
}

/// Refuses `edited` unless it reads back as `old` with the value at `segments`
/// set to `new` and nothing else changed.
///
/// The edit is made on byte ranges, where a mistake would write a broken or a
/// different config over the user's own file. Parsing the result first turns
/// that into an error that leaves the file as it was.
fn check(old: &str, edited: &str, segments: &[&str], new: &str) -> Result<(), String> {
    let wanted = || {
        let value = parse(&format!("v = {new}"))?.remove("v")?;
        let mut document = parse(old)?;
        let (last, parents) = segments.split_last()?;
        let mut table = &mut document;
        for segment in parents {
            table = table
                .entry((*segment).to_owned())
                .or_insert_with(|| toml::Value::Table(toml::Table::new()))
                .as_table_mut()?;
        }
        table.insert((*last).to_owned(), value);
        Some(document)
    };
    match (wanted(), parse(edited)) {
        (Some(wanted), Some(got)) if same_table(&wanted, &got) => Ok(()),
        _ => Err(
            "not written: the edited text would not hold the old config with \
                  only that value changed"
                .to_owned(),
        ),
    }
}

fn parse(text: &str) -> Option<toml::Table> {
    toml::from_str(text).ok()
}

/// Whether two value spellings mean the same TOML value, so that `'x'` is not
/// rewritten as `"x"`.
fn same_value(old: &str, new: &str) -> bool {
    let parse = |v: &str| parse(&format!("v = {v}"));
    matches!((parse(old), parse(new)), (Some(old), Some(new)) if same_table(&old, &new))
}

/// Table equality with floats compared by their bits: `==` calls `-0.0` and
/// `0.0` equal, and a NaN unequal to itself.
fn same_table(a: &toml::Table, b: &toml::Table) -> bool {
    a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| same(a, b)))
}

fn same(a: &toml::Value, b: &toml::Value) -> bool {
    use toml::Value::{
        Array,
        Float,
        Table,
    };
    match (a, b) {
        (Float(a), Float(b)) => a.to_bits() == b.to_bits(),
        (Array(a), Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Table(a), Table(b)) => same_table(a, b),
        _ => a == b,
    }
}

fn key_path(segments: &[&str]) -> String {
    let keys: Vec<String> = segments.iter().map(|s| Key::new(*s).to_string()).collect();
    keys.join(".")
}

fn splice(text: &str, range: Range<usize>, with: &str) -> String {
    let mut out = text.to_owned();
    out.replace_range(range, with);
    out
}

/// Where the last value written under `table`'s own header ends, counting
/// dotted keys and not sub-tables with headers of their own.
fn values_end(table: &Table) -> Option<usize> {
    table
        .iter()
        .filter_map(|(_, item)| match item {
            Item::Value(value) => value.span().map(|s| s.end),
            Item::Table(child) if child.is_dotted() => values_end(child),
            _ => None,
        })
        .max()
}

/// [`values_end`] for an inline table.
fn inline_values_end(table: &InlineTable) -> Option<usize> {
    table
        .iter()
        .filter_map(|(_, value)| match value {
            Value::InlineTable(child) if child.is_dotted() => inline_values_end(child),
            _ => value.span().map(|s| s.end),
        })
        .max()
}

/// Where the first `[header]` or `[[header]]` below `table` starts.
fn first_header(table: &Table) -> Option<usize> {
    let own = |t: &Table| {
        let header = t.position().and_then(|_| t.span()).map(|s| s.start);
        header.into_iter().chain(first_header(t)).min()
    };
    table
        .iter()
        .filter_map(|(_, item)| match item {
            Item::Table(child) => own(child),
            Item::ArrayOfTables(array) => array.iter().filter_map(own).min(),
            _ => None,
        })
        .min()
}

/// The length of the byte-order mark `text` starts with.
fn bom_len(text: &str) -> usize {
    if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    }
}

/// The ending of the last line of `text` that has one, or LF.
fn line_ending(text: &str) -> &'static str {
    match text.rfind('\n') {
        Some(i) if text[..i].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

/// `text` with `line` added as the line after the one holding byte `pos`.
fn insert_line_after(text: &str, pos: usize, line: &str) -> String {
    match text[pos..].find('\n') {
        Some(i) => {
            let at = pos + i + 1;
            let eol = line_ending(&text[..at]);
            splice(text, at..at, &format!("{line}{eol}"))
        }
        None => append_line(text, line),
    }
}

/// `text` with `line` added at the end, keeping a missing final newline
/// missing.
fn append_line(text: &str, line: &str) -> String {
    let eol = line_ending(text);
    if text.len() == bom_len(text) || text.ends_with('\n') {
        format!("{text}{line}{eol}")
    } else {
        format!("{text}{eol}{line}")
    }
}

/// `text` with `line` as a new key of the `root` table, which has none yet:
/// above the first header and the comments attached to it.
fn insert_top_level(text: &str, root: &Table, line: &str) -> String {
    let Some(header) = first_header(root) else {
        return append_line(text, line);
    };
    let bom = bom_len(text);
    let line_start = |pos: usize| text[..pos].rfind('\n').map_or(bom, |i| i + 1);
    let mut at = line_start(header);
    while at > bom {
        let previous = line_start(at - 1);
        if !text[previous..at].trim_start().starts_with('#') {
            break;
        }
        at = previous;
    }
    let eol = line_ending(text);
    splice(text, at..at, &format!("{line}{eol}{eol}"))
}

/// `text` with a new `[header]` table holding `line` at its end, after a blank
/// line.
fn append_table(text: &str, header: &str, line: &str) -> String {
    let eol = line_ending(text);
    if text.len() == bom_len(text) {
        return format!("{text}[{header}]{eol}{line}{eol}");
    }
    let mut out = text.to_owned();
    let terminated = out.ends_with('\n');
    if !terminated {
        out.push_str(eol);
    }
    if out
        .lines()
        .next_back()
        .is_some_and(|l| !l.trim().is_empty())
    {
        out.push_str(eol);
    }
    out = format!("{out}[{header}]{eol}{line}");
    if terminated {
        out.push_str(eol);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_that_changes_only_the_one_value_is_accepted() {
        let old = "f = nan\n[a]\nw = 1\n";
        check(old, "f = nan\n[a]\nw = 2 # c\n", &["a", "w"], "2").unwrap();
        check(
            old,
            "f = nan\n[a]\nw = 1\n[b.c]\nh = 'x'\n",
            &["b", "c", "h"],
            "\"x\"",
        )
        .unwrap();
    }

    #[test]
    fn an_edit_that_changes_anything_else_is_refused() {
        let old = "f = 0.0\n[a]\nw = 1\n";
        for edited in [
            "f = 0.0\n[a]\nw = 3\n",
            "[a]\nw = 2\n",
            "f = -0.0\n[a]\nw = 2\n",
            "f = 0.0\nw = 2\n[a]\nw = 1\n",
            "f = 0.0\n[a]\nw = 2\nh = 1\n",
            "f = 0.0\n[a\nw = 2\n",
        ] {
            assert!(check(old, edited, &["a", "w"], "2").is_err(), "{edited:?}");
        }
    }
}

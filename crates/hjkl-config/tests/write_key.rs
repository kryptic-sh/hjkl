//! What `write_key_at` leaves of the file it edits, compared byte for byte.

use hjkl_config::{
    ConfigError,
    write_key_at,
};
use toml_edit::Value;

/// The file's bytes after `key` is set to `value` in a file holding `before`.
fn written(before: &str, key: &str, value: impl Into<Value>) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, before).unwrap();
    write_key_at(&path, key, value).unwrap();
    std::fs::read_to_string(&path).unwrap()
}

#[test]
fn comments_around_a_rewritten_key_stay() {
    assert_eq!(
        written(
            "[editor]\n# above leader\n\nleader = ' ' # beside leader\n",
            "editor.leader",
            ",",
        ),
        "[editor]\n# above leader\n\nleader = \",\" # beside leader\n",
    );
}

#[test]
fn the_keys_spelling_and_spacing_stay() {
    assert_eq!(
        written("[a]\n  \"width\"   =\t20   \n", "a.width", 30i64),
        "[a]\n  \"width\"   =\t30   \n",
    );
    assert_eq!(
        written("[ 'a' . b ] # h\nwidth=20\n", "a.b.width", 30i64),
        "[ 'a' . b ] # h\nwidth=30\n",
    );
    assert_eq!(
        written("a . \"width\"=20 # c\n", "a.width", 30i64),
        "a . \"width\"=30 # c\n",
    );
}

#[test]
fn a_key_inside_an_inline_table_is_rewritten_in_place() {
    assert_eq!(
        written("a = {w=1, h = 2 } # c\n", "a.w", 30i64),
        "a = {w=30, h = 2 } # c\n",
    );
}

#[test]
fn implicit_out_of_order_and_array_tables_stay_where_they_are() {
    let before =
        "[[srv]]\nn = 1\n\n[a.b]\nw = 1 # c\n\n[z]\nq = 1\n\n[a]\nw = 2\n\n[[srv]]\nn = 2\n";
    assert_eq!(
        written(before, "a.w", 3i64),
        before.replace("w = 2", "w = 3"),
    );
    assert_eq!(
        written(before, "a.b.w", 3i64),
        before.replace("w = 1", "w = 3"),
    );
}

#[test]
fn crlf_endings_stay() {
    assert_eq!(
        written("# c\r\n[a]\r\nw = 1\r\n", "a.w", 2i64),
        "# c\r\n[a]\r\nw = 2\r\n",
    );
}

#[test]
fn each_line_of_a_mixed_file_keeps_its_own_ending() {
    assert_eq!(
        written("# c\n[a]\r\nw = 1\n# d\r\n", "a.w", 2i64),
        "# c\n[a]\r\nw = 2\n# d\r\n",
    );
}

#[test]
fn an_added_line_ends_as_the_line_before_it_does() {
    assert_eq!(
        written("[a]\r\nw = 1\n[b]\r\n", "a.h", 2i64),
        "[a]\r\nw = 1\nh = 2\n[b]\r\n",
    );
    assert_eq!(
        written("[a]\nw = 1\r\n[b]\n", "a.h", 2i64),
        "[a]\nw = 1\r\nh = 2\r\n[b]\n",
    );
}

#[test]
fn a_byte_order_mark_stays() {
    assert_eq!(written("\u{feff}w = 1\n", "w", 2i64), "\u{feff}w = 2\n",);
    assert_eq!(
        written("\u{feff}[a]\r\nw = 1\r\n", "top", 2i64),
        "\u{feff}top = 2\r\n\r\n[a]\r\nw = 1\r\n",
    );
}

#[test]
fn a_missing_final_newline_stays_missing() {
    assert_eq!(written("[a]\nw = 1", "a.w", 2i64), "[a]\nw = 2");
    assert_eq!(
        written("[a]\r\nw = 1", "a.h", 2i64),
        "[a]\r\nw = 1\r\nh = 2"
    );
    assert_eq!(
        written("[a]\nw = 1", "b.h", 2i64),
        "[a]\nw = 1\n\n[b]\nh = 2",
    );
}

#[test]
fn a_new_key_follows_the_last_key_of_its_table() {
    assert_eq!(
        written("[a]\nw = 1 # c\n\n# about b\n[b]\nq = 1\n", "a.h", 2i64,),
        "[a]\nw = 1 # c\nh = 2\n\n# about b\n[b]\nq = 1\n",
    );
    assert_eq!(
        written("[a] # c\r\n\r\n[b]\r\n", "a.h", 2i64),
        "[a] # c\r\nh = 2\r\n\r\n[b]\r\n",
    );
    assert_eq!(
        written("[a]\nl = [\n  1,\n] # c\n", "a.h", 2i64),
        "[a]\nl = [\n  1,\n] # c\nh = 2\n",
    );
}

#[test]
fn a_new_top_level_key_goes_above_the_first_table_and_its_comment() {
    assert_eq!(
        written("# file\n\n# about a\n[a]\nw = 1\n", "top", 2i64),
        "# file\n\ntop = 2\n\n# about a\n[a]\nw = 1\n",
    );
    assert_eq!(
        written("x = 1\n\n[a]\n", "top", 2i64),
        "x = 1\ntop = 2\n\n[a]\n"
    );
    assert_eq!(written("# only\n", "top", 2i64), "# only\ntop = 2\n");
}

#[test]
fn a_new_table_is_appended_after_a_blank_line() {
    assert_eq!(
        written("[a]\r\nw = 1\r\n# end\r\n", "p.q.h", 2i64),
        "[a]\r\nw = 1\r\n# end\r\n\r\n[p.q]\r\nh = 2\r\n",
    );
    assert_eq!(written("[a]\n\n", "p.h", 2i64), "[a]\n\n[p]\nh = 2\n");
    assert_eq!(written("", "p.h", 2i64), "[p]\nh = 2\n");
    assert_eq!(
        written("[a.b]\nw = 1\n", "a.h", 2i64),
        "[a.b]\nw = 1\n\n[a]\nh = 2\n"
    );
    assert_eq!(
        written("[a]\n", "a.b c.h", 2i64),
        "[a]\n\n[a.\"b c\"]\nh = 2\n"
    );
}

#[test]
fn a_new_key_joins_a_dotted_table_as_a_dotted_key() {
    assert_eq!(
        written("[x]\na.w = 1 # c\nz = 1\n", "x.a.h", 2i64),
        "[x]\na.w = 1 # c\na.h = 2\nz = 1\n",
    );
    assert_eq!(written("a.w = 1\n", "a.s.h", 2i64), "a.w = 1\na.s.h = 2\n",);
}

#[test]
fn a_new_key_joins_an_inline_table_inside_its_braces() {
    assert_eq!(
        written("a = {w=1} # c\n", "a.h", 2i64),
        "a = {w=1, h = 2} # c\n"
    );
    assert_eq!(written("a = {}\n", "a.h", 2i64), "a = { h = 2 }\n");
    assert_eq!(written("a = { }\n", "a.s.h", 2i64), "a = { s.h = 2 }\n");
}

#[test]
fn writing_the_value_already_there_leaves_the_file_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let before = "w = 0x10\ns = 'x'\nl = [ # c\n  'a',\n]\n";
    std::fs::write(&path, before).unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();

    write_key_at(&path, "w", 16i64).unwrap();
    write_key_at(&path, "s", "x").unwrap();
    write_key_at(&path, "l", toml_edit::Array::from_iter(["a"])).unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), old);
}

#[test]
fn a_rewritten_array_is_replaced_whole() {
    assert_eq!(
        written(
            "# above\nl = [ # inside\n  'a',\n] # beside\n",
            "l",
            toml_edit::Array::from_iter(["a", "b"]),
        ),
        "# above\nl = [\"a\", \"b\"] # beside\n",
    );
}

#[test]
fn a_key_that_cannot_be_set_leaves_the_file_untouched() {
    for (before, key) in [
        ("[a.w]\nx = 1 # c\n", "a.w"),
        ("a.w.x = 1\n", "a.w"),
        ("[[a]]\nx = 1\n", "a"),
        ("[[a]]\nx = 1\n", "a.x"),
        ("a = 1 # c\n", "a.w"),
        ("a = { w = 1 }\n", "a.w.x"),
        ("not [ valid", "a"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, before).unwrap();

        let result = write_key_at(&path, key, 2i64);

        assert!(
            matches!(result, Err(ConfigError::Invalid { .. })),
            "{before:?} {key}: {result:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }
}

#[test]
fn a_float_is_the_same_value_only_when_its_bits_are() {
    assert_eq!(written("f = 0.0 # c\n", "f", -0.0), "f = -0.0 # c\n");
    assert_eq!(written("f = -0.0\n", "f", 0.0), "f = 0.0\n");
    // Spelled with a plus sign, so a rewrite would show.
    assert_eq!(written("f = +nan\n", "f", f64::NAN), "f = +nan\n");
    assert_eq!(written("f = nan\nw = 1\n", "w", 2i64), "f = nan\nw = 2\n");
}

#[test]
fn a_new_key_in_an_inline_table_goes_before_its_comma_and_comment() {
    assert_eq!(written("a = {w=1,}\n", "a.h", 2i64), "a = {w=1, h = 2,}\n",);
    assert_eq!(
        written("a = {\n  w = 1, # c\n}\n", "a.h", 2i64),
        "a = {\n  w = 1, h = 2, # c\n}\n",
    );
    assert_eq!(
        written("a = {\n  w = 1 # c\n}\n", "a.h", 2i64),
        "a = {\n  w = 1, h = 2 # c\n}\n",
    );
}

#[test]
fn multi_byte_text_before_a_value_stays_whole() {
    assert_eq!(
        written("# héllo ✓\n\"ключ\" = 'ü' # ö\n", "ключ", "x"),
        "# héllo ✓\n\"ключ\" = \"x\" # ö\n",
    );
    assert_eq!(
        written("t = { n = 'é✓', w = 1 }\n", "t.w", 2i64),
        "t = { n = 'é✓', w = 2 }\n",
    );
}

#[test]
fn a_new_key_goes_under_an_empty_header_that_follows_its_sub_table() {
    assert_eq!(
        written("[a.b]\nw = 1\n\n[a] # h\n\n[z]\n", "a.h", 2i64),
        "[a.b]\nw = 1\n\n[a] # h\nh = 2\n\n[z]\n",
    );
}

#[test]
fn a_line_added_elsewhere_ends_as_the_last_ended_line_does() {
    assert_eq!(
        written("[a]\r\nw = 1\r\n# end\n", "p.h", 2i64),
        "[a]\r\nw = 1\r\n# end\n\n[p]\nh = 2\n",
    );
    assert_eq!(
        written("[a]\nw = 1\n# end\r\n", "p.h", 2i64),
        "[a]\nw = 1\n# end\r\n\r\n[p]\r\nh = 2\r\n",
    );
    assert_eq!(
        written("# f\n\n[a]\nw = 1\r\n", "top", 2i64),
        "# f\n\ntop = 2\r\n\r\n[a]\nw = 1\r\n",
    );
}

/// `text` without the bytes of the value at `key`, if it has one.
fn without_value(text: &str, key: &str) -> Option<String> {
    let doc = toml_edit::Document::parse(text).unwrap();
    let mut item = doc.as_item();
    for segment in key.split('.') {
        item = item.get(segment)?;
    }
    let span = item.span().unwrap();
    Some(format!("{}{}", &text[..span.start], &text[span.end..]))
}

/// `table` with the integer at `key` set to `value`.
fn with_value(mut table: toml::Table, key: &str, value: i64) -> toml::Table {
    let (head, rest) = key
        .split_once('.')
        .map_or((key, None), |(h, r)| (h, Some(r)));
    let new = match rest {
        None => toml::Value::Integer(value),
        Some(rest) => {
            let child = match table.remove(head) {
                Some(toml::Value::Table(child)) => child,
                _ => toml::Table::new(),
            };
            toml::Value::Table(with_value(child, rest, value))
        }
    };
    table.insert(head.to_string(), new);
    table
}

#[test]
fn a_write_changes_one_value_and_no_other_byte() {
    let files = [
        "a = 1\n[t]\nw = 1\n",
        "# c\r\n\r\n[t]  # h\r\n  w   =   1   # beside\r\n",
        "\u{feff}[t]\nw = 1",
        "t.w = 1\nt.h = 2\n",
        "t = { h = 1, w = 1 }\n",
        "[t.sub]\nw = 1\n[u]\n[t]\n# c\nw = 1\n",
        "[[arr]]\nw = 1\n[t]\n'w' = 1\n[[arr]]\nw = 2\n",
        "[t]\ns = \"\"\"\nw = 9\n[t]\n\"\"\"\nw = 1\n",
    ];
    for before in files {
        let after = written(before, "t.w", 12345i64);
        assert_eq!(
            without_value(&after, "t.w").unwrap(),
            without_value(before, "t.w").unwrap(),
            "{before:?}"
        );
        assert_eq!(
            toml::from_str::<toml::Table>(&after).unwrap(),
            with_value(toml::from_str(before).unwrap(), "t.w", 12345),
            "{before:?}"
        );
    }
}

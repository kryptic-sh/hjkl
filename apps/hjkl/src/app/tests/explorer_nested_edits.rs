//! Edits of the explorer's rows that move directories and what is in them at
//! once.

use std::fmt::Write;
use std::path::PathBuf;

use crate::app::explorer::apply::{
    apply_applied,
    apply_ops,
    revert_ops,
};
#[cfg(unix)]
use crate::app::explorer::reconcile::FsOp;
use crate::app::explorer::reconcile::{
    ID_SEP,
    reconcile,
};

use super::explorer_no_overwrite::{
    Sandbox,
    assert_refused,
    read,
    snapshot,
    trash_contents,
    tree,
};

/// Make the entries of `rows` and give the baseline of an explorer that lists
/// them. A row is a name, indented two spaces per directory above it, with `/`
/// after a directory's; a file holds the text given with it. Ids count from 1.
fn build(sb: &Sandbox, rows: &[(&str, &str)]) -> Vec<(u64, PathBuf, bool)> {
    let root = sb.work.path().to_path_buf();
    let mut baseline = vec![(0, root.clone(), true)];
    let mut dirs = vec![root];
    for (id, (row, content)) in (1..).zip(rows) {
        let name = row.trim_start();
        dirs.truncate((row.len() - name.len()) / 2 + 1);
        let is_dir = name.ends_with('/');
        let path = dirs.last().unwrap().join(name.trim_end_matches('/'));
        if is_dir {
            std::fs::create_dir(&path).unwrap();
            dirs.push(path.clone());
        } else {
            std::fs::write(&path, content).unwrap();
        }
        baseline.push((id, path, is_dir));
    }
    baseline
}

/// The explorer buffer of `rows`, indented as for [`build`]: `name#id` is the
/// row that had the id, a bare name a new one.
fn buffer(rows: &[&str]) -> String {
    let mut text = "  root".to_string();
    for row in rows {
        match row.split_once('#') {
            Some((name, id)) => write!(text, "\n    {name}{ID_SEP}{id}").unwrap(),
            None => write!(text, "\n    {row}").unwrap(),
        }
    }
    text
}

/// Edit the rows of `before` into `after`, undo that and redo it. The edit must
/// give the tree `want` with `gone` in the trash, all without a message.
fn check(before: &[(&str, &str)], after: &[&str], want: &[(&str, Option<&str>)], gone: &[&str]) {
    let sb = Sandbox::new();
    let baseline = build(&sb, before);
    let start = snapshot(sb.work.path());
    let ops = reconcile(&baseline, &buffer(after), sb.work.path());
    let in_trash = || {
        let mut contents = trash_contents(&sb);
        contents.sort();
        contents
    };

    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(snapshot(sb.work.path()), tree(want));
    assert_eq!(in_trash(), gone);

    let (redo, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "undo: {errors:?}");
    assert_eq!(snapshot(sb.work.path()), start, "undo");

    let (_, _, errors) = apply_applied(&redo, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "redo: {errors:?}");
    assert_eq!(snapshot(sb.work.path()), tree(want), "redo");
    assert_eq!(in_trash(), gone, "redo");
}

/// Two open directories, each with a file of the same name.
const TWINS: [(&str, &str); 4] = [("a/", ""), ("  f", "AF"), ("b/", ""), ("  f", "BF")];

#[test]
fn a_delete_under_a_renamed_directory_trashes_that_directorys_file() {
    // `a` becomes `c`, `b` takes its name, and the `f` of `a` is deleted.
    check(
        &TWINS,
        &["c/#1", "a/#3", "  f#4"],
        &[("a", None), ("a/f", Some("BF")), ("c", None)],
        &["AF"],
    );
}

#[test]
fn a_delete_under_swapped_directories_trashes_that_directorys_file() {
    check(
        &TWINS,
        &["b/#1", "a/#3", "  f#4"],
        &[("a", None), ("a/f", Some("BF")), ("b", None)],
        &["AF"],
    );
}

#[test]
fn a_delete_under_renamed_directories_one_inside_the_other_is_made() {
    check(
        &[("p/", ""), ("  q/", ""), ("    f", "F"), ("    k", "K")],
        &["r/#1", "  s/#2", "    k#4"],
        &[("r", None), ("r/s", None), ("r/s/k", Some("K"))],
        &["F"],
    );
}

#[test]
fn a_file_moved_out_of_a_deleted_directory_does_not_go_with_it() {
    // `d/f` takes the name of `e/g`, which moves on to `e/h`.
    check(
        &[("d/", ""), ("  f", "F"), ("e/", ""), ("  g", "G")],
        &["e/#3", "  g#2", "  h#4"],
        &[("e", None), ("e/g", Some("F")), ("e/h", Some("G"))],
        &[],
    );
}

#[test]
fn a_file_moved_into_a_renamed_directory_arrives_in_it() {
    check(
        &[("x", "X"), ("p/", ""), ("  d/", ""), ("    y", "Y")],
        &["p/#2", "  e/#3", "    y#4", "    x#1"],
        &[
            ("p", None),
            ("p/e", None),
            ("p/e/x", Some("X")),
            ("p/e/y", Some("Y")),
        ],
        &[],
    );
}

#[test]
fn a_file_moved_into_a_deleted_directorys_path_is_not_trashed_with_it() {
    check(
        &[("x", "X"), ("d/", ""), ("  y", "Y")],
        &["d/x#1"],
        &[("d", None), ("d/x", Some("X"))],
        &["Y"],
    );
}

#[test]
fn a_file_moved_to_a_renamed_directorys_old_name_is_not_taken_along() {
    check(
        &[("x", "X"), ("d/", ""), ("  y", "Y")],
        &["d/x#1", "e/#2", "  y#3"],
        &[
            ("d", None),
            ("d/x", Some("X")),
            ("e", None),
            ("e/y", Some("Y")),
        ],
        &[],
    );
}

#[test]
fn files_moved_between_swapped_directories_end_up_where_their_rows_are() {
    // `x` and `y` keep their paths, so each changes its directory.
    check(
        &[
            ("a/", ""),
            ("  x", "X"),
            ("  k", "K"),
            ("b/", ""),
            ("  y", "Y"),
        ],
        &["b/#1", "  k#3", "  y#5", "a/#4", "  x#2"],
        &[
            ("a", None),
            ("a/x", Some("X")),
            ("b", None),
            ("b/k", Some("K")),
            ("b/y", Some("Y")),
        ],
        &[],
    );
}

#[test]
fn a_delete_in_a_chain_of_renamed_directories_trashes_the_right_file() {
    // `a` becomes `b`, `b` becomes `c`, and the `f` of `b` is deleted.
    check(
        &TWINS,
        &["b/#1", "  f#2", "c/#3"],
        &[("b", None), ("b/f", Some("AF")), ("c", None)],
        &["BF"],
    );
}

#[test]
fn a_directory_and_its_files_can_change_when_only_its_case_does() {
    check(
        &[("a/", ""), ("  f", "F"), ("  g", "G")],
        &["A/#1", "  h#2"],
        &[("A", None), ("A/h", Some("F"))],
        &["G"],
    );
}

#[test]
fn a_copy_of_a_file_deleted_from_a_swapped_directory_takes_its_content() {
    check(
        &[
            ("d/", ""),
            ("  f", "DF"),
            ("e/", ""),
            ("  f", "EF"),
            ("m/", ""),
        ],
        &["e/#1", "d/#3", "  f#4", "m/#5", "  f"],
        &[
            ("d", None),
            ("d/f", Some("EF")),
            ("e", None),
            ("m", None),
            ("m/f", Some("DF")),
        ],
        &[],
    );
}

#[test]
fn a_copy_of_a_moved_file_is_a_new_empty_one() {
    check(
        &[("f", "F"), ("m/", "")],
        &["g#1", "m/#2", "  f#1"],
        &[("g", Some("F")), ("m", None), ("m/f", Some(""))],
        &[],
    );
}

#[test]
fn a_file_created_under_renamed_directories_leaves_the_rename_to_happen() {
    check(
        &[("p/", ""), ("  d/", ""), ("    k", "K")],
        &["q/#1", "  e/#2", "    k#3", "    n"],
        &[
            ("q", None),
            ("q/e", None),
            ("q/e/k", Some("K")),
            ("q/e/n", Some("")),
        ],
        &[],
    );
}

#[test]
fn a_renamed_directory_takes_its_listed_files_along_in_one_rename() {
    let sb = Sandbox::new();
    let baseline = build(&sb, &TWINS[..2]);
    let ops = reconcile(&baseline, &buffer(&["c/#1", "  f#2"]), sb.work.path());
    let (_, applied, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(applied.len(), 1, "{applied:?}");
    assert_eq!(read(&sb.path("c/f")), "AF");
}

#[test]
fn nothing_goes_into_a_directory_that_could_not_arrive() {
    let sb = Sandbox::new();
    let baseline = build(&sb, &[("x", "X"), ("d/", ""), ("  y", "Y")]);
    // Not listed, as an ignored directory is not.
    std::fs::create_dir(sb.path("e")).unwrap();
    let start = snapshot(sb.work.path());
    let after = buffer(&["e/#2", "  y#3", "  x#1"]);
    let ops = reconcile(&baseline, &after, sb.work.path());
    let (_, applied, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert_eq!(snapshot(sb.work.path()), start);
    assert!(applied.is_empty(), "{applied:?}");
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_refused(&errors[..1]);
    assert!(errors[1].contains("did not move"), "{errors:?}");
}

#[test]
fn a_directory_is_not_trashed_while_an_entry_cannot_be_moved_out_of_it() {
    let sb = Sandbox::new();
    let baseline = build(&sb, &[("d/", ""), ("  x", "X")]);
    sb.file("keep", "KEEP");
    let start = snapshot(sb.work.path());
    let ops = reconcile(&baseline, &buffer(&["keep#2"]), sb.work.path());
    let (_, applied, errors) = apply_ops(&ops, &mut Vec::new(), &sb.trash);
    assert_eq!(snapshot(sb.work.path()), start);
    assert!(trash_contents(&sb).is_empty());
    assert!(applied.is_empty(), "{applied:?}");
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_refused(&errors[..1]);
    assert!(errors[1].contains("could not be moved out"), "{errors:?}");
}

#[test]
fn a_parked_file_that_goes_back_into_another_directory_is_undone_from_there() {
    let sb = Sandbox::new();
    let baseline = build(&sb, &[("d/", ""), ("  f", "F"), ("e/", "")]);
    // Not listed, as an ignored file is not.
    sb.file("e/g", "G");
    let start = snapshot(sb.work.path());
    // `d` is deleted, `e` takes its name, and `f` is to become `d/g`, which
    // `e/g` already is. `f` goes back to `d/f`, by then inside the former `e`.
    let ops = reconcile(&baseline, &buffer(&["d/#3", "  g#2"]), sb.work.path());
    let want = tree(&[("d", None), ("d/f", Some("F")), ("d/g", Some("G"))]);

    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&ops, &mut trashed, &sb.trash);
    assert_refused(&errors);
    assert_eq!(snapshot(sb.work.path()), want);

    let (redo, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "undo: {errors:?}");
    assert_eq!(snapshot(sb.work.path()), start, "undo");

    let (_, _, errors) = apply_applied(&redo, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "redo: {errors:?}");
    assert_eq!(snapshot(sb.work.path()), want, "redo");
}

/// Where the file system ignores letter case, `A` is the deleted `a` until that
/// has gone.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_file_retyped_under_a_deleted_directory_in_other_case_is_not_trashed_with_it() {
    check(
        &[("a/", ""), ("  b", "B")],
        &["A/b#2"],
        &[("A", None), ("A/b", Some("B"))],
        &[],
    );
}

#[cfg(unix)]
#[test]
fn a_symlink_renamed_into_a_path_through_itself_can_be_undone() {
    let sb = Sandbox::new();
    let real = sb.path("real");
    std::fs::create_dir(&real).unwrap();
    let link = sb.path("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let inner = link.join("inner");
    let op = FsOp::Rename {
        from: link.clone(),
        to: inner.clone(),
    };
    let mut trashed = Vec::new();
    let (_, applied, errors) = apply_ops(&[op], &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(std::fs::read_link(&inner).unwrap(), real);
    assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);

    let (redo, errors) = revert_ops(&applied, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(std::fs::read_link(&link).unwrap(), real);

    let (_, _, errors) = apply_applied(&redo, &mut trashed, &sb.trash);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(std::fs::read_link(&inner).unwrap(), real);
}

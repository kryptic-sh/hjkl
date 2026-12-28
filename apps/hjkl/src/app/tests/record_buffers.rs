//! Buffers whose lines are records, a command or a file name, never wrap them.

use super::quit::{
    esc,
    explorer_setup,
    keys,
    open_explorer,
};
use super::*;
use tempfile::TempDir;

#[test]
fn a_long_command_typed_in_the_cmdline_window_reaches_the_dispatcher_whole() {
    let mut app = App::new(None, false, None, None).unwrap();
    app.disable_swapfiles();
    let (_dir, path) = long_missing_path();
    keys(&mut app, "q:i");
    keys(&mut app, &format!("e {}", path.display()));
    esc(&mut app);
    keys(&mut app, "\n");
    assert_eq!(app.active().filename, Some(path));
}

/// Type a long name with a blank into the open explorer, save, and check that
/// it stayed one entry and made one file.
fn assert_a_long_name_makes_one_file(app: &mut App, dir: &TempDir) {
    let name = format!("{} {}.txt", "a".repeat(50), "b".repeat(50));
    keys(app, "Go");
    keys(app, &name);
    esc(app);
    // A row ends in a unit separator and the entry's id, which is not shown.
    let typed = app.active().buffer().rope().to_string();
    assert!(
        typed
            .lines()
            .any(|line| line.split('\u{1f}').next().unwrap_or(line).trim() == name),
        "the name must stay on one line: {typed:?}"
    );
    keys(app, ":w\n");
    let mut files: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(files, [name, "x.txt".to_owned(), "y.txt".to_owned()]);
}

#[test]
fn a_long_name_typed_in_the_explorer_creates_one_file() {
    let (mut app, dir, _cwd) = explorer_setup();
    open_explorer(&mut app, &dir);
    assert_a_long_name_makes_one_file(&mut app, &dir);
}

#[test]
fn set_formatoptions_t_in_the_explorer_does_not_bring_wrapping_back() {
    let (mut app, dir, _cwd) = explorer_setup();
    open_explorer(&mut app, &dir);
    keys(&mut app, ":set fo+=t\n");
    assert_a_long_name_makes_one_file(&mut app, &dir);
}

/// The `formatoptions` that `:set fo+=j`, typed after `open` has moved the
/// focus, writes to a config file of its own.
fn formatoptions_saved_after(open: impl FnOnce(&mut App, &TempDir)) -> String {
    let (app, dir, _cwd) = explorer_setup();
    let config = dir.path().join("config.toml");
    let mut app = app.with_config_path(config.clone());
    open(&mut app, &dir);
    keys(&mut app, ":set fo+=j\n");
    let written = std::fs::read_to_string(config).expect("`:set` saves");
    written
        .lines()
        .find(|line| line.starts_with("formatoptions"))
        .expect("the option is saved")
        .to_owned()
}

#[test]
fn set_formatoptions_in_the_explorer_saves_what_a_normal_buffer_saves() {
    let normal = formatoptions_saved_after(|_, _| {});
    assert_eq!(formatoptions_saved_after(open_explorer), normal);
}

#[test]
fn set_formatoptions_in_the_cmdline_window_saves_what_a_normal_buffer_saves() {
    let normal = formatoptions_saved_after(|_, _| {});
    let in_window = formatoptions_saved_after(|app, _| {
        keys(app, "q:");
        assert!(app.is_cmdline_win_focused());
    });
    assert_eq!(in_window, normal);
}

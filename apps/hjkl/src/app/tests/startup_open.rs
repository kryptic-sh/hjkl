//! The files the startup flags open are taken by their names, literally.

use std::path::{
    Path,
    PathBuf,
};

use super::*;
use crate::cli::FileLayout;
use crate::test_cwd::CwdGuard;

/// Names with punctuation and spaces, limited to what the platform's
/// filesystem takes.
fn literal_names() -> Vec<PathBuf> {
    let names = ["100%.txt", "hash#.txt", " leading space.txt", "~tilde.txt"]
        .into_iter()
        .map(PathBuf::from);
    // Windows refuses `|` in a name and drops a trailing space.
    #[cfg(unix)]
    let names = names.chain(["one|two.txt", "trailing space "].map(PathBuf::from));
    // Apple's filesystems refuse a name that is not UTF-8.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    let names = {
        use std::os::unix::ffi::OsStrExt;
        let raw = std::ffi::OsStr::from_bytes(b"byte\xff.txt");
        names.chain([PathBuf::from(raw)])
    };
    names.collect()
}

/// The app on `first`, with its swap files in `dir`.
fn app_on(first: &Path, dir: &Path) -> App {
    let mut app = App::new(Some(first.to_path_buf()), false, None, None).unwrap();
    app.disable_swapfiles();
    app.swap_root = hjkl_app::swap::SwapRoot::At(dir.join("swap"));
    app
}

/// Open the literal names after a first file as `layout` asks, and check that
/// window `i` shows file `i`. The caller keeps the returned guards while it
/// looks at the app.
fn open_in(layout: FileLayout) -> (App, usize, tempfile::TempDir, CwdGuard) {
    let dir = tempfile::tempdir().unwrap();
    let cwd = CwdGuard::enter(dir.path());
    let mut files = vec![PathBuf::from("first.txt")];
    files.extend(literal_names());
    for (i, file) in files.iter().enumerate() {
        std::fs::write(file, format!("file {i}\n")).unwrap();
    }

    let mut app = app_on(&files[0], dir.path());
    crate::open_files(&mut app, files.clone(), layout, false);

    assert_eq!(app.windows.iter().flatten().count(), files.len());
    for (i, file) in files.iter().enumerate() {
        let slot = &app.slots[app.windows[i].as_ref().unwrap().slot];
        assert_eq!(slot.filename.as_ref(), Some(file));
        let line = hjkl_buffer::rope_line_str(&slot.buffer().rope(), 0);
        assert_eq!(line, format!("file {i}"), "content of {file:?}");
    }
    assert_eq!(app.focused_window(), 0);
    (app, files.len(), dir, cwd)
}

#[test]
fn dash_o_takes_file_names_literally() {
    let (app, count, _dir, _cwd) = open_in(FileLayout::HSplit);
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.layout().leaves().len(), count);
}

#[test]
fn dash_upper_o_takes_file_names_literally() {
    let (app, count, _dir, _cwd) = open_in(FileLayout::VSplit);
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.layout().leaves().len(), count);
}

#[test]
fn dash_p_takes_file_names_literally() {
    let (app, count, _dir, _cwd) = open_in(FileLayout::Tabs);
    assert_eq!(app.tabs.len(), count);
    assert_eq!(app.active_tab, 0);
    for (i, tab) in app.tabs.iter().enumerate() {
        assert_eq!(tab.focused_window, i);
    }
}

#[test]
fn dash_q_takes_the_errorfile_name_literally() {
    let dir = tempfile::tempdir().unwrap();
    let _cwd = CwdGuard::enter(dir.path());
    std::fs::write("first.txt", "first\n").unwrap();
    std::fs::write("target.txt", "one\ntwo\n").unwrap();

    for errorfile in literal_names() {
        std::fs::write(&errorfile, "target.txt:2:1:oops\n").unwrap();
        let mut app = app_on(Path::new("first.txt"), dir.path());

        crate::finish_opening(&mut app, false, Some(&errorfile));

        assert_eq!(app.quickfix.len(), 1, "entries read from {errorfile:?}");
        let shown = app.active().filename.as_deref().and_then(Path::file_name);
        assert_eq!(
            shown,
            Some("target.txt".as_ref()),
            "jump from {errorfile:?}"
        );
        assert_eq!(app.active_editor().cursor(), (1, 0));
    }
}

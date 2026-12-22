//! `hjkl --completions` and `--man`, which packagers run while building: they
//! print and exit before hjkl reads or creates anything.

use std::process::Command;

/// The stdout of a run that must succeed and leave its home directory empty.
fn printed(args: &[&str]) -> String {
    let home = tempfile::tempdir().expect("tempdir");
    let out = Command::new(env!("CARGO_BIN_EXE_hjkl"))
        .args(args)
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .output()
        .expect("spawn hjkl");
    assert!(
        out.status.success(),
        "{args:?}: {}; stderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let created: Vec<_> = std::fs::read_dir(home.path())
        .expect("read the home directory")
        .collect();
    assert!(created.is_empty(), "{args:?} created {created:?}");
    String::from_utf8(out.stdout).expect("utf-8 stdout")
}

#[test]
fn completions_prints_a_script_for_every_shell() {
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        let script = printed(&["--completions", shell]);
        assert!(script.contains("glyph-mode"), "{shell}: {script:?}");
    }
}

#[test]
fn man_prints_the_roff_page() {
    let page = printed(&["--man"]);
    assert!(page.starts_with(".ie "), "got: {page:?}");
    assert!(page.contains("\n.TH hjkl 1 "), "got: {page:?}");
}

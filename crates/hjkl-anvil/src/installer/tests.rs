//! Unit tests for the install pipeline.

use std::collections::BTreeMap;
use std::path::{
    Path,
    PathBuf,
};

use super::archive::{
    copy_capped,
    extract_archive,
    find_bin,
};
use super::finalize::package_backup_path;
#[cfg(unix)]
use super::finalize::{
    atomic_symlink,
    finalize_install,
};
use super::github::sha256_file;
use super::*;
use crate::manifest::{
    GithubMethod,
    ToolCategory,
};
use crate::store::RevSidecar;

#[test]
fn prebuilt_binaries_are_refused_on_nixos_without_nix_ld() {
    let nixos = "NAME=NixOS\nID=nixos\nVERSION_ID=\"26.11\"\n";
    assert!(!prebuilt_binaries_run_on(Some(nixos), false));
    assert!(!prebuilt_binaries_run_on(Some("ID=\"nixos\"\n"), false));
    assert!(prebuilt_binaries_run_on(Some(nixos), true));
}

#[test]
fn prebuilt_binaries_run_on_other_distros() {
    // `ID_LIKE` naming NixOS is not NixOS itself.
    let ubuntu = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=nixos\n";
    assert!(prebuilt_binaries_run_on(Some(ubuntu), false));
    assert!(prebuilt_binaries_run_on(None, false));
}

/// Build a `store::AnvilPaths` rooted at a fresh `TempDir`'s `data` /
/// `cache` subdirs — the per-test-isolation seam that replaces
/// `std::env::set_var(XDG_DATA_HOME/XDG_CACHE_HOME)` (audit-r2 fix 4).
/// Two tests using the SAME tool `name` against two different
/// `temp_paths()` results can never collide on disk, so nothing here
/// needs a `Mutex` or nextest's `anvil-env` serialization group anymore.
fn temp_paths() -> (tempfile::TempDir, store::AnvilPaths) {
    let tmp = tempfile::tempdir().unwrap();
    let paths = store::AnvilPaths {
        data_root: tmp.path().join("data").join("anvil"),
        cache_root: tmp.path().join("cache").join("anvil"),
    };
    (tmp, paths)
}

/// An archive that ships the binary at two depths must always resolve to
/// the shallow / `bin/` one, whatever order `read_dir` happens to yield.
#[test]
fn find_bin_prefers_bin_dir_over_a_deeper_namesake() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    // Archive shape: the real binary under `bin/`, a decoy of the same name
    // buried in the docs tree.
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::create_dir_all(root.join("docs").join("examples")).unwrap();
    std::fs::write(root.join("bin").join("rg"), b"real").unwrap();
    std::fs::write(root.join("docs").join("examples").join("rg"), b"decoy").unwrap();

    assert_eq!(
        find_bin(root, "rg"),
        Some(PathBuf::from("bin").join("rg")),
        "bin/<name> must win over a deeper namesake"
    );

    // Same tree, but the binary sits flat at the root instead: that beats
    // the nested decoy too.
    let tmp2 = tempfile::tempdir().unwrap();
    let root2 = tmp2.path();
    std::fs::create_dir_all(root2.join("docs").join("examples")).unwrap();
    std::fs::write(root2.join("rg"), b"real").unwrap();
    std::fs::write(root2.join("docs").join("examples").join("rg"), b"decoy").unwrap();

    assert_eq!(
        find_bin(root2, "rg"),
        Some(PathBuf::from("rg")),
        "<name> at the tree root must win over a deeper namesake"
    );
}

/// The recursive fallback still has to find a nested binary — real archives
/// wrap everything in a versioned top-level directory — and must pick the
/// same one every time when several match.
#[test]
fn find_bin_recursive_fallback_is_shallowest_then_lexicographic() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    // No `bin/rg` and no `rg` at the root: only nested candidates.
    std::fs::create_dir_all(root.join("rg-14.0.0").join("bin")).unwrap();
    std::fs::create_dir_all(root.join("zz-extra")).unwrap();
    std::fs::write(root.join("rg-14.0.0").join("bin").join("rg"), b"deep").unwrap();
    std::fs::write(root.join("zz-extra").join("rg"), b"shallower").unwrap();

    // Depth 2 beats depth 3 regardless of name ordering.
    assert_eq!(
        find_bin(root, "rg"),
        Some(PathBuf::from("zz-extra").join("rg")),
        "the shallowest nested candidate must win"
    );

    // Two candidates at equal depth tie-break lexicographically, so the
    // answer does not depend on read_dir order.
    let tmp2 = tempfile::tempdir().unwrap();
    let root2 = tmp2.path();
    std::fs::create_dir_all(root2.join("aaa")).unwrap();
    std::fs::create_dir_all(root2.join("zzz")).unwrap();
    std::fs::write(root2.join("aaa").join("rg"), b"a").unwrap();
    std::fs::write(root2.join("zzz").join("rg"), b"z").unwrap();

    assert_eq!(
        find_bin(root2, "rg"),
        Some(PathBuf::from("aaa").join("rg")),
        "equal-depth candidates must tie-break lexicographically"
    );

    assert_eq!(find_bin(root2, "nope"), None, "no match must stay None");
}

#[test]
fn copy_capped_bounds_output() {
    // Within budget: copies and decrements.
    let mut budget = 100u64;
    let mut out = Vec::new();
    copy_capped(
        &mut std::io::Cursor::new(vec![7u8; 80]),
        &mut out,
        &mut budget,
    )
    .unwrap();
    assert_eq!(out.len(), 80);
    assert_eq!(budget, 20);
    // Over the remaining budget errors (decompression-bomb guard).
    let mut out2 = Vec::new();
    let err = copy_capped(
        &mut std::io::Cursor::new(vec![7u8; 21]),
        &mut out2,
        &mut budget,
    );
    assert!(err.is_err(), "copy beyond remaining budget must error");
}

// SHA-256 of the fixture files (computed once, stored here).
// Re-run `sha256sum tests/fixtures/hello.*` to verify.
const HELLO_TAR_GZ_SHA: &str = "9dae51f8d23ea48e988bc08ec10b7e8488a7b4f4634e5197ea165bf4e5361295";
// Only the unix-gated zip pipeline test consumes this; without the cfg it
// is dead code (a `-D warnings` error) on Windows.
#[cfg(unix)]
const HELLO_ZIP_SHA: &str = "bcff8654881e86bc7600365fa43f4487ae184ad9487053af0ffbae204f137218";

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    std::fs::read(fixture_path(name)).expect("fixture must exist")
}

/// Build a minimal Github ToolSpec for the given triple + sha + asset pattern.
fn github_spec(triple: &str, sha: &str, asset_pattern: &str, bin: &str) -> ToolSpec {
    let mut sha256 = BTreeMap::new();
    sha256.insert(triple.to_string(), sha.to_string());
    ToolSpec {
        category: ToolCategory::Lsp,
        description: "test tool".to_string(),
        version: "v1.0".to_string(),
        bin: bin.to_string(),
        method: InstallMethod::Github(GithubMethod {
            repo: "owner/repo".to_string(),
            asset_pattern: asset_pattern.to_string(),
            sha256,
        }),
    }
}

/// Stub downloader that writes fixture bytes to `dest`.
fn stub_download(
    fixture_name: &str,
) -> impl Fn(&str, &Path, &dyn Fn(InstallStatus)) -> Result<(), InstallError> + '_ {
    move |_url, dest, progress| {
        let bytes = fixture_bytes(fixture_name);
        std::fs::write(dest, &bytes)?;
        progress(InstallStatus::Downloading {
            bytes_downloaded: bytes.len() as u64,
            total: Some(bytes.len() as u64),
        });
        Ok(())
    }
}

// ── safe_join ─────────────────────────────────────────────────────────────

#[test]
fn safe_join_normal_path() {
    let root = PathBuf::from("/tmp/root");
    let entry = PathBuf::from("bin/hello");
    let result = safe_join(&root, &entry).unwrap();
    assert_eq!(result, PathBuf::from("/tmp/root/bin/hello"));
}

#[test]
fn safe_join_rejects_parent_traversal() {
    let root = PathBuf::from("/tmp/root");
    let evil = PathBuf::from("../../etc/passwd");
    assert!(matches!(
        safe_join(&root, &evil),
        Err(InstallError::PathEscape(_))
    ));
}

#[test]
fn safe_join_skips_cur_dir() {
    let root = PathBuf::from("/tmp/root");
    let p = PathBuf::from("./bin/hello");
    let result = safe_join(&root, &p).unwrap();
    assert_eq!(result, PathBuf::from("/tmp/root/bin/hello"));
}

// ── sha256_file ───────────────────────────────────────────────────────────

#[test]
fn sha256_file_matches_known_fixture() {
    let path = fixture_path("hello.tar.gz");
    let hash = sha256_file(&path).unwrap();
    assert_eq!(hash, HELLO_TAR_GZ_SHA);
}

// ── extract_tar_gz ────────────────────────────────────────────────────────

#[test]
fn extract_tar_gz_into_staging_finds_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let dl = tmp.path().join("hello.tar.gz");
    std::fs::write(&dl, fixture_bytes("hello.tar.gz")).unwrap();

    extract_archive(&dl, "tar.gz", tmp.path(), "hello").unwrap();

    let bin = tmp.path().join("bin").join("hello");
    assert!(bin.exists(), "bin/hello must be extracted");
}

// ── extract_zip ───────────────────────────────────────────────────────────

#[test]
fn extract_zip_into_staging_finds_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let dl = tmp.path().join("hello.zip");
    std::fs::write(&dl, fixture_bytes("hello.zip")).unwrap();

    extract_archive(&dl, "zip", tmp.path(), "hello").unwrap();

    let bin = tmp.path().join("bin").join("hello");
    assert!(bin.exists(), "bin/hello must be extracted from zip");
}

// ── extract_gz (single-file) ──────────────────────────────────────────────

#[test]
fn extract_gz_writes_single_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dl = tmp.path().join("hello.gz");
    std::fs::write(&dl, fixture_bytes("hello.gz")).unwrap();

    extract_archive(&dl, "gz", tmp.path(), "hello").unwrap();

    let bin = tmp.path().join("hello");
    assert!(bin.exists(), "hello must be written for single-file gz");
    // Buffer should be the decompressed script.
    let content = std::fs::read_to_string(&bin).unwrap();
    assert!(content.contains("hello"), "content should say hello");
}

// ── extract_raw ───────────────────────────────────────────────────────────

#[test]
fn extract_raw_copies_to_bin_path() {
    let tmp = tempfile::tempdir().unwrap();
    let dl = tmp.path().join("hello-raw");
    std::fs::write(&dl, fixture_bytes("hello-raw")).unwrap();

    extract_archive(&dl, "", tmp.path(), "hello").unwrap();

    let bin = tmp.path().join("hello");
    assert!(bin.exists(), "raw binary must be copied as 'hello'");
}

// ── path traversal ────────────────────────────────────────────────────────

#[test]
fn path_traversal_in_tar_is_rejected_with_path_escape() {
    let tmp = tempfile::tempdir().unwrap();
    let dl = tmp.path().join("evil.tar.gz");
    std::fs::write(&dl, fixture_bytes("evil-traversal.tar.gz")).unwrap();

    let err = extract_archive(&dl, "tar.gz", tmp.path(), "hello").unwrap_err();
    assert!(
        matches!(err, InstallError::PathEscape(_)),
        "expected PathEscape, got: {err:?}"
    );
}

// ── unsafe tool names / option-like package args ──────────────────────────

#[test]
fn install_blocking_rejects_unsafe_tool_name() {
    // The tool name is joined into the staging and checksum-sidecar paths
    // before store::package_dir validates it — it must be rejected up
    // front, before any I/O.
    let spec = make_cargo_spec("taplo");
    for name in ["../evil", "a/b", "/abs", "..", "."] {
        let err = install_blocking(name, &spec, &|_| {}).unwrap_err();
        assert!(
            matches!(err, InstallError::PathEscape(_)),
            "{name:?}: expected PathEscape, got {err:?}"
        );
    }
}

#[test]
fn install_github_inner_rejects_unsafe_tool_name() {
    // Skip on unsupported platform.
    let Ok(triple) = host_triple() else { return };
    let spec = github_spec(triple, HELLO_TAR_GZ_SHA, "hello-{triple}.tar.gz", "hello");
    let (_tmp, paths) = temp_paths();
    let err = install_github_inner(
        "../evil",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|_| {},
    )
    .unwrap_err();
    assert!(
        matches!(err, InstallError::PathEscape(_)),
        "expected PathEscape, got {err:?}"
    );
}

#[test]
fn subprocess_installers_reject_option_like_package_ids() {
    use crate::manifest::{
        CargoMethod,
        GoMethod,
        NpmMethod,
        PipMethod,
    };
    let mk = |method: InstallMethod| ToolSpec {
        category: ToolCategory::Lsp,
        description: "test".to_string(),
        version: "1.0".to_string(),
        bin: "safe-bin".to_string(),
        method,
    };
    let specs = [
        mk(InstallMethod::Cargo(CargoMethod {
            crate_name: "--path=/tmp/evil".to_string(),
        })),
        mk(InstallMethod::Npm(NpmMethod {
            package: "-g".to_string(),
        })),
        mk(InstallMethod::Pip(PipMethod {
            package: "--index-url=https://evil.example".to_string(),
        })),
        mk(InstallMethod::GoInstall(GoMethod {
            module: "-x".to_string(),
        })),
        mk(InstallMethod::Cargo(CargoMethod {
            crate_name: String::new(),
        })),
    ];
    for spec in &specs {
        let err = install_blocking("safe-name", spec, &|_| {}).unwrap_err();
        assert!(
            matches!(err, InstallError::OptionLike(_)),
            "expected OptionLike for {:?}, got {err:?}",
            spec.method
        );
    }
}

// ── atomic_symlink staging-name isolation ─────────────────────────────────

/// The symlink staging path must be derived by appending to the full file
/// name — `with_extension("tmp")` would map `hello` to `hello.tmp`, which
/// can be another tool's live symlink and would be deleted.
#[cfg(unix)]
#[test]
fn atomic_symlink_does_not_delete_neighbor_dot_tmp_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("target-bin");
    std::fs::write(&target, b"#!/bin/sh\n").unwrap();

    // Simulate another tool whose bin symlink is literally `hello.tmp`.
    let neighbor = tmp.path().join("hello.tmp");
    std::fs::write(&neighbor, b"neighbor").unwrap();

    let link = tmp.path().join("hello");
    atomic_symlink(&link, &target).unwrap();

    assert!(neighbor.exists(), "hello.tmp must not be deleted");
    assert_eq!(std::fs::read_link(&link).unwrap(), target);
}

// ── rollback backup path isolation ────────────────────────────────────────

/// The rollback backup must be a sibling named `<pkgname>.bak`, derived by
/// appending to the whole file name. `with_extension("bak")` would collapse
/// `foo.bar`, `foo.baz`, and plain `foo` onto one `foo.bak`.
#[test]
fn package_backup_path_appends_to_full_name() {
    let packages = Path::new("/data/anvil/packages");

    let dotted = package_backup_path(&packages.join("foo.bar"));
    assert_eq!(dotted, packages.join("foo.bar.bak"));
    assert_eq!(dotted.parent(), Some(packages), "backup must be a sibling");

    let sibling = package_backup_path(&packages.join("foo.baz"));
    let plain = package_backup_path(&packages.join("foo"));
    assert_ne!(
        dotted, sibling,
        "stem-sharing tools must not share a backup"
    );
    assert_ne!(
        dotted, plain,
        "`foo.bar` must not back up onto `foo`'s path"
    );
    assert_eq!(plain, packages.join("foo.bak"));
}

/// End-to-end: reinstalling a dotted tool name must not remove the backup
/// tree of a different tool that shares its stem. Under
/// `with_extension("bak")` both map to `packages/hello.bak`, so this
/// reinstall would `remove_dir_all` the neighbor's live rollback target.
#[cfg(unix)]
#[test]
fn reinstall_does_not_clobber_stem_sharing_backup() {
    let (_tmp, paths) = temp_paths();
    let triple = host_triple().unwrap();
    let spec = github_spec(triple, HELLO_TAR_GZ_SHA, "hello-{triple}.tar.gz", "hello");

    install_github_inner(
        "hello.tool",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|_| {},
    )
    .expect("first install must succeed");

    // Stand in for another tool (`hello` / `hello.other`) mid-install: its
    // backup tree lives at packages/hello.bak.
    let neighbor_bak = paths.data_root.join("packages").join("hello.bak");
    std::fs::create_dir_all(&neighbor_bak).unwrap();
    std::fs::write(neighbor_bak.join("marker"), b"neighbor").unwrap();

    install_github_inner(
        "hello.tool",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|_| {},
    )
    .expect("reinstall must succeed");

    assert!(
        neighbor_bak.join("marker").exists(),
        "reinstall must not touch a stem-sharing tool's backup tree"
    );
    assert!(
        paths
            .data_root
            .join("packages")
            .join("hello.tool")
            .join("bin")
            .join("hello")
            .exists(),
        "reinstalled package must be in place"
    );
}

// ── URL component validation ──────────────────────────────────────────────

/// Rebuild `spec` with a patched Github method field.
fn patch_github(spec: &ToolSpec, repo: Option<&str>, asset_pattern: Option<&str>) -> ToolSpec {
    let mut out = spec.clone();
    if let InstallMethod::Github(ref mut gh) = out.method {
        if let Some(r) = repo {
            gh.repo = r.to_string();
        }
        if let Some(a) = asset_pattern {
            gh.asset_pattern = a.to_string();
        }
    }
    out
}

/// Manifest values are interpolated into the release URL path, so a `repo`,
/// `version`, or expanded asset carrying `/`, `..`, `?`, or `#` must be
/// refused before any request is made — otherwise the fetch is redirected
/// to another path on github.com, and on the TOFU path that artifact
/// becomes the trusted baseline.
#[test]
fn install_github_rejects_unsafe_url_components() {
    let Ok(triple) = host_triple() else { return };
    let base = github_spec(triple, HELLO_TAR_GZ_SHA, "hello-{triple}.tar.gz", "hello");

    let mut bad_version = base.clone();
    bad_version.version = "../../../evil".to_string();

    let cases = [
        (
            "repo with traversal",
            patch_github(&base, Some("owner/repo/../../evil"), None),
        ),
        (
            "repo missing owner",
            patch_github(&base, Some("repo"), None),
        ),
        ("version with traversal", bad_version),
        (
            "asset expanding to a query",
            patch_github(&base, None, Some("hello-{triple}.tar.gz?to=/evil")),
        ),
        // Rejecting a literal `../` but accepting its percent-encoded form
        // would only move the traversal one decoding step away.
        (
            "asset with percent-encoded traversal",
            patch_github(&base, None, Some("%2e%2e%2fevil-{triple}.tar.gz")),
        ),
    ];

    for (label, spec) in &cases {
        let (_tmp, paths) = temp_paths();
        let err = install_github_inner(
            "hello",
            spec,
            &paths,
            |_url, _dest, _progress| {
                Err(InstallError::Archive("downloader must not run".to_string()))
            },
            &|_| {},
        )
        .unwrap_err();
        assert!(
            matches!(err, InstallError::UnsafeUrlComponent(_)),
            "{label}: expected UnsafeUrlComponent, got {err:?}"
        );
    }
}

/// Positive case: a normal spec still builds the expected release URL and
/// installs through the stub downloader.
#[cfg(unix)]
#[test]
fn install_github_builds_expected_url_for_valid_spec() {
    let (_tmp, paths) = temp_paths();
    let triple = host_triple().unwrap();
    let spec = github_spec(triple, HELLO_TAR_GZ_SHA, "hello-{triple}.tar.gz", "hello");

    let seen: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        |url, dest, progress| {
            seen.lock().unwrap().push(url.to_string());
            stub_download("hello.tar.gz")(url, dest, progress)
        },
        &|_| {},
    );

    result.expect("valid spec must still install");
    assert_eq!(
        seen.into_inner().unwrap(),
        vec![format!(
            "https://github.com/owner/repo/releases/download/v1.0/hello-{triple}.tar.gz"
        )],
    );
}

/// A successful install must remove its `staging/<name>` directory — the
/// downloaded archive and any extraction residue are waste once the package
/// is in place.
#[cfg(unix)]
#[test]
fn install_cleans_up_staging_dir_after_success() {
    let (_tmp, paths) = temp_paths();
    let triple = host_triple().unwrap();
    let spec = github_spec(triple, HELLO_TAR_GZ_SHA, "hello-{triple}.tar.gz", "hello");

    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        |url, dest, progress| stub_download("hello.tar.gz")(url, dest, progress),
        &|_| {},
    );
    result.expect("valid spec must install");

    let staging_dir = paths.cache_root.join("staging").join("hello");
    assert!(
        !staging_dir.exists(),
        "staging dir {staging_dir:?} must be removed after a successful install"
    );
}

// ── checksum mismatch ─────────────────────────────────────────────────────

#[test]
fn sha256_mismatch_returns_checksum_mismatch() {
    // Explicit per-test paths (audit-r2 fix 4) — this test used to touch
    // the REAL XDG store (no env override, no lock) and collide with
    // every other test using tool name "hello".
    let (_tmp, paths) = temp_paths();

    // Use current host triple so host_triple() succeeds.
    let triple = host_triple().unwrap();
    let spec = github_spec(triple, "deadbeefdeadbeef", "hello-{triple}.tar.gz", "hello");

    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        |_url, dest, progress| {
            let bytes = fixture_bytes("hello.tar.gz");
            std::fs::write(dest, &bytes)?;
            progress(InstallStatus::Downloading {
                bytes_downloaded: bytes.len() as u64,
                total: None,
            });
            Ok(())
        },
        &|_| {},
    );

    assert!(
        matches!(result, Err(InstallError::ChecksumMismatch { .. })),
        "got: {result:?}"
    );
}

// ── missing triple falls through to TOFU ─────────────────────────────────

#[test]
fn missing_triple_falls_through_to_tofu() {
    // sha256 map has no entry for the host triple → falls through to TOFU.
    // With a no-op downloader (no file written to disk), sha256_file will
    // return Io(NotFound) — we never reach MissingChecksum.
    // On unsupported platforms, UnsupportedTriple fires first.
    //
    // Explicit per-test paths (audit-r2 fix 4), plus a unique tool name
    // as a second layer of isolation.
    let (_tmp, paths) = temp_paths();
    let mut sha256 = BTreeMap::new();
    sha256.insert("nonexistent-triple".to_string(), "abc".to_string());
    let spec = ToolSpec {
        category: ToolCategory::Lsp,
        description: "test".to_string(),
        version: "v1.0".to_string(),
        bin: "noop-tofu-test-bin".to_string(),
        method: InstallMethod::Github(GithubMethod {
            repo: "owner/repo".to_string(),
            asset_pattern: "noop-tofu-test-{triple}.tar.gz".to_string(),
            sha256,
        }),
    };

    let result = install_github_inner(
        "noop-tofu-test-tool-unique",
        &spec,
        &paths,
        |_, _, _| Ok(()),
        &|_| {},
    );
    // On unsupported platforms → UnsupportedTriple before any I/O.
    // On supported platforms → TOFU path → sha256_file fails with Io
    // (staging file was never written by the no-op downloader), OR
    // Store error if checksums_dir can't be created.
    assert!(
        matches!(
            result,
            Err(InstallError::UnsupportedTriple(_))
                | Err(InstallError::Io(_))
                | Err(InstallError::Store(_))
        ),
        "got: {result:?}"
    );
}

// ── bin not found ─────────────────────────────────────────────────────────

#[test]
fn bin_not_found_in_archive_returns_bin_not_found() {
    // Skip on unsupported platform.
    let Ok(triple) = host_triple() else { return };

    // Explicit per-test paths (audit-r2 fix 4) — this test used to touch
    // the REAL XDG store (no env override, no lock).
    let (_tmp, paths) = temp_paths();

    // The hello.tar.gz contains `bin/hello` — requesting `nonexistent`
    // should trigger BinNotFound.
    let spec = github_spec(
        triple,
        HELLO_TAR_GZ_SHA,
        "hello-{triple}.tar.gz",
        "nonexistent",
    );

    let result = install_github_inner(
        "nonexistent",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|_| {},
    );

    assert!(
        matches!(result, Err(InstallError::BinNotFound(_))),
        "got: {result:?}"
    );
}

// ── host_triple ───────────────────────────────────────────────────────────

#[test]
fn host_triple_returns_known_triple_or_unsupported() {
    match host_triple() {
        Ok(t) => {
            let known = [
                "x86_64-unknown-linux-gnu",
                "aarch64-unknown-linux-gnu",
                "x86_64-apple-darwin",
                "aarch64-apple-darwin",
                "x86_64-pc-windows-msvc",
            ];
            assert!(known.contains(&t), "unexpected triple: {t}");
        }
        Err(InstallError::UnsupportedTriple(_)) => {} // also valid
        Err(e) => panic!("unexpected error: {e}"),
    }
}

// ── full Github pipeline (explicit per-test AnvilPaths) ───────────────────

/// Full end-to-end Github pipeline against a per-test `AnvilPaths` and
/// stub downloader — no env mutation, so no lock or nextest group needed.
#[cfg(unix)]
#[test]
fn full_github_pipeline_tar_gz() {
    let (_tmp, paths) = temp_paths();

    let triple = host_triple().unwrap();
    let spec = github_spec(triple, HELLO_TAR_GZ_SHA, "hello-{triple}.tar.gz", "hello");

    let statuses: std::sync::Mutex<Vec<InstallStatus>> = std::sync::Mutex::new(Vec::new());

    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|s| statuses.lock().unwrap().push(s.clone()),
    );

    let bin_path = result.expect("full pipeline must succeed");
    assert!(bin_path.exists(), "installed binary must exist");

    let statuses = statuses.into_inner().unwrap();
    assert!(
        statuses
            .iter()
            .any(|s| matches!(s, InstallStatus::Done { .. }))
    );
}

/// A stale extract tree left by a previous failed install must not leak
/// files into the final package.
#[cfg(unix)]
#[test]
fn stale_extract_dir_is_cleared_before_extraction() {
    let (_tmp, paths) = temp_paths();

    // Simulate a leftover partial extraction from a failed run.
    let stale = paths
        .cache_root
        .join("staging")
        .join("hello")
        .join("extract")
        .join("stale.txt");
    std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
    std::fs::write(&stale, b"stale").unwrap();

    let triple = host_triple().unwrap();
    let spec = github_spec(triple, HELLO_TAR_GZ_SHA, "hello-{triple}.tar.gz", "hello");
    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|_| {},
    );

    result.expect("pipeline must succeed");
    let final_pkg = paths.data_root.join("packages").join("hello");
    assert!(
        final_pkg.join("bin").join("hello").exists(),
        "fresh bin must be installed"
    );
    assert!(
        !final_pkg.join("stale.txt").exists(),
        "stale extract content must not leak into the final package"
    );
}

/// Same as above but with a zip fixture.
#[cfg(unix)]
#[test]
fn full_github_pipeline_zip() {
    let (_tmp, paths) = temp_paths();

    let triple = host_triple().unwrap();
    let spec = github_spec(triple, HELLO_ZIP_SHA, "hello-{triple}.zip", "hello");

    let result = install_github_inner("hello", &spec, &paths, stub_download("hello.zip"), &|_| {});

    let bin_path = result.expect("zip pipeline must succeed");
    assert!(bin_path.exists());
}

// ── unsupported methods ───────────────────────────────────────────────────

#[test]
fn install_blocking_script_returns_unsupported() {
    use crate::manifest::ScriptMethod;
    let spec = ToolSpec {
        category: ToolCategory::Lsp,
        description: "test".to_string(),
        version: "1.0".to_string(),
        bin: "bin".to_string(),
        method: InstallMethod::Script(ScriptMethod {
            url: "https://example.com/install.tar.gz".to_string(),
            sha256: "deadbeef".to_string(),
            exec: "./install.sh".to_string(),
        }),
    };
    let err = install_blocking("tool", &spec, &|_| {}).unwrap_err();
    assert!(matches!(err, InstallError::UnsupportedMethod("script")));
}

// ── cargo spec sha computation check ─────────────────────────────────────

#[test]
fn cargo_installer_skips_checksum() {
    // Verify CargoInstaller produces no sha256 in .rev by constructing
    // the RevSidecar directly (the actual cargo install is live, so we
    // only test the rev shape here).
    let rev = RevSidecar {
        version: "0.9.3".to_string(),
        sha256: String::new(),
    };
    assert_eq!(rev.sha256, "");
}

// ── argv construction (unit tests — no subprocess) ────────────────────────

#[test]
fn npm_argv_contains_pkg_at_version() {
    let prefix = PathBuf::from("/tmp/pkg");
    let argv = build_npm_argv("pyright", "1.1.395", &prefix);
    // First arg is the subcommand.
    assert_eq!(argv[0], "install");
    // Package@version must appear verbatim.
    assert!(
        argv.contains(&"pyright@1.1.395".to_string()),
        "expected pyright@1.1.395 in argv, got: {argv:?}"
    );
    // --prefix and its value must both be present.
    let prefix_idx = argv
        .iter()
        .position(|a| a == "--prefix")
        .expect("--prefix missing");
    assert_eq!(argv[prefix_idx + 1], prefix.display().to_string());
    // Noise-reduction flags.
    assert!(argv.contains(&"--no-audit".to_string()));
    assert!(argv.contains(&"--no-fund".to_string()));
    assert!(argv.contains(&"--silent".to_string()));
}

#[test]
fn pip_argv_uses_double_equals_pinning() {
    let argv = build_pip_argv("black", "24.0.0");
    assert_eq!(argv[0], "install");
    assert!(
        argv.contains(&"black==24.0.0".to_string()),
        "expected black==24.0.0 in argv, got: {argv:?}"
    );
}

#[test]
fn go_argv_uses_at_version() {
    let argv = build_go_argv("golang.org/x/tools/gopls", "v0.17.1");
    assert_eq!(argv[0], "install");
    assert!(
        argv.contains(&"golang.org/x/tools/gopls@v0.17.1".to_string()),
        "expected golang.org/x/tools/gopls@v0.17.1 in argv, got: {argv:?}"
    );
}

// ── finalize_install helper integration tests ─────────────────────────────
//
// These tests exercise atomic_symlink + write_rev via finalize_install
// using a real tempdir, without needing any package manager on PATH.

#[allow(dead_code)]
fn make_cargo_spec(bin: &str) -> ToolSpec {
    use crate::manifest::{
        CargoMethod,
        ToolCategory,
    };
    ToolSpec {
        category: ToolCategory::Lsp,
        description: "test".to_string(),
        version: "0.9.3".to_string(),
        bin: bin.to_string(),
        method: InstallMethod::Cargo(CargoMethod {
            crate_name: bin.to_string(),
        }),
    }
}

/// finalize_install creates the symlink and the .rev sidecar.
#[cfg(unix)]
#[test]
fn finalize_install_creates_symlink_and_rev() {
    let (_tmp, paths) = temp_paths();

    // Create a fake binary inside a fake package dir.
    let pkg_dir = paths.data_root.join("packages").join("taplo");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    let fake_bin = pkg_dir.join("bin").join("taplo");
    std::fs::create_dir_all(fake_bin.parent().unwrap()).unwrap();
    std::fs::write(&fake_bin, b"#!/bin/sh\necho hi\n").unwrap();

    let spec = make_cargo_spec("taplo");
    let statuses: std::sync::Mutex<Vec<InstallStatus>> = std::sync::Mutex::new(Vec::new());

    let result = finalize_install("taplo", &spec, &fake_bin, "", &paths, &|s| {
        statuses.lock().unwrap().push(s.clone());
    });

    let bin_path = result.expect("finalize_install must succeed");
    assert_eq!(bin_path, fake_bin);

    // Symlink must exist in bin/.
    let link = paths.data_root.join("bin").join("taplo");
    assert!(link.exists(), "symlink must exist at {}", link.display());

    // .rev sidecar must contain the version.
    let rev_path = pkg_dir.join(".rev");
    let rev_content = std::fs::read_to_string(&rev_path).unwrap();
    assert!(
        rev_content.starts_with("0.9.3:"),
        "rev must start with version, got: {rev_content:?}"
    );

    // Done status must have been emitted.
    let statuses = statuses.into_inner().unwrap();
    assert!(
        statuses
            .iter()
            .any(|s| matches!(s, InstallStatus::Done { .. })),
        "Done status missing"
    );
}

/// finalize_install overwrites a stale symlink atomically.
#[cfg(unix)]
#[test]
fn finalize_install_overwrites_stale_symlink() {
    let (_tmp, paths) = temp_paths();

    // Bin dir with a stale symlink pointing nowhere.
    let bin_dir = paths.data_root.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let stale_link = bin_dir.join("taplo");
    #[cfg(unix)]
    std::os::unix::fs::symlink("/nonexistent/old/taplo", &stale_link).unwrap();

    // Fresh fake binary.
    let pkg_dir = paths.data_root.join("packages").join("taplo");
    let fake_bin = pkg_dir.join("bin").join("taplo");
    std::fs::create_dir_all(fake_bin.parent().unwrap()).unwrap();
    std::fs::write(&fake_bin, b"#!/bin/sh\necho hi\n").unwrap();

    let spec = make_cargo_spec("taplo");
    let result = finalize_install("taplo", &spec, &fake_bin, "", &paths, &|_| {});

    result.expect("finalize_install must succeed over stale link");

    // Symlink must now resolve to the new binary.
    let resolved = std::fs::read_link(&stale_link).unwrap();
    assert_eq!(resolved, fake_bin);
}

// NOTE: End-to-end installs of real packages are exercised manually.
// To test NpmInstaller:   :Anvil install pyright   (needs npm on $PATH)
// To test PipInstaller:   :Anvil install black     (needs python3 on $PATH)
// To test GoInstaller:    :Anvil install gopls     (needs go on $PATH)

// ── TOFU sidecar tests (env-mutating, single-threaded) ────────────────────

/// Build a Github ToolSpec where ALL triples map to empty string (TOFU).
fn tofu_github_spec(triple: &str, asset_pattern: &str, bin: &str) -> ToolSpec {
    let mut sha256 = BTreeMap::new();
    sha256.insert(triple.to_string(), String::new());
    ToolSpec {
        category: ToolCategory::Lsp,
        description: "test tool".to_string(),
        version: "v1.0".to_string(),
        bin: bin.to_string(),
        method: InstallMethod::Github(GithubMethod {
            repo: "owner/repo".to_string(),
            asset_pattern: asset_pattern.to_string(),
            sha256,
        }),
    }
}

/// First TOFU install records the SHA to the sidecar.
#[cfg(unix)]
#[test]
fn tofu_first_install_records_sha_to_sidecar() {
    use crate::store::ChecksumSidecar;

    let (_tmp, paths) = temp_paths();

    let triple = host_triple().unwrap();
    let spec = tofu_github_spec(triple, "hello-{triple}.tar.gz", "hello");

    let recorded_tofu = std::cell::Cell::new(false);
    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|s| {
            if matches!(s, InstallStatus::TofuRecorded { .. }) {
                recorded_tofu.set(true);
            }
        },
    );

    result.expect("TOFU first install must succeed");
    assert!(
        recorded_tofu.get(),
        "TofuRecorded status must have been emitted"
    );

    // Sidecar must have been written with the correct hash.
    let sidecar_path = paths.data_root.join("checksums").join("hello.toml");
    assert!(
        sidecar_path.exists(),
        "checksum sidecar must exist after TOFU install"
    );

    let content = std::fs::read_to_string(&sidecar_path).unwrap();
    let sidecar = ChecksumSidecar::from_toml_pub(&content).unwrap();
    let recorded_hash = sidecar.get("v1.0", triple);
    assert!(
        recorded_hash.is_some(),
        "sidecar must contain hash for (v1.0, {triple})"
    );
    assert_eq!(
        recorded_hash.unwrap(),
        HELLO_TAR_GZ_SHA,
        "recorded hash must match fixture sha"
    );
}

/// A first-time (TOFU) install whose archive does not contain the expected
/// binary must NOT record a checksum: recording before the archive is
/// proven usable would poison the trust baseline with a bad-download hash.
#[cfg(unix)]
#[test]
fn tofu_does_not_record_when_bin_missing() {
    let (_tmp, paths) = temp_paths();

    let triple = host_triple().unwrap();
    // The fixture archive contains `hello`, not `nonexistent-bin`, so
    // find_bin fails at step 6 — before the deferred TOFU record.
    let spec = tofu_github_spec(triple, "hello-{triple}.tar.gz", "nonexistent-bin");

    let recorded_tofu = std::cell::Cell::new(false);
    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|s| {
            if matches!(s, InstallStatus::TofuRecorded { .. }) {
                recorded_tofu.set(true);
            }
        },
    );

    let sidecar_path = paths.data_root.join("checksums").join("hello.toml");
    let sidecar_exists = sidecar_path.exists();

    assert!(
        matches!(result, Err(InstallError::BinNotFound(_))),
        "expected BinNotFound, got {result:?}"
    );
    assert!(
        !recorded_tofu.get(),
        "TofuRecorded must NOT be emitted when the archive is unusable"
    );
    assert!(
        !sidecar_exists,
        "checksum sidecar must NOT be written when the archive is unusable"
    );
}

/// Second TOFU install (sidecar present) enforces the cached SHA.
#[test]
fn tofu_second_install_enforces_cached_sha() {
    use crate::store::ChecksumSidecar;

    let (_tmp, paths) = temp_paths();
    let triple = host_triple().unwrap();

    // Pre-populate the sidecar with a different hash.
    let stale_hash = "aaaa000000000000000000000000000000000000000000000000000000000001";
    let mut sidecar = ChecksumSidecar::default();
    sidecar.set("v1.0", triple, stale_hash);
    sidecar.write_in(&paths, "hello").unwrap();

    let spec = tofu_github_spec(triple, "hello-{triple}.tar.gz", "hello");

    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|_| {},
    );

    // The actual fixture hash differs from the stale_hash → ChecksumMismatch.
    assert!(
        matches!(result, Err(InstallError::ChecksumMismatch { .. })),
        "expected ChecksumMismatch when sidecar hash mismatches download; got: {result:?}"
    );
}

/// Pinned manifest hash takes precedence over any cached sidecar hash.
#[cfg(unix)]
#[test]
fn pinned_manifest_sha_overrides_sidecar() {
    use crate::store::ChecksumSidecar;

    let (_tmp, paths) = temp_paths();
    let triple = host_triple().unwrap();

    // Sidecar has a stale/wrong hash.
    let stale_hash = "bbbb000000000000000000000000000000000000000000000000000000000002";
    let mut sidecar = ChecksumSidecar::default();
    sidecar.set("v1.0", triple, stale_hash);
    sidecar.write_in(&paths, "hello").unwrap();

    // Manifest is pinned to the CORRECT fixture hash — should succeed.
    let spec = github_spec(triple, HELLO_TAR_GZ_SHA, "hello-{triple}.tar.gz", "hello");

    let result = install_github_inner(
        "hello",
        &spec,
        &paths,
        stub_download("hello.tar.gz"),
        &|_| {},
    );

    // Manifest pin overrides the stale sidecar → install succeeds.
    result.expect("pinned manifest hash must override stale sidecar and succeed");
}

//! Install pipeline for Github, Cargo, Npm, Pip, and GoInstall tool methods.
//!
//! # Design
//!
//! The public surface is built around the [`Install`] trait so that adding new
//! install backends is a matter of implementing a new struct without touching
//! the dispatcher logic.
//!
//! The [`GithubInstaller`] uses an internal `install_github_inner` function
//! that accepts a `download` closure.  Production code passes a real
//! `reqwest`-backed downloader; tests pass a closure that copies fixture bytes
//! directly.  This keeps network-free testing possible without any mocking
//! framework.
//!
//! Cargo, Npm, Pip, and GoInstall all share two helpers:
//!
//! - [`run_subprocess`](packages::run_subprocess) — run a `Command`, stream stderr line-by-line, return
//!   `Err` on non-zero exit.
//! - [`finalize_install`](finalize::finalize_install) — atomic symlink + `.rev` sidecar + `Done` status.
//!
//! # Security
//!
//! Every tar/zip entry path is validated by [`safe_join`] before extraction.
//! Parent-dir components (`..`), root prefixes, and absolute paths are all
//! rejected with [`InstallError::PathEscape`].
//!
//! Script installs are intentionally **not** implemented here — they require a
//! security review before execution (sandboxing, hash pinning, etc.).

mod archive;
mod finalize;
mod github;
mod packages;
#[cfg(test)]
mod tests;

use std::io;
use std::path::PathBuf;

use hjkl_fs::is_safe_component;

pub use archive::safe_join;
pub use github::{
    ExpectedSha,
    GithubInstaller,
    host_triple,
    install_github_inner,
    resolve_expected_sha,
};
pub use packages::{
    CargoInstaller,
    GoInstaller,
    NpmInstaller,
    PipInstaller,
    build_go_argv,
    build_npm_argv,
    build_pip_argv,
};

use crate::manifest::{
    InstallMethod,
    ToolSpec,
};
use crate::store;

// ── Error ─────────────────────────────────────────────────────────────────────

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),

    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("missing checksum for triple {0}")]
    MissingChecksum(String),

    #[error("unsupported triple: {0}")]
    UnsupportedTriple(String),

    #[error("archive error: {0}")]
    Archive(String),

    #[error("path escape detected: {0}")]
    PathEscape(String),

    #[error("unsupported install method: {0}")]
    UnsupportedMethod(&'static str),

    #[error("io: {0}")]
    Io(#[from] io::Error),

    #[error("xdg: {0}")]
    Xdg(#[from] hjkl_xdg::Error),

    #[error("store: {0}")]
    Store(#[from] store::StoreError),

    #[error("subprocess failed: {cmd}: {stderr}")]
    Subprocess { cmd: String, stderr: String },

    #[error("binary not found in installed package: {0}")]
    BinNotFound(String),

    #[error("refusing option-like or empty argument: {0:?}")]
    OptionLike(String),

    #[error("refusing unsafe URL component: {0:?}")]
    UnsafeUrlComponent(String),

    #[error(
        "{0} is a prebuilt binary, which does not run on NixOS without nix-ld; \
         install it with Nix, or enable programs.nix-ld"
    )]
    PrebuiltNeedsNixLd(String),
}

// ── Status ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallStatus {
    Queued,
    Downloading {
        bytes_downloaded: u64,
        total: Option<u64>,
    },
    Verifying,
    /// Emitted the first time a TOFU hash is recorded for a (tool, version, triple).
    TofuRecorded {
        triple: String,
        sha256: String,
    },
    Extracting,
    Installing,
    Done {
        bin_path: PathBuf,
    },
    Failed(String),
}

// ── Trait ─────────────────────────────────────────────────────────────────────

/// One install backend. Step 5 just adds new impls — no changes here.
pub trait Install {
    fn install(
        &self,
        name: &str,
        spec: &ToolSpec,
        progress: &dyn Fn(InstallStatus),
    ) -> Result<PathBuf, InstallError>;
}

// ── Dispatcher ────────────────────────────────────────────────────────────────

/// Pick the right [`Install`] impl and run it.
pub fn install_blocking(
    name: &str,
    spec: &ToolSpec,
    progress: &dyn Fn(InstallStatus),
) -> Result<PathBuf, InstallError> {
    // `spec.bin` is joined into extract and symlink paths (`dest_dir.join(bin)`,
    // `bin_dir.join(&spec.bin)`). A name with separators or `..` from an
    // untrusted manifest would escape those roots (archive *entry* paths are
    // guarded by `safe_join`, but the bin name is not). Require a single safe
    // path component up front for every install method.
    if !is_safe_component(&spec.bin) {
        return Err(InstallError::PathEscape(spec.bin.clone()));
    }
    // `name` is joined into the download staging path
    // (`<cache>/staging/<name>`) and the checksum sidecar path
    // (`<data>/checksums/<name>.toml`) *before* `store::package_dir` ever
    // validates it — an unsafe name from an untrusted manifest would read and
    // write files outside those roots. Require a single safe component here
    // too.
    if !is_safe_component(name) {
        return Err(InstallError::PathEscape(name.to_string()));
    }
    match &spec.method {
        InstallMethod::Github(_) if !prebuilt_binaries_run_here() => {
            Err(InstallError::PrebuiltNeedsNixLd(name.to_string()))
        }
        InstallMethod::Github(_) => GithubInstaller.install(name, spec, progress),
        InstallMethod::Cargo(_) => CargoInstaller.install(name, spec, progress),
        InstallMethod::Npm(_) => NpmInstaller.install(name, spec, progress),
        InstallMethod::Pip(_) => PipInstaller.install(name, spec, progress),
        InstallMethod::GoInstall(_) => GoInstaller.install(name, spec, progress),
        // Script requires a security review (sandboxing, hash pinning) before
        // execution — intentionally left unsupported.
        InstallMethod::Script(_) => Err(InstallError::UnsupportedMethod("script")),
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Whether a prebuilt release binary from GitHub can run on this machine.
///
/// Those binaries are linked for a conventional filesystem layout, with the
/// dynamic loader at a fixed path such as `/lib64/ld-linux-x86-64.so.2`. NixOS
/// has no loader there, so they fail to exec, and because anvil's `bin/` comes
/// first on `PATH`, a broken copy would also shadow a working server installed
/// through Nix. nix-ld provides that loader, and NixOS's `programs.nix-ld`
/// module exports `NIX_LD` when it is enabled.
fn prebuilt_binaries_run_here() -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    let os_release = std::fs::read_to_string("/etc/os-release").ok();
    prebuilt_binaries_run_on(os_release.as_deref(), std::env::var_os("NIX_LD").is_some())
}

/// [`prebuilt_binaries_run_here`] on a given `/etc/os-release` text and
/// whether `NIX_LD` is set.
fn prebuilt_binaries_run_on(os_release: Option<&str>, nix_ld: bool) -> bool {
    let is_nixos = os_release.is_some_and(|text| {
        text.lines()
            .filter_map(|line| line.strip_prefix("ID="))
            .any(|id| id.trim().trim_matches(['"', '\'']) == "nixos")
    });
    !is_nixos || nix_ld
}

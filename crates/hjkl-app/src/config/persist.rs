//! Write-back of runtime `:set` options to the user's config file.

use std::path::Path;

use hjkl_config::ConfigError;

/// Strip a `:set` token down to the option name it addresses, or `None` when
/// the token must not trigger a write-back.
///
/// `None` for the query form (`name?`), which reads rather than writes.
/// `formatoptions+=`/`-=` resolve to plain `formatoptions`, whose *result* the
/// caller then persists by reading the post-set value.
///
/// The negation and toggle prefixes are recognised here because they name the
/// same option: `:set nolist`, `:set invlist` and `:set list!` all have to
/// write `options.list`. Resolution tries the WHOLE token first, so an option
/// whose name merely starts with `no` or `inv` is not mistaken for a prefixed
/// form — `number` is the live example.
pub fn setting_name_from_token(token: &str) -> Option<&str> {
    if token.ends_with('?') {
        return None;
    }
    if let Some(i) = token.find("+=").or_else(|| token.find("-=")) {
        return Some(&token[..i]);
    }
    let token = token.strip_suffix('!').unwrap_or(token);
    let name = token.split_once('=').map_or(token, |(n, _)| n);
    if options_key_for_setting(name).is_some() {
        return Some(name);
    }
    name.strip_prefix("no")
        .filter(|rest| options_key_for_setting(rest).is_some())
        .or_else(|| {
            name.strip_prefix("inv")
                .filter(|rest| options_key_for_setting(rest).is_some())
        })
}

/// Map a `:set` option name (canonical **or** alias) to its key inside the
/// `[options]` table, or `None` when the option must not be persisted.
///
/// Derived from [`hjkl_engine::options_registry`], so the config surface and
/// the `:set` surface cannot disagree about what exists or what it is called.
/// `None` means one of:
///
/// - **non-persisted** (`!desc.persist`) — `filetype`,
///   `commentstring`, `readonly`, `modifiable`. Each describes one buffer, not
///   a preference; see [`OptionsConfig`](super::OptionsConfig).
/// - **host-owned** — `background`, `mouse`, `endofline`. Not engine settings;
///   the host applies them before `:set` reaches the engine, so they have no
///   registry entry.
///
/// `linebreak` is the one name that does not map to a key of its own: it is a
/// second spelling over the same tri-state as `wrap`, so both land on `"wrap"`.
pub fn options_key_for_setting(name: &str) -> Option<&'static str> {
    if name == "linebreak" || name == "lbr" {
        return Some("wrap");
    }
    let desc = hjkl_engine::options_registry::lookup(name)?;
    desc.persist.then_some(desc.name)
}

/// Write the live value of `set_name` into the `[options]` table of the config
/// file at `path`.
///
/// The value is read back off `settings` through the registry's own getter
/// rather than re-parsed from the `:set` token, so what lands in the file is
/// exactly what the editor ended up with — clamped, normalised, and with
/// `formatoptions+=` already folded in.
///
/// The TOML type follows [`OptKind`], so there is no per-option writer to keep
/// in step: booleans write booleans, `Int` writes an integer, `StrList` writes
/// an array, and everything else writes a string.
///
/// A name that is not persistable ([`options_key_for_setting`] returns `None`)
/// is a silent no-op: buffer-local options are session-scoped by design.
pub fn persist_option(
    path: &Path,
    set_name: &str,
    settings: &hjkl_engine::Settings,
) -> Result<(), ConfigError> {
    use hjkl_config::write_key_at;
    use hjkl_engine::options_registry::{
        OptKind,
        lookup,
    };
    use hjkl_engine::types::OptionValue;

    let Some(key) = options_key_for_setting(set_name) else {
        return Ok(());
    };
    let dotted = format!("options.{key}");

    // `wrap` is the one key whose config spelling is richer than its `:set`
    // one: `:set wrap` / `:set linebreak` are two booleans over a tri-state,
    // and the file stores the tri-state so a reader can tell char-break from
    // word-break.
    if key == "wrap" {
        let mode = match settings.wrap {
            hjkl_buffer::Wrap::None => "off",
            hjkl_buffer::Wrap::Char => "char",
            hjkl_buffer::Wrap::Word => "word",
        };
        return write_key_at(path, &dotted, mode);
    }

    // Look up by the CANONICAL name — `key` is `desc.name` by construction.
    let desc = lookup(key).ok_or_else(|| ConfigError::Invalid {
        path: path.to_path_buf(),
        message: format!("`{key}` is persistable but has no registry entry"),
    })?;

    match ((desc.get)(settings), desc.kind) {
        (OptionValue::Bool(b), _) => write_key_at(path, &dotted, b),
        (OptionValue::Int(n), _) => write_key_at(path, &dotted, n),
        (OptionValue::String(s), OptKind::StrList) => {
            let arr: toml_edit::Array = s.split(',').filter(|p| !p.is_empty()).collect();
            write_key_at(path, &dotted, arr)
        }
        (OptionValue::String(s), _) => write_key_at(path, &dotted, s),
    }
}

//! Which glyph set the UI draws with: the `--glyph-mode` flag, the
//! `HJKL_GLYPH_MODE` environment variable and the `glyph_mode` config key,
//! folded into one [`capr::GlyphMode`].

use capr::GlyphMode;

/// Environment variable that sets the glyph mode below the flag and above the
/// config key.
pub const ENV_VAR: &str = "HJKL_GLYPH_MODE";

/// The glyph mode to resolve, and a warning for each source that was set but
/// not a valid mode.
///
/// Precedence, highest first: `flag` (already validated by clap), `env`, then
/// `config`, then [`GlyphMode::Auto`]. A source that fails to parse is ignored
/// and the next one decides; it earns a warning in the returned list.
pub fn pick(flag: Option<GlyphMode>, env: Option<&str>, config: &str) -> (GlyphMode, Vec<String>) {
    let mut warnings = Vec::new();
    if let Some(mode) = flag {
        return (mode, warnings);
    }
    if let Some(raw) = env.filter(|raw| !raw.is_empty()) {
        match raw.parse() {
            Ok(mode) => return (mode, warnings),
            Err(e) => warnings.push(format!("hjkl: warning: {ENV_VAR}: {e}; ignoring it")),
        }
    }
    match config.parse() {
        Ok(mode) => (mode, warnings),
        Err(e) => {
            warnings.push(format!(
                "hjkl: warning: glyph_mode in config: {e}; ignoring it"
            ));
            (GlyphMode::Auto, warnings)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_beats_env_and_config() {
        let (mode, warnings) = pick(Some(GlyphMode::Ascii), Some("unicode"), "unicode");
        assert_eq!(mode, GlyphMode::Ascii);
        assert!(warnings.is_empty());
    }

    #[test]
    fn env_beats_config() {
        let (mode, warnings) = pick(None, Some("ascii"), "unicode");
        assert_eq!(mode, GlyphMode::Ascii);
        assert!(warnings.is_empty());
    }

    #[test]
    fn config_beats_auto() {
        let (mode, warnings) = pick(None, None, "ascii");
        assert_eq!(mode, GlyphMode::Ascii);
        assert!(warnings.is_empty());
        assert_eq!(pick(None, None, "auto").0, GlyphMode::Auto);
    }

    #[test]
    fn empty_env_is_unset() {
        let (mode, warnings) = pick(None, Some(""), "ascii");
        assert_eq!(mode, GlyphMode::Ascii);
        assert!(warnings.is_empty());
    }

    #[test]
    fn bad_env_falls_through_to_config_with_a_warning() {
        let (mode, warnings) = pick(None, Some("fancy"), "ascii");
        assert_eq!(mode, GlyphMode::Ascii);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(ENV_VAR), "{warnings:?}");
    }

    #[test]
    fn bad_config_falls_through_to_auto_with_a_warning() {
        let (mode, warnings) = pick(None, None, "fancy");
        assert_eq!(mode, GlyphMode::Auto);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("glyph_mode"), "{warnings:?}");
    }

    #[test]
    fn bad_env_and_bad_config_both_warn() {
        let (mode, warnings) = pick(None, Some("x"), "y");
        assert_eq!(mode, GlyphMode::Auto);
        assert_eq!(warnings.len(), 2);
    }
}

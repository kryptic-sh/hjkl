//! Author initials, deterministic colors, and conventional-commit styling.

use hjkl_engine::types::Color as EngineColor;

/// 2-char initials for an author name, lazygit-style. Wide unicode → that
/// single grapheme; single word → first 2 chars; multi-word → first char of
/// word[0] + first char of word[1]. Empty input returns two spaces.
pub(super) fn author_initials(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "  ".to_string();
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let take_first = |w: &str| w.chars().next().unwrap_or(' ').to_uppercase().to_string();
    if words.len() == 1 {
        let w = words[0];
        let mut chars = w.chars();
        let a = chars.next().unwrap_or(' ').to_uppercase().to_string();
        let b = chars
            .next()
            .map_or_else(|| " ".to_string(), |c| c.to_uppercase().to_string());
        return format!("{a}{b}");
    }
    format!("{}{}", take_first(words[0]), take_first(words[1]))
}

/// Deterministic color from author name. FNV-1a hash → HSL → RGB. Matches
/// lazygit's behavior: same name always picks the same color.
pub(super) fn author_color(name: &str) -> EngineColor {
    let h = fnv1a_64(name.as_bytes());
    let hue = ((h & 0xFFFF) as f32 / 65535.0) * 360.0;
    let sat = 0.6 + (((h >> 16) & 0xFFFF) as f32 / 65535.0) * 0.4;
    let lit = 0.45 + (((h >> 32) & 0xFFFF) as f32 / 65535.0) * 0.15;
    let (r, g, b) = hsl_to_rgb(hue, sat, lit);
    EngineColor(r, g, b)
}

// Named RGB constants used by branch/commit/status decoration. Inlined here
// so the crate stays host-agnostic (no ratatui dep).
pub(super) const YELLOW: EngineColor = EngineColor(255, 215, 0);
pub(super) const MAGENTA: EngineColor = EngineColor(255, 0, 255);
pub(super) const CYAN: EngineColor = EngineColor(0, 255, 255);
pub(super) const GREEN: EngineColor = EngineColor(0, 205, 0);

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_p = h / 60.0;
    let x = c * (1.0 - (h_p.rem_euclid(2.0) - 1.0).abs());
    let (r1, g1, b1) = match h_p as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to_u8 = |v: f32| ((v + m) * 255.0).clamp(0.0, 255.0) as u8;
    (to_u8(r1), to_u8(g1), to_u8(b1))
}

/// Detects a Conventional Commits prefix at `start` (char index) inside
/// `label`. Returns the char index just past the colon if matched.
/// Pattern: `<type>(<scope>)?!?:` where type is alphanumerics + `_`/`-`,
/// scope is anything except `)`/`(`.
pub(super) fn conv_commit_prefix_end(label: &str, start: usize) -> Option<usize> {
    let mut iter = label.chars().enumerate().skip_while(|&(i, _)| i < start);
    let mut ci = start;
    let mut saw_type = false;
    // Type chars
    for (i, c) in iter.by_ref() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            saw_type = true;
            ci = i + 1;
        } else {
            ci = i;
            break;
        }
    }
    if !saw_type {
        return None;
    }
    // Look at next char: '(' for scope, '!' for breaking, ':' for end.
    let rest: String = label.chars().skip(ci).collect();
    let mut chars = rest.chars();
    let mut consumed = 0usize;
    match chars.next()? {
        '(' => {
            consumed += 1;
            // Scope until ')'
            let mut closed = false;
            for c in chars.by_ref() {
                consumed += 1;
                if c == ')' {
                    closed = true;
                    break;
                }
                if c == '(' {
                    return None;
                }
            }
            if !closed {
                return None;
            }
            // Optional '!'
            if let Some('!') = chars.clone().next() {
                chars.next();
                consumed += 1;
            }
            if chars.next()? != ':' {
                return None;
            }
            consumed += 1;
        }
        '!' => {
            consumed += 1;
            if chars.next()? != ':' {
                return None;
            }
            consumed += 1;
        }
        ':' => {
            consumed += 1;
        }
        _ => return None,
    }
    Some(ci + consumed)
}

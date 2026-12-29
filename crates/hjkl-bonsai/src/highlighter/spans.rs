//! Highlight span representation and deterministic ordering.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

#[cfg(doc)]
use super::compile::CompiledArtifacts;
use crate::predicate::MetaValue;

/// A byte-range tagged with the tree-sitter capture name that applies to it,
/// plus any per-capture metadata written by directives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    /// Byte range in the source buffer.
    pub byte_range: Range<usize>,
    /// The capture name from the highlights.scm query, e.g. `"keyword.control"`.
    ///
    /// Stored as `Arc<str>` so the per-span clone in the highlight hot loop is
    /// a refcount bump instead of a fresh heap allocation. The names are
    /// interned once at query-compile time (see [`CompiledArtifacts`]).
    pub capture: Arc<str>,
    /// Per-capture metadata written by directives such as `#set!`.
    ///
    /// `None` when no directives produced metadata for this capture (the common
    /// case) — boxed so the empty span is a null pointer (8 bytes) rather than
    /// an inline 48-byte `HashMap`. INVARIANT: an empty map is always stored as
    /// `None`, never `Some(Box::new(HashMap::new()))`, so that two logically
    /// equal spans compare equal under the derived `PartialEq`.
    pub metadata: Option<Box<HashMap<String, MetaValue>>>,
}

impl HighlightSpan {
    /// The capture name as a `&str` slice.
    pub fn capture(&self) -> &str {
        &self.capture
    }

    /// Read-only access to per-capture metadata; `None` when absent.
    pub fn metadata(&self) -> Option<&HashMap<String, MetaValue>> {
        self.metadata.as_deref()
    }
}

/// Sort highlight spans by `(byte_range.start asc, capture-depth desc)`.
///
/// Two captures that cover the same byte range (e.g. tree-sitter-markdown
/// emits both `@markup.link` and `@markup.link.url` on a (link_destination)
/// node) must be ordered with the more-specific one FIRST in `flat_spans`.
/// `hjkl-buffer`'s `resolve_span_style` walks spans first-equal-wins on
/// equal-length matches — so first-emitted ⇒ first-encountered ⇒ kept.
/// Putting the deeper capture first makes `@markup.link.url` win over
/// `@markup.link` instead of the source-order accident.
pub(super) fn sort_by_start_then_depth(spans: &mut [HighlightSpan]) {
    spans.sort_by(|a, b| {
        a.byte_range.start.cmp(&b.byte_range.start).then_with(|| {
            // More-specific (more `.` segments) wins → comes first.
            let a_depth = a.capture.matches('.').count();
            let b_depth = b.capture.matches('.').count();
            b_depth.cmp(&a_depth)
        })
    });
}

#[cfg(test)]
mod tests {
    use super::super::tests::span;
    use super::*;

    /// Regression: tree-sitter-markdown emits both `@markup.link` and
    /// `@markup.link.url` on a (link_destination) node with identical byte
    /// ranges. `hjkl-buffer`'s span resolver picks the *first* encountered
    /// span on equal-length ties, so the deeper capture must come first in
    /// `flat_spans` to win. Before this sort, source-order in the .scm file
    /// decided the winner — and markdown's @markup.link pattern is declared
    /// first, so URLs rendered the same colour as the surrounding link
    /// (label colour), losing the dim-url distinction.
    #[test]
    fn sort_puts_deeper_capture_first_on_identical_range() {
        let mut spans = vec![span(10, 30, "markup.link"), span(10, 30, "markup.link.url")];
        sort_by_start_then_depth(&mut spans);
        assert_eq!(spans[0].capture(), "markup.link.url");
        assert_eq!(spans[1].capture(), "markup.link");
    }

    /// Reverse-order regression: even when the broader capture is pushed
    /// AFTER the deeper one, the sort still places the deeper one first.
    #[test]
    fn sort_is_order_independent_on_identical_range() {
        let mut spans = vec![span(10, 30, "markup.link.url"), span(10, 30, "markup.link")];
        sort_by_start_then_depth(&mut spans);
        assert_eq!(spans[0].capture(), "markup.link.url");
        assert_eq!(spans[1].capture(), "markup.link");
    }

    /// Three-deep tie: `@markup.heading.1` must beat `@markup.heading`
    /// must beat `@markup` for the same range.
    #[test]
    fn sort_prefers_deepest_capture() {
        let mut spans = vec![
            span(0, 5, "markup"),
            span(0, 5, "markup.heading.1"),
            span(0, 5, "markup.heading"),
        ];
        sort_by_start_then_depth(&mut spans);
        assert_eq!(spans[0].capture(), "markup.heading.1");
        assert_eq!(spans[1].capture(), "markup.heading");
        assert_eq!(spans[2].capture(), "markup");
    }

    /// Sort still orders by start byte first; depth is a tie-breaker.
    #[test]
    fn sort_preserves_start_order_across_depths() {
        let mut spans = vec![
            span(20, 30, "markup"), // later start, shallow
            span(10, 30, "markup.link"),
            span(10, 30, "markup.link.url"),
        ];
        sort_by_start_then_depth(&mut spans);
        assert_eq!(spans[0].byte_range.start, 10);
        assert_eq!(spans[0].capture(), "markup.link.url");
        assert_eq!(spans[1].byte_range.start, 10);
        assert_eq!(spans[1].capture(), "markup.link");
        assert_eq!(spans[2].byte_range.start, 20);
    }
}

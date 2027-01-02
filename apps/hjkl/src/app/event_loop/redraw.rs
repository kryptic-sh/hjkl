//! Whether the next frame has to be drawn.

use std::time::Duration;

use crate::app::App;

/// Inline-blame ghost idle gate, mirroring `render/window_view.rs::render_window`'s
/// `BLAME_IDLE_DELAY`: the ghost appears once the cursor has been still for
/// this long. The event loop keeps repainting within the window after each
/// cursor move so the ghost's first appearance isn't skipped by the
/// idle-draw gate (the renderer reads `blame_cursor_moved_at` directly).
const BLAME_IDLE_DELAY: Duration = Duration::from_millis(400);

impl App {
    /// `true` when the current frame changes on wall-clock even with no input
    /// — i.e. the event loop must keep repainting on idle polls, not just
    /// when `needs_draw` is set. The renderer has several such elements:
    ///
    /// * the app's own animations — the start screen, smooth scroll
    ///   (`scroll_anim`), and the indent flash;
    /// * the status-line spinner (`hjkl_editor_tui::spinner::frame` is
    ///   wall-clock based) while LSP requests or grammar loads are in flight;
    /// * holler toast dimming + expiry (`render_active` is fed `now`);
    /// * the picker's "scanning" spinner + `Spawn`-source requery debounce;
    /// * the inline-blame ghost — it appears once the cursor has been still
    ///   for [`BLAME_IDLE_DELAY`], so the 400 ms window after each cursor
    ///   move needs repaints to land on the crossing tick.
    ///
    /// When none of these is active the frame is fully input/state-driven and
    /// a purely idle poll skips the draw entirely — that is the perf win.
    fn frame_is_time_animated(&self) -> bool {
        self.start_screen.is_some()
            || self.scroll_anim.is_some()
            || self.indent_flash.is_some()
            || self.picker.is_some()
            || !self.lsp_pending.is_empty()
            || !self.directory.in_flight_names().is_empty()
            || self
                .bus
                .active(std::time::SystemTime::now())
                .next()
                .is_some()
            || self.blame_cursor_moved_at.elapsed() < BLAME_IDLE_DELAY
    }

    /// Whether this loop iteration must repaint: an explicit redraw request
    /// (input event, async poll output, resize, timeout-triggered UI), or a
    /// wall-clock-driven element (see [`Self::frame_is_time_animated`]).
    pub(crate) fn frame_needs_redraw(&self) -> bool {
        self.needs_draw || self.frame_is_time_animated()
    }

    /// Cheap fingerprint of the render-visible LSP state that
    /// [`Self::drain_lsp_events`] can change: the pending-request map (status
    /// spinner + response handling), the live server set, active toasts,
    /// hover/completion popups, and every slot's diagnostic list. The
    /// diagnostic content is folded in (not just the count) so a same-count
    /// `publishDiagnostics` still flips the fingerprint. The event loop
    /// compares before/after the drain — the drain cannot be observed any
    /// other way without modifying `drain_lsp_events` itself.
    pub(super) fn lsp_render_fingerprint(&self) -> (usize, usize, usize, bool, bool, u64, usize) {
        let mut diag_hash = 0x517c_c1b7_2722_0a95u64; // FNV offset basis
        let mut diag_count = 0usize;
        for s in self.slots() {
            for d in &s.lsp_diags {
                diag_count += 1;
                diag_hash = (diag_hash ^ (d.start_row as u64)).wrapping_mul(0x100_0000_01b3);
                diag_hash = (diag_hash ^ (d.start_col as u64)).wrapping_mul(0x100_0000_01b3);
                diag_hash = (diag_hash ^ (d.end_row as u64)).wrapping_mul(0x100_0000_01b3);
                diag_hash = (diag_hash ^ (d.end_col as u64)).wrapping_mul(0x100_0000_01b3);
                diag_hash = (diag_hash ^ d.severity as u64).wrapping_mul(0x100_0000_01b3);
                diag_hash = (diag_hash ^ d.message.len() as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
        (
            self.lsp_pending.len(),
            self.lsp_state.len(),
            self.bus.active(std::time::SystemTime::now()).count(),
            self.hover_popup.is_some(),
            self.completion.is_some(),
            diag_hash,
            diag_count,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_app() -> App {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("needs_draw.txt");
        std::fs::write(&path, "hello\nworld\n").unwrap();
        App::new(Some(path), false, None, None).unwrap()
    }

    /// A fresh `App` must repaint its first frame: the loop draws at the top
    /// of the first iteration before any event arrives, so `App::new` has to
    /// seed the flag.
    #[test]
    fn fresh_app_requests_a_first_frame() {
        let app = temp_app();
        assert!(app.needs_draw, "App::new must seed needs_draw");
        assert!(app.frame_needs_redraw(), "the first frame must be drawn");
    }

    /// The whole point of the gate: an input event requests a repaint, while
    /// a purely idle poll (no state change, no wall-clock animation) must
    /// NOT — that is where the draw cost is saved.
    #[test]
    fn input_event_requests_draw_but_pure_idle_poll_does_not() {
        let mut app = temp_app();
        // Settle every wall-clock-driven element so the frame is static: a
        // fresh app has no start screen (file arg), scroll/indent animation,
        // picker, toast, or in-flight request — but the blame idle window
        // starts at "now", so push it far into the past.
        app.blame_cursor_moved_at = std::time::Instant::now() - std::time::Duration::from_secs(5);
        app.needs_draw = false; // simulate the loop having drawn the first frame

        // Pure idle poll: nothing changed, nothing animating → no repaint.
        assert!(
            !app.frame_is_time_animated(),
            "settled app has no time-animated element"
        );
        assert!(
            !app.frame_needs_redraw(),
            "a settled app must skip the idle redraw"
        );

        // An input event (the resize handler is the event-arm path that sets
        // the flag inside its own handler; key/mouse/paste set it in the
        // loop's event arm before dispatch) requests a repaint.
        app.handle_resize(100, 40);
        assert!(app.needs_draw, "an input event must set needs_draw");
        assert!(
            app.frame_needs_redraw(),
            "an input event must request a repaint"
        );
    }

    /// The draw arm clears the flag, so the NEXT idle poll is draw-free
    /// again — the flag must not latch.
    #[test]
    fn draw_clears_flag_and_next_idle_poll_stays_draw_free() {
        let mut app = temp_app();
        app.blame_cursor_moved_at = std::time::Instant::now() - std::time::Duration::from_secs(5);
        // The loop's draw arm clears `needs_draw` right before drawing.
        app.needs_draw = false;
        assert!(
            !app.frame_needs_redraw(),
            "after a draw, an idle poll must not redraw"
        );
    }
}

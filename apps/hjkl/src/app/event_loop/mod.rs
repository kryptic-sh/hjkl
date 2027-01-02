mod insert;
mod keys;
mod mouse_events;

use anyhow::Result;
use hjkl_engine::{
    CursorShape,
    Host,
};
use ratatui::Terminal;
use std::io::Stdout;
use std::time::Duration;
use ttyr::backend::TtyrBackend;
use ttyr::cursor::SetCursorStyle;
use ttyr::event::Event;
use ttyr::execute;
use ttyr::reader::Reader;

use super::{
    App,
    STATUS_LINE_HEIGHT,
    prompt_cursor_shape,
};
use crate::render;

pub use keys::{
    KeyOutcome,
    op_kind_to_operator,
};

/// How long the mouse must rest on a Code zone before the LSP hover RPC fires.
const HOVER_DELAY: Duration = Duration::from_millis(500);

/// Inline-blame ghost idle gate, mirroring `render/window_view.rs::render_window`'s
/// `BLAME_IDLE_DELAY`: the ghost appears once the cursor has been still for
/// this long. The event loop keeps repainting within the window after each
/// cursor move so the ghost's first appearance isn't skipped by the
/// idle-draw gate (the renderer reads `blame_cursor_moved_at` directly).
const BLAME_IDLE_DELAY: Duration = Duration::from_millis(400);

impl App {
    /// Handle a terminal `Event::Resize(w, h)` — update the active editor's
    /// viewport dims and request a syntax recompute.
    ///
    /// Both `run()`'s primary read arm and the same-tick drain-loop mirror
    /// previously updated the viewport dims inline but never set
    /// `pending_recompute`, so growing the terminal exposed new rows with no
    /// syntax spans until the next keypress forced a recompute for an
    /// unrelated reason. Factored into one method (mirroring the
    /// `dispatch_fallthrough_key` fix) so both call sites share the fix and a
    /// unit test can drive it directly without a real terminal.
    pub(crate) fn handle_resize(&mut self, w: u16, h: u16) {
        let vp = self.active_editor_mut().host_mut().viewport_mut();
        vp.width = w;
        vp.height = h.saturating_sub(STATUS_LINE_HEIGHT);
        self.pending_recompute = true;
        // Resize always repaints — even when called outside the event arm
        // (both `run()` read arms set `needs_draw` too, but self-contained
        // here so the draw-on-resize contract holds for any caller).
        self.needs_draw = true;
    }

    /// Poll in-flight grammar loads, git signs, format results, and anvil jobs.
    /// Called once per event loop tick before the poll wait.
    ///
    /// Returns `true` when any poll produced output that changed the frame
    /// (a grammar load installed, git/blame data arrived, a format result
    /// was applied, an anvil job surfaced a toast, or fs-watch reloaded a
    /// buffer). The caller sets `needs_draw` from this — the polls run
    /// AFTER `terminal.draw`, so without the flag the updated frame would
    /// only appear on the next input event.
    pub(crate) fn drain_async_polls(&mut self) -> bool {
        let mut changed = false;

        // Poll any in-flight async grammar loads each tick so a freshly
        // compiled grammar installs without needing a keypress.
        if self.poll_grammar_loads() {
            self.recompute_and_install();
            changed = true;
        }

        // Install any git diff-sign / blame results that arrived from workers.
        // When either poll returns true (new data arrived), set pending_recompute
        // so the top-of-loop flush redraws the updated column/signs on the next
        // iteration — without this the blame column stays blank until the next
        // keypress because drain_async_polls runs AFTER terminal.draw.
        if self.poll_git_signs() | self.poll_blame() {
            self.pending_recompute = true;
            changed = true;
        }

        // Install any completed async format results (#118).
        changed |= self.poll_format_results();

        // Poll any in-flight anvil install jobs and surface status toasts.
        changed |= self.poll_anvil_jobs();

        // Event-driven autoreload (#242): reconcile any external file changes
        // the fs-watch surfaced. Like the git/blame polls above, this runs AFTER
        // terminal.draw, so request a repaint when a buffer was reloaded.
        if self.drain_fs_watch_events() {
            self.pending_recompute = true;
            changed = true;
        }

        changed
    }

    /// Compute how long to wait for the next event.
    ///
    /// Normally 120 ms (splash animation cadence), but shortened to the soonest
    /// of (a) which-key popup deadline while a chord is pending, (b) chord-timeout
    /// deadline (Ambiguous → timeout_resolve), (c) active indent-flash so each
    /// 75 ms phase paints.
    pub(crate) fn compute_poll_timeout(&self) -> Duration {
        let base = Duration::from_millis(120);
        let now = std::time::Instant::now();
        let mut t = base;
        if let Some(prefix_at) = self.pending_prefix_at {
            if self.which_key_enabled
                && !self.which_key_active
                && !self.active_which_key_prefix().is_empty()
            {
                let deadline = prefix_at + self.which_key_delay;
                t = t.min(deadline.saturating_duration_since(now));
            }
            if !self.which_key_active && !self.app_keymap.pending(hjkl_vim::Mode::Normal).is_empty()
            {
                let deadline = prefix_at + self.app_keymap.timeout_duration();
                t = t.min(deadline.saturating_duration_since(now));
            }
        }
        if self.indent_flash.is_some() {
            t = t.min(Duration::from_millis(30));
        }
        // Wake at `updatetime` after the last keystroke so the idle swap-write
        // fires promptly. Gated on swap_pending (gen changed since last swap),
        // NOT bare `dirty` — otherwise the deadline stays in the past after the
        // swap is written and the poll timeout collapses to 0 (busy loop).
        // `any_swap_pending` (not just the focused slot) so a dirty buffer
        // left in the background still wakes the sweep promptly (fix 3).
        if self.any_swap_pending() {
            let ut_ms = self.active_editor().settings().updatetime;
            let deadline = self.last_input_at + Duration::from_millis(ut_ms as u64);
            t = t.min(deadline.saturating_duration_since(now));
        }
        if self.scroll_anim.is_some() {
            t = t.min(std::time::Duration::from_millis(16));
        }
        // While the start screen is up, wake for its animation (it redraws
        // every frame) and land exactly on its expiry rather than up to one
        // base tick late.
        if let Some(remaining) = self.start_screen_remaining() {
            t = t.min(remaining).min(std::time::Duration::from_millis(33));
        }
        t
    }

    /// Idle swap-write sweep (issue #185, audit-r2 fix 3).
    ///
    /// Once `updatetime` ms have elapsed since the last keystroke, write the
    /// swap for EVERY slot with a pending swap write — not just the focused
    /// one. Previously only the focused slot's swap was refreshed on idle,
    /// and nothing flushed a defocused slot's swap on buffer switch either,
    /// so a dirty background buffer had no crash protection at all.
    ///
    /// The deadline is a single global one (based on `last_input_at` and the
    /// active editor's `updatetime`) rather than per-slot, matching the
    /// pre-existing pacing: a sweep only runs at most once per `updatetime`
    /// window, and `slot_swap_pending` (a cheap `dirty_gen` comparison) skips
    /// every already-current slot, so the sweep stays cheap even with many
    /// open buffers.
    pub(crate) fn tick_idle_swap_write(&mut self, now: std::time::Instant) {
        if !self.any_swap_pending() {
            return;
        }
        let ut_ms = self.active_editor().settings().updatetime;
        let deadline = self.last_input_at + Duration::from_millis(ut_ms as u64);
        if now < deadline {
            return;
        }
        for idx in 0..self.slots.len() {
            if self.slot_swap_pending(idx) {
                self.write_swap_for_slot(idx);
            }
        }
    }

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
    fn lsp_render_fingerprint(&self) -> (usize, usize, usize, bool, bool, u64, usize) {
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

    /// Main event loop. Draws every frame, routes key events through
    /// the vim FSM, handles resize, exits on Ctrl-C.
    ///
    /// WARN: This loop batches expensive sync work (tree-sitter reparse,
    /// span query, git signs) via `self.pending_recompute = true` flushed
    /// at the top of each iteration right before `terminal.draw`. The
    /// invariants are load-bearing — break them and per-keystroke CPU
    /// regresses by multiple TS parses per key on huge files:
    ///
    /// 1. Keystroke arms (insert + normal) MUST set `pending_recompute = true`
    ///    and never call `recompute_and_install()` inline.
    /// 2. `KeyOutcome::Continue` MUST NOT `continue` to the top of the loop —
    ///    it must fall through to the drain block below so queued events
    ///    fold into the same flush. Use the `consumed_inline` flag pattern.
    /// 3. `render::frame` MUST NOT call `recompute_and_install()` — the
    ///    flush above already handled it. `App::new` seeds
    ///    `pending_recompute = true` so the first frame still runs an
    ///    initial parse via this flush.
    /// 4. Order is fixed: lsp drain → viewport → cursor shape → FLUSH →
    ///    draw → async polls → poll(timeout) → read → handle + drain.
    pub fn run_event_loop(
        &mut self,
        terminal: &mut Terminal<TtyrBackend<Stdout>>,
        reader: &mut Reader,
    ) -> Result<()> {
        // Toast visibility as of the previous iteration. Toasts expire on a
        // wall clock while `frame_is_time_animated` only keeps repainting
        // while one is VISIBLE — the tick that flips Some→None must request
        // the draw that clears the expired toast from the screen.
        let mut last_toast_visible = false;
        loop {
            // ── Per-tick setup ────────────────────────────────────
            // NOTE: sync_viewport_to_editor() is NOT called here — it is
            // called only on focus change (switch_focus / close_focused_window
            // / move_window_to_new_tab).  Calling it before every keypress
            // clobbered sticky_col and broke j/k column preservation (#151).
            // Ensure every window has a view editor onto its slot's Buffer
            // (#151 Phase D). Splits create a window before its editor exists;
            // buffer switches change a window's slot. Idempotent — rebuilds a
            // window editor only on a real content change (Arc::ptr_eq).
            self.reconcile_window_editors();
            {
                let size = terminal.size()?;
                let vp = self.active_editor_mut().host_mut().viewport_mut();
                vp.width = size.width;
                vp.height = size.height.saturating_sub(STATUS_LINE_HEIGHT);
                // A terminal size change that never produced a `Resize` event
                // still changes the frame — repaint so the viewport catch-up
                // is visible. `last_frame_rect` is the dims of the last
                // actually-drawn frame; `None` (never drawn) forces the draw.
                if self
                    .last_frame_rect
                    .is_none_or(|r| r.width != size.width || r.height != size.height)
                {
                    self.needs_draw = true;
                }
            }
            // LSP async events can push toasts, update diagnostics/signs,
            // show hover/completion popups, or drop stale pending requests —
            // all render-visible. Fingerprint the LSP-driven state before and
            // after the drain (the drain itself can't be observed otherwise)
            // and repaint when it changed.
            if self.lsp.is_some() {
                let lsp_pre = self.lsp_render_fingerprint();
                self.drain_lsp_events();
                if self.lsp_render_fingerprint() != lsp_pre {
                    self.needs_draw = true;
                }
            } else {
                // No LSP manager — the drain is a guaranteed no-op.
                self.drain_lsp_events();
            }

            // ── Cursor shape ──────────────────────────────────────
            let current_shape = if let Some(ref f) = self.command_field {
                prompt_cursor_shape(f)
            } else if let Some(ref f) = self.search_field {
                prompt_cursor_shape(f)
            } else {
                self.active_editor().host().cursor_shape()
            };
            if current_shape != self.last_cursor_shape {
                match current_shape {
                    CursorShape::Block => {
                        let _ = execute!(terminal.backend_mut(), SetCursorStyle::SteadyBlock);
                    }
                    CursorShape::Bar => {
                        let _ = execute!(terminal.backend_mut(), SetCursorStyle::SteadyBar);
                    }
                    CursorShape::Underline => {
                        let _ = execute!(terminal.backend_mut(), SetCursorStyle::SteadyUnderScore);
                    }
                }
                self.last_cursor_shape = current_shape;
            }

            // Flush any deferred syntax recompute before drawing so the
            // frame sees the latest spans. Insert-mode arms `return
            // KeyOutcome::Continue` and skip the end-of-drain flush, so
            // without this the highlights would only catch up when the
            // user pressed a non-insert-arm key (e.g. ESC).
            if self.pending_recompute {
                self.pending_recompute = false;
                self.recompute_and_install();
                // New spans installed → the frame changed.
                self.needs_draw = true;
            }

            if self.scroll_anim_expired() {
                self.scroll_anim = None;
                // Animation ended: the next frame shows the settled position.
                self.needs_draw = true;
            }

            // ── Draw ──────────────────────────────────────────────
            // 120 ms bookkeeping runs on EVERY poll regardless of whether a
            // draw happens: the inline-blame idle debounce (source-agnostic,
            // so the blame ghost engages only after the cursor has settled
            // for `BLAME_IDLE_DELAY`) and the start-screen expiry (it must
            // retire on time even with no input at all). When the expiry
            // actually clears the splash, the transition frame must draw.
            self.note_blame_cursor_motion();
            let had_start_screen = self.start_screen.is_some();
            self.expire_start_screen();
            if had_start_screen && self.start_screen.is_none() {
                self.needs_draw = true;
            }
            // Same transition for toasts: while one is visible the repaints
            // are continuous (`frame_is_time_animated`), but the tick it
            // expires needs an explicit draw to clear it off the screen.
            let toast_visible = self
                .bus
                .active(std::time::SystemTime::now())
                .next()
                .is_some();
            if last_toast_visible && !toast_visible {
                self.needs_draw = true;
            }
            last_toast_visible = toast_visible;
            // Repaint only when something changed since the last frame, or a
            // wall-clock-driven element is animating (`frame_is_time_animated`).
            // Purely idle polls — no input, no async output, nothing animating
            // — skip the redraw entirely.
            if self.frame_needs_redraw() {
                self.needs_draw = false;
                // `:redraw!` sets force_clear_screen; clear before drawing so
                // stale terminal content is wiped. Cleared immediately so only
                // the next frame pays the cost.
                if self.force_clear_screen {
                    self.force_clear_screen = false;
                    terminal.clear()?;
                }
                let t_draw = std::time::Instant::now();
                terminal.draw(|frame| render::frame(frame, self))?;
                tracing::debug!(
                    target: "hjkl::profile",
                    draw_us = t_draw.elapsed().as_micros(),
                    "draw"
                );
            }

            // ── Async polls ───────────────────────────────────────
            // Runs after the draw; when a poll produced output, request a
            // repaint so the next iteration shows it (the polls used to set
            // `pending_recompute` and rely on the unconditional draw to pick
            // the new state up).
            if self.drain_async_polls() {
                self.needs_draw = true;
            }

            // ── Poll timeout ──────────────────────────────────────
            let poll_timeout = self.compute_poll_timeout();

            // ── Wait for event ────────────────────────────────────
            if !reader.poll(poll_timeout)? {
                let now = std::time::Instant::now();
                // Timeout-triggered UI changes (which-key popup, chord
                // resolution, hover popup show/expiry, indent-flash end) all
                // need a repaint — tracked here so a purely idle timeout
                // (nothing to show) stays draw-free.
                let mut repaint = false;
                if !self.which_key_active
                    && !self.active_which_key_prefix().is_empty()
                    && hjkl_which_key::should_show(
                        self.pending_prefix_at,
                        self.which_key_delay,
                        self.which_key_enabled,
                        now,
                    )
                {
                    self.which_key_active = true;
                    repaint = true;
                }
                // Chord timeout: resolves an ambiguous prefix (only while the
                // which-key popup is not visible — see `tick_chord_timeout`)
                // and repaints when a binding fired or keys were replayed.
                if self.tick_chord_timeout(now) {
                    repaint = true;
                }
                // ── Idle swap-write (issue #185, audit-r2 fix 3) ───────
                self.tick_idle_swap_write(now);
                // The hover timer can show a popup (blame-mode hover sets it
                // synchronously), and the expiry check below can clear one —
                // both change the frame.
                let had_hover = self.hover_popup.is_some();
                self.tick_hover_timer();
                if self
                    .hover_popup
                    .as_ref()
                    .is_some_and(|p| p.is_expired(std::time::Instant::now()))
                {
                    self.hover_popup = None;
                    self.hover_timer = None;
                }
                if self.hover_popup.is_some() != had_hover {
                    repaint = true;
                }
                // Indent flash: repaint while it animates (it is also part of
                // `frame_is_time_animated`), and repaint on the tick that
                // expires it so the flash's disappearance shows.
                if self.indent_flash.is_some() {
                    self.indent_flash_active();
                    if self.indent_flash.is_none() {
                        repaint = true;
                    }
                }
                if repaint {
                    self.needs_draw = true;
                }
                continue;
            }

            // ── Dispatch event ────────────────────────────────────
            // ANY terminal event may have changed render state — flag the
            // repaint before dispatching so a handler that mutates something
            // the renderer reads can never be missed (conservative default:
            // draw when in doubt).
            self.needs_draw = true;
            match reader.read()? {
                Event::Key(key) => {
                    // Record keystroke time for the idle swap-write timer (#185).
                    self.last_input_at = std::time::Instant::now();

                    // Inline-consumed keys still hit the drain loop below so
                    // a burst of them folds into one recompute + draw.
                    if let KeyOutcome::Break = self.handle_key_event(key) {
                        break;
                    }
                }
                Event::Mouse(me) => {
                    let _ = self.handle_mouse(me);
                }
                Event::Resize(w, h) => self.handle_resize(w, h),
                Event::FocusGained => {
                    self.checktime_all();
                }
                Event::Paste(text) => {
                    self.handle_paste(text);
                }
                _ => {}
            }

            // After every key tick (both consumed-inline and fall-through
            // paths), check whether the explorer buffer changed and apply any
            // pending filesystem ops. The dirty_gen guard and Normal-mode
            // check make this a no-op on most ticks.
            self.maybe_reconcile_explorer();

            // Drain any additional events currently ready (e.g. a burst
            // of mouse-wheel scrolls) before running the deferred sync
            // query. Each scroll handler set `pending_recompute = true`
            // instead of firing `recompute_and_install` synchronously,
            // so we collapse the whole burst into one sync query install.
            let t_drain = std::time::Instant::now();
            let mut drained = 0usize;
            while reader.poll(Duration::from_millis(0)).unwrap_or(false) {
                drained += 1;
                if let Ok(extra) = reader.read() {
                    match extra {
                        // Drain-loop mirror of the primary key arm above —
                        // routes through the same shared method so the two
                        // paths cannot drift out of sync again.
                        Event::Key(k) => {
                            if let KeyOutcome::Break = self.handle_key_event(k) {
                                self.exit_requested = true;
                                break;
                            }
                        }
                        Event::Mouse(me2) => {
                            let _ = self.handle_mouse(me2);
                        }
                        // Drain-loop mirror of the primary Resize arm above —
                        // shares `handle_resize` so both paths stay in sync.
                        Event::Resize(w, h) => self.handle_resize(w, h),
                        Event::FocusGained => {
                            self.checktime_all();
                        }
                        Event::Paste(text) => {
                            self.handle_paste(text);
                        }
                        _ => {}
                    }
                }
            }

            // Flush deferred recompute once after the drain loop ends.
            // Coalesces burst-scrolls (and rapid keystrokes within one
            // poll tick) into a single sync query + install.
            if drained > 0 {
                tracing::debug!(
                    target: "hjkl::profile",
                    drained,
                    drain_us = t_drain.elapsed().as_micros(),
                    "event drain"
                );
            }
            if self.pending_recompute {
                self.pending_recompute = false;
                self.recompute_and_install();
            }

            if self.exit_requested {
                break;
            }
        }
        // Graceful exit: remember every open buffer's last cursor position for
        // cross-session restore, in a single store write, BEFORE the
        // swap files are removed. Best-effort — never blocks the quit.
        self.persist_all_cursors();
        // Graceful exit: remove all swap files so clean sessions leave no stale
        // swap behind. Crashes / SIGKILL bypass this block and the swap survives
        // for recovery — which is exactly the distinction we want.
        self.cleanup_swaps_on_exit();
        Ok(())
    }

    /// Tick the Phase 5 hover timer.
    ///
    /// Called on every poll-timeout tick AND on every `MouseEventKind::Moved`
    /// event so the RPC fires promptly when the mouse has been stationary for
    /// [`HOVER_DELAY`]. If the timer is armed, the cell is in a Code zone, and
    /// the 500ms threshold has elapsed, sends the LSP hover RPC once.
    pub(crate) fn tick_hover_timer(&mut self) {
        // If a popup is already showing, nothing to do.
        if self.hover_popup.is_some() {
            return;
        }
        // Suppress hover firing while any overlay is on top of the editor —
        // a hover RPC for the doc cell BEHIND the overlay would show the
        // popup through the menu/picker/command field. Drop the timer too
        // so it doesn't fire the instant the overlay closes.
        if self.overlay_active() {
            self.hover_timer = None;
            return;
        }
        let (cell, should_fire) = match &self.hover_timer {
            Some(h) if !h.request_sent && h.started_at.elapsed() >= HOVER_DELAY => (h.cell, true),
            _ => return,
        };

        if !should_fire {
            return;
        }
        // In BLAME mode, hovering ANY row — including the virtual commit-header
        // border — shows the full commit message in the markdown popup. Resolve
        // the commit's doc row via the box-plan-aware helper (hit_test_zone
        // returns None on border rows, so it can't be used here).
        if self.active_editor().is_blame() {
            if let Some(doc_row) = crate::app::mouse::blame_hover_doc_row(self, cell.0, cell.1) {
                self.show_blame_commit_hover(doc_row, cell);
                if let Some(h) = self.hover_timer.as_mut() {
                    h.request_sent = true;
                }
            }
            return;
        }
        // Otherwise a code cell triggers an LSP hover.
        if let crate::app::mouse::Zone::Code {
            win_id,
            doc_row,
            doc_col,
        } = crate::app::mouse::hit_test_zone(self, cell.0, cell.1)
        {
            // Skip (and clear the timer) when the hovered window's buffer has
            // hover popups disabled — avoids spurious LSP requests over the
            // explorer or other special scratch buffers.
            let hover_disabled = self
                .windows
                .get(win_id)
                .and_then(|w| w.as_ref())
                .is_some_and(|w| !self.slots[w.slot].features.hover);
            if hover_disabled {
                self.hover_timer = None;
                return;
            }
            self.lsp_hover_at_doc(doc_row, doc_col);
            if let Some(h) = self.hover_timer.as_mut() {
                h.request_sent = true;
            }
        }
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

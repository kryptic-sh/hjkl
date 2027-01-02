//! Bringing settings, messages and state up to date after a change.

use super::{
    App,
    window,
};
use hjkl_engine::Options;

impl App {
    /// Build a fresh `Settings` seeded from `self.config.options` for a newly
    /// created empty buffer slot.
    pub(crate) fn settings_from_config(&self) -> hjkl_engine::Settings {
        let mut opts = Options::default();
        self.config.options.apply_to_options(&mut opts);
        let mut settings = hjkl_engine::Settings::default();
        settings.apply_options(&opts);
        self.config.options.apply_to_settings(&mut settings);
        settings
    }

    /// Propagate any settings changed on the focused window editor (compared
    /// against `before`) according to each option's [`OptScope`]:
    /// - [`OptScope::BufferLocal`] writes through to the focused slot's
    ///   template and every other live window showing that slot.
    /// - [`OptScope::Global`] writes through to every open slot, every live
    ///   window editor, and `self.config.options` in memory so newly opened
    ///   slots inherit the change.
    /// - [`OptScope::WindowLocal`] stays on the focused window editor only.
    pub(crate) fn sync_settings_from_active(&mut self, before: &hjkl_engine::Settings) {
        use hjkl_engine::options_registry::{
            OptScope,
            changed_options,
        };
        let changed = changed_options(before, self.active_editor().settings());
        if changed.is_empty() {
            return;
        }
        let focused_win = self.focused_window();
        let focused_slot = self.focused_slot_idx();
        let after = self.active_editor().settings().clone();
        for desc in changed {
            let val = (desc.get)(&after);
            match desc.scope {
                OptScope::WindowLocal => {}
                OptScope::BufferLocal => {
                    let _ = (desc.set)(self.slots[focused_slot].settings_mut(), val.clone());
                    for wid in self.windows_for_slot(focused_slot) {
                        if wid != focused_win
                            && let Some(ed) = self.window_editors.get_mut(&wid)
                        {
                            let _ = (desc.set)(ed.settings_mut(), val.clone());
                        }
                    }
                }
                OptScope::Global => {
                    for slot in &mut self.slots {
                        let _ = (desc.set)(slot.settings_mut(), val.clone());
                    }
                    for (&wid, ed) in &mut self.window_editors {
                        if wid != focused_win {
                            let _ = (desc.set)(ed.settings_mut(), val.clone());
                        }
                    }
                    match desc.name {
                        "ignorecase" => self.config.options.ignorecase = after.ignore_case,
                        "smartcase" => self.config.options.smartcase = after.smartcase,
                        "wrapscan" => self.config.options.wrapscan = after.wrapscan,
                        "hlsearch" => self.config.options.hlsearch = after.hlsearch,
                        "incsearch" => self.config.options.incsearch = after.incsearch,
                        "scroll_duration_ms" => {
                            self.config.options.scroll_duration_ms = after.scroll_duration_ms;
                        }
                        "foldlevelstart" => {
                            self.config.options.foldlevelstart = after.foldlevelstart;
                        }
                        "motion_sneak" => self.config.options.motion_sneak = after.motion_sneak,
                        "matchparen" => self.config.options.matchparen = after.matchparen,
                        "timeoutlen" => {
                            self.config.options.timeoutlen = after.timeout_len.as_millis() as u64;
                        }
                        "updatetime" => self.config.options.updatetime = after.updatetime,
                        "colorizer" => self.config.options.colorizer = after.colorizer,
                        "colorizer_filetypes" => self
                            .config
                            .options
                            .colorizer_filetypes
                            .clone_from(&after.colorizer_filetypes),
                        "tabline_icons" => self.config.options.tabline_icons = after.tabline_icons,
                        "modelines" => self.config.options.modelines = after.modelines,
                        _ => {
                            debug_assert!(
                                false,
                                "unhandled global option `{}` in sync_settings_from_active",
                                desc.name
                            );
                        }
                    }
                }
            }
        }
    }

    /// Show every message the engine queued via `Editor::push_error` since the
    /// last drain.
    ///
    /// Engine and discipline crates cannot reach `HollerBus` — `hjkl-vim` does
    /// not depend on `hjkl-holler`, and the `Host` trait's `emit_intent` hook
    /// carries `()` in every implementor — so they queue messages on their
    /// editor and this drains them from every window editor, so a message
    /// raised on any window's editor is shown exactly once.
    pub(crate) fn drain_engine_errors(&mut self) {
        let mut win_ids: Vec<window::WindowId> = self.window_editors.keys().copied().collect();
        win_ids.sort_unstable();
        for wid in win_ids {
            if let Some(ed) = self.window_editors.get_mut(&wid) {
                for message in ed.take_errors() {
                    self.bus.error(message);
                }
            }
        }
    }

    /// Compatibility wrapper around [`Self::settle`] — the one cleanup after
    /// an edit.
    pub(crate) fn sync_after_engine_mutation(&mut self) {
        self.settle();
    }

    /// Compatibility wrapper around [`Self::settle_deferred`], which defers
    /// the syntax recompute to the event loop's `pending_recompute` flush (one
    /// query per drawn frame).
    pub(crate) fn sync_after_engine_mutation_deferred(&mut self) {
        self.settle_deferred();
    }
}

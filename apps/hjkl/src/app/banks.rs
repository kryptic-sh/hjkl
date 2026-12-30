//! Adopting another [`App`]'s session-shared banks.
//!
//! `App` owns six session-wide banks: registers, global marks, last `:s`,
//! abbrevs, search, and the per-buffer changelist map. The TUI has one App, so
//! they are one session by construction; `--headless` builds one App per file
//! and calls [`App::share_banks_with`] so the next file sees the registers and
//! history of the previous one.

use super::App;
use super::window::WindowId;

impl App {
    /// Make this App and every live window editor share `other`'s session
    /// banks (registers, global marks, last `:s`, abbrevs, search, and the
    /// per-buffer changelist map).
    ///
    /// `--headless` runs one non-interactive `App` per file; adopting the
    /// previous file's banks keeps `hjkl --headless a b` as one editing
    /// session, as the TUI's single App is. Unlike `reconcile_window_editors`,
    /// this rewires the window editors already built, since their content
    /// still matches their slot and would otherwise keep the old `Arc`s.
    ///
    /// The first App's changelist map is retained across files: its entries
    /// win for a shared `buffer_id`, while any bank this App already created
    /// for an id the first App lacks is kept, and a window whose id is in
    /// neither map gets an entry here (through the same per-buffer lookup the
    /// rest of the App uses).
    pub(crate) fn share_banks_with(&mut self, other: &Self) {
        self.registers = other.registers.clone();
        self.global_marks = other.global_marks.clone();
        self.last_substitute = other.last_substitute.clone();
        self.abbrevs = other.abbrevs.clone();
        self.search = other.search.clone();
        for (buffer_id, bank) in &other.change_banks {
            self.change_banks.insert(*buffer_id, bank.clone());
        }
        // Re-seed `"%` for this App's own buffer, as `new_inner` does.
        let fname = self
            .active()
            .filename
            .as_deref()
            .map(|p| p.to_string_lossy().into_owned());
        self.registers.lock().unwrap().set_filename(fname);
        let windows: Vec<(WindowId, u64)> = self
            .windows
            .iter()
            .enumerate()
            .filter_map(|(wid, w)| {
                let slot = w.as_ref()?.slot;
                Some((wid, self.slots.get(slot)?.buffer_id))
            })
            .collect();
        for (wid, buffer_id) in windows {
            let bank = self.change_bank_for(buffer_id);
            if let Some(ed) = self.window_editors.get_mut(&wid) {
                ed.set_registers_arc(self.registers.clone());
                ed.set_global_marks_arc(self.global_marks.clone());
                ed.set_last_substitute_arc(self.last_substitute.clone());
                ed.set_abbrevs_arc(self.abbrevs.clone());
                ed.set_search_arc(self.search.clone());
                ed.set_change_bank_arc(bank);
            }
        }
    }
}

//! Crash recoveries waiting for an answer, one prompt at a time.

use super::{
    App,
    PendingRecovery,
};

impl App {
    /// Ask about `recovery` now, or after the ones already waiting. A buffer
    /// already waiting is asked about once, with the newer offer.
    pub(crate) fn offer_recovery(&mut self, recovery: PendingRecovery) {
        let waiting = self
            .pending_recovery
            .iter_mut()
            .chain(&mut self.recovery_queue)
            .find(|r| r.buffer_id == recovery.buffer_id);
        if let Some(waiting) = waiting {
            *waiting = recovery;
        } else if self.pending_recovery.is_none() {
            self.pending_recovery = Some(recovery);
        } else {
            self.recovery_queue.push_back(recovery);
        }
    }

    /// Give the buffer in slot `idx` a swap of its own, leaving the one it had
    /// for a later open of its file. The new one is a scratch swap, so the next
    /// start after a crash recovers it as an unnamed buffer.
    pub(crate) fn swap_aside(&mut self, idx: usize) {
        let buffer_id = self.slots[idx].buffer_id;
        let pid = std::process::id();
        match hjkl_app::swap::scratch_swap_path_in(&self.swap_root, pid, buffer_id) {
            Ok(path) => {
                self.slots[idx].swap_path = Some(path);
                self.slots[idx].last_swap_dirty_gen = None;
                self.write_swap_for_slot(idx);
            }
            Err(e) => {
                // No swap is better than writing over the declined one.
                self.slots[idx].swap_path = None;
                self.bus.warn(format!("no swap file for this buffer: {e}"));
            }
        }
    }

    /// Whether the swap of buffer `buffer_id` still holds an unanswered
    /// recovery, which nothing may overwrite or delete.
    pub(crate) fn has_pending_recovery(&self, buffer_id: u64) -> bool {
        self.pending_recovery
            .iter()
            .chain(&self.recovery_queue)
            .any(|r| r.buffer_id == buffer_id)
    }

    /// Drop the answered prompt and show the buffer of the next one.
    pub(crate) fn next_recovery(&mut self) {
        self.pending_recovery = None;
        while let Some(recovery) = self.recovery_queue.pop_front() {
            if let Some(idx) = self.slot_of(recovery.buffer_id) {
                self.switch_to(idx);
                self.pending_recovery = Some(recovery);
                return;
            }
        }
    }
}

//! The outcome of one command: the messages it pushed to the bus, its error
//! and whether it asked the app to exit.
//!
//! The bus history is left untouched — toasts and the prompt log still read it
//! — so the outcome only reports what the command added. The history is a ring
//! capped at `hjkl_holler::DEFAULT_HISTORY_CAP`, so a command that pushes more
//! messages than the cap loses its earliest ones from the outcome.

use hjkl_holler::{
    HollerBus,
    Severity,
};

/// A notification pushed while a command ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Bus severity of the notification.
    pub severity: Severity,
    /// Notification body text.
    pub text: String,
}

/// What one command produced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Bus messages pushed while the command ran, in push order.
    pub messages: Vec<Message>,
    /// Message of the last error-severity notification, if any.
    pub error: Option<String>,
    /// Whether this command asked the app to exit.
    pub exit: bool,
}

impl Outcome {
    /// Whether the command produced an error.
    #[cfg(test)]
    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }

    /// The command's error message, if it produced one.
    pub fn error_text(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Collect the messages and error a command pushed since `mark`, plus
    /// whether it requested exit.
    pub fn capture(bus: &HollerBus, mark: BusMark, exit: bool) -> Self {
        let mut messages: Vec<Message> = bus
            .history()
            .filter(|h| h.id >= mark.next_id)
            .map(|h| Message {
                severity: h.severity,
                text: h.body.clone(),
            })
            .collect();
        // A repeated identical message collapses into the tail entry instead
        // of taking a new id, so the bumped count is its only trace. The entry
        // may no longer be the tail by capture time (the command pushed more
        // after it), so find it by id and put its copy first: it precedes
        // every new id.
        if let Some((tail_id, tail_count)) = mark.tail
            && let Some(prev) = bus.history().find(|h| h.id == tail_id)
            && prev.count > tail_count
        {
            messages.insert(
                0,
                Message {
                    severity: prev.severity,
                    text: prev.body.clone(),
                },
            );
        }
        let error = messages
            .iter()
            .rev()
            .find(|m| m.severity == Severity::Error)
            .map(|m| m.text.clone());
        Self {
            messages,
            error,
            exit,
        }
    }
}

/// Where the bus stood before a command ran, so the outcome can pick out
/// only what the command added.
#[derive(Debug, Clone, Copy)]
pub struct BusMark {
    next_id: u64,
    /// The tail entry's id and duplicate count. A repeated identical message
    /// collapses into the tail instead of taking a new id, so the count is
    /// the only trace it left.
    tail: Option<(u64, u32)>,
}

impl BusMark {
    /// Snapshot the bus before a command runs.
    pub fn take(bus: &HollerBus) -> Self {
        Self {
            next_id: bus.next_id,
            tail: bus.history.back().map(|h| (h.id, h.count)),
        }
    }
}

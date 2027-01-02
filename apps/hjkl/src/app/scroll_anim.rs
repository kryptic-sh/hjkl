//! The render-only smooth-scroll animation.

use super::{
    App,
    window,
};

/// Active smooth-scroll animation (#195). Render-only: the window editor's
/// real viewport top is already at `target_top`; this interpolates the
/// RENDERED top from `start_top` over `duration`.
pub struct ScrollAnim {
    pub win_id: window::WindowId,
    pub start_top: usize,
    pub target_top: usize,
    pub started_at: std::time::Instant,
    pub duration: std::time::Duration,
}

impl App {
    /// Interpolated RENDER top for `win_id` if a scroll animation is mid-flight,
    /// else None (render uses the real viewport top). Ease-out cubic.
    pub(crate) fn scroll_anim_render_top(&self, win_id: window::WindowId) -> Option<usize> {
        let a = self.scroll_anim.as_ref()?;
        if a.win_id != win_id {
            return None;
        }
        let elapsed = a.started_at.elapsed();
        if elapsed >= a.duration {
            return None;
        }
        let p = (elapsed.as_secs_f32() / a.duration.as_secs_f32()).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - p).powi(3); // ease-out cubic
        let start = a.start_top as f32;
        let target = a.target_top as f32;
        Some((start + (target - start) * eased).round().max(0.0) as usize)
    }

    /// True once the active animation has run its full duration.
    pub(crate) fn scroll_anim_expired(&self) -> bool {
        self.scroll_anim
            .as_ref()
            .is_some_and(|a| a.started_at.elapsed() >= a.duration)
    }
}

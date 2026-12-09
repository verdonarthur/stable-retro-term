use std::collections::VecDeque;
use std::time::{Duration, Instant};

use winit::dpi::PhysicalSize;

use crate::tabs::TabId;

const BLINK: Duration = Duration::from_millis(500);
const EFFECT_FRAME: Duration = Duration::from_millis(33);
const RETRY: Duration = Duration::from_millis(50);
const HIDDEN_RESIZE_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Default)]
pub(crate) struct HiddenResizes {
    tabs: VecDeque<TabId>,
    next: Option<Instant>,
}

impl HiddenResizes {
    pub(crate) fn replace(&mut self, tabs: impl IntoIterator<Item = TabId>, now: Instant) {
        self.tabs.clear();
        self.tabs.extend(tabs);
        self.next = Some(now + HIDDEN_RESIZE_INTERVAL);
    }

    pub(crate) fn contains(&self, tab: TabId) -> bool {
        self.tabs.contains(&tab)
    }

    pub(crate) fn remove(&mut self, tab: TabId) {
        self.tabs.retain(|&id| id != tab);
    }

    pub(crate) fn take_due(&mut self, now: Instant) -> Option<TabId> {
        if self.deadline().is_some_and(|next| next <= now) {
            self.next = Some(now + HIDDEN_RESIZE_INTERVAL);
            return self.tabs.pop_front();
        }
        None
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.next.filter(|_| !self.tabs.is_empty())
    }
}

#[derive(Default)]
pub(crate) struct Scheduler {
    resize: Option<WindowGeometry>,
    dirty: bool,
    pending: Option<Redraw>,
    presentable: bool,
    surface_occluded: bool,
    effect_at: Option<Instant>,
    blink_at: Option<Instant>,
    retry_at: Option<Instant>,
    cursor_hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Redraw {
    Scene,
    Effect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WindowGeometry {
    pub(crate) size: PhysicalSize<u32>,
    pub(crate) scale: f64,
}

impl Scheduler {
    pub(crate) fn queue_resize(&mut self, geometry: WindowGeometry) {
        self.resize = Some(geometry);
        self.invalidate();
    }

    pub(crate) fn take_resize(&mut self) -> Option<WindowGeometry> {
        self.resize.take()
    }

    /// A zero-sized window or a blocked redraw still needs to apply the pending geometry.
    pub(crate) fn take_resize_before_wait(&mut self) -> Option<WindowGeometry> {
        let size = self.resize?.size;
        if size.width == 0
            || size.height == 0
            || !self.can_request_frame()
            || !self.can_begin_frame()
        {
            return self.take_resize();
        }
        None
    }

    pub(crate) fn invalidate(&mut self) {
        self.dirty = true;
    }

    pub(crate) fn set_presentable(&mut self, presentable: bool) {
        self.presentable = presentable;
        self.surface_occluded = false;
        self.retry_at = None;
        if presentable {
            self.invalidate();
        } else {
            self.pending = None;
            self.blink_at = None;
            self.effect_at = None;
            self.cursor_hidden = false;
        }
    }

    pub(crate) fn request_frame(&mut self, now: Instant) -> bool {
        if self.can_request_frame() {
            if self.blink_at.is_some_and(|deadline| deadline <= now) {
                self.cursor_hidden = !self.cursor_hidden;
                self.blink_at = Some(now + BLINK);
                self.invalidate();
            }
            let effect_due = self.effect_at.is_some_and(|deadline| deadline <= now);
            if effect_due {
                self.effect_at = None;
            }
            if self.retry_at.is_some_and(|deadline| deadline <= now) {
                self.retry_at = None;
            }
            if (self.dirty || effect_due) && self.pending.is_none() && self.retry_at.is_none() {
                self.pending = Some(if self.dirty {
                    Redraw::Scene
                } else {
                    Redraw::Effect
                });
                return true;
            }
        }
        false
    }

    pub(crate) fn can_request_frame(&self) -> bool {
        self.presentable && !self.surface_occluded
    }

    pub(crate) fn can_begin_frame(&self) -> bool {
        self.presentable && self.retry_at.is_none()
    }

    /// A system redraw also indicates that an occluded surface may be visible again.
    pub(crate) fn begin_frame(&mut self) -> Option<Redraw> {
        let pending = self.pending.take();
        if !self.can_begin_frame() {
            return None;
        }
        // Winit can coalesce a window-system redraw with a pending request.
        let redraw = if self.dirty || self.surface_occluded {
            Redraw::Scene
        } else {
            pending.unwrap_or(Redraw::Scene)
        };
        self.surface_occluded = false;
        self.dirty = false;
        Some(redraw)
    }

    pub(crate) fn cursor_visible(&mut self, now: Instant, blinking: bool) -> bool {
        if blinking {
            self.blink_at.get_or_insert(now + BLINK);
        } else {
            self.blink_at = None;
            self.cursor_hidden = false;
        }
        !self.cursor_hidden
    }

    pub(crate) fn schedule_effect(&mut self, now: Instant, enabled: bool) {
        self.effect_at = enabled.then_some(now + EFFECT_FRAME);
    }

    pub(crate) fn retry(&mut self, now: Instant) {
        self.invalidate();
        self.retry_at = Some(now + RETRY);
    }

    pub(crate) fn surface_occluded(&mut self) {
        self.surface_occluded = true;
        self.effect_at = None;
        self.blink_at = None;
        self.cursor_hidden = false;
        self.invalidate();
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.blink_at
            .into_iter()
            .chain(self.retry_at)
            .chain(self.effect_at)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_resizes_wait_and_process_one_tab_per_interval() {
        let now = Instant::now();
        let mut pending = HiddenResizes::default();
        pending.replace([TabId(1), TabId(2)], now);
        assert_eq!(pending.take_due(now), None);

        let late = now + Duration::from_secs(1);
        assert_eq!(pending.take_due(late), Some(TabId(1)));
        assert_eq!(pending.take_due(late), None);
        let next = late + HIDDEN_RESIZE_INTERVAL;
        assert_eq!(pending.deadline(), Some(next));
        assert_eq!(pending.take_due(next), Some(TabId(2)));
        assert_eq!(pending.deadline(), None);
    }

    #[test]
    fn latest_font_change_restarts_pending_work_and_resolved_tabs_leave_the_queue() {
        let now = Instant::now();
        let mut pending = HiddenResizes::default();
        pending.replace([TabId(1), TabId(2)], now);
        let next = now + HIDDEN_RESIZE_INTERVAL;
        assert_eq!(pending.take_due(next), Some(TabId(1)));
        pending.replace([TabId(1), TabId(2), TabId(3)], next);
        assert!(pending.contains(TabId(1)));
        pending.remove(TabId(1)); // Activated and laid out synchronously.
        pending.remove(TabId(2)); // Closed before its turn.
        assert!(!pending.contains(TabId(1)));
        assert_eq!(pending.take_due(next), None);
        assert_eq!(
            pending.take_due(next + HIDDEN_RESIZE_INTERVAL),
            Some(TabId(3))
        );
        assert_eq!(pending.deadline(), None);
    }

    #[test]
    fn coalesces_redraws_and_does_not_poll_nonblinking_idle() {
        let now = Instant::now();
        let mut scheduler = Scheduler::default();
        scheduler.set_presentable(true);
        assert!(scheduler.request_frame(now));
        scheduler.invalidate();
        assert!(!scheduler.request_frame(now));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
        scheduler.invalidate();
        assert!(scheduler.request_frame(now));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
        assert!(scheduler.cursor_visible(now, false));
        assert!(!scheduler.request_frame(now + Duration::from_secs(3)));
        assert_eq!(scheduler.deadline(), None);
    }

    #[test]
    fn resize_burst_keeps_only_the_latest_size_and_scale_until_redraw() {
        let now = Instant::now();
        let mut scheduler = Scheduler::default();
        scheduler.set_presentable(true);
        assert!(scheduler.begin_frame().is_some());
        scheduler.queue_resize(WindowGeometry {
            size: PhysicalSize::new(800, 500),
            scale: 1.0,
        });
        assert_eq!(scheduler.take_resize_before_wait(), None);
        assert!(scheduler.request_frame(now));

        scheduler.queue_resize(WindowGeometry {
            size: PhysicalSize::new(0, 500),
            scale: 1.0,
        });
        let latest = WindowGeometry {
            size: PhysicalSize::new(1000, 625),
            scale: 1.25,
        };
        scheduler.queue_resize(latest);
        assert_eq!(scheduler.take_resize_before_wait(), None);
        assert!(!scheduler.request_frame(now));
        assert_eq!(scheduler.take_resize(), Some(latest));
        assert!(scheduler.begin_frame().is_some());
        assert_eq!(scheduler.take_resize(), None);
        assert!(!scheduler.request_frame(now));
    }

    #[test]
    fn resize_is_applied_without_waiting_for_a_blocked_redraw() {
        let now = Instant::now();
        let mut scheduler = Scheduler::default();
        let zero = WindowGeometry {
            size: PhysicalSize::new(800, 0),
            scale: 1.0,
        };
        let drawable = WindowGeometry {
            size: PhysicalSize::new(800, 500),
            scale: 1.0,
        };
        scheduler.set_presentable(true);
        scheduler.queue_resize(zero);
        assert_eq!(scheduler.take_resize_before_wait(), Some(zero));
        scheduler.set_presentable(false);
        scheduler.queue_resize(drawable);
        assert_eq!(scheduler.take_resize_before_wait(), Some(drawable));
        scheduler.set_presentable(true);
        assert!(scheduler.request_frame(now));
        assert!(scheduler.begin_frame().is_some());

        scheduler.surface_occluded();
        scheduler.queue_resize(drawable);
        assert_eq!(scheduler.take_resize_before_wait(), Some(drawable));
        scheduler.set_presentable(true);
        assert!(scheduler.begin_frame().is_some());

        scheduler.retry(now);
        scheduler.queue_resize(drawable);
        assert_eq!(scheduler.take_resize_before_wait(), Some(drawable));
        scheduler.set_presentable(true);
        assert!(scheduler.request_frame(now));
    }

    #[test]
    fn blink_and_recovery_use_deadlines() {
        let now = Instant::now();
        let mut scheduler = Scheduler::default();
        scheduler.set_presentable(true);
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
        assert!(scheduler.cursor_visible(now, true));
        assert!(!scheduler.request_frame(now));
        assert_eq!(scheduler.deadline(), Some(now + BLINK));
        assert!(scheduler.request_frame(now + BLINK));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
        assert!(!scheduler.cursor_visible(now + BLINK, true));
        scheduler.retry(now + BLINK);
        assert!(!scheduler.request_frame(now + BLINK));
        assert!(scheduler.request_frame(now + BLINK + RETRY));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
    }

    #[test]
    fn reuses_only_an_effect_request_without_scene_changes() {
        let now = Instant::now();
        let mut scheduler = Scheduler::default();
        scheduler.set_presentable(true);
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));

        let first = now + EFFECT_FRAME;
        scheduler.schedule_effect(now, true);
        assert!(scheduler.request_frame(first));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Effect));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));

        scheduler.schedule_effect(first, true);
        assert!(scheduler.request_frame(first + EFFECT_FRAME));
        scheduler.invalidate();
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));

        scheduler.cursor_visible(now, true);
        scheduler.schedule_effect(now + BLINK - EFFECT_FRAME, true);
        assert!(scheduler.request_frame(now + BLINK));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
    }

    #[test]
    fn suspension_retains_the_need_to_redraw_without_timers() {
        let now = Instant::now();
        let mut scheduler = Scheduler::default();
        scheduler.set_presentable(true);
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
        scheduler.cursor_visible(now, true);
        scheduler.set_presentable(false);
        scheduler.invalidate();
        assert!(!scheduler.can_begin_frame());
        assert!(!scheduler.request_frame(now + BLINK));
        assert_eq!(scheduler.deadline(), None);
        scheduler.set_presentable(true);
        assert!(scheduler.request_frame(now));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
        scheduler.surface_occluded();
        assert!(!scheduler.can_request_frame());
        assert!(!scheduler.request_frame(now + BLINK));
        assert_eq!(scheduler.begin_frame(), Some(Redraw::Scene));
    }
}

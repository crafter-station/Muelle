//! Dragging a tray icon along the bar to reorder them. The icons change
//! places as the pointer passes them; the order is saved on release.

use windows::Win32::UI::{
    Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
    WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG},
};

use super::{Action, Gfx, MenuBar};
use crate::tray::{self, order};
use anyhow::Result;

pub(super) struct TrayDrag {
    marker: Marker,
    from_x: f32,
    /// The order to go back to if the drag is cancelled; `None` until the
    /// pointer has moved far enough to be a drag and not a click.
    before: Option<Vec<u64>>,
}

/// The edge of the dragged icon facing the direction of the last move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Marker {
    id: u64,
    after: bool,
}

impl Marker {
    pub(super) fn center(self, action: Action, left: f32, right: f32, gap: f32) -> Option<f32> {
        if action != Action::TrayIcon(self.id) {
            return None;
        }
        Some(if self.after {
            right + gap / 2.0
        } else {
            left - gap / 2.0
        })
    }
}

/// Where the dragged icon goes: after the others whose middle is left of `x`.
fn slot(others: impl Iterator<Item = f32>, x: f32) -> usize {
    others.filter(|middle| *middle < x).count()
}

impl MenuBar {
    pub(super) fn tray_snapshot(&self) -> tray::Snapshot {
        self.tray
            .as_ref()
            .map_or_else(tray::Snapshot::default, tray::Watch::snapshot)
            .arranged(&self.tray_order)
    }

    pub fn set_tray_order(&mut self, gfx: &Gfx, saved: &[u64]) -> Result<()> {
        // A drag under way has the last word.
        if self.dragging_tray() || self.tray_order == saved {
            return Ok(());
        }
        self.tray_order = saved.to_vec();
        for mirror in &mut self.mirrors {
            mirror.tray_order = saved.to_vec();
        }
        self.tray_changed(gfx, false)
    }

    /// The pointer went down at `x`, `y`: over a tray icon, a drag may start.
    pub fn press_tray(&mut self, x: f32, y: f32) {
        self.tray_drag = match self.tray_action_at(x, y) {
            Some(Action::TrayIcon(id)) => Some(TrayDrag {
                marker: Marker { id, after: false },
                from_x: x,
                before: None,
            }),
            _ => None,
        };
    }

    pub(super) fn tray_action_at(&self, x: f32, y: f32) -> Option<Action> {
        if y < 0.0 || y >= super::HEIGHT * self.look.as_ref().map_or(1.0, |look| look.scale) {
            return None;
        }
        self.zones
            .iter()
            .find(|(left, right, _)| x >= *left && x < *right)
            .map(|(_, _, action)| *action)
    }

    fn dragging_tray(&self) -> bool {
        std::iter::once(self)
            .chain(&self.mirrors)
            .any(|bar| bar.tray_drag.as_ref().is_some_and(|d| d.before.is_some()))
    }

    pub(super) fn tray_marker(&self, tray: &tray::Snapshot) -> Option<Marker> {
        let drag = self.tray_drag.as_ref()?;
        drag.before.as_ref()?;
        let icons = tray.icons();
        let present = icons.iter().any(|icon| icon.id == drag.marker.id);
        (icons.len() > 1 && present).then_some(drag.marker)
    }

    /// Moves the pressed icon to where the pointer is. Returns whether a drag
    /// is using the pointer.
    pub(super) fn drag_tray(&mut self, x: f32, pressed: bool) -> bool {
        let Some(drag) = &mut self.tray_drag else {
            return false;
        };
        if !pressed {
            // Released where the window did not hear of it.
            self.release_tray(true);
            return false;
        }
        if drag.before.is_none() {
            // SAFETY: Read-only system metric.
            let reach = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(1) as f32;
            if (x - drag.from_x).abs() <= reach {
                return false;
            }
            drag.before = Some(self.tray_order.clone());
            drag.marker.after = x > drag.from_x;
            self.tray_moved = true;
            // SAFETY: Our own window, until the button is released.
            unsafe {
                SetCapture(self.hwnd);
            }
        }
        let id = drag.marker.id;
        let mut shown: Vec<u64> = self
            .look
            .iter()
            .flat_map(|look| look.tray.icons())
            .map(|icon| icon.id)
            .collect();
        // Its app closed during the drag.
        let Some(from) = shown.iter().position(|&other| other == id) else {
            return true;
        };
        let to = slot(
            self.zones
                .iter()
                .filter_map(|(left, right, action)| match action {
                    Action::TrayIcon(other) if *other != id => Some((left + right) / 2.0),
                    _ => None,
                }),
            x,
        )
        .min(shown.len() - 1);
        if to != from {
            drag.marker.after = to > from;
            shown.remove(from);
            shown.insert(to, id);
            self.tray_order = order::remember(&self.tray_order, &shown);
            self.tray_moved = true;
        }
        true
    }

    /// Ends the drag, going back to the order it started from unless `keep`.
    /// Returns whether there was one, so that the release is not a click.
    pub fn release_tray(&mut self, keep: bool) -> bool {
        let Some(before) = self.tray_drag.take().and_then(|drag| drag.before) else {
            return false;
        };
        self.tray_moved = true;
        if !keep {
            self.tray_order = before;
        }
        // SAFETY: Only our own capture; the drag is over by now.
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
        }
        true
    }

    /// Shows on every display the order a drag on `window`, this bar or a copy,
    /// left the icons in. Returns it once the drag is over.
    pub fn share_tray_order(&mut self, gfx: &Gfx, window: isize) -> Result<Option<Vec<u64>>> {
        let Some(bar) = self.bar_mut(window) else {
            return Ok(None);
        };
        if !std::mem::take(&mut bar.tray_moved) {
            return Ok(None);
        }
        let order = bar.tray_order.clone();
        for mirror in &mut self.mirrors {
            mirror.tray_order.clone_from(&order);
        }
        self.tray_order.clone_from(&order);
        self.tray_changed(gfx, false)?;
        Ok((!self.dragging_tray()).then_some(order))
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Marker, slot};

    #[test]
    fn the_marker_follows_the_dragged_icon_in_the_gap_without_covering_it() {
        let mut marker = Marker {
            id: 7,
            after: false,
        };
        let center = |marker: Marker, action| marker.center(action, 20.0, 44.0, 9.0);
        assert_eq!(center(marker, Action::TrayIcon(7)), Some(15.5));
        assert_eq!(center(marker, Action::TrayIcon(8)), None);
        assert_eq!(center(marker, Action::HiddenIcons), None);
        marker.after = true;
        assert_eq!(center(marker, Action::TrayIcon(7)), Some(48.5));
        let scaled = marker.center(Action::TrayIcon(7), 40.0, 88.0, 18.0);
        assert_eq!(scaled, Some(97.0));
    }

    #[test]
    fn an_icon_changes_places_once_the_pointer_passes_the_middle_of_the_next() {
        // Dragging the first of three 20 px icons: the others are at 30 and 50.
        let others = || [30.0, 50.0].into_iter();
        assert_eq!(slot(others(), 12.0), 0);
        assert_eq!(slot(others(), 31.0), 1);
        assert_eq!(slot(others(), 500.0), 2);
        // Now second: its neighbour is at 10, so it does not flicker back.
        assert_eq!(slot([10.0, 50.0].into_iter(), 31.0), 1);
    }
}

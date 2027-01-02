//! The notices the notch grows into: what Claude Code finished or waits
//! for, with a button that opens the window it runs in; and, for a moment, a
//! file that came to the shelf by itself, with a button that opens the shelf.

use std::time::Duration;

use anyhow::Result;
use windows::{
    UI::Composition::VisualCollection,
    Win32::{
        Foundation::POINT,
        UI::WindowsAndMessaging::{GetCursorPos, KillTimer, SetTimer},
    },
    core::Interface,
};

use super::{
    Island, IslandAction, IslandHit, Look, MenuBar, NOTICE_HEIGHT, NOTICE_TIMER, NOTICE_WIDTH,
    SHELF_NOTICE_TIMER, Span,
    island::IslandGeometry,
    merged::{Reveal, content_span, merged_span, merged_surface},
    paint::{add_rounded_box, add_visual, rgba},
    window::hit_zones,
};
use crate::{
    claude::{self, Kind, Notice, Outlet},
    gfx::{Gfx, Ink},
    shelf::{self, Arrival},
    strings,
    usage::{self, Provider},
};

pub(crate) const POLL_MS: u32 = 300;
/// How long the notice of a file that came to the shelf stays up.
const SHELF_NOTICE_MS: u32 = 3500;
/// More, while the pointer rests on it.
const SHELF_NOTICE_HELD_MS: u32 = 1000;
/// A file that came longer ago than this is not told of: the bar was off,
/// or the shelf hidden, when it came.
const ARRIVAL_FRESH: Duration = Duration::from_secs(3);

/// What the notch grows into.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum IslandNotice {
    /// Claude Code finished or waits: it stays until answered or expired.
    Claude(Notice),
    /// A file came to the shelf by itself: it goes after a moment.
    Shelf(Arrival),
}

/// Whether a file that came at `serial`, `age` ago, is still to be told of
/// by a bar that last told of `told`.
fn untold(serial: u64, age: Duration, told: u64) -> bool {
    serial > told && age < ARRIVAL_FRESH
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeButton {
    /// Brings Claude Code's window to the front.
    Open,
    /// Closes this notice immediately without opening its window.
    Dismiss,
    /// Clears all queued notices.
    ClearAll,
}

impl MenuBar {
    /// Shows, replaces or closes the notice after the files changed, on the
    /// primary bar and its copies. Returns the one now on screen.
    pub fn claude_changed(&mut self, gfx: &Gfx) -> Result<Option<Notice>> {
        let outlet = if !self.widgets.claude_notices {
            Outlet::Nowhere
        } else if self.browsing() || self.mirrors.iter().any(Self::browsing) {
            // It waits for the popup the user has open to close.
            Outlet::Hidden
        } else if self.visible || self.mirrors.iter().any(|bar| bar.visible) {
            Outlet::Shown
        } else {
            Outlet::Hidden
        };
        let notice = claude::next(outlet);
        // One timer, the primary bar's, for all of them.
        // SAFETY: A timer of our own live window.
        unsafe {
            if notice.is_some() {
                SetTimer(Some(self.hwnd), NOTICE_TIMER, POLL_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), NOTICE_TIMER);
            }
        }
        self.spread_notice(gfx, notice.as_ref())?;
        Ok(notice)
    }

    /// The same notice, or none, on every bar.
    pub(super) fn spread_notice(&mut self, gfx: &Gfx, notice: Option<&Notice>) -> Result<()> {
        let result = self.set_notice(gfx, notice);
        for index in 0..self.mirrors.len() {
            if let Err(error) = self.lend(index, |bar| bar.set_notice(gfx, notice)) {
                muelle_shell::log::line(&format!("barra superior en otra pantalla: {error:#}"));
            }
        }
        result
    }

    /// A bar hidden by a full-screen app shows none. Claude's takes the place
    /// of the shelf's, which otherwise goes by its own timer.
    fn set_notice(&mut self, gfx: &Gfx, notice: Option<&Notice>) -> Result<()> {
        match notice.filter(|_| self.visible) {
            Some(notice) => self.show_notice(gfx, IslandNotice::Claude(notice.clone())),
            None if matches!(self.notice, Some(IslandNotice::Shelf(_))) => Ok(()),
            None => self.close_notice(gfx),
        }
    }

    fn show_notice(&mut self, gfx: &Gfx, notice: IslandNotice) -> Result<()> {
        if !self.notice_closing && self.notice.as_ref() == Some(&notice) {
            return Ok(());
        }
        self.cancel_island_hover();
        self.cancel_panel_close();
        self.notice = Some(notice);
        self.notice_closing = false;
        self.panel = Some(Island::Notice);
        if self.auto_hide && !self.revealed {
            self.hover(gfx, true)?;
        }
        self.refresh(gfx)
    }

    fn close_notice(&mut self, gfx: &Gfx) -> Result<()> {
        if self.notice.is_none() || self.notice_closing {
            return Ok(());
        }
        self.notice_closing = true;
        self.dismiss_island(gfx)?;
        if self.panel.is_none() {
            self.forget_closed_notice();
        }
        Ok(())
    }

    /// Once the closing movement ends, the notice is gone.
    pub(super) fn forget_closed_notice(&mut self) {
        if self.notice_closing {
            self.notice = None;
            self.notice_closing = false;
        }
    }

    /// Whether the user has a popup of this bar open.
    fn browsing(&self) -> bool {
        self.visible && self.panel.is_some_and(|panel| panel != Island::Notice)
    }

    /// The user asks for something else in the bar: the notice makes room at
    /// once, here and, once the primary bar rereads them, on the other bars.
    pub(super) fn yield_notice(&mut self) {
        let Some(notice) = self.notice.take() else {
            return;
        };
        self.notice_closing = false;
        if self.panel == Some(Island::Notice) {
            self.panel = None;
        }
        if let IslandNotice::Claude(notice) = notice {
            claude::dismiss(&notice);
            claude::recheck();
        }
    }

    /// Whether a notice is up, so pointer movements must not close the popup.
    pub(super) fn holds_notice(&self) -> bool {
        self.notice.is_some() && !self.notice_closing
    }

    pub(super) fn press_notice(&mut self, button: NoticeButton) {
        match &self.notice {
            Some(IslandNotice::Claude(notice)) => {
                match button {
                    NoticeButton::Open => claude::open(notice),
                    NoticeButton::Dismiss => claude::dismiss(notice),
                    NoticeButton::ClearAll => claude::clear_all(),
                }
                // This may be a copy: the primary bar closes it on all of them.
                claude::recheck();
            }
            Some(IslandNotice::Shelf(_)) => {
                if matches!(button, NoticeButton::Dismiss | NoticeButton::ClearAll) {
                    self.notice = None;
                    self.notice_closing = false;
                    if self.panel == Some(Island::Notice) {
                        self.panel = None;
                    }
                }
            }
            None => {}
        }
    }

    /// Draws the notice under the island, or on its own without one.
    pub(super) fn draw_notice(
        &mut self,
        gfx: &Gfx,
        look: &Look,
        layers: &VisualCollection,
        width: f32,
        bar_height: f32,
        row: Span,
    ) -> Result<()> {
        let Some(notice) = look.notice.as_ref() else {
            return Ok(());
        };
        let px = |logical: f32| (logical * look.scale).round();
        let c = &gfx.compositor;
        let height = px(NOTICE_HEIGHT);
        self.panel_span = merged_span(row, px(NOTICE_WIDTH), width, look.scale);
        let group = c.CreateContainerVisual()?;
        let (content, shape, clip) = merged_surface(
            gfx,
            look,
            look.popup_theme(),
            &group.Children()?,
            self.panel_span,
            bar_height,
            height,
            None,
        )?;
        let geometry =
            IslandGeometry::new(content_span(self.panel_span, look.scale), bar_height, look);
        match notice {
            IslandNotice::Claude(notice) => {
                draw_notice_content(gfx, &content, geometry, notice, &mut self.island_hits)?;
            }
            IslandNotice::Shelf(arrival) => {
                draw_shelf_notice(gfx, &content, geometry, arrival, &mut self.island_hits)?;
            }
        }
        layers.InsertAtTop(&group)?;
        let closed = Reveal {
            left: row.left,
            width: row.width(),
            height: bar_height,
        };
        self.animate_merged(gfx, look, &shape, &clip, closed)?;
        self.merged_clip = Some(clip);
        self.panel_visual = Some(group);
        Ok(())
    }
}

impl MenuBar {
    /// The shelf changed: this bar and its copies redraw, and a file that
    /// came by itself is told of.
    pub fn shelf_changed(&mut self, gfx: &Gfx) -> Result<()> {
        self.refresh(gfx)?;
        let Some(arrival) = shelf::snapshot().arrival else {
            return Ok(());
        };
        if !untold(arrival.serial, arrival.at.elapsed(), self.shelf_told) {
            return Ok(());
        }
        self.shelf_told = arrival.serial;
        if !self.widgets.shelf {
            return Ok(());
        }
        let mut shown = self.tell_arrival(gfx, &arrival)?;
        for index in 0..self.mirrors.len() {
            match self.lend(index, |bar| bar.tell_arrival(gfx, &arrival)) {
                Ok(here) => shown |= here,
                Err(error) => {
                    muelle_shell::log::line(&format!("barra superior en otra pantalla: {error:#}"));
                }
            }
        }
        if shown {
            // One timer, the primary bar's, for all of them.
            // SAFETY: A timer of our own live window.
            unsafe {
                SetTimer(Some(self.hwnd), SHELF_NOTICE_TIMER, SHELF_NOTICE_MS, None);
            }
        }
        Ok(())
    }

    /// Shows the notice of `arrival` unless something else has the island:
    /// a popup the user opened or Claude Code's notice. The capsule's pulse
    /// tells of it then. Returns whether it shows.
    fn tell_arrival(&mut self, gfx: &Gfx, arrival: &Arrival) -> Result<bool> {
        let claude = matches!(self.notice, Some(IslandNotice::Claude(_))) && !self.notice_closing;
        if !self.visible || self.browsing() || claude {
            return Ok(false);
        }
        self.show_notice(gfx, IslandNotice::Shelf(arrival.clone()))?;
        Ok(true)
    }

    /// The shelf's notice has been up long enough: it closes on every bar,
    /// unless the pointer rests on one, about to open the shelf.
    pub fn shelf_notice_tick(&mut self, gfx: &Gfx) -> Result<()> {
        let resting = self.rests_on_notice() || self.mirrors.iter().any(MenuBar::rests_on_notice);
        // SAFETY: A timer of our own live window.
        unsafe {
            if resting {
                SetTimer(
                    Some(self.hwnd),
                    SHELF_NOTICE_TIMER,
                    SHELF_NOTICE_HELD_MS,
                    None,
                );
                return Ok(());
            }
            let _ = KillTimer(Some(self.hwnd), SHELF_NOTICE_TIMER);
        }
        let result = self.close_shelf_notice(gfx);
        for index in 0..self.mirrors.len() {
            if let Err(error) = self.lend(index, |bar| bar.close_shelf_notice(gfx)) {
                muelle_shell::log::line(&format!("barra superior en otra pantalla: {error:#}"));
            }
        }
        result
    }

    fn close_shelf_notice(&mut self, gfx: &Gfx) -> Result<()> {
        if matches!(self.notice, Some(IslandNotice::Shelf(_))) {
            self.close_notice(gfx)
        } else {
            Ok(())
        }
    }

    /// Whether the pointer is on this bar's shelf notice.
    fn rests_on_notice(&self) -> bool {
        if !matches!(self.notice, Some(IslandNotice::Shelf(_))) || self.notice_closing {
            return false;
        }
        let mut point = POINT::default();
        // SAFETY: Writes the cursor position into a local.
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            return false;
        }
        let x = (point.x - self.bounds.left) as f32;
        x >= self.panel_span.left
            && x < self.panel_span.right
            && point.y >= self.bounds.top
            && point.y < hit_zones(self.hwnd.0 as isize).panel_bottom
    }
}

/// The notice of a file that came to the shelf by itself: its thumbnail,
/// what it is, its name, and a button that opens the shelf.
fn draw_shelf_notice(
    gfx: &Gfx,
    layers: &VisualCollection,
    geometry: IslandGeometry,
    arrival: &Arrival,
    hits: &mut Vec<IslandHit>,
) -> Result<()> {
    let px = |v| geometry.px(v);
    let c = &gfx.compositor;
    let ink = geometry.ink();
    let scale = geometry.scale;
    let text = strings::text();
    let middle = px(21.0);
    let mut left = px(14.0);

    let side = px(26.0);
    match arrival.thumbnail.as_ref() {
        Some(image) => {
            let brush = gfx.icon_brush(&image.0, side as u32)?;
            add_visual(
                c,
                layers,
                &brush.cast()?,
                left,
                middle - side / 2.0,
                side,
                side,
            )?;
        }
        None => add_rounded_box(
            c,
            layers,
            left,
            middle - side / 2.0,
            side,
            side,
            px(6.0),
            geometry.control_fill(),
            Some(geometry.border()),
        )?,
    }
    left += side + px(10.0);

    let label = gfx.text_brush_sized(text.shelf_show, scale, 11.5, true, Ink::Light)?;
    let close_side = px(24.0);
    let close_x = geometry.width - px(10.0) - close_side;
    let close_y = middle - close_side / 2.0;
    let (width, height) = (label.width + px(24.0), px(26.0));
    let (x, y) = (close_x - px(6.0) - width, middle - height / 2.0);
    let room = (x - px(10.0) - left).max(px(1.0));
    let title = gfx.text_brush_fitted(
        match arrival.source {
            shelf::Source::Screenshot => text.shelf_added_screenshot,
            shelf::Source::Download | shelf::Source::Dropped => text.shelf_added_image,
        },
        scale,
        12.5,
        true,
        ink,
        room,
    )?;
    let name = gfx.text_brush_fitted(&arrival.name, scale, 11.0, false, ink, room)?;
    let lines = title.height + name.height;
    let top = middle - lines / 2.0;
    add_visual(
        c,
        layers,
        &title.brush.cast()?,
        left,
        top,
        title.width,
        title.height,
    )?;
    add_visual(
        c,
        layers,
        &name.brush.cast()?,
        left,
        top + title.height,
        name.width,
        name.height,
    )?
    .SetOpacity(0.6)?;

    add_rounded_box(
        c,
        layers,
        x,
        y,
        width,
        height,
        height / 2.0,
        rgba(37, 99, 235, 255),
        None,
    )?;
    add_visual(
        c,
        layers,
        &label.brush.cast()?,
        x + px(12.0),
        y + (height - label.height) / 2.0,
        label.width,
        label.height,
    )?;
    // The same as the capsule: the notice gives way to the shelf.
    hits.push(geometry.hit(x, y, width, height, IslandAction::Toggle(Island::Shelf)));
    add_rounded_box(
        c,
        layers,
        close_x,
        close_y,
        close_side,
        close_side,
        close_side / 2.0,
        geometry.control_fill(),
        Some(geometry.border()),
    )?;
    let xg = gfx.glyph_brush(&[('\u{E711}', 0.72)], scale * 0.62, ink)?;
    add_visual(
        c,
        layers,
        &xg.brush.cast()?,
        close_x + (close_side - xg.width) / 2.0,
        close_y + (close_side - xg.height) / 2.0,
        xg.width,
        xg.height,
    )?
    .SetOpacity(0.8)?;
    hits.push(geometry.hit(
        close_x,
        close_y,
        close_side,
        close_side,
        IslandAction::Notice(NoticeButton::Dismiss),
    ));
    Ok(())
}

/// Draws the notice in one row, on the bar or over the Dock, and what its
/// button does.
pub(crate) fn draw_notice_content(
    gfx: &Gfx,
    layers: &VisualCollection,
    geometry: IslandGeometry,
    notice: &Notice,
    hits: &mut Vec<IslandHit>,
) -> Result<()> {
    let px = |v| geometry.px(v);
    let c = &gfx.compositor;
    let ink = geometry.ink();
    let scale = geometry.scale;
    let text = strings::text();
    let inset = px(18.0);

    // One row: Claude's mark, what happened, where, and the button.
    let middle = px(21.0);
    let mut left = inset;
    if let Some(logo) = usage::logo(Provider::Claude) {
        let side = px(16.0);
        let brush = gfx.icon_brush(logo, side as u32)?;
        add_visual(
            c,
            layers,
            &brush.cast()?,
            left,
            middle - side / 2.0,
            side,
            side,
        )?;
        left += side + px(8.0);
    }
    let title = gfx.text_brush_sized(
        match notice.kind {
            Kind::Permission => text.claude_permission,
            Kind::Question => text.claude_question,
            Kind::Done => text.claude_done,
        },
        scale,
        13.0,
        true,
        ink,
    )?;
    add_visual(
        c,
        layers,
        &title.brush.cast()?,
        left,
        middle - title.height / 2.0,
        title.width,
        title.height,
    )?;
    left += title.width + px(10.0);

    let close_side = px(24.0);
    let close_x = geometry.width - px(10.0) - close_side;
    let close_y = middle - close_side / 2.0;
    let mut right_edge = close_x - px(6.0);
    let pending = claude::pending_count();
    if pending > 1 {
        let clr_label = gfx.text_brush_sized("Clear", scale, 10.5, false, ink)?;
        let clr_w = clr_label.width + px(14.0);
        let clr_h = px(24.0);
        let clr_x = right_edge - clr_w;
        let clr_y = middle - clr_h / 2.0;
        add_rounded_box(
            c,
            layers,
            clr_x,
            clr_y,
            clr_w,
            clr_h,
            clr_h / 2.0,
            geometry.control_fill(),
            Some(geometry.border()),
        )?;
        add_visual(
            c,
            layers,
            &clr_label.brush.cast()?,
            clr_x + px(7.0),
            clr_y + (clr_h - clr_label.height) / 2.0,
            clr_label.width,
            clr_label.height,
        )?;
        hits.push(geometry.hit(
            clr_x,
            clr_y,
            clr_w,
            clr_h,
            IslandAction::Notice(NoticeButton::ClearAll),
        ));
        right_edge = clr_x - px(6.0);
    }

    let label = gfx.text_brush_sized(text.notice_open, scale, 11.5, true, Ink::Light)?;
    let (width, height) = (label.width + px(22.0), px(26.0));
    let (x, y) = (right_edge - width, middle - height / 2.0);
    if !notice.project.is_empty() {
        let project = gfx.text_brush_fitted(
            &notice.project,
            scale,
            11.5,
            false,
            ink,
            (x - px(10.0) - left).max(px(1.0)),
        )?;
        add_visual(
            c,
            layers,
            &project.brush.cast()?,
            left,
            middle - project.height / 2.0,
            project.width,
            project.height,
        )?
        .SetOpacity(0.6)?;
    }
    add_rounded_box(
        c,
        layers,
        x,
        y,
        width,
        height,
        height / 2.0,
        rgba(37, 99, 235, 255),
        None,
    )?;
    add_visual(
        c,
        layers,
        &label.brush.cast()?,
        x + px(11.0),
        y + (height - label.height) / 2.0,
        label.width,
        label.height,
    )?;
    hits.push(geometry.hit(
        x,
        y,
        width,
        height,
        IslandAction::Notice(NoticeButton::Open),
    ));
    add_rounded_box(
        c,
        layers,
        close_x,
        close_y,
        close_side,
        close_side,
        close_side / 2.0,
        geometry.control_fill(),
        Some(geometry.border()),
    )?;
    let xg = gfx.glyph_brush(&[('\u{E711}', 0.72)], scale * 0.62, ink)?;
    add_visual(
        c,
        layers,
        &xg.brush.cast()?,
        close_x + (close_side - xg.width) / 2.0,
        close_y + (close_side - xg.height) / 2.0,
        xg.width,
        xg.height,
    )?
    .SetOpacity(0.8)?;
    hits.push(geometry.hit(
        close_x,
        close_y,
        close_side,
        close_side,
        IslandAction::Notice(NoticeButton::Dismiss),
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_file_that_came_is_told_of_once_and_only_while_fresh() {
        let now = Duration::ZERO;
        assert!(untold(1, now, 0));
        // Already told, or an older one read again.
        assert!(!untold(1, now, 1));
        assert!(!untold(1, now, 2));
        // Came while the bar was off or the shelf hidden.
        assert!(!untold(3, ARRIVAL_FRESH, 2));
        assert!(untold(3, ARRIVAL_FRESH - Duration::from_millis(1), 2));
    }
}

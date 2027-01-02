//! Active download and task progress capsule in the menu bar / Dynamic Island.
//!
//! Powered entirely by `ITaskbarList3` progress messages already captured in
//! `crate::overlays` (browser downloads, File Explorer copies, installers,
//! Steam, etc.): 0% idle CPU, zero polling, no settings toggle, and GPU-only
//! animations. Clicking the capsule focuses the reporting window.

use std::fmt;

use anyhow::Result;
use muelle_shell::{
    system,
    taskband::{Progress, ProgressState},
};
use windows::{
    Foundation::TimeSpan,
    UI::{
        Color,
        Composition::{AnimationIterationBehavior, CompositionSurfaceBrush, VisualCollection},
    },
    core::{Interface, h},
};
use windows_numerics::{Vector2, Vector3};

use crate::gfx::{Gfx, Ink};

use super::{
    IslandAction, IslandHit, Look, MenuBar, Span,
    island::{IslandGeometry, bubble_surface},
    paint::{add_visual, rgba},
};

/// Space between this capsule and neighboring island/shelf capsules.
const PILL_GAP: f32 = 6.0;
const ICON_DIP: f32 = 14.0;
const RING_DIP: f32 = 15.0;
const RING_INSET_GAP: f32 = 5.0;

/// Snapshot of the active taskbar progress shown in the menu bar pill.
#[derive(Clone)]
pub struct TaskProgress {
    pub hwnd: isize,
    pub state: ProgressState,
    /// Quantized whole percent (`0..=100`), or `None` when indeterminate.
    pub percent: Option<u8>,
    /// Total tracked windows currently reporting progress.
    pub count: usize,
    /// Cached GPU icon brush reused from the Dock's asset map (no disk I/O).
    pub icon: Option<CompositionSurfaceBrush>,
}

impl fmt::Debug for TaskProgress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskProgress")
            .field("hwnd", &self.hwnd)
            .field("state", &self.state)
            .field("percent", &self.percent)
            .field("count", &self.count)
            .field("has_icon", &self.icon.is_some())
            .finish()
    }
}

impl PartialEq for TaskProgress {
    fn eq(&self, other: &Self) -> bool {
        self.hwnd == other.hwnd
            && self.state == other.state
            && self.percent == other.percent
            && self.count == other.count
            && self.icon.is_some() == other.icon.is_some()
    }
}

impl Eq for TaskProgress {}

const fn state_priority(state: ProgressState) -> u8 {
    match state {
        ProgressState::Error => 0,
        ProgressState::Paused => 1,
        ProgressState::Normal => 2,
        ProgressState::Indeterminate => 3,
    }
}

fn state_accent(state: ProgressState) -> Color {
    match state {
        // macOS system blue, amber, and red.
        ProgressState::Normal | ProgressState::Indeterminate => rgba(10, 132, 255, 255),
        ProgressState::Paused => rgba(255, 159, 10, 255),
        ProgressState::Error => rgba(255, 69, 58, 255),
    }
}

/// Picks one deterministic primary task from all windows currently reporting
/// progress and quantizes its fraction to whole percent so fractional updates
/// do not trigger redundant redraws.
pub fn select(entries: &[(isize, Progress)]) -> Option<(isize, ProgressState, Option<u8>, usize)> {
    let count = entries.len();
    let &(hwnd, progress) = entries
        .iter()
        .min_by_key(|&&(hwnd, progress)| (state_priority(progress.state), hwnd))?;
    let percent = match progress.state {
        ProgressState::Indeterminate => None,
        ProgressState::Normal | ProgressState::Paused | ProgressState::Error => {
            Some((progress.fraction.clamp(0.0, 1.0) * 100.0).round() as u8)
        }
    };
    Some((hwnd, progress.state, percent, count))
}

fn label_text(percent: Option<u8>, count: usize) -> Option<String> {
    match (percent, count) {
        (Some(pct), c) if c > 1 => Some(format!("{pct}% +{extra}", extra = c - 1)),
        (Some(pct), _) => Some(format!("{pct}%")),
        (None, c) if c > 1 => Some(format!("+{extra}", extra = c - 1)),
        (None, _) => None,
    }
}

/// Places a capsule of `width` beside existing `taken` spans (preferring after,
/// then before, then centered in the bar), strictly inside `room`.
pub(super) fn pill_span(
    room: Span,
    middle: f32,
    taken: &[Span],
    width: f32,
    gap: f32,
) -> Option<Span> {
    let active: Vec<Span> = taken
        .iter()
        .copied()
        .filter(|span| span.width() > 0.0)
        .collect();
    let mut candidates = Vec::with_capacity(active.len() * 2 + 1);
    for span in &active {
        candidates.push(Span {
            left: (span.right + gap).round(),
            right: (span.right + gap).round() + width,
        });
        candidates.push(Span {
            left: (span.left - gap - width).round(),
            right: (span.left - gap - width).round() + width,
        });
    }
    let centered = (middle - width / 2.0).round();
    candidates.push(Span {
        left: centered,
        right: centered + width,
    });
    candidates.into_iter().find(|candidate| {
        candidate.left >= room.left
            && candidate.right <= room.right
            && active
                .iter()
                .all(|span| candidate.right <= span.left || candidate.left >= span.right)
    })
}

impl MenuBar {
    #[expect(
        clippy::too_many_arguments,
        reason = "Mirrors draw_shelf's measured bar layout signature"
    )]
    pub(super) fn draw_task_progress(
        &mut self,
        gfx: &Gfx,
        look: &Look,
        layers: &VisualCollection,
        width: f32,
        bar_height: f32,
        left_end: f32,
        right_start: f32,
    ) -> Result<()> {
        self.progress_span = Span::default();
        let Some(progress) = &look.task_progress else {
            return Ok(());
        };
        let px = |logical: f32| (logical * look.scale).round();
        let c = &gfx.compositor;
        let ink = if look.light { Ink::Dark } else { Ink::Light };
        let icon_side = px(ICON_DIP);
        let ring_side = px(RING_DIP);
        let inner_gap = px(RING_INSET_GAP);
        let pad_left = px(8.0);
        let pad_right = px(9.0);

        let accent = state_accent(progress.state);
        let ring_percent = match progress.state {
            ProgressState::Indeterminate => Some(35),
            _ => progress.percent,
        };
        let ring = gfx.usage_ring(ring_percent, look.scale * (RING_DIP / 18.0), accent)?;
        let label = label_text(progress.percent, progress.count)
            .map(|text| gfx.text_brush_sized(&text, look.scale, 11.5, true, ink))
            .transpose()?;

        let mut pill_width = pad_left + ring_side + pad_right;
        if progress.icon.is_some() {
            pill_width += icon_side + inner_gap;
        }
        if let Some(label) = &label {
            pill_width += inner_gap + label.width;
        }
        let room = Span {
            left: left_end + px(8.0),
            right: right_start,
        };
        let taken = [self.triggers_span, self.usage_span, self.shelf_span];
        let Some(span) = pill_span(room, width / 2.0, &taken, pill_width, px(PILL_GAP)) else {
            return Ok(());
        };

        let geometry = IslandGeometry::new(span, 0.0, look);
        let holder = c.CreateContainerVisual()?;
        layers.InsertAtTop(&holder)?;
        let (content, pill_height) =
            bubble_surface(gfx, look, &holder.Children()?, geometry, bar_height)?;

        let mut x = pad_left;
        let middle = pill_height / 2.0;
        if let Some(icon) = &progress.icon {
            add_visual(
                c,
                &content,
                &icon.cast()?,
                x,
                (middle - icon_side / 2.0).round(),
                icon_side,
                icon_side,
            )?;
            x += icon_side + inner_gap;
        }

        let ring_visual = add_visual(
            c,
            &content,
            &ring.brush.cast()?,
            x,
            (middle - ring.height / 2.0).round(),
            ring.width,
            ring.height,
        )?;
        if progress.state == ProgressState::Indeterminate && system::animations_enabled() {
            ring_visual.SetCenterPoint(Vector3::new(ring.width / 2.0, ring.height / 2.0, 0.0))?;
            let spin = c.CreateScalarKeyFrameAnimation()?;
            let linear = c.CreateLinearEasingFunction()?;
            spin.InsertKeyFrame(0.0, 0.0)?;
            spin.InsertKeyFrameWithEasingFunction(1.0, 360.0, &linear)?;
            spin.SetDuration(TimeSpan {
                Duration: 1_100 * 10_000,
            })?;
            spin.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            ring_visual.StartAnimation(h!("RotationAngleInDegrees"), &spin)?;
        }
        x += ring.width;

        if let Some(label) = label {
            x += inner_gap;
            add_visual(
                c,
                &content,
                &label.brush.cast()?,
                x,
                (middle - label.height / 2.0).round(),
                label.width,
                label.height,
            )?;
        }

        // Smooth GPU-only pop-in when a download/task first appears.
        let appeared = self
            .look
            .as_ref()
            .is_some_and(|prev| prev.task_progress.is_none());
        if appeared && system::animations_enabled() {
            holder.SetCenterPoint(Vector3::new(
                (span.left + span.right) / 2.0,
                bar_height / 2.0,
                0.0,
            ))?;
            let ease = c.CreateCubicBezierEasingFunction(
                Vector2::new(0.18, 0.95),
                Vector2::new(0.28, 1.04),
            )?;
            let scale = c.CreateVector3KeyFrameAnimation()?;
            scale.SetDuration(TimeSpan {
                Duration: 200 * 10_000,
            })?;
            scale.InsertKeyFrame(0.0, Vector3::new(0.86, 0.86, 1.0))?;
            scale.InsertKeyFrameWithEasingFunction(1.0, Vector3::new(1.0, 1.0, 1.0), &ease)?;
            let fade = c.CreateScalarKeyFrameAnimation()?;
            fade.SetDuration(TimeSpan {
                Duration: 140 * 10_000,
            })?;
            fade.InsertKeyFrame(0.0, 0.0)?;
            fade.InsertKeyFrame(1.0, 1.0)?;
            holder.StartAnimation(h!("Scale"), &scale)?;
            holder.StartAnimation(h!("Opacity"), &fade)?;
        }

        self.progress_span = span;
        self.island_hits.push(IslandHit {
            bounds: (span.left, 0.0, span.right, bar_height),
            action: IslandAction::FocusWindow(progress.hwnd),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_prioritizes_errors_then_paused_then_normal_and_quantizes_percent() {
        assert!(select(&[]).is_none());
        let normal = Progress {
            state: ProgressState::Normal,
            fraction: 0.426,
        };
        let indeterminate = Progress {
            state: ProgressState::Indeterminate,
            fraction: 0.0,
        };
        let paused = Progress {
            state: ProgressState::Paused,
            fraction: 0.8,
        };
        let err = Progress {
            state: ProgressState::Error,
            fraction: 0.5,
        };
        assert_eq!(
            select(&[(20, indeterminate), (10, normal)]),
            Some((10, ProgressState::Normal, Some(43), 2))
        );
        assert_eq!(
            select(&[(10, normal), (20, paused)]),
            Some((20, ProgressState::Paused, Some(80), 2))
        );
        assert_eq!(
            select(&[(20, paused), (30, err)]),
            Some((30, ProgressState::Error, Some(50), 2))
        );
        assert_eq!(
            select(&[(50, indeterminate)]),
            Some((50, ProgressState::Indeterminate, None, 1))
        );
    }

    #[test]
    fn label_text_formats_single_multi_and_indeterminate_tasks() {
        assert_eq!(label_text(Some(64), 1).as_deref(), Some("64%"));
        assert_eq!(label_text(Some(64), 3).as_deref(), Some("64% +2"));
        assert_eq!(label_text(None, 1), None);
        assert_eq!(label_text(None, 2).as_deref(), Some("+1"));
    }

    #[test]
    fn pill_span_avoids_island_and_shelf_collisions() {
        let room = Span {
            left: 200.0,
            right: 1200.0,
        };
        let island = Span {
            left: 600.0,
            right: 840.0,
        };
        let shelf = Span {
            left: 846.0,
            right: 910.0,
        };
        let placed = pill_span(room, 720.0, &[island, shelf], 72.0, 6.0);
        let Some(span) = placed else {
            panic!("expected room beside island/shelf");
        };
        assert!(span.left >= room.left && span.right <= room.right);
        assert!(span.right <= island.left || span.left >= island.right);
        assert!(span.right <= shelf.left || span.left >= shelf.right);
    }
}

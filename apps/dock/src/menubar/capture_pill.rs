//! The camera and the microphone on the bar. When an app starts using one, a
//! pill in the device's color grows out of the bar with the app's name, then
//! folds into the icon and its dot.

use std::time::{Duration, Instant};

use anyhow::Result;
use muelle_shell::{
    capture::{self, Device, Privacy},
    system,
};
use windows::{
    Foundation::TimeSpan,
    UI::{
        Color,
        Composition::{CompositionObject, Compositor, ContainerVisual, VisualCollection},
    },
    core::{HSTRING, Interface, h},
};
use windows_numerics::{Vector2, Vector3};

use crate::gfx::{Gfx, Ink, LabelBrush};

use super::paint::{add_visual, retained_rounded_box, rgba};

/// From the first sign of the pill to the dot at rest, in milliseconds.
const ARRIVAL: f32 = 3000.0;
/// The neighbours have made room by now.
const APPEARS: f32 = 70.0;
const GROWN: f32 = 480.0;
const FOLDS: f32 = 2250.0;
const FOLDED: f32 = 2650.0;
const DEPARTURE: f32 = 320.0;
/// An app that stops and starts again this soon gets no second pill.
const AGAIN: Duration = Duration::from_secs(2);
/// In DIPs.
const PILL_HEIGHT: f32 = 22.0;
const PILL_PADDING: f32 = 7.0;
const TEXT_GAP: f32 = 5.0;
const NAME_WIDTH: f32 = 150.0;

struct Change {
    at: Instant,
    on: bool,
    /// When its pill began, and what it says. An icon on its way out takes
    /// along a pill that had not folded yet.
    pill: Option<(Instant, String)>,
}

/// What each device last did, to carry on with its motion when something else
/// redraws the bar halfway.
#[derive(Default)]
pub(super) struct Motion {
    seen: Option<Privacy>,
    camera: Option<Change>,
    microphone: Option<Change>,
    /// Where the pills push the icons beside them, from right to left.
    pills: Vec<Pill>,
}

/// A pill at its full length, in window pixels.
#[derive(Clone, Copy)]
struct Pill {
    at: Instant,
    /// Its icon at rest.
    left: f32,
    right: f32,
    extent: f32,
}

impl Pill {
    /// Where what shows at `x` is once the pill folds, `elapsed` milliseconds
    /// after it began.
    fn settled(&self, x: f32, elapsed: f32) -> f32 {
        if !(GROWN / 3.0..(FOLDS + FOLDED) / 2.0).contains(&elapsed) || x >= self.right {
            x
        } else if x < self.left - self.extent {
            x + self.extent
        } else {
            (self.left + self.right) / 2.0
        }
    }
}

impl Motion {
    /// Where the icon under `x` rests: the click areas are those of the bar at
    /// rest, even while a pill holds its neighbours aside.
    pub(super) fn settled(&self, x: f32) -> f32 {
        self.pills.iter().fold(x, |x, pill| {
            pill.settled(x, pill.at.elapsed().as_secs_f32() * 1000.0)
        })
    }

    /// Takes note of what the bar is about to show. What was already in use
    /// when the bar appeared does not move.
    pub(super) fn follow(&mut self, now: Privacy) {
        self.pills.clear();
        let Some(before) = self.seen.replace(now) else {
            return;
        };
        for (was, on, device) in [
            (before.camera, now.camera, Device::Camera),
            (before.microphone, now.microphone, Device::Microphone),
        ] {
            if was != on {
                let last = self.of_mut(device).take();
                let again = on && last.as_ref().is_some_and(|last| last.at.elapsed() < AGAIN);
                let pill = if on {
                    let app = capture::apps(device).into_iter().next();
                    Some((Instant::now(), app.unwrap_or_default().name))
                } else {
                    last.and_then(|last| last.pill)
                        .filter(|(began, _)| began.elapsed() < millis(FOLDED))
                };
                let change = (!again && system::animations_enabled()).then(|| Change {
                    at: Instant::now(),
                    on,
                    pill,
                });
                *self.of_mut(device) = change;
            }
        }
    }

    fn of_mut(&mut self, device: Device) -> &mut Option<Change> {
        match device {
            Device::Camera => &mut self.camera,
            Device::Microphone => &mut self.microphone,
        }
    }

    /// The change still moving, if any.
    fn of(&self, device: Device) -> Option<&Change> {
        match device {
            Device::Camera => &self.camera,
            Device::Microphone => &self.microphone,
        }
        .as_ref()
        .filter(|change| {
            let time = if change.on { ARRIVAL } else { DEPARTURE };
            change.at.elapsed() < millis(time)
        })
    }

    /// Whether the icon of a device no longer in use is still going.
    pub(super) fn leaving(&self, device: Device) -> bool {
        self.of(device).is_some_and(|change| !change.on)
    }
}

fn millis(time: f32) -> Duration {
    Duration::from_secs_f32(time / 1000.0)
}

/// Keyframes in milliseconds, started as if `elapsed` had already gone by.
struct Timeline<'a> {
    c: &'a Compositor,
    total: f32,
    elapsed: Duration,
}

#[derive(Clone, Copy)]
enum Ease {
    Smooth,
    /// Goes a little past its end and comes back.
    Spring,
}

impl Timeline<'_> {
    fn run(
        &self,
        target: &CompositionObject,
        property: &HSTRING,
        keys: &[(f32, f32, Ease)],
    ) -> Result<()> {
        let smooth = self
            .c
            .CreateCubicBezierEasingFunction(Vector2::new(0.3, 0.0), Vector2::new(0.1, 1.0))?;
        let spring = self
            .c
            .CreateCubicBezierEasingFunction(Vector2::new(0.3, 1.25), Vector2::new(0.5, 1.0))?;
        let animation = self.c.CreateScalarKeyFrameAnimation()?;
        for &(at, value, ease) in keys {
            let ease = match ease {
                Ease::Smooth => &smooth,
                Ease::Spring => &spring,
            };
            animation.InsertKeyFrameWithEasingFunction(
                (at / self.total).clamp(0.0, 1.0),
                value,
                ease,
            )?;
        }
        animation.SetDuration(TimeSpan {
            Duration: (self.total * 10_000.0) as i64,
        })?;
        target.StartAnimation(property, &animation)?;
        let progress = self.elapsed.as_secs_f32() * 1000.0 / self.total;
        if progress > 0.01
            && let Ok(controller) = target.TryGetAnimationController(property)
        {
            controller.Pause()?;
            controller.SetProgress(progress.min(1.0))?;
            controller.Resume()?;
        }
        Ok(())
    }
}

fn pill_color(device: Device) -> Color {
    match device {
        Device::Camera => rgba(36, 166, 72, 255),
        Device::Microphone => rgba(226, 122, 0, 255),
    }
}

fn dot_color(device: Device) -> Color {
    match device {
        Device::Camera => rgba(51, 214, 89, 255),
        Device::Microphone => rgba(255, 158, 10, 255),
    }
}

/// One device's place on the bar.
pub(super) struct Spot<'a> {
    pub device: Device,
    pub icon: &'a LabelBrush,
    pub left: f32,
    pub height: f32,
    pub scale: f32,
    /// The icon's own scale, which the user's chosen size changes.
    pub size: f32,
    /// Between one icon and the next.
    pub gap: f32,
    /// How far the icons on the left can go without touching anything.
    pub room: f32,
}

/// Draws `spot`, and moves `beside`, the icons on its left, out of its way;
/// returns how far they go.
pub(super) fn draw(
    gfx: &Gfx,
    layers: &VisualCollection,
    beside: &ContainerVisual,
    motion: &mut Motion,
    spot: &Spot,
) -> Result<f32> {
    let c = &gfx.compositor;
    let px = |logical: f32| (logical * spot.scale).round();
    let side = spot.icon.width;
    let top = ((spot.height - spot.icon.height) / 2.0).round();

    let cell = c.CreateContainerVisual()?;
    cell.SetSize(Vector2::new(side, spot.height))?;
    cell.SetOffset(Vector3::new(spot.left.round(), 0.0, 0.0))?;
    cell.SetCenterPoint(Vector3::new(side / 2.0, spot.height / 2.0, 0.0))?;
    layers.InsertAtTop(&cell)?;
    let parts = cell.Children()?;

    let change = motion.of(spot.device);
    let leaving = change.filter(|change| !change.on).map(|change| Timeline {
        c,
        total: DEPARTURE,
        elapsed: change.at.elapsed(),
    });
    let pill = change.and_then(|change| change.pill.as_ref());
    let arriving = pill.map(|(began, name)| {
        let timeline = Timeline {
            c,
            total: ARRIVAL,
            elapsed: began.elapsed(),
        };
        (name, timeline)
    });
    let mut extent = 0.0;
    if let Some((name, timeline)) = &arriving {
        let name = if name.is_empty() {
            None
        } else {
            let label =
                gfx.text_brush_fitted(name, spot.scale, 12.5, true, Ink::Light, px(NAME_WIDTH))?;
            Some(label).filter(|label| label.width + px(TEXT_GAP) <= spot.room)
        };
        extent = name
            .as_ref()
            .map_or(0.0, |label| label.width + px(TEXT_GAP));
        let padding = px(PILL_PADDING);
        let pill_height = px(PILL_HEIGHT).min(spot.height);
        let folded = side + padding * 2.0;
        let (pill, shape) = retained_rounded_box(
            c,
            &parts,
            -(extent + padding),
            (spot.height - pill_height) / 2.0,
            folded + extent,
            pill_height,
            pill_height / 2.0,
            pill_color(spot.device),
            None,
        )?;
        pill.SetOpacity(0.0)?;
        timeline.run(
            &pill.cast()?,
            h!("Opacity"),
            &[
                (APPEARS, 0.0, Ease::Smooth),
                (APPEARS + 140.0, 1.0, Ease::Smooth),
                (FOLDED - 160.0, 1.0, Ease::Smooth),
                (FOLDED + 60.0, 0.0, Ease::Smooth),
            ],
        )?;
        for (property, small, large) in [
            (h!("Offset.X"), extent, 0.0),
            (h!("Size.X"), folded, folded + extent),
        ] {
            timeline.run(
                &shape.cast()?,
                property,
                &[
                    (0.0, small, Ease::Smooth),
                    (GROWN, large, Ease::Smooth),
                    (FOLDS, large, Ease::Smooth),
                    (FOLDED, small, Ease::Smooth),
                ],
            )?;
        }
        if let Some(label) = &name {
            let text = add_visual(
                c,
                &parts,
                &label.brush.cast()?,
                side - label.width,
                (spot.height - label.height) / 2.0,
                label.width,
                label.height,
            )?;
            text.SetOpacity(0.0)?;
            timeline.run(
                &text.cast()?,
                h!("Opacity"),
                &[
                    (0.0, 0.0, Ease::Smooth),
                    (240.0, 0.0, Ease::Smooth),
                    (GROWN, 1.0, Ease::Smooth),
                    (FOLDS - 60.0, 1.0, Ease::Smooth),
                    (FOLDS + 100.0, 0.0, Ease::Smooth),
                ],
            )?;
        }
    }

    // The icon rides the pill's left end, white on its color.
    let travel = [
        (0.0, 0.0, Ease::Smooth),
        (GROWN, -extent, Ease::Smooth),
        (FOLDS, -extent, Ease::Smooth),
        (FOLDED, 0.0, Ease::Smooth),
    ];
    let icon = add_visual(
        c,
        &parts,
        &spot.icon.brush.cast()?,
        0.0,
        top,
        side,
        spot.icon.height,
    )?;
    if let Some((_, timeline)) = &arriving {
        let white = gfx.capture_brush(spot.device, spot.size, Ink::Light)?;
        let white = add_visual(c, &parts, &white.brush.cast()?, 0.0, top, side, side)?;
        white.SetOpacity(0.0)?;
        timeline.run(&icon.cast()?, h!("Offset.X"), &travel)?;
        timeline.run(&white.cast()?, h!("Offset.X"), &travel)?;
        let (late, done) = (FOLDED - 160.0, FOLDED + 60.0);
        timeline.run(
            &white.cast()?,
            h!("Opacity"),
            &[
                (APPEARS, 0.0, Ease::Smooth),
                (APPEARS + 140.0, 1.0, Ease::Smooth),
                (late, 1.0, Ease::Smooth),
                (done, 0.0, Ease::Smooth),
            ],
        )?;
        timeline.run(
            &icon.cast()?,
            h!("Opacity"),
            &[
                (0.0, 0.0, Ease::Smooth),
                (late, 0.0, Ease::Smooth),
                (done, 1.0, Ease::Smooth),
            ],
        )?;
    }

    let radius = (2.6 * spot.size).max(2.0);
    let (dot, _) = retained_rounded_box(
        c,
        &parts,
        side - radius * 2.0,
        top,
        radius * 2.0,
        radius * 2.0,
        radius,
        dot_color(spot.device),
        None,
    )?;
    dot.SetCenterPoint(Vector3::new(radius, radius, 0.0))?;
    if let Some((_, timeline)) = &arriving {
        for axis in [h!("Scale.X"), h!("Scale.Y")] {
            timeline.run(
                &dot.cast()?,
                axis,
                &[
                    (0.0, 0.0, Ease::Smooth),
                    (FOLDED - 20.0, 0.0, Ease::Smooth),
                    (FOLDED + 160.0, 1.35, Ease::Smooth),
                    (ARRIVAL, 1.0, Ease::Smooth),
                ],
            )?;
        }
    }
    if let Some(timeline) = &leaving {
        cell.SetOpacity(0.0)?;
        timeline.run(
            &cell.cast()?,
            h!("Opacity"),
            &[(0.0, 1.0, Ease::Smooth), (DEPARTURE, 0.0, Ease::Smooth)],
        )?;
        if arriving.is_none() {
            for axis in [h!("Scale.X"), h!("Scale.Y")] {
                timeline.run(
                    &cell.cast()?,
                    axis,
                    &[(0.0, 1.0, Ease::Smooth), (DEPARTURE, 0.5, Ease::Smooth)],
                )?;
            }
        }
        timeline.run(
            &beside.cast()?,
            h!("Offset.X"),
            &[
                (0.0, -(side + spot.gap + extent), Ease::Smooth),
                (DEPARTURE, 0.0, Ease::Smooth),
            ],
        )?;
    } else if let Some((_, timeline)) = &arriving {
        // The neighbours start where they stood before there was an icon.
        timeline.run(
            &beside.cast()?,
            h!("Offset.X"),
            &[
                (0.0, side + spot.gap, Ease::Smooth),
                (GROWN, -extent, Ease::Spring),
                (FOLDS, -extent, Ease::Smooth),
                (FOLDED, 0.0, Ease::Smooth),
            ],
        )?;
    }
    let pushed = pill.filter(|_| leaving.is_none()).map(|&(at, _)| Pill {
        at,
        left: spot.left,
        right: spot.left + side,
        extent,
    });
    motion.pills.extend(pushed);
    Ok(extent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_beside_an_open_pill_finds_the_icon_it_shows() {
        let pill = Pill {
            at: Instant::now(),
            left: 200.0,
            right: 218.0,
            extent: 60.0,
        };
        // An icon at 160, pushed to 100 while the pill is open.
        assert_eq!(pill.settled(100.0, 1000.0), 160.0);
        assert_eq!(pill.settled(150.0, 1000.0), 209.0, "the pill is its icon");
        assert_eq!(pill.settled(230.0, 1000.0), 230.0, "on its right");
        for folded in [0.0, FOLDED, ARRIVAL] {
            assert_eq!(pill.settled(160.0, folded), 160.0);
        }
    }

    #[test]
    fn only_a_device_that_starts_while_the_bar_shows_moves() {
        let both = Privacy {
            microphone: true,
            camera: true,
        };
        let mut motion = Motion::default();
        motion.follow(both);
        assert!(motion.camera.is_none() && motion.microphone.is_none());
        motion.follow(Privacy {
            microphone: true,
            camera: false,
        });
        assert_eq!(motion.leaving(Device::Camera), system::animations_enabled());
        assert!(!motion.leaving(Device::Microphone));
        // Back at once: no second pill.
        motion.follow(both);
        assert!(motion.camera.is_none());
    }
}

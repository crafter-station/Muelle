//! The open postcard: the envelope comes up from the mascot, opens, and the
//! card rises out of it. A click turns it over; a click beside it, Escape or
//! using another window closes it.
//!
//! The compositor plays the whole opening from one set of keyframes. The only
//! timer turns the card over once, so that its message is not missed.

use std::time::{Duration, Instant};

use anyhow::Result;
use muelle_config::MascotCharacter;
use muelle_shell::icons::IconImage;
use windows::{
    Foundation::TimeSpan,
    UI::{
        Color,
        Composition::{
            AnimationDelayBehavior, CompositionBitmapInterpolationMode, CompositionBrush,
            CompositionStretch, CompositionSurfaceBrush, ContainerVisual,
        },
    },
    Win32::Foundation::{HWND, RECT},
    core::{HSTRING, Interface, h},
};
use windows_numerics::{Vector2, Vector3};

use super::{
    Card,
    album::{BORDER, PAPER},
    decode, finale,
    sheet::{Event, Next, Sheet},
    strings,
};
use crate::{
    gfx::{Gfx, Ink, LabelBrush},
    mascot::{self, companion::Spot},
    menubar::short_date,
};

/// Sizes in cells, the squares the pixel art is made of.
pub const SCENE: (u32, u32) = (112, 84);
const CARD: (f32, f32) = (120.0, 92.0);
const ENVELOPE: (f32, f32) = (128.0, 97.0);
const FLAP: f32 = 52.0;
/// The window: the envelope at the bottom, and room for the card over it.
pub(super) const CANVAS: (f32, f32) = (132.0, 193.0);
const ENVELOPE_TOP: f32 = CANVAS.1 - ENVELOPE.1 - 1.0;
/// Where the card ends up, once the envelope is gone.
const CARD_TOP: f32 = CANVAS.1 - CARD.1 - 12.0;
/// The way to the album, under the card.
const ALBUM: (f32, f32) = (64.0, 9.5);
const ALBUM_TOP: f32 = CANVAS.1 - ALBUM.1 - 0.5;
/// A cell, in logical pixels.
const CELL: f32 = 3.0;

/// The opening, in milliseconds.
const GROW: (u64, u64) = (0, 420);
const UNSEAL: (u64, u64) = (640, 160);
const UNFOLD: (u64, u64) = (800, 180);
const LINING: (u64, u64) = (980, 180);
const RISE: (u64, u64) = (1160, 480);
const LEAVE: (u64, u64) = (1640, 320);
const SETTLE: (u64, u64) = (1700, 420);
const READY: u64 = 2120;
/// Long enough to look at the picture before its message.
const TURN_AFTER: u64 = 2400;
const TURN: u64 = 360;

pub struct Postcard {
    sheet: Sheet,
    front: ContainerVisual,
    back: ContainerVisual,
    /// The card at rest and the way to the album, in the window.
    card: RECT,
    album: RECT,
    ready: Instant,
    /// Whether it shows its back.
    turned: bool,
}

/// The whole pixels of a cell: the art stays crisp, and the window fits in
/// `room` pixels of height.
pub(super) fn cell(scale: f32, room: f32) -> f32 {
    (CELL * scale)
        .round()
        .min((room / CANVAS.1).floor())
        .max(1.0)
}

impl Postcard {
    /// `from` is where the mascot stands, and `motion` whether to play the
    /// opening.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        gfx: &Gfx,
        card: Card,
        character: MascotCharacter,
        from: Spot,
        screen: RECT,
        scale: f32,
        motion: bool,
    ) -> Result<Self> {
        let cell = cell(scale, (screen.bottom - screen.top) as f32 * 0.8);
        let mut sheet = Sheet::new(gfx, from, (CANVAS.0 * cell, CANVAS.1 * cell), screen)?;
        let art = Art { gfx, cell };
        let front = art.front(card, character)?;
        let back = art.back(card, character)?;
        art.show(&back, false)?;
        let paper = art.layer(CARD, left_of_card(), CARD_TOP)?;
        paper.Children()?.InsertAtTop(&front)?;
        paper.Children()?.InsertAtTop(&back)?;
        let album = art.layer(ALBUM, (CANVAS.0 - ALBUM.0) / 2.0, ALBUM_TOP)?;
        art.paper(&album, (0.0, 0.0), ALBUM)?;
        let name = (2.0, 0.0, ALBUM.0 - 4.0, ALBUM.1);
        art.text(&album, strings::album(), name, 4.8, 0.9)?;
        if motion {
            let mouth = Vector2::new(
                (from.at.x - sheet.corner.0) as f32,
                (from.at.y - sheet.corner.1) as f32,
            );
            art.play_opening(&sheet.root, &paper, mouth, false)?;
            art.fade(&album, SETTLE, true)?;
        } else {
            sheet.root.Children()?.InsertAtTop(&paper)?;
        }
        sheet.root.Children()?.InsertAtTop(&album)?;
        let area = |x: f32, y: f32, size: (f32, f32)| RECT {
            left: (x * cell) as i32,
            top: (y * cell) as i32,
            right: ((x + size.0) * cell) as i32,
            bottom: ((y + size.1) * cell) as i32,
        };
        let opening = if motion { READY } else { 0 };
        sheet.turn_after(Some(TURN_AFTER + opening));
        sheet.show();
        Ok(Self {
            sheet,
            front,
            back,
            card: area(left_of_card(), CARD_TOP, CARD),
            album: area((CANVAS.0 - ALBUM.0) / 2.0, ALBUM_TOP, ALBUM),
            ready: Instant::now() + Duration::from_millis(opening),
            turned: false,
        })
    }

    /// The secret golden completion postcard: gilded stationery, pixelated
    /// snapshot of the user's own desktop, royal crown on the mascot, golden
    /// shimmer sweep, and GPU pixel-art confetti when `motion` is enabled.
    #[allow(clippy::too_many_arguments)]
    pub fn open_finale(
        gfx: &Gfx,
        date: (i32, u32, u32),
        scene: &IconImage,
        character: MascotCharacter,
        from: Spot,
        screen: RECT,
        scale: f32,
        motion: bool,
    ) -> Result<Self> {
        let cell = cell(scale, (screen.bottom - screen.top) as f32 * 0.8);
        let mut sheet = Sheet::new(gfx, from, (CANVAS.0 * cell, CANVAS.1 * cell), screen)?;
        let art = Art { gfx, cell };
        let front = art.front_finale(scene, character, motion)?;
        let back = art.back_finale(date, character)?;
        art.show(&back, false)?;
        let paper = art.layer(CARD, left_of_card(), CARD_TOP)?;
        paper.Children()?.InsertAtTop(&front)?;
        paper.Children()?.InsertAtTop(&back)?;
        let album = art.layer(ALBUM, (CANVAS.0 - ALBUM.0) / 2.0, ALBUM_TOP)?;
        art.paper(&album, (0.0, 0.0), ALBUM)?;
        let name = (2.0, 0.0, ALBUM.0 - 4.0, ALBUM.1);
        art.text(&album, strings::album(), name, 4.8, 0.9)?;
        if motion {
            let mouth = Vector2::new(
                (from.at.x - sheet.corner.0) as f32,
                (from.at.y - sheet.corner.1) as f32,
            );
            art.play_opening(&sheet.root, &paper, mouth, true)?;
            art.fade(&album, SETTLE, true)?;
        } else {
            sheet.root.Children()?.InsertAtTop(&paper)?;
        }
        sheet.root.Children()?.InsertAtTop(&album)?;
        let area = |x: f32, y: f32, size: (f32, f32)| RECT {
            left: (x * cell) as i32,
            top: (y * cell) as i32,
            right: ((x + size.0) * cell) as i32,
            bottom: ((y + size.1) * cell) as i32,
        };
        let opening = if motion { READY } else { 0 };
        sheet.turn_after(Some(TURN_AFTER + 600 + opening));
        sheet.show();
        Ok(Self {
            sheet,
            front,
            back,
            card: area(left_of_card(), CARD_TOP, CARD),
            album: area((CANVAS.0 - ALBUM.0) / 2.0, ALBUM_TOP, ALBUM),
            ready: Instant::now() + Duration::from_millis(opening),
            turned: false,
        })
    }

    /// Without it, it is about to close.
    pub fn has_keyboard(&self) -> bool {
        self.sheet.has_keyboard()
    }

    pub fn hwnd(&self) -> HWND {
        self.sheet.hwnd
    }

    pub fn handle(&mut self, gfx: &Gfx, event: Event) -> Result<Next> {
        match event {
            Event::Close => return Ok(Next::Close),
            Event::FocusLost if self.sheet.lost_focus() => return Ok(Next::Close),
            Event::Turn if !self.turned => self.turn(gfx)?,
            Event::FocusLost | Event::Turn | Event::Page(_) => {}
            // The envelope is still opening.
            Event::Click(..) if Instant::now() < self.ready => {}
            Event::Click(x, y) if within(self.card, x, y) => self.turn(gfx)?,
            Event::Click(x, y) if within(self.album, x, y) => return Ok(Next::Album),
            Event::Click(..) => return Ok(Next::Close),
        }
        Ok(Next::Stay)
    }

    fn turn(&mut self, gfx: &Gfx) -> Result<()> {
        self.sheet.turn_after(None);
        self.turned = !self.turned;
        let (hides, shows) = if self.turned {
            (&self.front, &self.back)
        } else {
            (&self.back, &self.front)
        };
        let whole = Vector3::new(1.0, 1.0, 1.0);
        let edge = Vector3::new(0.0, 1.0, 1.0);
        let art = Art { gfx, cell: 1.0 };
        art.scale(hides, (0, TURN / 2), whole, edge)?;
        art.scale(shows, (TURN / 2, TURN / 2), edge, whole)
    }
}

fn within(area: RECT, x: f32, y: f32) -> bool {
    (area.left..area.right).contains(&(x as i32)) && (area.top..area.bottom).contains(&(y as i32))
}

/// Korean breaks lines at its spaces, not between any two syllables as
/// DirectWrite does: a word joiner holds each word together, and shortcuts
/// as Ctrl+Z.
fn whole_words(text: &str) -> String {
    let hangul = |c: char| matches!(c, '\u{ac00}'..='\u{d7a3}');
    let mut whole = String::with_capacity(text.len());
    let mut last = ' ';
    for c in text.chars() {
        let korean = (hangul(last) && !c.is_whitespace()) || (hangul(c) && !last.is_whitespace());
        if korean || c == '+' {
            whole.push('\u{2060}');
        }
        whole.push(c);
        last = c;
    }
    whole
}

fn left_of_card() -> f32 {
    (CANVAS.0 - CARD.0) / 2.0
}

fn span((_, length): (u64, u64)) -> TimeSpan {
    ticks(length)
}

fn ticks(ms: u64) -> TimeSpan {
    TimeSpan {
        Duration: ms as i64 * 10_000,
    }
}

/// Draws the pieces, `cell` pixels a cell.
pub(super) struct Art<'a> {
    pub gfx: &'a Gfx,
    pub cell: f32,
}

macro_rules! paper {
    ($file:literal) => {
        &decode(include_bytes!(concat!(
            "../../../../assets/postcards/",
            $file,
            ".png"
        )))?
    };
}

impl Art<'_> {
    /// An empty layer, sized and placed in cells, that turns on its middle.
    pub fn layer(&self, size: (f32, f32), x: f32, y: f32) -> Result<ContainerVisual> {
        let layer = self.gfx.compositor.CreateContainerVisual()?;
        let size = Vector2::new(size.0 * self.cell, size.1 * self.cell);
        layer.SetSize(size)?;
        layer.SetCenterPoint(Vector3::new(size.X / 2.0, size.Y / 2.0, 0.0))?;
        layer.SetOffset(Vector3::new(x * self.cell, y * self.cell, 0.0))?;
        Ok(layer)
    }

    /// `image`, a pixel of it a cell, at a place in cells of `layer`.
    pub(super) fn picture(
        &self,
        layer: &ContainerVisual,
        image: &IconImage,
        x: f32,
        y: f32,
    ) -> Result<ContainerVisual> {
        let brush = self.image(image)?;
        brush.SetBitmapInterpolationMode(CompositionBitmapInterpolationMode::NearestNeighbor)?;
        self.fill(
            layer,
            &brush.cast()?,
            (x, y),
            (image.width as f32, image.height as f32),
        )
    }

    /// `image`, smaller than its own size.
    pub fn thumbnail(
        &self,
        layer: &ContainerVisual,
        image: &IconImage,
        at: (f32, f32),
        size: (f32, f32),
    ) -> Result<()> {
        self.fill(layer, &self.image(image)?.cast()?, at, size)?;
        Ok(())
    }

    fn image(&self, image: &IconImage) -> Result<CompositionSurfaceBrush> {
        let surface = self.gfx.image_surface(image)?;
        let brush = self
            .gfx
            .compositor
            .CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::Fill)?;
        Ok(brush)
    }

    /// A plain rectangle.
    pub fn block(
        &self,
        layer: &ContainerVisual,
        at: (f32, f32),
        size: (f32, f32),
        color: Color,
    ) -> Result<()> {
        let brush = self.gfx.compositor.CreateColorBrushWithColor(color)?;
        self.fill(layer, &brush.cast()?, at, size)?;
        Ok(())
    }

    /// A sheet of the cards' paper, its corners cut by a cell.
    pub fn paper(
        &self,
        layer: &ContainerVisual,
        (x, y): (f32, f32),
        (width, height): (f32, f32),
    ) -> Result<()> {
        for (inset, color) in [(0.0, BORDER), (1.0, PAPER)] {
            for (dx, dy) in [(1.0, 0.0), (0.0, 1.0)] {
                let (dx, dy) = (inset + dx, inset + dy);
                let size = (width - 2.0 * dx, height - 2.0 * dy);
                self.block(layer, (x + dx, y + dy), size, color)?;
            }
        }
        Ok(())
    }

    fn fill(
        &self,
        layer: &ContainerVisual,
        brush: &CompositionBrush,
        (x, y): (f32, f32),
        (width, height): (f32, f32),
    ) -> Result<ContainerVisual> {
        let sprite = self.gfx.compositor.CreateSpriteVisual()?;
        sprite.SetBrush(brush)?;
        sprite.SetSize(Vector2::new(width * self.cell, height * self.cell))?;
        sprite.SetOffset(Vector3::new(x * self.cell, y * self.cell, 0.0))?;
        layer.Children()?.InsertAtTop(&sprite)?;
        Ok(sprite.cast()?)
    }

    /// `text` in a box given in cells, with the largest letters that fit.
    pub fn text(
        &self,
        layer: &ContainerVisual,
        text: &str,
        (x, y, width, height): (f32, f32, f32, f32),
        largest: f32,
        opacity: f32,
    ) -> Result<()> {
        // Sizes in cells, as everything here.
        let fonts: Vec<f32> = (0..5)
            .map(|step| (largest - step as f32 * 0.55) * self.cell)
            .collect();
        let LabelBrush {
            brush,
            width,
            height,
        } = self.gfx.paragraph_brush(
            &whole_words(text),
            (width * self.cell, height * self.cell),
            &fonts,
            Ink::Dark,
        )?;
        let sprite = self.gfx.compositor.CreateSpriteVisual()?;
        sprite.SetBrush(&brush)?;
        sprite.SetSize(Vector2::new(width, height))?;
        sprite.SetOffset(Vector3::new(x * self.cell, y * self.cell, 0.0))?;
        sprite.SetOpacity(opacity)?;
        layer.Children()?.InsertAtTop(&sprite)?;
        Ok(())
    }

    fn front(&self, card: Card, character: MascotCharacter) -> Result<ContainerVisual> {
        let layer = self.layer(CARD, 0.0, 0.0)?;
        self.picture(&layer, paper!("card-front"), 0.0, 0.0)?;
        let border = (CARD.0 - SCENE.0 as f32) / 2.0;
        self.picture(&layer, &card.scene.image()?, border, border)?;
        let traveller = mascot::portrait(character);
        self.picture(
            &layer,
            &traveller,
            ((CARD.0 - traveller.width as f32) / 2.0).round(),
            CARD.1 - 6.0 - traveller.height as f32,
        )?;
        Ok(layer)
    }

    fn back(&self, card: Card, character: MascotCharacter) -> Result<ContainerVisual> {
        let layer = self.layer(CARD, 0.0, 0.0)?;
        self.picture(&layer, paper!("card-back"), 0.0, 0.0)?;
        // Standing on the grass of the stamp.
        let face = mascot::portrait(character);
        self.picture(
            &layer,
            &face,
            (97.0 - face.width as f32 / 2.0).round(),
            41.0 - face.height as f32,
        )?;
        let (title, message) = card.text();
        self.text(
            &layer,
            &short_date(card.date),
            (57.0, 15.0, 17.0, 18.0),
            5.0,
            0.7,
        )?;
        self.text(&layer, title, (4.0, 7.0, 31.0, 34.0), 5.6, 1.0)?;
        self.text(&layer, message, (7.0, 46.0, 106.0, 25.0), 6.2, 0.95)?;
        self.text(
            &layer,
            card.note(character),
            (7.0, 73.0, 106.0, 15.0),
            4.8,
            0.65,
        )?;
        Ok(layer)
    }

    fn front_finale(
        &self,
        scene: &IconImage,
        character: MascotCharacter,
        motion: bool,
    ) -> Result<ContainerVisual> {
        let layer = self.layer(CARD, 0.0, 0.0)?;
        let gilded = finale::gild_card_frame(paper!("card-front"));
        self.picture(&layer, &gilded, 0.0, 0.0)?;
        let border = (CARD.0 - SCENE.0 as f32) / 2.0;
        self.picture(&layer, scene, border, border)?;
        let traveller = mascot::portrait(character);
        let mascot_x = ((CARD.0 - traveller.width as f32) / 2.0).round();
        let mascot_y = CARD.1 - 6.0 - traveller.height as f32;
        self.picture(&layer, &traveller, mascot_x, mascot_y)?;
        let crown = finale::crown_sprite();
        let crown_x = ((CARD.0 - crown.width as f32) / 2.0).round();
        let crown_y = (mascot_y - crown.height as f32 + 1.0).max(border + 1.0);
        self.picture(&layer, &crown, crown_x, crown_y)?;
        if motion {
            self.play_gold_shimmer(&layer)?;
        }
        Ok(layer)
    }

    fn back_finale(
        &self,
        date: (i32, u32, u32),
        character: MascotCharacter,
    ) -> Result<ContainerVisual> {
        let layer = self.layer(CARD, 0.0, 0.0)?;
        let gilded = finale::gild_card_frame(paper!("card-back"));
        self.picture(&layer, &gilded, 0.0, 0.0)?;
        let face = mascot::portrait(character);
        let face_x = (97.0 - face.width as f32 / 2.0).round();
        let face_y = 41.0 - face.height as f32;
        self.picture(&layer, &face, face_x, face_y)?;
        let crown = finale::crown_sprite();
        let crown_x = (97.0 - crown.width as f32 / 2.0).round();
        let crown_y = (face_y - crown.height as f32 + 1.0).max(5.0);
        self.picture(&layer, &crown, crown_x, crown_y)?;
        let (title, message, note) = strings::finale();
        self.text(
            &layer,
            &short_date(date),
            (57.0, 15.0, 17.0, 18.0),
            5.0,
            0.7,
        )?;
        self.text(&layer, title, (4.0, 7.0, 31.0, 34.0), 5.6, 1.0)?;
        self.text(&layer, message, (7.0, 46.0, 106.0, 25.0), 6.2, 0.95)?;
        self.text(&layer, note, (7.0, 73.0, 106.0, 15.0), 4.8, 0.65)?;
        Ok(layer)
    }

    /// A single GPU-driven golden sheen gliding across the secret card as it settles.
    fn play_gold_shimmer(&self, card: &ContainerVisual) -> Result<()> {
        let clip = self
            .gfx
            .compositor
            .CreateInsetClipWithInsets(0.0, 0.0, 0.0, 0.0)?;
        card.SetClip(&clip)?;
        let sheen = self.gfx.compositor.CreateSpriteVisual()?;
        let brush = self.gfx.compositor.CreateColorBrushWithColor(Color {
            A: 72,
            R: 255,
            G: 244,
            B: 178,
        })?;
        sheen.SetBrush(&brush)?;
        sheen.SetSize(Vector2::new(18.0 * self.cell, (CARD.1 + 40.0) * self.cell))?;
        sheen.SetRotationAngleInDegrees(16.0)?;
        sheen.SetOpacity(0.0)?;
        card.Children()?.InsertAtTop(&sheen)?;

        let start = SETTLE.0 + 180;
        let duration = 820;
        let slide = self.gfx.compositor.CreateVector3KeyFrameAnimation()?;
        slide.InsertKeyFrame(0.0, Vector3::new(-32.0 * self.cell, -18.0 * self.cell, 0.0))?;
        slide.InsertKeyFrameWithEasingFunction(
            1.0,
            Vector3::new((CARD.0 + 28.0) * self.cell, -18.0 * self.cell, 0.0),
            &self.ease()?,
        )?;
        slide.SetDuration(ticks(duration))?;
        slide.SetDelayTime(ticks(start))?;
        slide.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        sheen.StartAnimation(h!("Offset"), &slide)?;

        let glow = self.gfx.compositor.CreateScalarKeyFrameAnimation()?;
        glow.InsertKeyFrame(0.0, 0.0)?;
        glow.InsertKeyFrame(0.25, 1.0)?;
        glow.InsertKeyFrame(0.75, 1.0)?;
        glow.InsertKeyFrame(1.0, 0.0)?;
        glow.SetDuration(ticks(duration))?;
        glow.SetDelayTime(ticks(start))?;
        glow.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        sheen.StartAnimation(h!("Opacity"), &glow)?;
        Ok(())
    }

    /// Launches 24 pixel-art confetti flakes from the envelope mouth on the GPU.
    fn play_confetti(&self, root: &ContainerVisual) -> Result<()> {
        let launch_y = ENVELOPE_TOP + 12.0;
        let ease = self.ease()?;
        for flake in finale::confetti_burst() {
            let sprite = self.gfx.compositor.CreateSpriteVisual()?;
            let brush = self.gfx.compositor.CreateColorBrushWithColor(flake.color)?;
            sprite.SetBrush(&brush)?;
            let w = flake.size.0 * self.cell;
            let h = flake.size.1 * self.cell;
            sprite.SetSize(Vector2::new(w, h))?;
            sprite.SetCenterPoint(Vector3::new(w / 2.0, h / 2.0, 0.0))?;
            sprite.SetOpacity(0.0)?;
            root.Children()?.InsertAtTop(&sprite)?;

            let start = RISE.0 + flake.delay;
            let origin = Vector3::new(flake.start_x * self.cell, launch_y * self.cell, 0.0);
            let peak = Vector3::new(
                (flake.start_x + flake.dx * 0.65) * self.cell,
                (launch_y - flake.lift).max(2.0) * self.cell,
                0.0,
            );
            let end = Vector3::new(
                (flake.start_x + flake.dx) * self.cell,
                (launch_y + flake.drop).min(CANVAS.1 - 4.0) * self.cell,
                0.0,
            );

            let move_anim = self.gfx.compositor.CreateVector3KeyFrameAnimation()?;
            move_anim.InsertKeyFrame(0.0, origin)?;
            move_anim.InsertKeyFrameWithEasingFunction(0.36, peak, &ease)?;
            move_anim.InsertKeyFrame(1.0, end)?;
            move_anim.SetDuration(ticks(flake.duration))?;
            move_anim.SetDelayTime(ticks(start))?;
            move_anim.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            sprite.StartAnimation(h!("Offset"), &move_anim)?;

            let spin_anim = self.gfx.compositor.CreateScalarKeyFrameAnimation()?;
            spin_anim.InsertKeyFrame(0.0, 0.0)?;
            spin_anim.InsertKeyFrame(1.0, flake.spin)?;
            spin_anim.SetDuration(ticks(flake.duration))?;
            spin_anim.SetDelayTime(ticks(start))?;
            spin_anim.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            sprite.StartAnimation(h!("RotationAngleInDegrees"), &spin_anim)?;

            let fade_anim = self.gfx.compositor.CreateScalarKeyFrameAnimation()?;
            fade_anim.InsertKeyFrame(0.0, 0.0)?;
            fade_anim.InsertKeyFrame(0.08, 1.0)?;
            fade_anim.InsertKeyFrame(0.72, 1.0)?;
            fade_anim.InsertKeyFrame(1.0, 0.0)?;
            fade_anim.SetDuration(ticks(flake.duration))?;
            fade_anim.SetDelayTime(ticks(start))?;
            fade_anim.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            sprite.StartAnimation(h!("Opacity"), &fade_anim)?;
        }
        Ok(())
    }

    fn show(&self, side: &ContainerVisual, shown: bool) -> Result<()> {
        side.SetScale(Vector3::new(if shown { 1.0 } else { 0.0 }, 1.0, 1.0))?;
        Ok(())
    }

    /// Everything around `card`, which ends alone in `root`. `mouth` is where
    /// the mascot holds the envelope, in the window.
    fn play_opening(
        &self,
        root: &ContainerVisual,
        card: &ContainerVisual,
        mouth: Vector2,
        golden: bool,
    ) -> Result<()> {
        let x = (CANVAS.0 - ENVELOPE.0) / 2.0;
        let behind = self.layer(ENVELOPE, x, ENVELOPE_TOP)?;
        let ahead = self.layer(ENVELOPE, x, ENVELOPE_TOP)?;
        let draw_sheet = |layer: &ContainerVisual,
                          img: &IconImage,
                          ox: f32,
                          oy: f32|
         -> Result<ContainerVisual> {
            if golden {
                self.picture(layer, &finale::gild_paper(img), ox, oy)
            } else {
                self.picture(layer, img, ox, oy)
            }
        };
        draw_sheet(&behind, paper!("envelope-back"), 0.0, 0.0)?;
        let lining = draw_sheet(&behind, paper!("flap-open"), 0.0, -FLAP)?;
        draw_sheet(&ahead, paper!("envelope-front"), 0.0, 0.0)?;
        let flap = draw_sheet(&ahead, paper!("flap-closed"), 0.0, 0.0)?;
        let seal_img = if golden {
            Some(finale::gild_seal(paper!("seal")))
        } else {
            None
        };
        let seal = match &seal_img {
            Some(gold) => self.picture(&ahead, gold, 50.5, 36.0)?,
            None => self.picture(&ahead, paper!("seal"), 50.5, 36.0)?,
        };
        let layers = root.Children()?;
        layers.InsertAtTop(&behind)?;
        layers.InsertAtTop(card)?;
        layers.InsertAtTop(&ahead)?;
        if golden {
            self.play_confetti(root)?;
        }

        let whole = Vector3::new(1.0, 1.0, 1.0);
        let folded = Vector3::new(1.0, 0.0, 1.0);
        // The envelope grows out of the mascot's hands.
        root.SetCenterPoint(Vector3::new(mouth.X, mouth.Y, 0.0))?;
        self.scale(root, GROW, Vector3::new(0.1, 0.1, 1.0), whole)?;
        // The flap turns on the envelope's edge, and its lining follows.
        self.fade(&seal, UNSEAL, false)?;
        self.scale(&flap, UNFOLD, whole, folded)?;
        lining.SetCenterPoint(Vector3::new(0.0, FLAP * self.cell, 0.0))?;
        self.scale(&lining, LINING, folded, whole)?;
        // The card, held inside, goes up and then takes the envelope's place.
        let at = |y: f32| Vector3::new(left_of_card() * self.cell, y * self.cell, 0.0);
        let inside = at(ENVELOPE_TOP + (ENVELOPE.1 - CARD.1) / 2.0);
        let out = at(1.0);
        self.slide(card, &[(RISE, inside, out), (SETTLE, out, at(CARD_TOP))])?;
        self.fade(&behind, LEAVE, false)?;
        self.fade(&ahead, LEAVE, false)
    }

    fn scale(
        &self,
        visual: &ContainerVisual,
        time: (u64, u64),
        from: Vector3,
        to: Vector3,
    ) -> Result<()> {
        let animation = self.gfx.compositor.CreateVector3KeyFrameAnimation()?;
        animation.InsertKeyFrame(0.0, from)?;
        animation.InsertKeyFrameWithEasingFunction(1.0, to, &self.ease()?)?;
        animation.SetDuration(span(time))?;
        animation.SetDelayTime(ticks(time.0))?;
        animation.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        visual.StartAnimation(&HSTRING::from("Scale"), &animation)?;
        Ok(())
    }

    fn fade(&self, visual: &ContainerVisual, time: (u64, u64), comes: bool) -> Result<()> {
        let animation = self.gfx.compositor.CreateScalarKeyFrameAnimation()?;
        let (from, to) = if comes { (0.0, 1.0) } else { (1.0, 0.0) };
        animation.InsertKeyFrame(0.0, from)?;
        animation.InsertKeyFrame(1.0, to)?;
        animation.SetDuration(span(time))?;
        animation.SetDelayTime(ticks(time.0))?;
        animation.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        visual.StartAnimation(h!("Opacity"), &animation)?;
        Ok(())
    }

    /// Goes through `legs` in one animation, waiting between them.
    fn slide(
        &self,
        visual: &ContainerVisual,
        legs: &[((u64, u64), Vector3, Vector3)],
    ) -> Result<()> {
        let animation = self.gfx.compositor.CreateVector3KeyFrameAnimation()?;
        let end = legs.last().map_or(1, |((at, length), ..)| at + length);
        let ease = self.ease()?;
        for &((start, length), from, to) in legs {
            let at = |ms: u64| ms as f32 / end as f32;
            animation.InsertKeyFrame(at(start), from)?;
            animation.InsertKeyFrameWithEasingFunction(at(start + length), to, &ease)?;
        }
        if let Some((_, from, _)) = legs.first() {
            animation.InsertKeyFrame(0.0, *from)?;
        }
        animation.SetDuration(ticks(end))?;
        visual.StartAnimation(h!("Offset"), &animation)?;
        Ok(())
    }

    fn ease(&self) -> Result<windows::UI::Composition::CubicBezierEasingFunction> {
        Ok(self
            .gfx
            .compositor
            .CreateCubicBezierEasingFunction(Vector2::new(0.3, 0.0), Vector2::new(0.2, 1.0))?)
    }
}

#[cfg(test)]
#[path = "window/tests.rs"]
mod tests;

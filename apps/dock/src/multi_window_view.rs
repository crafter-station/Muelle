//! Window picker for Dock hover and the optional active-app overview. DWM owns
//! the live previews; the dock draws cards
//! and titles without capturing or retaining the contents of other windows.

mod overview_layout;
mod peek;

use std::{
    sync::atomic::{AtomicIsize, Ordering},
    time::{Duration, Instant},
};

use anyhow::Result;
use muelle_core::frame::DockEdge;
use muelle_shell::{system::animations_enabled, tracker};
use windows::{
    UI::{
        Color,
        Composition::{
            CompositionSurfaceBrush, ContainerVisual, Desktop::DesktopWindowTarget, SpriteVisual,
        },
    },
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, WinRT::Composition::ICompositorDesktopInterop},
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetForegroundWindow,
                HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, MA_NOACTIVATE, RegisterClassW,
                SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetTimer,
                SetWindowPos, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP,
                WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
                WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_POPUP,
            },
        },
    },
    core::{Interface, w},
};
use windows_numerics::{Vector2, Vector3};

use crate::{
    app,
    gfx::{Gfx, Ink},
    overview_backdrop::Backdrop,
    scene::Theme,
    strings::text,
    thumbnails::Thumbnails,
};

const TIMER: usize = 1;
const PADDING: f32 = 6.0;
const GAP: f32 = 6.0;
const CARD_WIDTH: f32 = 216.0;
const CARD_HEIGHT: f32 = 152.0;
const HEADER: f32 = 24.0;
const CAPTION_HEIGHT: f32 = 30.0;
const OVERVIEW_CAPTION: f32 = 24.0;
const CAPTION_INSET: f32 = 8.0;
const PREVIEW_INSET: f32 = 4.0;
const CLOSE_BUTTON_GAP: f32 = 4.0;
const OPEN_SECONDS: f32 = 0.2;
const OVERVIEW_OPEN_SECONDS: f32 = 0.32;
const OVERVIEW_SHADE_SECONDS: f32 = 0.18;
const OVERVIEW_CLOSE_SECONDS: f32 = 0.27;
const LEAVE_DELAY: Duration = Duration::from_millis(400);
static OVERVIEW_WINDOW: AtomicIsize = AtomicIsize::new(0);

pub fn is_overview_window(hwnd: HWND) -> bool {
    hwnd.0 as isize != 0 && OVERVIEW_WINDOW.load(Ordering::Relaxed) == hwnd.0 as isize
}

/// Pure layout shared by rendering and hit testing, including negative-origin
/// monitors. Overflow is paged instead of shrinking previews to unreadable sizes.
struct MultiWindowLayout {
    screen: RECT,
    bounds: RECT,
    cards: Vec<RECT>,
    per_page: usize,
    /// The screen edge the dock is on: the view opens away from it.
    edge: DockEdge,
}

impl MultiWindowLayout {
    fn new(screen: RECT, anchor: RECT, edge: DockEdge, scale: f32, count: usize) -> Self {
        let gap = (10.0 * scale) as i32;
        // On a side dock the row of previews sits beside the icon, in the
        // width left between the dock and the far side of the screen.
        let room = match edge {
            DockEdge::Bottom => screen.right - screen.left,
            DockEdge::Left => screen.right - anchor.right - gap,
            DockEdge::Right => anchor.left - gap - screen.left,
        };
        let available = (room as f32 - 32.0 * scale).max(1.0);
        let per_page = (((available - 2.0 * PADDING * scale + GAP * scale)
            / ((CARD_WIDTH + GAP) * scale)) as usize)
            .clamp(1, 5);
        let shown = count.min(per_page);
        let header = if count > per_page { HEADER } else { 0.0 };
        let card_width = (CARD_WIDTH * scale).min((available - 2.0 * PADDING * scale).max(1.0));
        let width = (2.0 * PADDING * scale
            + shown as f32 * card_width
            + shown.saturating_sub(1) as f32 * GAP * scale)
            .ceil() as i32;
        let height = ((2.0 * PADDING + header + CARD_HEIGHT) * scale).ceil() as i32;
        let middle_y = (anchor.top + (anchor.bottom - anchor.top) / 2) - height / 2;
        let beside_top = middle_y.clamp(screen.top, (screen.bottom - height).max(screen.top));
        let (left, top) = match edge {
            DockEdge::Bottom => (
                ((anchor.left + (anchor.right - anchor.left) / 2) - width / 2)
                    .clamp(screen.left, (screen.right - width).max(screen.left)),
                (anchor.top - height - gap).max(screen.top),
            ),
            DockEdge::Left => ((anchor.right + gap).min(screen.right - width), beside_top),
            DockEdge::Right => ((anchor.left - gap - width).max(screen.left), beside_top),
        };
        let cards = (0..shown)
            .map(|index| {
                let x = PADDING * scale + index as f32 * (card_width + GAP * scale);
                let y = (PADDING + header) * scale;
                RECT {
                    left: x.round() as i32,
                    top: y.round() as i32,
                    right: (x + card_width).round() as i32,
                    bottom: (y + CARD_HEIGHT * scale).round() as i32,
                }
            })
            .collect();
        Self {
            screen,
            bounds: RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
            cards,
            per_page,
            edge,
        }
    }

    fn hit(&self, point: POINT) -> Option<usize> {
        self.cards.iter().position(|rect| contains(*rect, point))
    }

    fn hit_close(&self, point: POINT, scale: f32) -> Option<usize> {
        self.cards.iter().position(|rect| {
            let card_rect = muelle_core::layout::Rect {
                x: rect.left as f32,
                y: rect.top as f32,
                width: (rect.right - rect.left) as f32,
                height: (rect.bottom - rect.top) as f32,
            };
            let bounds = muelle_core::preview::close_button_bounds(card_rect, scale);
            muelle_core::preview::contains(
                bounds.hit,
                muelle_core::preview::Point {
                    x: point.x as f32,
                    y: point.y as f32,
                },
            )
        })
    }

    fn keeps_open(&self, anchor: RECT, point: POINT) -> bool {
        if contains(self.bounds, point) || contains(anchor, point) {
            return true;
        }
        // Widen towards the whole picker: a diagonal path to an outer card
        // must stay connected, even when the picker is clamped to a screen edge.
        // The narrow end still belongs only to the source icon.
        match self.edge {
            DockEdge::Bottom => in_handoff(
                (point.x, point.y),
                (anchor.left, anchor.right),
                (self.bounds.left, self.bounds.right),
                (anchor.top, self.bounds.bottom),
            ),
            DockEdge::Left => in_handoff(
                (point.y, point.x),
                (anchor.top, anchor.bottom),
                (self.bounds.top, self.bounds.bottom),
                (anchor.right, self.bounds.left),
            ),
            DockEdge::Right => in_handoff(
                (point.y, point.x),
                (anchor.top, anchor.bottom),
                (self.bounds.top, self.bounds.bottom),
                (anchor.left, self.bounds.right),
            ),
        }
    }
}

fn in_handoff(
    point: (i32, i32),
    source: (i32, i32),
    picker: (i32, i32),
    faces: (i32, i32),
) -> bool {
    let distance = f64::from(faces.1) - f64::from(faces.0);
    if distance == 0.0 {
        return false;
    }
    let t = (f64::from(point.1) - f64::from(faces.0)) / distance;
    if !(0.0..=1.0).contains(&t) {
        return false;
    }
    let left = f64::from(source.0) + (f64::from(picker.0) - f64::from(source.0)) * t;
    let right = f64::from(source.1) + (f64::from(picker.1) - f64::from(source.1)) * t;
    f64::from(point.0) >= left && f64::from(point.0) < right
}

fn contains(rect: RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

fn ease_out(progress: f32) -> f32 {
    1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3)
}

// Accelerate briefly before settling. The compact hover picker retains its
// original ease-out, which would move a full-screen window too far on frame one.
fn overview_motion(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t) + 2.0 * t * t * (1.0 - t).powi(2)
}

fn closing_value(start: f32, progress: f32) -> f32 {
    start * (1.0 - overview_motion(progress))
}

fn next_keyboard_card(cards: &[RECT], current: usize, key: usize) -> usize {
    if cards.is_empty() {
        return 0;
    }
    let current = current.min(cards.len() - 1);
    if key == 0x09 {
        return (current + 1) % cards.len();
    }
    let center = |r: &RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (x, y) = center(&cards[current]);
    cards
        .iter()
        .enumerate()
        .filter_map(|(i, rect)| {
            let (cx, cy) = center(rect);
            let dx = i64::from(cx - x);
            let dy = i64::from(cy - y);
            let (primary, secondary) = match key {
                0x25 if dx < 0 => (-dx, dy.abs()),
                0x27 if dx > 0 => (dx, dy.abs()),
                0x26 if dy < 0 => (-dy, dx.abs()),
                0x28 if dy > 0 => (dy, dx.abs()),
                _ => return None,
            };
            Some((primary * primary + 2 * secondary * secondary, i))
        })
        .min()
        .map_or(current, |(_, i)| i)
}

/// The thumbnail starts below the shared title/close-button row.
fn thumbnail_top_inset(scale: f32) -> f32 {
    let close = muelle_core::preview::close_button_bounds(
        muelle_core::layout::Rect {
            x: 0.0,
            y: 0.0,
            width: CARD_WIDTH,
            height: CARD_HEIGHT,
        },
        scale,
    );
    (CAPTION_HEIGHT * scale)
        .max(close.visual.y + close.visual.height + CLOSE_BUTTON_GAP * scale.max(0.5))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultiWindowAction {
    Activate(isize),
    Close(isize),
    Dismiss,
}

struct Card {
    root: ContainerVisual,
    highlight: SpriteVisual,
    close: Option<CloseButton>,
    flight: Option<Flight>,
}

struct CloseButton {
    close_btn: SpriteVisual,
    close_normal_brush: CompositionSurfaceBrush,
    close_hover_brush: CompositionSurfaceBrush,
}

/// Both endpoints are in physical pixels relative to the overlay. Resolve them
/// once per page, so closing retraces the same path without querying windows
/// on every frame. The source windows themselves never move.
struct Flight {
    origin: RECT,
    target: RECT,
    fade: bool,
    shadow: SpriteVisual,
}

fn local_origin(source: Option<RECT>, screen: RECT, target: RECT) -> (RECT, bool) {
    if let Some(r) = source
        && r.left < screen.right
        && r.right > screen.left
        && r.top < screen.bottom
        && r.bottom > screen.top
        && r.left < r.right
        && r.top < r.bottom
    {
        // Do not crop a partially visible or maximized frame. DWM clips the
        // destination itself without distorting the thumbnail's aspect ratio.
        return (
            RECT {
                left: r.left - screen.left,
                top: r.top - screen.top,
                right: r.right - screen.left,
                bottom: r.bottom - screen.top,
            },
            false,
        );
    }
    // Minimized windows and windows on another monitor have no visible start
    // here. Fade them up from a smaller version of their own slot.
    let dx = (target.right - target.left) / 8;
    let dy = (target.bottom - target.top) / 8;
    (
        RECT {
            left: target.left + dx,
            right: target.right - dx,
            top: target.top + dy,
            bottom: target.bottom - dy,
        },
        true,
    )
}

fn flight_rect(origin: RECT, target: RECT, t: f32) -> RECT {
    let lerp = |from: i32, to: i32| from + ((to - from) as f32 * t).round() as i32;
    let left = lerp(origin.left, target.left);
    let top = lerp(origin.top, target.top);
    RECT {
        left,
        top,
        right: lerp(origin.right, target.right).max(left + 1),
        bottom: lerp(origin.bottom, target.bottom).max(top + 1),
    }
}

pub struct MultiWindowView {
    pub app_id: String,
    hwnd: HWND,
    target: Option<DesktopWindowTarget>,
    thumbnails: Thumbnails,
    windows: Vec<isize>,
    layout: MultiWindowLayout,
    anchor: RECT,
    /// Whether the dock has the pointer on the icon. For the dock that reaches
    /// the screen edge, past `anchor`: closing there would only make it open
    /// the view again, over and over.
    on_icon: bool,
    /// Explicitly opened by the touchpad shortcut, not by pointer hover.
    pub(crate) persistent: bool,
    scale: f32,
    theme: Theme,
    page: usize,
    cards: Vec<Card>,
    shade: Option<SpriteVisual>,
    backdrop: Option<Backdrop>,
    pub(crate) pending_activation: Option<isize>,
    page_label: Option<SpriteVisual>,
    opened: Instant,
    shade_started: Instant,
    closing: Option<(Instant, f32, f32)>,
    animated: bool,
    left_at: Option<Instant>,
    pressed: Option<usize>,
    pressed_background: bool,
    keyboard_selection: Option<usize>,
    close_hovered: Option<usize>,
    close_pressed: Option<usize>,
    mouse_was_down: bool,
    foreground: isize,
    peek_dwell: peek::Dwell,
    peek: Option<peek::Preview>,
    /// The card lit when the opened view was last drawn. Once open, only that
    /// changes what it shows, so a tick that finds it the same touches
    /// nothing: no composition batch and no DWM work while the view rests.
    drawn: Option<Option<usize>>,
}

/// Where the view opens: the app's icon and display, and the screen edge
/// the dock is on.
pub struct Anchor {
    pub icon: RECT,
    pub screen: RECT,
    pub edge: DockEdge,
}

impl MultiWindowView {
    pub fn refresh_backdrops(&self, gfx: &Gfx) -> Result<()> {
        if let Some(target) = &self.target {
            gfx.refresh_window_backdrops(self.hwnd, &target.Root()?.cast()?)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        gfx: &Gfx,
        app_id: String,
        windows: Vec<isize>,
        at: &Anchor,
        scale: f32,
        theme: Theme,
    ) -> Result<Self> {
        Self::show_mode(gfx, app_id, windows, at, scale, theme, false)
    }

    pub fn show_expose(
        gfx: &Gfx,
        app_id: String,
        windows: Vec<isize>,
        at: &Anchor,
        scale: f32,
        theme: Theme,
    ) -> Result<Self> {
        Self::show_mode(gfx, app_id, windows, at, scale, theme, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn show_mode(
        gfx: &Gfx,
        app_id: String,
        windows: Vec<isize>,
        at: &Anchor,
        scale: f32,
        theme: Theme,
        persistent: bool,
    ) -> Result<Self> {
        // SAFETY: Class and window belong to this UI thread. Once created,
        // `view` owns the HWND even if subsequent graphics setup fails.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = w!("MuelleMultiWindowView");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(multi_window_view_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: class,
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                w!("Muelle window previews"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        let mut view = Self {
            app_id,
            hwnd,
            target: None,
            thumbnails: Thumbnails::new(hwnd),
            layout: if persistent {
                MultiWindowLayout::expose(at.screen, at.edge, scale, windows.len())
            } else {
                MultiWindowLayout::new(at.screen, at.icon, at.edge, scale, windows.len())
            },
            windows,
            anchor: at.icon,
            on_icon: false,
            persistent,
            scale,
            theme,
            page: 0,
            cards: Vec::new(),
            shade: None,
            backdrop: if persistent {
                Backdrop::new(hwnd, at.screen)
            } else {
                None
            },
            pending_activation: None,
            page_label: None,
            opened: Instant::now(),
            shade_started: Instant::now(),
            closing: None,
            drawn: None,
            animated: animations_enabled(),
            left_at: None,
            pressed: None,
            pressed_background: false,
            keyboard_selection: None,
            close_hovered: None,
            close_pressed: None,
            mouse_was_down: false,
            foreground: tracker::foreground_window(),
            peek_dwell: peek::Dwell::default(),
            peek: None,
        };
        if persistent {
            OVERVIEW_WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        }
        // Match the dock's native backdrop setup. Unsupported Windows versions
        // fall back to an opaque tint.
        let _ = muelle_shell::system::enable_host_backdrop(hwnd.0 as isize);
        // SAFETY: This process owns the top-level destination window.
        view.target = Some(unsafe {
            gfx.compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(hwnd, true)?
        });
        view.rebuild(gfx)?;
        // Start both animations after the potentially expensive first thumbnail setup.
        view.shade_started = view.opened;
        let bounds = view.layout.bounds;
        // SAFETY: Show our window without stealing focus from the active app.
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            SetTimer(Some(hwnd), TIMER, if persistent { 60 } else { 16 }, None);
        }
        view.update()?;
        Ok(view)
    }

    pub fn matches(&self, windows: &[isize]) -> bool {
        self.windows.len() == windows.len()
            && self.windows.iter().all(|hwnd| windows.contains(hwnd))
    }

    /// Called after the view is installed in App, while handling the user's hotkey.
    pub fn focus_overview(&self) -> bool {
        // SAFETY: The view owns this live HWND and Windows may refuse activation.
        unsafe { SetForegroundWindow(self.hwnd).as_bool() }
    }

    pub fn owns_foreground(&self, foreground: isize) -> bool {
        self.persistent && self.hwnd.0 as isize == foreground
    }

    pub fn focus_on_drop(&mut self, hwnd: isize) {
        self.foreground = hwnd;
    }

    /// Start a short exit for explicit dismissal. External focus changes and
    /// application shutdown still close immediately.
    pub fn begin_dismiss(&mut self) -> Result<bool> {
        if !self.persistent || !self.animated {
            return Ok(false);
        }
        if self.closing.is_none() {
            // DWM stacks the last registered preview on top. Change only the
            // selected relationship before the windows start overlapping.
            if let Some(selected) = self.pending_activation {
                let shown = &self.windows[self.page..self.page + self.cards.len()];
                let others: Vec<_> = shown.iter().copied().filter(|&h| h != selected).collect();
                self.thumbnails.sync(&others);
                self.thumbnails.sync(shown);
            }
            let cards = overview_motion(self.open_progress());
            let shade =
                ease_out(self.shade_started.elapsed().as_secs_f32() / OVERVIEW_SHADE_SECONDS);
            self.closing = Some((Instant::now(), cards, shade));
            self.drawn = None;
            self.update()?;
        }
        Ok(true)
    }

    pub fn pointer_moved(&mut self) -> Result<()> {
        if self.closing.is_some() {
            return Ok(());
        }
        if self.keyboard_selection.take().is_some() {
            self.drawn = None;
            self.update()?;
        }
        Ok(())
    }

    pub fn key(&mut self, gfx: &Gfx, key: usize) -> Result<Option<MultiWindowAction>> {
        if !self.persistent || self.closing.is_some() {
            return Ok(None);
        }
        let selected = self
            .keyboard_selection
            .or(self.drawn.flatten())
            .unwrap_or(0);
        match key {
            0x1B => return Ok(Some(MultiWindowAction::Dismiss)), // Escape
            0x0D => {
                return Ok(self
                    .windows
                    .get(self.page + selected)
                    .copied()
                    .map(MultiWindowAction::Activate));
            }
            0x21 => {
                self.scroll(gfx, true)?;
                self.keyboard_selection = Some(0);
            }
            0x22 => {
                self.scroll(gfx, false)?;
                self.keyboard_selection = Some(0);
            }
            0x25..=0x28 | 0x09 => {
                self.keyboard_selection =
                    Some(next_keyboard_card(&self.layout.cards, selected, key));
            }
            _ => return Ok(None),
        }
        self.drawn = None;
        self.update()?;
        Ok(None)
    }

    fn local_cursor(&self) -> Result<POINT> {
        let mut point = POINT::default();
        // SAFETY: Valid output buffer for a read-only query.
        unsafe {
            GetCursorPos(&mut point)?;
        }
        point.x -= self.layout.bounds.left;
        point.y -= self.layout.bounds.top;
        Ok(point)
    }

    fn rebuild(&mut self, gfx: &Gfx) -> Result<()> {
        self.clear_peek();
        // A page or window-list change invalidates card indices. A release
        // after that change must not activate/close a different session.
        self.pressed = None;
        self.pressed_background = false;
        if let Some(selected) = &mut self.keyboard_selection {
            *selected = (*selected).min(self.layout.cards.len().saturating_sub(1));
        }
        self.close_pressed = None;
        self.close_hovered = None;
        let c = &gfx.compositor;
        let root = c.CreateContainerVisual()?;
        let layers = root.Children()?;
        let width = (self.layout.bounds.right - self.layout.bounds.left) as f32;
        let height = (self.layout.bounds.bottom - self.layout.bounds.top) as f32;
        if self.persistent {
            let shade = c.CreateSpriteVisual()?;
            shade.SetSize(Vector2 {
                X: width,
                Y: height,
            })?;
            shade.SetBrush(&c.CreateColorBrushWithColor(Color {
                A: if self.backdrop.is_some() { 62 } else { 180 },
                R: 8,
                G: 10,
                B: 14,
            })?)?;
            shade.SetOpacity(if self.animated {
                ease_out(self.shade_started.elapsed().as_secs_f32() / OVERVIEW_SHADE_SECONDS)
            } else {
                1.0
            })?;
            layers.InsertAtTop(&shade)?;
            self.shade = Some(shade);
        } else {
            self.shade = None;
            let panel = self.theme.panel(
                gfx,
                Vector2 {
                    X: width,
                    Y: height,
                },
                18.0 * self.scale,
                self.scale,
            )?;
            layers.InsertAtTop(&panel)?;
        }
        let ink = if self.theme.light && !self.persistent {
            Ink::Dark
        } else {
            Ink::Light
        };
        self.page_label = None;
        if self.windows.len() > self.layout.per_page {
            let heading = format!(
                "{}–{} / {}",
                self.page + 1,
                (self.page + self.layout.per_page).min(self.windows.len()),
                self.windows.len()
            );
            let label = gfx.text_brush(&heading, self.scale, true, ink)?;
            let header = c.CreateSpriteVisual()?;
            header.SetBrush(&label.brush)?;
            header.SetSize(Vector2 {
                X: label.width.min(width - 2.0 * PADDING * self.scale),
                Y: label.height,
            })?;
            header.SetOffset(Vector3 {
                X: PADDING * self.scale,
                Y: PADDING * self.scale,
                Z: 0.0,
            })?;
            layers.InsertAtTop(&header)?;
            if self.persistent {
                self.page_label = Some(header);
            }
        }
        self.cards.clear();
        let shown =
            &self.windows[self.page..(self.page + self.layout.per_page).min(self.windows.len())];
        if self.persistent {
            // Register the foreground window last, so it covers the others
            // while they are still stacked in their original positions.
            let mut stack: Vec<_> = shown.iter().rev().copied().collect();
            if let Some(i) = stack.iter().position(|&h| h == self.foreground) {
                let front = stack.remove(i);
                stack.push(front);
            }
            self.thumbnails.sync(&stack);
        } else {
            self.thumbnails.sync(shown);
        }
        for (&hwnd, rect) in shown.iter().zip(&self.layout.cards) {
            let card = c.CreateContainerVisual()?;
            let size = Vector2 {
                X: (rect.right - rect.left) as f32,
                Y: (rect.bottom - rect.top) as f32,
            };
            card.SetSize(size)?;
            let title = tracker::title(hwnd);
            let title = if title.is_empty() {
                text().new_window.replace('&', "")
            } else {
                title
            };
            if self.persistent {
                let slot = RECT {
                    bottom: (rect.bottom - (OVERVIEW_CAPTION * self.scale).round() as i32)
                        .max(rect.top + 1),
                    ..*rect
                };
                let mut target = self.thumbnails.preview_bounds(hwnd, slot).unwrap_or(slot);
                let dy = (target.top - slot.top) / 2;
                target.top -= dy;
                target.bottom -= dy;
                let (origin, fade) =
                    local_origin(tracker::visible_rect(hwnd), self.layout.bounds, target);

                // The visual behind each DWM image follows the fitted window,
                // never the entire grid cell. Only a selected window gets a rim.
                let shadow = c.CreateSpriteVisual()?;
                let drop_shadow = c.CreateDropShadow()?;
                drop_shadow.SetBlurRadius(16.0 * self.scale)?;
                drop_shadow.SetOffset(Vector3::new(0.0, 5.0 * self.scale, 0.0))?;
                drop_shadow.SetColor(Color {
                    A: 130,
                    R: 0,
                    G: 0,
                    B: 0,
                })?;
                shadow.SetShadow(&drop_shadow)?;
                layers.InsertAtTop(&shadow)?;

                let highlight = c.CreateSpriteVisual()?;
                let rim = (2.5 * self.scale).round().max(1.0);
                let outline = Vector2::new(
                    (target.right - target.left) as f32 + 2.0 * rim,
                    (target.bottom - target.top) as f32 + 2.0 * rim,
                );
                highlight.SetSize(outline)?;
                highlight.SetOffset(Vector3::new(
                    (target.left - rect.left) as f32 - rim,
                    (target.top - rect.top) as f32 - rim,
                    0.0,
                ))?;
                let shape = c.CreateRoundedRectangleGeometry()?;
                shape.SetSize(outline)?;
                shape.SetCornerRadius(Vector2::new(4.0 * self.scale, 4.0 * self.scale))?;
                highlight.SetClip(&c.CreateGeometricClipWithGeometry(&shape)?)?;
                highlight.SetBrush(&c.CreateColorBrushWithColor(Color {
                    A: 215,
                    R: 64,
                    G: 155,
                    B: 255,
                })?)?;
                highlight.SetOpacity(0.0)?;
                card.Children()?.InsertAtTop(&highlight)?;
                let label =
                    gfx.text_brush_fitted(&title, self.scale, 12.0, false, ink, size.X.max(1.0))?;
                let caption = c.CreateSpriteVisual()?;
                caption.SetBrush(&label.brush)?;
                let text_shadow = c.CreateDropShadow()?;
                text_shadow.SetMask(&label.brush)?;
                text_shadow.SetBlurRadius(4.0 * self.scale)?;
                text_shadow.SetOffset(Vector3::new(0.0, self.scale, 0.0))?;
                text_shadow.SetColor(Color {
                    A: 210,
                    R: 0,
                    G: 0,
                    B: 0,
                })?;
                caption.SetShadow(&text_shadow)?;
                caption.SetSize(Vector2::new(label.width, label.height))?;
                caption.SetOffset(Vector3::new(
                    ((size.X - label.width) / 2.0).round(),
                    (target.bottom - rect.top) as f32
                        + ((OVERVIEW_CAPTION * self.scale - label.height) / 2.0).round(),
                    0.0,
                ))?;
                card.Children()?.InsertAtTop(&caption)?;
                card.SetOffset(Vector3::new(rect.left as f32, rect.top as f32, 0.0))?;
                card.SetOpacity(0.0)?;
                layers.InsertAtTop(&card)?;
                self.cards.push(Card {
                    root: card,
                    highlight,
                    close: None,
                    flight: Some(Flight {
                        origin,
                        target,
                        fade,
                        shadow,
                    }),
                });
                continue;
            }
            let shape = c.CreateRoundedRectangleGeometry()?;
            shape.SetSize(size)?;
            shape.SetCornerRadius(Vector2 {
                X: muelle_core::preview::PREVIEW_CARD_CORNER_RADIUS * self.scale,
                Y: muelle_core::preview::PREVIEW_CARD_CORNER_RADIUS * self.scale,
            })?;
            card.SetClip(&c.CreateGeometricClipWithGeometry(&shape)?)?;
            let background = c.CreateSpriteVisual()?;
            background.SetSize(size)?;
            background.SetBrush(&c.CreateColorBrushWithColor(if self.theme.light {
                Color {
                    A: 56,
                    R: 241,
                    G: 241,
                    B: 244,
                }
            } else {
                Color {
                    A: 40,
                    R: 38,
                    G: 38,
                    B: 43,
                }
            })?)?;
            card.Children()?.InsertAtTop(&background)?;
            let highlight = c.CreateSpriteVisual()?;
            highlight.SetSize(size)?;
            highlight.SetBrush(&c.CreateColorBrushWithColor(Color {
                A: 75,
                R: 80,
                G: 150,
                B: 255,
            })?)?;
            highlight.SetOpacity(0.0)?;
            card.Children()?.InsertAtTop(&highlight)?;
            let close_bounds = muelle_core::preview::close_button_bounds(
                muelle_core::layout::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: size.X,
                    height: size.Y,
                },
                self.scale,
            );
            let label = gfx.text_brush_fitted(
                &title,
                self.scale,
                13.0,
                false,
                ink,
                (close_bounds.hit.x - (CAPTION_INSET + CLOSE_BUTTON_GAP) * self.scale).max(1.0),
            )?;
            let caption = c.CreateSpriteVisual()?;
            caption.SetBrush(&label.brush)?;
            caption.SetSize(Vector2 {
                X: label.width,
                Y: label.height,
            })?;
            caption.SetOffset(Vector3 {
                X: CAPTION_INSET * self.scale,
                Y: ((CAPTION_HEIGHT * self.scale - label.height) / 2.0).round(),
                Z: 0.0,
            })?;
            card.Children()?.InsertAtTop(&caption)?;

            let (close_btn, close_normal_brush, close_hover_brush) = {
                let card_rect = muelle_core::layout::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: size.X,
                    height: size.Y,
                };
                let btn_bounds = muelle_core::preview::close_button_bounds(card_rect, self.scale);
                let btn_side = btn_bounds.visual.width as u32;
                let light = self.theme.light && !self.persistent;
                let normal_brush = gfx.close_button_brush(btn_side, false, light)?;
                let hover_brush = gfx.close_button_brush(btn_side, true, light)?;

                let btn_visual = c.CreateSpriteVisual()?;
                btn_visual.SetBrush(&normal_brush)?;
                btn_visual.SetSize(Vector2 {
                    X: btn_bounds.visual.width,
                    Y: btn_bounds.visual.height,
                })?;
                btn_visual.SetOffset(Vector3 {
                    X: btn_bounds.visual.x,
                    Y: btn_bounds.visual.y,
                    Z: 0.0,
                })?;
                btn_visual.SetOpacity(0.0)?;
                card.Children()?.InsertAtTop(&btn_visual)?;

                (btn_visual, normal_brush, hover_brush)
            };

            layers.InsertAtTop(&card)?;
            self.cards.push(Card {
                root: card,
                highlight,
                close: Some(CloseButton {
                    close_btn,
                    close_normal_brush,
                    close_hover_brush,
                }),
                flight: None,
            });
        }
        if let Some(target) = &self.target {
            target.SetRoot(&root)?;
        }
        self.opened = Instant::now();
        self.drawn = None;
        Ok(())
    }

    fn update(&mut self) -> Result<()> {
        self.update_at(self.local_cursor()?)
    }

    fn hit(&self, point: POINT) -> Option<usize> {
        if !self.persistent {
            return self.layout.hit(point);
        }
        // Unused space in a cell belongs to the desktop, not to the window.
        self.cards.iter().position(|card| {
            card.flight.as_ref().is_some_and(|flight| {
                let mut bounds = flight.target;
                bounds.bottom += (OVERVIEW_CAPTION * self.scale).round() as i32;
                contains(bounds, point)
            })
        })
    }

    fn hit_close(&self, point: POINT) -> Option<usize> {
        if self.persistent {
            None
        } else {
            self.layout.hit_close(point, self.scale)
        }
    }

    /// Stay on the compositor clock until the endpoint has actually been
    /// drawn, even when a delayed frame crosses the duration boundary.
    pub(crate) fn needs_frame(&self) -> bool {
        self.persistent && self.animated && (self.drawn.is_none() || self.closing.is_some())
    }

    fn open_progress(&self) -> f32 {
        let elapsed = self.opened.elapsed().as_secs_f32();
        let duration = if self.persistent {
            OVERVIEW_OPEN_SECONDS
        } else {
            OPEN_SECONDS
        };
        if self.animated {
            (elapsed / duration).min(1.0)
        } else {
            1.0
        }
    }

    fn update_at(&mut self, cursor: POINT) -> Result<()> {
        let progress = self.open_progress();
        let eased = self.closing.map_or_else(
            || {
                if self.persistent {
                    overview_motion(progress)
                } else {
                    ease_out(progress)
                }
            },
            |(started, start, _)| {
                closing_value(
                    start,
                    started.elapsed().as_secs_f32() / OVERVIEW_CLOSE_SECONDS,
                )
            },
        );
        let shade_opacity = self.closing.map_or_else(
            || {
                if self.animated {
                    ease_out(self.shade_started.elapsed().as_secs_f32() / OVERVIEW_SHADE_SECONDS)
                } else {
                    1.0
                }
            },
            |(started, _, start)| {
                closing_value(
                    start,
                    started.elapsed().as_secs_f32() / OVERVIEW_CLOSE_SECONDS,
                )
            },
        );
        let hovered = self.keyboard_selection.or_else(|| self.hit(cursor));
        let close_hovered = self.hit_close(cursor);
        if self.closing.is_none()
            && progress >= 1.0
            && self.drawn == Some(hovered)
            && self.close_hovered == close_hovered
        {
            return Ok(());
        }
        if let Some(backdrop) = &mut self.backdrop {
            // Cover the real windows before their moving copies separate.
            // Unlike the card clock, the shade clock survives page changes.
            backdrop.update((shade_opacity * 16.0).min(1.0));
        }
        if let Some(shade) = &self.shade {
            shade.SetOpacity(shade_opacity)?;
        }
        if let Some(label) = &self.page_label {
            label.SetOpacity(eased)?;
        }
        self.close_hovered = close_hovered;
        let center = (self.anchor.left + (self.anchor.right - self.anchor.left) / 2
            - self.layout.bounds.left) as f32;
        let travel = (1.0 - eased) * 36.0 * self.scale;
        for (index, (card, rect)) in self.cards.iter().zip(&self.layout.cards).enumerate() {
            if let Some(flight) = &card.flight {
                let hwnd = self.windows[self.page + index];
                let frame = flight_rect(flight.origin, flight.target, eased);
                let opacity = if flight.fade {
                    (255.0 * eased) as u8
                } else {
                    255
                };
                self.thumbnails.place_fitted(hwnd, frame, opacity);
                flight
                    .shadow
                    .SetOffset(Vector3::new(frame.left as f32, frame.top as f32, 0.0))?;
                flight.shadow.SetSize(Vector2::new(
                    (frame.right - frame.left) as f32,
                    (frame.bottom - frame.top) as f32,
                ))?;
                flight.shadow.SetOpacity(eased)?;
                // Keep captions at their final baseline. Reveal them only as
                // the windows settle, and remove them first on the way back.
                card.root
                    .SetOpacity(((eased - 0.92) / 0.08).clamp(0.0, 1.0))?;
                card.highlight
                    .SetOpacity(if hovered == Some(index) && eased >= 1.0 {
                        1.0
                    } else {
                        0.0
                    })?;
                continue;
            }
            let width = (rect.right - rect.left) as f32;
            let height = (rect.bottom - rect.top) as f32;
            // Above a bottom dock the cards fan out of the icon and rise; beside
            // a side dock they slide out of it.
            let (x, y) = match self.layout.edge {
                DockEdge::Bottom => {
                    let start_x = center - width / 2.0;
                    (
                        start_x + (rect.left as f32 - start_x) * eased,
                        rect.top as f32 + travel,
                    )
                }
                DockEdge::Left => (rect.left as f32 - travel, rect.top as f32),
                DockEdge::Right => (rect.left as f32 + travel, rect.top as f32),
            };
            card.root.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
            card.root.SetOpacity(eased)?;
            card.highlight
                .SetOpacity(if hovered == Some(index) { 1.0 } else { 0.0 })?;
            if let Some(close) = &card.close {
                close.close_btn.SetBrush(if close_hovered == Some(index) {
                    &close.close_hover_brush
                } else {
                    &close.close_normal_brush
                })?;
                close
                    .close_btn
                    .SetOpacity(if hovered == Some(index) { 1.0 } else { 0.0 })?;
            }
            if let Some(&hwnd) = self.windows.get(self.page + index) {
                let slot = RECT {
                    left: (x + PREVIEW_INSET * self.scale).round() as i32,
                    top: (y + thumbnail_top_inset(self.scale)).round() as i32,
                    right: (x + width - PREVIEW_INSET * self.scale).round() as i32,
                    bottom: (y + height - PREVIEW_INSET * self.scale).round() as i32,
                };
                if slot.right > slot.left && slot.bottom > slot.top {
                    self.thumbnails
                        .place_preview(hwnd, slot, (255.0 * eased) as u8);
                } else {
                    // Extremely small screens can leave only the title. Do not
                    // send DWM an inverted rectangle or leave an old preview up.
                    self.thumbnails.place_preview(
                        hwnd,
                        RECT {
                            left: 0,
                            top: 0,
                            right: 1,
                            bottom: 1,
                        },
                        0,
                    );
                }
            }
        }
        self.drawn = (progress >= 1.0 && self.closing.is_none()).then_some(hovered);
        // Only the compact hover picker uses its timer for animation.
        if !self.persistent {
            unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TIMER,
                    if progress < 1.0 { 16 } else { 60 },
                    None,
                );
            }
        }
        Ok(())
    }

    /// Returns false after Escape, an outside click, or leaving the view/icon bridge.
    pub fn tick(
        &mut self,
        on_icon: bool,
        remembered: &std::collections::HashMap<isize, RECT>,
    ) -> Result<bool> {
        self.on_icon = on_icon;
        let foreground = tracker::foreground_window();
        // Even switching back to the original app takes keyboard focus away.
        if self.persistent && !self.owns_foreground(foreground) {
            return Ok(false);
        }
        let mut point = POINT::default();
        // SAFETY: Read-only pointer/key state queries; no global input hook.
        let (escape, mouse_down) = unsafe {
            if let Err(error) = GetCursorPos(&mut point) {
                self.clear_peek();
                return Err(error.into());
            }
            (
                !self.persistent && GetAsyncKeyState(i32::from(VK_ESCAPE.0)) < 0,
                app::primary_button_down(),
            )
        };
        let now = Instant::now();
        if let Some((started, _, _)) = self.closing {
            if foreground != self.foreground && !self.owns_foreground(foreground) {
                return Ok(false);
            }
            self.update_at(POINT {
                x: point.x - self.layout.bounds.left,
                y: point.y - self.layout.bounds.top,
            })?;
            return Ok(
                now.saturating_duration_since(started).as_secs_f32() < OVERVIEW_CLOSE_SECONDS
            );
        }
        match self.tick_at(point, foreground, escape, mouse_down, now) {
            Ok(true) => {}
            result => {
                self.clear_peek();
                return result;
            }
        }
        if !self.persistent {
            self.sync_peek_at(point, now, remembered);
        }
        Ok(true)
    }

    fn clear_peek(&mut self) {
        self.peek = None;
        self.peek_dwell = peek::Dwell::default();
    }

    fn sync_peek_at(
        &mut self,
        point: POINT,
        now: Instant,
        remembered: &std::collections::HashMap<isize, RECT>,
    ) {
        let local = POINT {
            x: point.x - self.layout.bounds.left,
            y: point.y - self.layout.bounds.top,
        };
        let settled = self.open_progress() >= 1.0;
        let target =
            (settled && !self.mouse_was_down && self.layout.hit_close(local, self.scale).is_none())
                .then(|| self.layout.hit(local))
                .flatten()
                .and_then(|index| self.windows.get(self.page + index).copied());
        if self.peek_dwell.target(target, now) {
            self.peek = None;
        }
        if let Some(source) = self.peek_dwell.due(now) {
            // This optional visual must not close the picker on unsupported or
            // protected windows. A failed source is retried only after re-entry.
            self.peek =
                peek::Preview::show(source, self.hwnd, remembered.get(&source).copied()).ok();
        }
    }

    fn tick_at(
        &mut self,
        point: POINT,
        foreground: isize,
        escape: bool,
        mouse_down: bool,
        now: Instant,
    ) -> Result<bool> {
        if foreground != self.foreground && !self.owns_foreground(foreground) {
            self.clear_peek();
            return Ok(false);
        }
        let inside = self.on_icon || self.layout.keeps_open(self.anchor, point);
        let click_inside = if self.persistent {
            contains(self.layout.bounds, point)
        } else {
            inside
        };
        if escape || (mouse_down && !self.mouse_was_down && !click_inside) {
            self.clear_peek();
            return Ok(false);
        }
        self.mouse_was_down = mouse_down;
        if inside {
            self.left_at = None;
        } else if !self.persistent
            && now.saturating_duration_since(*self.left_at.get_or_insert(now)) >= LEAVE_DELAY
        {
            self.clear_peek();
            return Ok(false);
        }
        self.update_at(POINT {
            x: point.x - self.layout.bounds.left,
            y: point.y - self.layout.bounds.top,
        })?;
        Ok(true)
    }

    pub fn press(&mut self) -> Result<()> {
        self.press_at(self.local_cursor()?);
        Ok(())
    }

    fn press_at(&mut self, point: POINT) {
        if self.closing.is_some() {
            return;
        }
        self.clear_peek();
        self.pressed_background =
            self.persistent && self.open_progress() >= 1.0 && self.hit(point).is_none();
        // Do not select a card while it is still moving past another card.
        if self.open_progress() >= 1.0 {
            if let Some(index) = self.hit_close(point) {
                self.close_pressed = Some(index);
                self.pressed = None;
                return;
            }
            self.close_pressed = None;
            self.pressed = self.hit(point);
        } else {
            self.close_pressed = None;
            self.pressed = None;
        }
    }

    pub fn release(&mut self) -> Result<Option<MultiWindowAction>> {
        Ok(self.release_at(self.local_cursor()?))
    }

    fn release_at(&mut self, point: POINT) -> Option<MultiWindowAction> {
        if self.closing.is_some() {
            return None;
        }
        if std::mem::take(&mut self.pressed_background) && self.hit(point).is_none() {
            return Some(MultiWindowAction::Dismiss);
        }
        if let Some(pressed_close) = self.close_pressed.take()
            && self.hit_close(point) == Some(pressed_close)
        {
            return self
                .windows
                .get(self.page + pressed_close)
                .copied()
                .map(MultiWindowAction::Close);
        }
        let hit = self.hit(point);
        self.pressed
            .take()
            .filter(|pressed| Some(*pressed) == hit)
            .and_then(|index| self.windows.get(self.page + index).copied())
            .map(MultiWindowAction::Activate)
    }

    pub fn middle_click(&mut self) -> Result<Option<isize>> {
        if self.closing.is_some() || self.open_progress() < 1.0 {
            return Ok(None);
        }
        self.clear_peek();
        let point = self.local_cursor()?;
        let hit = self.hit(point);
        Ok(hit.and_then(|index| self.windows.get(self.page + index).copied()))
    }

    pub fn sync_windows(&mut self, gfx: &Gfx, windows: Vec<isize>) -> Result<bool> {
        if self.closing.is_some() {
            return Ok(true);
        }
        self.clear_peek();
        self.windows = windows;
        if self.windows.is_empty() {
            return Ok(false);
        }
        if self.page >= self.windows.len() {
            self.page = (self.windows.len() - 1) / self.layout.per_page * self.layout.per_page;
        }
        self.layout = if self.persistent {
            MultiWindowLayout::expose(
                self.layout.screen,
                self.layout.edge,
                self.scale,
                self.windows.len() - self.page,
            )
        } else {
            MultiWindowLayout::new(
                self.layout.screen,
                self.anchor,
                self.layout.edge,
                self.scale,
                self.windows.len(),
            )
        };
        let bounds = self.layout.bounds;
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_NOACTIVATE
                    | SWP_SHOWWINDOW
                    | if self.persistent {
                        SWP_NOZORDER
                    } else {
                        Default::default()
                    },
            )?;
        }
        self.rebuild(gfx)?;
        self.update()?;
        Ok(true)
    }

    pub fn remove_window(&mut self, gfx: &Gfx, hwnd: isize) -> Result<bool> {
        let mut windows = self.windows.clone();
        windows.retain(|&h| h != hwnd);
        self.sync_windows(gfx, windows)
    }

    pub fn scroll(&mut self, gfx: &Gfx, previous: bool) -> Result<()> {
        if self.closing.is_some() {
            return Ok(());
        }
        let page = if previous {
            self.page.saturating_sub(self.layout.per_page)
        } else {
            (self.page + self.layout.per_page).min(
                self.windows.len().saturating_sub(1) / self.layout.per_page * self.layout.per_page,
            )
        };
        if page != self.page {
            self.page = page;
            if self.persistent {
                self.layout = MultiWindowLayout::expose(
                    self.layout.screen,
                    self.layout.edge,
                    self.scale,
                    self.windows.len() - self.page,
                );
            }
            self.pressed = None;
            self.rebuild(gfx)?;
            self.update()?;
        }
        Ok(())
    }
}

impl Drop for MultiWindowView {
    fn drop(&mut self) {
        self.clear_peek();
        if self.persistent {
            let _ = OVERVIEW_WINDOW.compare_exchange(
                self.hwnd.0 as isize,
                0,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
        }
        // Restore the original app only if the overview still owns focus.
        if self.owns_foreground(unsafe { GetForegroundWindow() }.0 as isize) {
            let _ = unsafe { SetForegroundWindow(HWND(self.foreground as *mut _)) };
        }
        // Release DWM relationships and composition target before the HWND.
        self.thumbnails.sync(&[]);
        self.backdrop = None;
        self.target = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn multi_window_view_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_KEYDOWN => app::multi_window_view_key(w.0),
        WM_MOUSEMOVE => app::multi_window_view_moved(),
        WM_TIMER if w.0 == TIMER => app::multi_window_view_tick(false),
        WM_LBUTTONDOWN => app::multi_window_view_press(),
        WM_LBUTTONUP => app::multi_window_view_release(),
        WM_MBUTTONUP => app::multi_window_view_middle_click(),
        WM_RBUTTONUP => app::multi_window_view_dismiss(),
        WM_MOUSEWHEEL => app::multi_window_view_scroll(((w.0 >> 16) as i16) > 0),
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_retraces_partially_visible_windows_on_negative_monitors() {
        let screen = RECT {
            left: -1920,
            top: -100,
            right: 0,
            bottom: 980,
        };
        let window = RECT {
            left: -1930,
            top: -110,
            right: -930,
            bottom: 490,
        };
        let target = RECT {
            left: 900,
            top: 300,
            right: 1400,
            bottom: 600,
        };
        let (origin, fade) = local_origin(Some(window), screen, target);
        assert!(!fade);
        assert_eq!((origin.left, origin.top), (-10, -10));
        assert_eq!(flight_rect(origin, target, 0.0), origin);
        assert_eq!(flight_rect(origin, target, 1.0), target);
        let mid = flight_rect(origin, target, 0.5);
        assert_eq!(
            (mid.left, mid.top, mid.right, mid.bottom),
            (445, 145, 1195, 595)
        );
        let progress = overview_motion(0.23);
        assert_eq!(
            flight_rect(origin, target, closing_value(progress, 0.0)),
            flight_rect(origin, target, progress)
        );
        assert_eq!(
            flight_rect(origin, target, closing_value(progress, 1.0)),
            origin
        );
        for source in [None, Some(target)] {
            let (fallback, fade) = local_origin(source, screen, target);
            assert!(fade && fallback.left > target.left && fallback.right < target.right);
        }
    }

    #[test]
    fn overview_motion_is_smooth_and_closing_preserves_current_opacity() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert!(ease_out(0.5) > 0.5);
        assert!(overview_motion(0.1) < 0.06);
        assert!(overview_motion(0.9) > 0.97);
        let mid_open = overview_motion(0.35);
        assert_eq!(closing_value(mid_open, 0.0), mid_open);
        assert!(closing_value(mid_open, 0.5) < mid_open);
        assert_eq!(closing_value(mid_open, 1.0), 0.0);
    }

    #[test]
    fn keyboard_moves_to_nearest_card_in_requested_direction() {
        let cards = [
            RECT {
                left: 0,
                top: 0,
                right: 100,
                bottom: 100,
            },
            RECT {
                left: 120,
                top: 0,
                right: 220,
                bottom: 100,
            },
            RECT {
                left: 0,
                top: 120,
                right: 100,
                bottom: 220,
            },
        ];
        assert_eq!(next_keyboard_card(&cards, 0, 0x27), 1);
        assert_eq!(next_keyboard_card(&cards, 0, 0x28), 2);
        assert_eq!(next_keyboard_card(&cards, 0, 0x25), 0);
        assert_eq!(next_keyboard_card(&cards, 2, 0x09), 0);
    }

    #[test]
    fn expose_centers_large_non_overlapping_cards_on_each_page() {
        let screen = RECT {
            left: -1920,
            top: -200,
            right: 0,
            bottom: 880,
        };
        for count in [1, 2, 5, 12, 20] {
            for scale in [1.0, 1.5, 2.0] {
                let layout = MultiWindowLayout::expose(screen, DockEdge::Bottom, scale, count);
                assert_eq!(layout.bounds, screen);
                assert_eq!(layout.cards.len(), count.min(layout.per_page));
                for (i, card) in layout.cards.iter().enumerate() {
                    assert!(card.left >= 0 && card.top >= 0);
                    assert!(card.right <= 1920 && card.bottom <= 1080);
                    assert!(card.right > card.left && card.bottom > card.top);
                    for other in &layout.cards[i + 1..] {
                        assert!(
                            card.right <= other.left
                                || other.right <= card.left
                                || card.bottom <= other.top
                                || other.bottom <= card.top
                        );
                    }
                }
                let last = &layout.cards[layout.cards.len() - 1];
                let first = layout.cards.iter().find(|r| r.top == last.top);
                assert!(first.is_some_and(|r| (r.left + last.right - 1920).abs() <= 2));
                if count <= 2 {
                    assert!(layout.cards[0].right - layout.cards[0].left > 500);
                }
            }
        }
    }

    #[test]
    fn expose_pages_keep_previews_usable_at_high_dpi_on_a_small_display() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        let scale = 2.5;
        let first = MultiWindowLayout::expose(screen, DockEdge::Bottom, scale, 12);
        assert!(first.per_page < 12);
        for card in &first.cards {
            assert!((card.bottom - card.top) as f32 > thumbnail_top_inset(scale) + 32.0 * scale);
            assert!(card.left >= 0 && card.top >= 0 && card.right <= 800 && card.bottom <= 600);
        }
        let last = MultiWindowLayout::expose(screen, DockEdge::Bottom, scale, 1);
        assert_eq!(first.per_page, last.per_page);
    }

    #[test]
    fn thumbnail_starts_below_close_button_when_enabled() {
        for scale in [0.75, 1.0, 1.1, 1.25, 1.5, 2.0] {
            let close = muelle_core::preview::close_button_bounds(
                muelle_core::layout::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: CARD_WIDTH,
                    height: CARD_HEIGHT,
                },
                scale,
            );
            assert!(
                thumbnail_top_inset(scale)
                    >= close.visual.y + close.visual.height + CLOSE_BUTTON_GAP * scale
            );
        }
    }

    #[test]
    fn compact_picker_uses_one_header_row_and_keeps_cards_aligned() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 482,
            bottom: 800,
        };
        let anchor = RECT {
            left: 200,
            top: 700,
            right: 248,
            bottom: 748,
        };
        // Exactly enough width for two cards plus one gap and screen margins.
        let row = MultiWindowLayout::new(screen, anchor, DockEdge::Bottom, 1.0, 2);
        assert_eq!(row.per_page, 2);
        assert_eq!(row.cards[0].top, row.cards[1].top);
        assert_eq!(row.bounds.bottom - row.bounds.top, 164);
        assert_eq!(row.bounds.right - row.bounds.left, 450);
        assert!(thumbnail_top_inset(1.0) >= CAPTION_HEIGHT);
        for scale in [0.75, 1.0, 1.25, 1.5, 2.0] {
            let single = MultiWindowLayout::new(
                RECT {
                    right: 1920,
                    ..screen
                },
                anchor,
                DockEdge::Bottom,
                scale,
                1,
            );
            assert_eq!(
                single.bounds.bottom - single.bounds.top,
                ((CARD_HEIGHT + 2.0 * PADDING) * scale).ceil() as i32
            );
            let close = muelle_core::preview::close_button_bounds(
                muelle_core::layout::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: CARD_WIDTH * scale,
                    height: CARD_HEIGHT * scale,
                },
                scale,
            );
            assert!(close.hit.y + close.hit.height < thumbnail_top_inset(scale));
        }
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop and DWM"]
    fn native_multi_window_view_should_page_select_without_focus_and_release_its_window()
    -> Result<()> {
        use windows::Win32::{
            System::WinRT::{
                CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
                DispatcherQueueOptions,
            },
            UI::WindowsAndMessaging::{
                GetForegroundWindow, IsWindow, IsWindowVisible, SW_SHOWNOACTIVATE, ShowWindow,
                WS_OVERLAPPEDWINDOW,
            },
        };
        struct Source(HWND);
        impl Drop for Source {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        // These blank windows belong to the test; no existing user window is
        // activated, moved, closed or used as a preview source.
        let _queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            })?
        };
        let foreground = unsafe { GetForegroundWindow() };
        let mut sources = Vec::new();
        for _ in 0..6 {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("STATIC"),
                    w!("Muelle preview test"),
                    WS_OVERLAPPEDWINDOW,
                    -32000,
                    -32000,
                    300,
                    180,
                    None,
                    None,
                    None,
                    None,
                )?
            };
            let source = Source(hwnd);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            sources.push(source);
        }
        let windows: Vec<_> = sources.iter().map(|source| source.0.0 as isize).collect();
        let gfx = Gfx::new()?;
        // Four independent top-level sources expose four direct targets,
        // without having to cycle through the application's windows.
        let mut four = MultiWindowView::show(
            &gfx,
            "sessions".into(),
            windows[..4].to_vec(),
            &Anchor {
                icon: RECT {
                    left: -32000,
                    top: -31000,
                    right: -31940,
                    bottom: -30940,
                },
                screen: RECT {
                    left: -33000,
                    top: -33000,
                    right: -30000,
                    bottom: -30000,
                },
                edge: DockEdge::Bottom,
            },
            1.0,
            Theme::new(crate::appearance::current()),
        )?;
        four.animated = false;
        assert_eq!(four.layout.cards.len(), 4);
        let now = Instant::now();
        for (i, &hwnd) in windows[..4].iter().enumerate() {
            let rect = four.layout.cards[i];
            let point = POINT {
                x: (rect.left + rect.right) / 2,
                y: (rect.top + rect.bottom) / 2,
            };
            let screen_point = POINT {
                x: point.x + four.layout.bounds.left,
                y: point.y + four.layout.bounds.top,
            };
            assert!(four.tick_at(
                screen_point,
                four.foreground,
                false,
                false,
                now + Duration::from_secs(i as u64 * 10)
            )?);
            four.press_at(point);
            assert_eq!(
                four.release_at(point),
                Some(MultiWindowAction::Activate(hwnd))
            );
        }
        let first = four.layout.cards[0];
        let point = POINT {
            x: (first.left + first.right) / 2,
            y: (first.top + first.bottom) / 2,
        };
        four.press_at(point);
        four.sync_windows(&gfx, windows[1..4].to_vec())?;
        assert_eq!(
            four.release_at(point),
            None,
            "a changed list cancels the old press instead of selecting another session"
        );
        drop(four);
        let mut overview = MultiWindowView::show_expose(
            &gfx,
            "sessions".into(),
            windows[..4].to_vec(),
            &Anchor {
                icon: RECT {
                    left: -32000,
                    top: -31000,
                    right: -31940,
                    bottom: -30940,
                },
                screen: RECT {
                    left: -33000,
                    top: -33000,
                    right: -30000,
                    bottom: -30000,
                },
                edge: DockEdge::Bottom,
            },
            1.0,
            Theme::new(crate::appearance::current()),
        )?;
        overview.animated = false;
        assert!(overview.persistent);
        assert!(!overview.needs_frame());
        let card = overview.layout.cards[0];
        let center = POINT {
            x: (card.left + card.right) / 2,
            y: (card.top + card.bottom) / 2,
        };
        overview.press_at(center);
        assert_eq!(
            overview.release_at(center),
            Some(MultiWindowAction::Activate(windows[0]))
        );
        let background = POINT { x: 1, y: 1 };
        overview.press_at(background);
        assert_eq!(
            overview.release_at(background),
            Some(MultiWindowAction::Dismiss)
        );
        assert!(
            !overview.begin_dismiss()?,
            "disabled animations close immediately"
        );
        overview.animated = true;
        overview.drawn = None;
        overview.opened = Instant::now() - Duration::from_secs(1);
        assert!(overview.needs_frame(), "the final frame is still pending");
        overview.update()?;
        assert!(
            !overview.needs_frame(),
            "a settled view must let the UI sleep"
        );
        let flight = overview.cards[0]
            .flight
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("expected overview geometry"))?;
        let (origin, target) = (flight.origin, flight.target);
        assert_ne!(origin, target);
        assert_eq!(overview.thumbnails.placed_bounds(windows[0]), Some(target));
        assert!(overview.begin_dismiss()?);
        assert!(overview.needs_frame());
        assert!(overview.closing.is_some());
        if let Some((started, _, _)) = overview.closing.as_mut() {
            *started -= Duration::from_secs(1);
        }
        overview.update()?;
        assert_eq!(overview.thumbnails.placed_bounds(windows[0]), Some(origin));
        assert_eq!(
            overview.key(&gfx, 0x0D)?,
            None,
            "input is ignored while closing"
        );
        drop(overview);
        let themes = crate::appearance::Material::ALL
            .into_iter()
            .flat_map(|material| {
                [false, true].into_iter().flat_map(move |light| {
                    crate::appearance::Glass::ALL.into_iter().map(move |glass| {
                        Theme::new(crate::appearance::Look {
                            material,
                            light,
                            glass,
                        })
                    })
                })
            });
        for theme in themes {
            let mut view = MultiWindowView::show(
                &gfx,
                "test".into(),
                windows.clone(),
                &Anchor {
                    icon: RECT {
                        left: -31720,
                        top: -31400,
                        right: -31660,
                        bottom: -31330,
                    },
                    screen: RECT {
                        left: -32000,
                        top: -32000,
                        right: -31360,
                        bottom: -31280,
                    },
                    edge: DockEdge::Bottom,
                },
                1.0,
                theme,
            )?;
            view.animated = false;
            view.update_at(POINT { x: -1, y: -1 })?;
            for card in &view.cards {
                assert_eq!(
                    card.close
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("compact close button missing"))?
                        .close_btn
                        .Opacity()?,
                    0.0
                );
            }
            let first = view.layout.cards[0];
            view.update_at(POINT {
                x: (first.left + first.right) / 2,
                y: (first.top + first.bottom) / 2,
            })?;
            for (index, card) in view.cards.iter().enumerate() {
                assert_eq!(
                    card.close
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("compact close button missing"))?
                        .close_btn
                        .Opacity()?,
                    if index == 0 { 1.0 } else { 0.0 }
                );
            }
            let bounds = view.layout.bounds;
            let source = view.anchor;
            let diagonal = POINT {
                x: ((source.left + source.right) / 2 + bounds.left + 18) / 2,
                y: (source.top + bounds.bottom) / 2,
            };
            assert!(
                diagonal.x < source.left,
                "exercise a diagonal outside the old icon-width bridge"
            );
            let now = Instant::now();
            assert!(view.tick_at(diagonal, view.foreground, false, false, now)?);
            assert!(
                view.tick_at(
                    diagonal,
                    view.foreground,
                    false,
                    false,
                    now + LEAVE_DELAY + Duration::from_secs(1)
                )?,
                "moving slowly to another card must not close the picker"
            );
            let outside = POINT {
                x: bounds.right + 100,
                y: bounds.bottom + 100,
            };
            let later = now + Duration::from_secs(2);
            assert!(view.tick_at(outside, view.foreground, false, false, later)?);
            assert!(!view.tick_at(outside, view.foreground, false, false, later + LEAVE_DELAY)?);
            assert!(view.tick_at(diagonal, view.foreground, false, false, later + LEAVE_DELAY)?);
            assert!(!view.tick_at(diagonal, view.foreground, true, false, later + LEAVE_DELAY)?);
            assert!(!view.tick_at(outside, view.foreground, false, true, later + LEAVE_DELAY)?);
            // Between the icon and the screen edge.
            let below = POINT {
                x: (source.left + source.right) / 2,
                y: source.bottom + 10,
            };
            let last = later + Duration::from_secs(2);
            view.on_icon = true;
            assert!(view.tick_at(below, view.foreground, false, false, last)?);
            assert!(view.tick_at(below, view.foreground, false, false, last + LEAVE_DELAY)?);
            assert!(!view.tick_at(below, view.foreground, true, false, last)?);
            view.on_icon = false;
            assert!(view.tick_at(below, view.foreground, false, false, last)?);
            assert!(!view.tick_at(below, view.foreground, false, false, last + LEAVE_DELAY)?);
            // A gesture can start with the pointer far from the dock. Keep the
            // picker open until it is dismissed or the foreground changes.
            view.persistent = true;
            assert!(view.tick_at(outside, view.foreground, false, false, last)?);
            assert!(view.tick_at(
                outside,
                view.foreground,
                false,
                false,
                last + LEAVE_DELAY * 2
            )?);
            assert!(!view.tick_at(outside, view.foreground, true, false, last)?);
            assert!(!view.tick_at(outside, view.foreground, false, true, last)?);
            view.persistent = false;
            for (&source, rect) in windows.iter().zip(&view.layout.cards) {
                let image = view
                    .thumbnails
                    .placed_bounds(source)
                    .ok_or_else(|| anyhow::anyhow!("DWM did not place the preview"))?;
                assert_eq!(
                    image.bottom,
                    (rect.top as f32 + (CARD_HEIGHT - PREVIEW_INSET) * view.scale).round() as i32,
                    "each preview uses the body below the title row"
                );
                assert!(
                    image.top >= (rect.top as f32 + thumbnail_top_inset(view.scale)).round() as i32,
                    "the DWM thumbnail must leave room for the close button"
                );
            }
            let hwnd = view.hwnd;
            assert!(unsafe { IsWindowVisible(hwnd) }.as_bool());
            assert_eq!(
                unsafe { GetForegroundWindow() },
                foreground,
                "hover must not steal focus"
            );
            view.scroll(&gfx, false)?;
            let rect = view.layout.cards[0];
            let point = POINT {
                x: (rect.left + rect.right) / 2,
                y: (rect.top + rect.bottom) / 2,
            };
            view.press_at(point);
            assert_eq!(
                view.release_at(point),
                Some(MultiWindowAction::Activate(windows[view.layout.per_page]))
            );
            view.press_at(point);
            assert_eq!(
                view.release_at(POINT { x: 0, y: 0 }),
                None,
                "dragging off a card must cancel"
            );
            view.scroll(&gfx, true)?;
            view.press_at(point);
            assert_eq!(
                view.release_at(point),
                Some(MultiWindowAction::Activate(windows[0]))
            );
            let original_screen = view.layout.screen;
            let per_page = view.layout.per_page;
            let first = view.layout.cards[0];
            let close = muelle_core::preview::close_button_bounds(
                muelle_core::layout::Rect {
                    x: first.left as f32,
                    y: first.top as f32,
                    width: (first.right - first.left) as f32,
                    height: (first.bottom - first.top) as f32,
                },
                view.scale,
            );
            let close_point = POINT {
                x: (close.hit.x + close.hit.width / 2.0) as i32,
                y: (close.hit.y + close.hit.height / 2.0) as i32,
            };
            view.press_at(close_point);
            assert_eq!(
                view.release_at(close_point),
                Some(MultiWindowAction::Close(windows[0]))
            );
            view.press_at(close_point);
            view.scroll(&gfx, false)?;
            assert_eq!(
                view.release_at(close_point),
                None,
                "paging cancels a held close button"
            );
            view.scroll(&gfx, true)?;
            assert!(view.remove_window(&gfx, windows[0])?);
            assert_eq!(view.layout.screen, original_screen);
            assert_eq!(
                view.layout.per_page, per_page,
                "closing does not use the old popup as its monitor"
            );
            drop(view);
            assert!(
                !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
                "popup must release its HWND"
            );
        }
        Ok(())
    }

    #[test]
    fn multi_window_view_should_stay_on_screen_at_both_edges_and_high_dpi() {
        for scale in [1.0, 1.5, 2.0] {
            for left in [-1920, -960, -60] {
                let screen = RECT {
                    left: -1920,
                    top: -200,
                    right: 0,
                    bottom: 1080,
                };
                let anchor = RECT {
                    left,
                    top: 950,
                    right: left + 60,
                    bottom: 1020,
                };
                let layout = MultiWindowLayout::new(screen, anchor, DockEdge::Bottom, scale, 12);
                assert!(layout.bounds.left >= screen.left && layout.bounds.right <= screen.right);
                for rect in &layout.cards {
                    assert!(
                        rect.left >= 0 && rect.right <= layout.bounds.right - layout.bounds.left
                    );
                    assert!(
                        rect.top >= 0 && rect.bottom <= layout.bounds.bottom - layout.bounds.top
                    );
                }
            }
        }
    }

    #[test]
    fn beside_a_side_dock_the_previews_open_inward_and_keep_a_bridge() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        for (edge, anchor) in [
            (
                DockEdge::Left,
                RECT {
                    left: 14,
                    top: 480,
                    right: 74,
                    bottom: 540,
                },
            ),
            (
                DockEdge::Right,
                RECT {
                    left: 1846,
                    top: 480,
                    right: 1906,
                    bottom: 540,
                },
            ),
        ] {
            let layout = MultiWindowLayout::new(screen, anchor, edge, 1.25, 7);
            let bounds = layout.bounds;
            assert!(bounds.left >= screen.left && bounds.right <= screen.right);
            assert!(bounds.top >= screen.top && bounds.bottom <= screen.bottom);
            let gap_x = if edge == DockEdge::Left {
                assert!(bounds.left >= anchor.right);
                (anchor.right + bounds.left) / 2
            } else {
                assert!(bounds.right <= anchor.left);
                (bounds.right + anchor.left) / 2
            };
            assert!(layout.keeps_open(anchor, POINT { x: gap_x, y: 510 }));
            assert!(!layout.keeps_open(anchor, POINT { x: gap_x, y: 40 }));
        }
    }

    #[test]
    fn diagonal_paths_reach_each_preview_without_leaving_the_handoff_area() {
        for scale in [1.0, 1.25, 2.0] {
            for origin in [0, -1920] {
                let screen = RECT {
                    left: origin,
                    top: -200,
                    right: origin + 1920,
                    bottom: 1080,
                };
                for (edge, anchor) in [
                    (
                        DockEdge::Bottom,
                        RECT {
                            left: origin + 160,
                            top: 950,
                            right: origin + 240,
                            bottom: 1030,
                        },
                    ),
                    (
                        DockEdge::Left,
                        RECT {
                            left: origin + 14,
                            top: 480,
                            right: origin + 94,
                            bottom: 560,
                        },
                    ),
                    (
                        DockEdge::Right,
                        RECT {
                            left: origin + 1826,
                            top: 480,
                            right: origin + 1906,
                            bottom: 560,
                        },
                    ),
                ] {
                    let layout = MultiWindowLayout::new(screen, anchor, edge, scale, 3);
                    let b = layout.bounds;
                    for fraction in [0.1, 0.5, 0.9] {
                        let (source, target) = match edge {
                            DockEdge::Bottom => (
                                POINT {
                                    x: (anchor.left + anchor.right) / 2,
                                    y: anchor.top,
                                },
                                POINT {
                                    x: b.left + ((b.right - b.left) as f32 * fraction) as i32,
                                    y: b.bottom - 1,
                                },
                            ),
                            DockEdge::Left => (
                                POINT {
                                    x: anchor.right - 1,
                                    y: (anchor.top + anchor.bottom) / 2,
                                },
                                POINT {
                                    x: b.left + 1,
                                    y: b.top + ((b.bottom - b.top) as f32 * fraction) as i32,
                                },
                            ),
                            DockEdge::Right => (
                                POINT {
                                    x: anchor.left,
                                    y: (anchor.top + anchor.bottom) / 2,
                                },
                                POINT {
                                    x: b.right - 1,
                                    y: b.top + ((b.bottom - b.top) as f32 * fraction) as i32,
                                },
                            ),
                        };
                        for step in 0..=10 {
                            let t = step as f32 / 10.0;
                            let point = POINT {
                                x: (source.x as f32 + (target.x - source.x) as f32 * t).round()
                                    as i32,
                                y: (source.y as f32 + (target.y - source.y) as f32 * t).round()
                                    as i32,
                            };
                            assert!(
                                layout.keeps_open(anchor, point),
                                "edge={edge:?} scale={scale} target={fraction} step={step} point={point:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pointer_should_cross_gap_from_icon_without_dismissing() {
        let anchor = RECT {
            left: 900,
            top: 950,
            right: 960,
            bottom: 1020,
        };
        let layout = MultiWindowLayout::new(
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            anchor,
            DockEdge::Bottom,
            1.0,
            2,
        );
        assert!(layout.keeps_open(
            anchor,
            POINT {
                x: 930,
                y: anchor.top - 5
            }
        ));
        assert!(!layout.keeps_open(
            anchor,
            POINT {
                x: 20,
                y: anchor.top - 5
            }
        ));
    }

    #[test]
    fn every_visible_card_should_have_a_distinct_click_target() {
        let layout = MultiWindowLayout::new(
            RECT {
                left: 0,
                top: 0,
                right: 1366,
                bottom: 768,
            },
            RECT {
                left: 600,
                top: 660,
                right: 660,
                bottom: 730,
            },
            DockEdge::Bottom,
            1.0,
            20,
        );
        for (index, rect) in layout.cards.iter().enumerate() {
            assert_eq!(
                layout.hit(POINT {
                    x: (rect.left + rect.right) / 2,
                    y: (rect.top + rect.bottom) / 2
                }),
                Some(index)
            );
        }
        assert!(layout.per_page < 20);
    }
}

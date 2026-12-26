//! Speaker volume popup in two styles:
//! - Vertical (`VolumeStyle::Vertical`, default): keeps the classic `44x180`
//!   capsule when no app audio sessions are present. When one or more apps
//!   exist, extends to `44x198` with a compact chevron below the speaker icon;
//!   clicking it expands rightward into a unified vertical mixer with up to 5
//!   app columns.
//! - Horizontal (`VolumeStyle::Horizontal`): Option A "Native Glass Clean"
//!   (`272px` wide) drawn directly on `popup_surface` with no nested card box:
//!   default output header, optional inline Output/Input device picker, slim
//!   `6px` Master slider, and up to 5 compact per-app rows (`4px` slider).

use anyhow::Result;
use windows::{
    Foundation::TimeSpan,
    UI::{
        Color,
        Composition::{Compositor, VisualCollection},
    },
    core::{Interface, h},
};
use windows_numerics::Vector2;

use crate::{gfx::Gfx, strings};

use super::{
    AppSliderControls, HoverZone, IslandAction, Look, MenuBar, Span, ValueAnchor, VolumeControls,
    VolumeTrack, glyph,
    island::IslandGeometry,
    paint::{add_rounded_box, add_visual, retained_rounded_box, rgba},
};

pub(super) const VERTICAL_MASTER_WIDTH: f32 = 44.0;
pub(super) const VERTICAL_COLLAPSED_HEIGHT: f32 = 180.0;
pub(super) const VERTICAL_EXTENDED_HEIGHT: f32 = 198.0;
pub(super) const VERTICAL_APP_COL_WIDTH: f32 = 46.0;
pub(super) const VERTICAL_DIVIDER_GAP: f32 = 9.0;
pub(super) const VERTICAL_RIGHT_PAD: f32 = 6.0;
pub(super) const MAX_APP_MIXER_ROWS: usize = 5;
pub(super) const HORIZONTAL_VOLUME_WIDTH: f32 = 272.0;

const APP_ICON_CACHE_MAX: usize = 32;

pub(super) fn vertical_volume_panel_height(has_apps: bool) -> f32 {
    if has_apps {
        VERTICAL_EXTENDED_HEIGHT
    } else {
        VERTICAL_COLLAPSED_HEIGHT
    }
}

pub(super) fn vertical_volume_span_under(
    center: f32,
    screen_width: f32,
    scale: f32,
    expanded_apps: usize,
) -> Span {
    let px = |value: f32| (value * scale).round();
    let master = px(VERTICAL_MASTER_WIDTH);
    let margin = px(8.0);
    if expanded_apps == 0 {
        return super::controls::volume_span_under(center, screen_width, scale);
    }
    let count = expanded_apps.min(MAX_APP_MIXER_ROWS) as f32;
    let natural = px(VERTICAL_MASTER_WIDTH
        + VERTICAL_DIVIDER_GAP
        + count * VERTICAL_APP_COL_WIDTH
        + VERTICAL_RIGHT_PAD);
    let width = natural.min((screen_width - margin * 2.0).max(master));
    // Anchor the Master column on the left directly under the speaker icon and
    // expand rightward; if that would clip past the right edge, shift leftward.
    let left = (center - master / 2.0)
        .round()
        .clamp(margin, (screen_width - margin - width).max(margin));
    Span {
        left,
        right: left + width,
    }
}

pub(super) fn app_mixer_extra_height(app_sessions_count: usize) -> f32 {
    if app_sessions_count == 0 {
        34.0
    } else {
        10.0 + app_sessions_count.min(MAX_APP_MIXER_ROWS) as f32 * 34.0
    }
}

pub(super) fn audio_picker_extra_height(outputs_count: usize, inputs_count: usize) -> f32 {
    if outputs_count == 0 && inputs_count == 0 {
        return 0.0;
    }
    let mut h = 12.0;
    if outputs_count > 0 {
        h += 18.0 + outputs_count.min(4) as f32 * 26.0;
    }
    if outputs_count > 0 && inputs_count > 0 {
        h += 4.0;
    }
    if inputs_count > 0 {
        h += 18.0 + inputs_count.min(3) as f32 * 26.0;
    }
    h
}

pub(super) fn horizontal_volume_panel_height(
    output_picker_open: bool,
    audio_outputs_count: usize,
    audio_inputs_count: usize,
    app_sessions_count: usize,
) -> f32 {
    let picker = if output_picker_open {
        audio_picker_extra_height(audio_outputs_count, audio_inputs_count)
    } else {
        0.0
    };
    72.0 + picker + app_mixer_extra_height(app_sessions_count)
}

pub(super) fn horizontal_volume_span_under(center: f32, screen_width: f32, scale: f32) -> Span {
    let px = |value: f32| (value * scale).round();
    let width = px(HORIZONTAL_VOLUME_WIDTH).min((screen_width - px(24.0)).max(px(160.0)));
    let margin = px(12.0).min(screen_width / 10.0);
    let left = (center - width / 2.0)
        .round()
        .clamp(margin, (screen_width - margin - width).max(margin));
    Span {
        left,
        right: left + width,
    }
}

fn hover_fill(light: bool) -> Color {
    if light {
        rgba(0, 0, 0, 14)
    } else {
        rgba(255, 255, 255, 20)
    }
}

fn active_tile_fill(light: bool) -> Color {
    if light {
        rgba(0, 122, 255, 42)
    } else {
        rgba(64, 156, 255, 76)
    }
}

fn active_tile_border(light: bool) -> Color {
    if light {
        rgba(0, 122, 255, 88)
    } else {
        rgba(110, 185, 255, 112)
    }
}

fn pill_track_bg(light: bool) -> Color {
    if light {
        rgba(0, 0, 0, 26)
    } else {
        rgba(255, 255, 255, 36)
    }
}

fn active_dot_color() -> Color {
    rgba(48, 209, 88, 240)
}

fn vertical_fill_color(light: bool, muted: bool) -> Color {
    if muted {
        if light {
            rgba(115, 122, 132, 165)
        } else {
            rgba(160, 168, 180, 155)
        }
    } else if light {
        rgba(40, 48, 58, 220)
    } else {
        rgba(240, 244, 250, 235)
    }
}

fn add_hairline(
    c: &Compositor,
    content: &VisualCollection,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: Color,
) -> Result<()> {
    add_visual(
        c,
        content,
        &c.CreateColorBrushWithColor(color)?.cast()?,
        x,
        y,
        w,
        h,
    )?
    .SetOpacity(0.75)?;
    Ok(())
}

impl MenuBar {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPU hover overlay needs geometry, rectangle and corner radius"
    )]
    fn add_hover_zone(
        &mut self,
        c: &Compositor,
        content: &VisualCollection,
        geometry: IslandGeometry,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
    ) -> Result<()> {
        let (visual, _) = retained_rounded_box(
            c,
            content,
            x,
            y,
            width,
            height,
            radius,
            hover_fill(geometry.light),
            None,
        )?;
        visual.SetOpacity(0.0)?;
        self.hover_zones.push(HoverZone {
            bounds: (
                geometry.left + x,
                geometry.top + y,
                geometry.left + x + width,
                geometry.top + y + height,
            ),
            visual,
        });
        Ok(())
    }

    fn resolve_app_icon(
        &mut self,
        exe_path: &str,
        side: u32,
    ) -> Option<muelle_shell::icons::IconImage> {
        if let Some((_, cached)) = self.app_icon_cache.iter().find(|(p, _)| p == exe_path) {
            return cached.clone();
        }
        let icon = muelle_shell::icons::load_icon(exe_path, side).ok();
        if self.app_icon_cache.len() >= APP_ICON_CACHE_MAX {
            self.app_icon_cache.remove(0);
        }
        self.app_icon_cache
            .push((exe_path.to_owned(), icon.clone()));
        icon
    }

    /// Classic vertical capsule (`44x180` when no apps exist), extending to
    /// `44x198` with a compact chevron when apps are available, and expanding
    /// rightward into vertical per-app columns when `look.volume_mixer_expanded`.
    pub(super) fn draw_vertical_volume_panel(
        &mut self,
        gfx: &Gfx,
        content: &VisualCollection,
        geometry: IslandGeometry,
        look: &Look,
        animate_apps: bool,
    ) -> Result<()> {
        if look.app_sessions.is_empty() {
            return self.draw_volume_capsule(gfx, content, geometry);
        }
        let c = &gfx.compositor;
        let px = |v: f32| geometry.px(v);
        let ink = geometry.ink();
        let master_w = px(VERTICAL_MASTER_WIDTH);
        let master_cx = master_w / 2.0;

        if let Some(volume) = self.status.volume {
            let symbol = if volume.muted {
                glyph::MUTE
            } else {
                glyph::VOLUME[volume.level.min(3) as usize]
            };
            let speaker = gfx.glyph_brush(&[(symbol, 1.0)], geometry.scale, ink)?;
            add_visual(
                c,
                content,
                &speaker.brush.cast()?,
                master_cx - speaker.width / 2.0,
                px(155.0) - speaker.height / 2.0,
                speaker.width,
                speaker.height,
            )?;
            self.island_hits.push(geometry.hit(
                master_cx - px(14.0),
                px(141.0),
                px(28.0),
                px(28.0),
                IslandAction::Mute,
            ));

            let track_left = master_cx - px(2.0);
            let track_top = px(34.0);
            let track_height = px(96.0);
            let percent = self.volume_target.unwrap_or(volume.percent);
            add_rounded_box(
                c,
                content,
                track_left,
                track_top,
                px(4.0),
                track_height,
                px(2.0),
                geometry.control_fill(),
                None,
            )?;
            let (_, fill) = retained_rounded_box(
                c,
                content,
                track_left,
                track_top,
                px(4.0),
                track_height,
                px(2.0),
                vertical_fill_color(geometry.light, false),
                None,
            )?;
            let lbl =
                gfx.text_brush_sized(&format!("{percent}%"), geometry.scale, 10.5, false, ink)?;
            let value = add_visual(
                c,
                content,
                &lbl.brush.cast()?,
                master_cx - lbl.width / 2.0,
                px(12.0),
                lbl.width,
                lbl.height,
            )?;
            value.SetOpacity(0.8)?;
            let mut controls = VolumeControls {
                fill,
                value: Some(value),
                geometry,
                length: track_height,
                horizontal: false,
                track_height: 4.0,
                value_anchor: Some(ValueAnchor::CenteredTop {
                    center_x: master_cx,
                    top_y: px(12.0),
                }),
                position_percent: None,
                label_percent: percent,
            };
            controls.move_to(percent)?;
            self.volume_controls = Some(controls);
            self.island_hits.push(geometry.hit(
                master_cx - px(14.0),
                track_top - px(8.0),
                px(28.0),
                track_height + px(16.0),
                IslandAction::Volume(VolumeTrack {
                    start: geometry.top + track_top + track_height,
                    end: geometry.top + track_top,
                    across: geometry.left + master_cx,
                    horizontal: false,
                }),
            ));
        }

        // Compact, subtle extend / collapse chevron under the speaker mute icon.
        let chev_cy = px(181.0);
        let chev_size = px(16.0);
        let chev_x = master_cx - chev_size / 2.0;
        let chev_y = chev_cy - chev_size / 2.0;
        self.add_hover_zone(
            c,
            content,
            geometry,
            chev_x,
            chev_y,
            chev_size,
            chev_size,
            chev_size / 2.0,
        )?;
        let chev_glyph = if look.volume_mixer_expanded {
            '\u{E76B}'
        } else {
            '\u{E76C}'
        };
        let chev = gfx.glyph_brush(&[(chev_glyph, 1.0)], geometry.scale * 0.45, ink)?;
        add_visual(
            c,
            content,
            &chev.brush.cast()?,
            master_cx - chev.width / 2.0,
            chev_cy - chev.height / 2.0,
            chev.width,
            chev.height,
        )?
        .SetOpacity(0.50)?;
        self.island_hits.push(geometry.hit(
            master_cx - px(13.0),
            chev_cy - px(10.0),
            px(26.0),
            px(20.0),
            IslandAction::ToggleVerticalMixer,
        ));

        if !look.volume_mixer_expanded {
            return Ok(());
        }

        // Group divider + app columns so expanding can fade and slide smoothly.
        let apps_group = c.CreateContainerVisual()?;
        let apps_layers = apps_group.Children()?;

        add_hairline(
            c,
            &apps_layers,
            master_w + px(4.0),
            px(14.0),
            geometry.scale.max(1.0),
            px(VERTICAL_EXTENDED_HEIGHT - 28.0),
            geometry.border(),
        )?;

        let col_w = px(VERTICAL_APP_COL_WIDTH);
        let icon_side = px(18.0).max(1.0);
        let icon_px = icon_side as u32;
        let track_top = px(34.0);
        let track_height = px(96.0);
        let mut col_x = master_w + px(VERTICAL_DIVIDER_GAP);

        for (idx, (_app_name, app_pct, app_muted, app_active, exe_path)) in look
            .app_sessions
            .iter()
            .take(MAX_APP_MIXER_ROWS)
            .enumerate()
        {
            let cx = col_x + col_w / 2.0;

            let pct_lbl =
                gfx.text_brush_sized(&format!("{app_pct}%"), geometry.scale, 10.5, false, ink)?;
            let pct_vis = add_visual(
                c,
                &apps_layers,
                &pct_lbl.brush.cast()?,
                cx - pct_lbl.width / 2.0,
                px(12.0),
                pct_lbl.width,
                pct_lbl.height,
            )?;
            pct_vis.SetOpacity(if *app_muted { 0.45 } else { 0.80 })?;

            let track_left = cx - px(2.0);
            add_rounded_box(
                c,
                &apps_layers,
                track_left,
                track_top,
                px(4.0),
                track_height,
                px(2.0),
                geometry.control_fill(),
                None,
            )?;
            let (_, fill) = retained_rounded_box(
                c,
                &apps_layers,
                track_left,
                track_top,
                px(4.0),
                track_height,
                px(2.0),
                vertical_fill_color(geometry.light, *app_muted),
                None,
            )?;
            let mut slider = AppSliderControls {
                fill,
                value: pct_vis,
                geometry,
                length: track_height,
                horizontal: false,
                track_height: 4.0,
                value_anchor: ValueAnchor::CenteredTop {
                    center_x: cx,
                    top_y: px(12.0),
                },
                font_size: 10.5,
                bold: false,
                position_percent: None,
                label_percent: Some(*app_pct),
            };
            slider.move_to(*app_pct)?;
            self.app_volume_controls.push((idx, slider));

            let hit_w = (col_w - px(10.0)).max(px(24.0));
            self.island_hits.push(geometry.hit(
                cx - hit_w / 2.0,
                track_top - px(8.0),
                hit_w,
                track_height + px(16.0),
                IslandAction::AppVolume(
                    idx,
                    VolumeTrack {
                        start: geometry.top + track_top + track_height,
                        end: geometry.top + track_top,
                        across: geometry.left + cx,
                        horizontal: false,
                    },
                ),
            ));

            // App icon button at y = 155 (click to mute/unmute).
            let btn_s = px(28.0);
            self.add_hover_zone(
                c,
                &apps_layers,
                geometry,
                cx - btn_s / 2.0,
                px(155.0) - btn_s / 2.0,
                btn_s,
                btn_s,
                btn_s / 2.0,
            )?;
            let app_icon = exe_path
                .as_deref()
                .and_then(|path| self.resolve_app_icon(path, icon_px));
            if let Some(icon) = app_icon
                && let Ok(brush) = gfx.icon_brush(&icon, icon_px)
            {
                let vis = add_visual(
                    c,
                    &apps_layers,
                    &brush.cast()?,
                    cx - icon_side / 2.0,
                    px(155.0) - icon_side / 2.0,
                    icon_side,
                    icon_side,
                )?;
                if *app_muted {
                    vis.SetOpacity(0.42)?;
                }
            } else {
                let sym = if *app_muted { glyph::MUTE } else { '\u{E994}' };
                let sym_b = gfx.glyph_brush(&[(sym, 1.0)], geometry.scale * 0.72, ink)?;
                add_visual(
                    c,
                    &apps_layers,
                    &sym_b.brush.cast()?,
                    cx - sym_b.width / 2.0,
                    px(155.0) - sym_b.height / 2.0,
                    sym_b.width,
                    sym_b.height,
                )?
                .SetOpacity(if *app_muted { 0.45 } else { 0.88 })?;
            }
            self.island_hits.push(geometry.hit(
                cx - btn_s / 2.0,
                px(155.0) - btn_s / 2.0,
                btn_s,
                btn_s,
                IslandAction::ToggleAppMute(idx),
            ));

            // Active playing dot or subtle muted glyph aligned with Master's chevron.
            if *app_muted {
                let mute_b = gfx.glyph_brush(&[(glyph::MUTE, 1.0)], geometry.scale * 0.45, ink)?;
                add_visual(
                    c,
                    &apps_layers,
                    &mute_b.brush.cast()?,
                    cx - mute_b.width / 2.0,
                    chev_cy - mute_b.height / 2.0,
                    mute_b.width,
                    mute_b.height,
                )?
                .SetOpacity(0.48)?;
            } else if *app_active {
                let dot_d = px(4.5).max(4.0);
                add_rounded_box(
                    c,
                    &apps_layers,
                    cx - dot_d / 2.0,
                    chev_cy - dot_d / 2.0,
                    dot_d,
                    dot_d,
                    dot_d / 2.0,
                    active_dot_color(),
                    None,
                )?;
            }

            // Full-column tooltip zone for native StatusTip showing the app's name.
            self.app_tip_zones.push((
                idx,
                (
                    geometry.left + col_x,
                    geometry.top,
                    geometry.left + col_x + col_w,
                    geometry.top + px(VERTICAL_EXTENDED_HEIGHT),
                ),
            ));

            col_x += col_w;
        }

        content.InsertAtTop(&apps_group)?;
        if animate_apps {
            let ease = c.CreateCubicBezierEasingFunction(
                Vector2::new(0.22, 1.0),
                Vector2::new(0.36, 1.0),
            )?;
            let fade = c.CreateScalarKeyFrameAnimation()?;
            fade.SetDuration(TimeSpan {
                Duration: 180 * 10_000,
            })?;
            fade.InsertKeyFrame(0.0, 0.0)?;
            fade.InsertKeyFrameWithEasingFunction(1.0, 1.0, &ease)?;
            let _ = apps_group.StartAnimation(h!("Opacity"), &fade);
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Shared icon pill toggle button with GPU hover for horizontal volume popup"
    )]
    fn draw_icon_pill(
        &mut self,
        gfx: &Gfx,
        content: &VisualCollection,
        geometry: IslandGeometry,
        x: f32,
        y: f32,
        size: f32,
        sym: char,
        active: bool,
        action: IslandAction,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| geometry.px(v);
        let light = geometry.light;
        self.add_hover_zone(c, content, geometry, x, y, size, size, px(6.0))?;
        if active {
            add_rounded_box(
                c,
                content,
                x,
                y,
                size,
                size,
                px(6.0),
                active_tile_fill(light),
                Some(active_tile_border(light)),
            )?;
        }
        let icon = gfx.glyph_brush(&[(sym, 1.0)], geometry.scale * 0.60, geometry.ink())?;
        add_visual(
            c,
            content,
            &icon.brush.cast()?,
            x + (size - icon.width) / 2.0,
            y + (size - icon.height) / 2.0,
            icon.width,
            icon.height,
        )?
        .SetOpacity(if active { 0.98 } else { 0.68 })?;
        self.island_hits.push(geometry.hit(
            x - px(2.0),
            y - px(2.0),
            size + px(4.0),
            size + px(4.0),
            action,
        ));
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPU-retained horizontal master volume row"
    )]
    fn draw_master_volume_row(
        &mut self,
        gfx: &Gfx,
        content: &VisualCollection,
        geometry: IslandGeometry,
        left_x: f32,
        vol_y: f32,
        content_w: f32,
        vol_h: f32,
    ) -> Result<()> {
        let Some(volume) = self.status.volume else {
            return Ok(());
        };
        let c = &gfx.compositor;
        let px = |v: f32| geometry.px(v);
        let ink = geometry.ink();
        let light = geometry.light;
        let percent = self.volume_target.unwrap_or(volume.percent);
        let sym = if volume.muted {
            glyph::MUTE
        } else {
            glyph::VOLUME[volume.level.min(3) as usize]
        };
        let mute_btn_s = px(24.0);
        let mute_btn_x = left_x - px(4.0);
        let mute_btn_y = vol_y + (vol_h - mute_btn_s) / 2.0;
        self.add_hover_zone(
            c,
            content,
            geometry,
            mute_btn_x,
            mute_btn_y,
            mute_btn_s,
            mute_btn_s,
            mute_btn_s / 2.0,
        )?;
        let mute_icon = gfx.glyph_brush(&[(sym, 1.0)], geometry.scale * 0.84, ink)?;
        add_visual(
            c,
            content,
            &mute_icon.brush.cast()?,
            mute_btn_x + (mute_btn_s - mute_icon.width) / 2.0,
            mute_btn_y + (mute_btn_s - mute_icon.height) / 2.0,
            mute_icon.width,
            mute_icon.height,
        )?
        .SetOpacity(0.90)?;
        self.island_hits.push(geometry.hit(
            mute_btn_x,
            mute_btn_y,
            mute_btn_s,
            mute_btn_s,
            IslandAction::Mute,
        ));

        let track_x = left_x + px(28.0);
        let track_w = (content_w - px(28.0) - px(38.0)).max(px(40.0));
        let track_h_logical = 6.0;
        let track_h = px(track_h_logical);
        let track_y = vol_y + (vol_h - track_h) / 2.0;
        let center_y = vol_y + vol_h / 2.0;

        add_rounded_box(
            c,
            content,
            track_x,
            track_y,
            track_w,
            track_h,
            track_h / 2.0,
            pill_track_bg(light),
            None,
        )?;
        let fill_color = if volume.muted {
            if light {
                rgba(115, 122, 132, 180)
            } else {
                rgba(160, 168, 180, 175)
            }
        } else if light {
            rgba(0, 122, 255, 235)
        } else {
            rgba(244, 247, 252, 238)
        };
        let (_, fill) = retained_rounded_box(
            c,
            content,
            track_x,
            track_y,
            track_w,
            track_h,
            track_h / 2.0,
            fill_color,
            None,
        )?;
        let right_edge = left_x + content_w;
        let pct_lbl =
            gfx.text_brush_sized(&format!("{percent}%"), geometry.scale, 10.5, true, ink)?;
        let value = add_visual(
            c,
            content,
            &pct_lbl.brush.cast()?,
            right_edge - pct_lbl.width,
            center_y - pct_lbl.height / 2.0,
            pct_lbl.width,
            pct_lbl.height,
        )?;
        value.SetOpacity(0.80)?;

        let mut controls = VolumeControls {
            fill,
            value: Some(value),
            geometry,
            length: track_w,
            horizontal: true,
            track_height: track_h_logical,
            value_anchor: Some(ValueAnchor::RightAligned {
                right_edge,
                center_y,
            }),
            position_percent: None,
            label_percent: percent,
        };
        controls.move_to(percent)?;
        self.volume_controls = Some(controls);

        self.island_hits.push(geometry.hit(
            track_x - px(4.0),
            vol_y + px(2.0),
            track_w + px(8.0),
            vol_h - px(4.0),
            IslandAction::Volume(VolumeTrack {
                start: geometry.left + track_x,
                end: geometry.left + track_x + track_w,
                across: geometry.top + center_y,
                horizontal: true,
            }),
        ));
        Ok(())
    }

    fn draw_audio_device_picker(
        &mut self,
        gfx: &Gfx,
        content: &VisualCollection,
        geometry: IslandGeometry,
        left_x: f32,
        sep_y: f32,
        content_w: f32,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| geometry.px(v);
        let ink = geometry.ink();
        let light = geometry.light;
        let text = strings::text();

        add_hairline(
            c,
            content,
            left_x,
            sep_y,
            content_w,
            geometry.scale.max(1.0),
            geometry.border(),
        )?;

        let mut py = sep_y + px(6.0);
        let row_x = left_x - px(4.0);
        let row_w = content_w + px(8.0);
        let row_h = px(24.0);

        let outputs: Vec<_> = self.audio_outputs.iter().take(4).cloned().collect();
        if !outputs.is_empty() {
            let hdr = gfx.text_brush_sized(text.sound_output, geometry.scale, 9.4, true, ink)?;
            add_visual(
                c,
                content,
                &hdr.brush.cast()?,
                left_x,
                py + px(1.0),
                hdr.width,
                hdr.height,
            )?
            .SetOpacity(0.52)?;
            py += px(18.0);
            for (idx, dev) in outputs.iter().enumerate() {
                self.add_hover_zone(c, content, geometry, row_x, py, row_w, row_h, px(7.0))?;
                if dev.default {
                    add_rounded_box(
                        c,
                        content,
                        row_x,
                        py,
                        row_w,
                        row_h,
                        px(7.0),
                        active_tile_fill(light),
                        None,
                    )?;
                    let check =
                        gfx.glyph_brush(&[('\u{E73E}', 1.0)], geometry.scale * 0.62, ink)?;
                    add_visual(
                        c,
                        content,
                        &check.brush.cast()?,
                        row_x + row_w - px(8.0) - check.width,
                        py + (row_h - check.height) / 2.0,
                        check.width,
                        check.height,
                    )?
                    .SetOpacity(0.95)?;
                }
                let lbl = gfx.text_brush_fitted(
                    &dev.name,
                    geometry.scale,
                    10.1,
                    dev.default,
                    ink,
                    row_w - px(28.0),
                )?;
                add_visual(
                    c,
                    content,
                    &lbl.brush.cast()?,
                    row_x + px(8.0),
                    py + (row_h - lbl.height) / 2.0,
                    lbl.width,
                    lbl.height,
                )?
                .SetOpacity(if dev.default { 0.98 } else { 0.76 })?;
                self.island_hits.push(geometry.hit(
                    row_x,
                    py,
                    row_w,
                    row_h,
                    IslandAction::SelectAudioOutput(idx),
                ));
                py += px(26.0);
            }
        }

        let inputs: Vec<_> = self.audio_inputs.iter().take(3).cloned().collect();
        if !outputs.is_empty() && !inputs.is_empty() {
            py += px(4.0);
        }
        if !inputs.is_empty() {
            let hdr = gfx.text_brush_sized(text.sound_input, geometry.scale, 9.4, true, ink)?;
            add_visual(
                c,
                content,
                &hdr.brush.cast()?,
                left_x,
                py + px(1.0),
                hdr.width,
                hdr.height,
            )?
            .SetOpacity(0.52)?;
            py += px(18.0);
            for (idx, dev) in inputs.iter().enumerate() {
                self.add_hover_zone(c, content, geometry, row_x, py, row_w, row_h, px(7.0))?;
                if dev.default {
                    add_rounded_box(
                        c,
                        content,
                        row_x,
                        py,
                        row_w,
                        row_h,
                        px(7.0),
                        active_tile_fill(light),
                        None,
                    )?;
                    let check =
                        gfx.glyph_brush(&[('\u{E73E}', 1.0)], geometry.scale * 0.62, ink)?;
                    add_visual(
                        c,
                        content,
                        &check.brush.cast()?,
                        row_x + row_w - px(8.0) - check.width,
                        py + (row_h - check.height) / 2.0,
                        check.width,
                        check.height,
                    )?
                    .SetOpacity(0.95)?;
                }
                let lbl = gfx.text_brush_fitted(
                    &dev.name,
                    geometry.scale,
                    10.1,
                    dev.default,
                    ink,
                    row_w - px(28.0),
                )?;
                add_visual(
                    c,
                    content,
                    &lbl.brush.cast()?,
                    row_x + px(8.0),
                    py + (row_h - lbl.height) / 2.0,
                    lbl.width,
                    lbl.height,
                )?
                .SetOpacity(if dev.default { 0.98 } else { 0.76 })?;
                self.island_hits.push(geometry.hit(
                    row_x,
                    py,
                    row_w,
                    row_h,
                    IslandAction::SelectAudioInput(idx),
                ));
                py += px(26.0);
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Clean native-glass per-app mixer rows for the horizontal Volume popup"
    )]
    fn draw_app_mixer_rows(
        &mut self,
        gfx: &Gfx,
        content: &VisualCollection,
        geometry: IslandGeometry,
        left_x: f32,
        sep_y: f32,
        content_w: f32,
        extra_h: f32,
        app_sessions: &[(String, u8, bool, bool, Option<String>)],
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| geometry.px(v);
        let ink = geometry.ink();
        let light = geometry.light;
        let text = strings::text();

        add_hairline(
            c,
            content,
            left_x,
            sep_y,
            content_w,
            geometry.scale.max(1.0),
            geometry.border(),
        )?;
        if app_sessions.is_empty() {
            let empty_lbl = gfx.text_brush_fitted(
                text.volume_no_apps,
                geometry.scale,
                10.4,
                false,
                ink,
                content_w,
            )?;
            add_visual(
                c,
                content,
                &empty_lbl.brush.cast()?,
                left_x + (content_w - empty_lbl.width) / 2.0,
                sep_y + (extra_h - empty_lbl.height) / 2.0,
                empty_lbl.width,
                empty_lbl.height,
            )?
            .SetOpacity(0.55)?;
            return Ok(());
        }

        let mut my = sep_y + px(6.0);
        let row_h = px(34.0);
        let icon_side = px(16.0).max(1.0);
        let icon_px = icon_side as u32;
        let track_bg = pill_track_bg(light);

        for (idx, (app_name, app_pct, app_muted, app_active, exe_path)) in
            app_sessions.iter().take(MAX_APP_MIXER_ROWS).enumerate()
        {
            let is_playing = *app_active && !*app_muted;

            let pct_text = if *app_muted {
                text.volume_muted.to_owned()
            } else {
                format!("{app_pct}%")
            };
            let pct_b = gfx.text_brush_sized(&pct_text, geometry.scale, 9.5, true, ink)?;
            let dot_d = px(5.0).max(4.0);
            let dot_room = if is_playing { dot_d + px(5.0) } else { 0.0 };
            let text_left = left_x + px(22.0);
            let max_name_w =
                (left_x + content_w - text_left - pct_b.width - px(8.0) - dot_room).max(px(36.0));

            // App icon button (click to mute/unmute — no redundant second speaker glyph).
            let icon_btn_s = px(22.0);
            let icon_cx = left_x + icon_side / 2.0;
            let icon_cy = my + px(1.0) + icon_side / 2.0;
            self.add_hover_zone(
                c,
                content,
                geometry,
                icon_cx - icon_btn_s / 2.0,
                icon_cy - icon_btn_s / 2.0,
                icon_btn_s,
                icon_btn_s,
                icon_btn_s / 2.0,
            )?;
            let app_icon = exe_path
                .as_deref()
                .and_then(|path| self.resolve_app_icon(path, icon_px));
            if let Some(icon) = app_icon
                && let Ok(brush) = gfx.icon_brush(&icon, icon_px)
            {
                let vis = add_visual(
                    c,
                    content,
                    &brush.cast()?,
                    left_x,
                    my + px(1.0),
                    icon_side,
                    icon_side,
                )?;
                if *app_muted {
                    vis.SetOpacity(0.42)?;
                }
            } else {
                let sym = if *app_muted { glyph::MUTE } else { '\u{E994}' };
                let sym_b = gfx.glyph_brush(&[(sym, 1.0)], geometry.scale * 0.65, ink)?;
                add_visual(
                    c,
                    content,
                    &sym_b.brush.cast()?,
                    icon_cx - sym_b.width / 2.0,
                    icon_cy - sym_b.height / 2.0,
                    sym_b.width,
                    sym_b.height,
                )?
                .SetOpacity(if *app_muted { 0.45 } else { 0.85 })?;
            }
            self.island_hits.push(geometry.hit(
                icon_cx - icon_btn_s / 2.0,
                icon_cy - icon_btn_s / 2.0,
                icon_btn_s,
                icon_btn_s,
                IslandAction::ToggleAppMute(idx),
            ));

            let app_lbl =
                gfx.text_brush_fitted(app_name, geometry.scale, 10.4, true, ink, max_name_w)?;
            add_visual(
                c,
                content,
                &app_lbl.brush.cast()?,
                text_left,
                my + px(1.0),
                app_lbl.width,
                app_lbl.height,
            )?
            .SetOpacity(if *app_muted { 0.50 } else { 0.94 })?;

            if is_playing {
                add_rounded_box(
                    c,
                    content,
                    text_left + app_lbl.width + px(5.0),
                    my + px(1.0) + (app_lbl.height - dot_d) / 2.0,
                    dot_d,
                    dot_d,
                    dot_d / 2.0,
                    active_dot_color(),
                    None,
                )?;
            }

            let pct_right = left_x + content_w;
            let pct_center_y = my + px(1.0) + app_lbl.height / 2.0;
            let pct_vis = add_visual(
                c,
                content,
                &pct_b.brush.cast()?,
                pct_right - pct_b.width,
                pct_center_y - pct_b.height / 2.0,
                pct_b.width,
                pct_b.height,
            )?;
            pct_vis.SetOpacity(0.72)?;

            // Sleek 4px slider aligned directly under the app name.
            let app_track_x = text_left;
            let app_track_w = (content_w - px(22.0)).max(px(40.0));
            let track_h_logical = 4.0;
            let app_track_h = px(track_h_logical);
            let app_track_y = my + px(21.0);

            add_rounded_box(
                c,
                content,
                app_track_x,
                app_track_y,
                app_track_w,
                app_track_h,
                app_track_h / 2.0,
                track_bg,
                None,
            )?;
            let app_fill_color = if *app_muted {
                if light {
                    rgba(115, 122, 132, 180)
                } else {
                    rgba(160, 168, 180, 170)
                }
            } else if light {
                rgba(0, 122, 255, 232)
            } else {
                rgba(115, 185, 255, 238)
            };
            let (_, fill) = retained_rounded_box(
                c,
                content,
                app_track_x,
                app_track_y,
                app_track_w,
                app_track_h,
                app_track_h / 2.0,
                app_fill_color,
                None,
            )?;
            let mut slider = AppSliderControls {
                fill,
                value: pct_vis,
                geometry,
                length: app_track_w,
                horizontal: true,
                track_height: track_h_logical,
                value_anchor: ValueAnchor::RightAligned {
                    right_edge: pct_right,
                    center_y: pct_center_y,
                },
                font_size: 9.5,
                bold: true,
                position_percent: None,
                label_percent: (!*app_muted).then_some(*app_pct),
            };
            slider.move_to(*app_pct)?;
            self.app_volume_controls.push((idx, slider));

            let track_cy = app_track_y + app_track_h / 2.0;
            self.island_hits.push(geometry.hit(
                app_track_x - px(4.0),
                track_cy - px(7.0),
                app_track_w + px(8.0),
                px(14.0),
                IslandAction::AppVolume(
                    idx,
                    VolumeTrack {
                        start: geometry.left + app_track_x,
                        end: geometry.left + app_track_x + app_track_w,
                        across: geometry.top + track_cy,
                        horizontal: true,
                    },
                ),
            ));
            my += row_h;
        }
        Ok(())
    }

    /// Option A — Native Glass Clean (`272px`): drawn directly on `popup_surface`
    /// with no nested card box. Header with output device name & picker toggle,
    /// sleek `6px` Master slider, optional inline Output/Input picker, and
    /// compact `34px` per-app rows with `4px` sliders.
    pub(super) fn draw_horizontal_volume_panel(
        &mut self,
        gfx: &Gfx,
        content: &VisualCollection,
        geometry: IslandGeometry,
        look: &Look,
        animate_picker: bool,
    ) -> Result<()> {
        let c = &gfx.compositor;
        let px = |v: f32| geometry.px(v);
        let ink = geometry.ink();
        let pad_x = px(14.0);
        let pad_top = px(10.0);
        let content_w = geometry.width - 2.0 * pad_x;
        let header_h = px(24.0);
        let vol_h = px(30.0);
        let picker_h = if look.volume_output_picker_open {
            px(audio_picker_extra_height(
                look.audio_outputs_count,
                look.audio_inputs_count,
            ))
        } else {
            0.0
        };
        let mixer_h = px(app_mixer_extra_height(look.app_sessions.len()));

        let pill_s = px(20.0);
        let pill_y = pad_top + (header_h - pill_s) / 2.0;
        let picker_x = geometry.width - pad_x - pill_s;
        let has_picker = !self.audio_outputs.is_empty() || !self.audio_inputs.is_empty();
        let right_room = if has_picker { px(26.0) } else { 0.0 };
        let output_title = look
            .default_output_name
            .as_deref()
            .unwrap_or(strings::text().sound_output);
        let title_lbl = gfx.text_brush_fitted(
            output_title,
            geometry.scale,
            11.0,
            true,
            ink,
            (content_w - right_room).max(px(40.0)),
        )?;
        add_visual(
            c,
            content,
            &title_lbl.brush.cast()?,
            pad_x,
            pad_top + (header_h - title_lbl.height) / 2.0,
            title_lbl.width,
            title_lbl.height,
        )?
        .SetOpacity(0.94)?;

        if has_picker {
            let chev = if look.volume_output_picker_open {
                '\u{E70E}'
            } else {
                '\u{E70D}'
            };
            self.draw_icon_pill(
                gfx,
                content,
                geometry,
                picker_x,
                pill_y,
                pill_s,
                chev,
                look.volume_output_picker_open,
                IslandAction::ToggleVolumeOutputPicker,
            )?;
        }

        let vol_y = pad_top + header_h;
        self.draw_master_volume_row(gfx, content, geometry, pad_x, vol_y, content_w, vol_h)?;

        let mut sep_y = vol_y + vol_h;
        if picker_h > 0.0 {
            let picker_group = c.CreateContainerVisual()?;
            let picker_layers = picker_group.Children()?;
            self.draw_audio_device_picker(gfx, &picker_layers, geometry, pad_x, sep_y, content_w)?;
            content.InsertAtTop(&picker_group)?;
            if animate_picker {
                let ease = c.CreateCubicBezierEasingFunction(
                    Vector2::new(0.22, 1.0),
                    Vector2::new(0.36, 1.0),
                )?;
                let fade = c.CreateScalarKeyFrameAnimation()?;
                fade.SetDuration(TimeSpan {
                    Duration: 150 * 10_000,
                })?;
                fade.InsertKeyFrame(0.0, 0.0)?;
                fade.InsertKeyFrameWithEasingFunction(1.0, 1.0, &ease)?;
                let slide = c.CreateScalarKeyFrameAnimation()?;
                slide.SetDuration(TimeSpan {
                    Duration: 180 * 10_000,
                })?;
                slide.InsertKeyFrame(0.0, -px(4.0))?;
                slide.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease)?;
                let _ = picker_group.StartAnimation(h!("Opacity"), &fade);
                let _ = picker_group.StartAnimation(h!("Offset.Y"), &slide);
            }
            sep_y += picker_h;
        }
        self.draw_app_mixer_rows(
            gfx,
            content,
            geometry,
            pad_x,
            sep_y,
            content_w,
            mixer_h,
            &look.app_sessions,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_height_keeps_original_180_without_apps_and_extends_with_apps() {
        assert_eq!(vertical_volume_panel_height(false), 180.0);
        assert_eq!(vertical_volume_panel_height(true), 198.0);
    }

    #[test]
    fn vertical_span_centers_when_collapsed_expands_rightward_and_clamps_at_right_edge() {
        let collapsed = vertical_volume_span_under(500.0, 1200.0, 1.0, 0);
        assert_eq!(
            collapsed,
            Span {
                left: 478.0,
                right: 522.0
            }
        );

        let expanded = vertical_volume_span_under(500.0, 1200.0, 1.0, 2);
        assert_eq!(expanded.left, 478.0);
        assert_eq!(expanded.width(), 44.0 + 9.0 + 92.0 + 6.0);

        let clamped = vertical_volume_span_under(1160.0, 1200.0, 1.0, 3);
        assert_eq!(clamped.right, 1192.0);
        assert_eq!(clamped.width(), 44.0 + 9.0 + 138.0 + 6.0);

        // Caps at 5 apps.
        let five = vertical_volume_span_under(200.0, 1600.0, 1.0, 5);
        let eight = vertical_volume_span_under(200.0, 1600.0, 1.0, 8);
        assert_eq!(five, eight);
    }

    #[test]
    fn horizontal_span_centers_and_clamps_inside_margins() {
        let mid = horizontal_volume_span_under(600.0, 1200.0, 1.0);
        assert_eq!(
            mid,
            Span {
                left: 464.0,
                right: 736.0
            }
        );

        let right = horizontal_volume_span_under(1180.0, 1200.0, 1.0);
        assert_eq!(right.right, 1188.0);
        assert_eq!(right.width(), 272.0);
    }

    #[test]
    fn horizontal_height_grows_for_picker_and_caps_apps_at_five() {
        assert_eq!(horizontal_volume_panel_height(false, 2, 1, 0), 106.0);
        assert_eq!(horizontal_volume_panel_height(false, 2, 1, 3), 184.0);
        assert_eq!(horizontal_volume_panel_height(false, 2, 1, 5), 252.0);
        assert_eq!(horizontal_volume_panel_height(false, 2, 1, 9), 252.0);
        assert!(
            horizontal_volume_panel_height(true, 2, 1, 2)
                > horizontal_volume_panel_height(false, 2, 1, 2)
        );
    }
}

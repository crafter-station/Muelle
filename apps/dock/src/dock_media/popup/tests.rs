use super::Layout;
use muelle_config::PlayerStyle;
use muelle_core::frame::DockEdge;
use windows::Win32::Foundation::RECT;

#[test]
fn bottom_dock_popup_anchors_above_card_and_expands_upward_for_library() {
    let screen = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let anchor = RECT {
        left: 1100,
        top: 1016,
        right: 1320,
        bottom: 1064,
    };
    let closed = Layout::compute(
        anchor,
        screen,
        DockEdge::Bottom,
        1.0,
        PlayerStyle::Card,
        false,
        false,
        true,
    );
    let open = Layout::compute(
        anchor,
        screen,
        DockEdge::Bottom,
        1.0,
        PlayerStyle::Card,
        false,
        true,
        true,
    );
    // Bottom edge stays anchored right above the Dock card while library opens upward.
    assert_eq!(closed.bounds.bottom, open.bounds.bottom);
    assert!(open.bounds.top < closed.bounds.top);
    assert!(open.bounds.top >= screen.top);
    assert!(closed.volume_span.is_none());
}

#[test]
fn classic_style_attaches_volume_capsule_beside_player() {
    let screen = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let anchor = RECT {
        left: 800,
        top: 1016,
        right: 1020,
        bottom: 1064,
    };
    let with_vol = Layout::compute(
        anchor,
        screen,
        DockEdge::Bottom,
        1.0,
        PlayerStyle::Classic,
        false,
        false,
        true,
    );
    let no_vol = Layout::compute(
        anchor,
        screen,
        DockEdge::Bottom,
        1.0,
        PlayerStyle::Classic,
        false,
        false,
        false,
    );
    assert!(with_vol.volume_span.is_some());
    assert!(no_vol.volume_span.is_none());
    assert!(
        with_vol.bounds.right - with_vol.bounds.left > no_vol.bounds.right - no_vol.bounds.left
    );
}

#[test]
fn side_dock_popup_stays_inside_screen_on_left_and_right_edges() {
    let screen = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let left_anchor = RECT {
        left: 8,
        top: 500,
        right: 56,
        bottom: 580,
    };
    let left = Layout::compute(
        left_anchor,
        screen,
        DockEdge::Left,
        1.0,
        PlayerStyle::Card,
        false,
        false,
        true,
    );
    assert!(left.bounds.left + left.player_top as i32 >= left_anchor.right);

    let right_anchor = RECT {
        left: 1864,
        top: 500,
        right: 1912,
        bottom: 580,
    };
    let right = Layout::compute(
        right_anchor,
        screen,
        DockEdge::Right,
        1.0,
        PlayerStyle::Card,
        false,
        false,
        true,
    );
    assert!(right.bounds.right - right.player_top as i32 <= right_anchor.left);
}

/// Issue #498: each redraw closes the tree it replaces, and a cover closed with
/// it could not be drawn again, which left the song list without its hit areas.
#[test]
#[ignore = "Offscreen composition only; no windows, focus or audio"]
fn a_cached_cover_outlives_the_tree_it_was_drawn_in() -> anyhow::Result<()> {
    use crate::weather::{close_tree, close_tree_keeping};
    use windows::Win32::System::WinRT::{
        CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
        DispatcherQueueOptions,
    };
    let _queue = unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?
    };
    let gfx = crate::gfx::Gfx::new()?;
    let cover = gfx.gradient_cover_brush("Song", "Artist", 34, 17.0)?;
    let draw = || -> anyhow::Result<_> {
        let root = gfx.compositor.CreateContainerVisual()?;
        let sprite = gfx.compositor.CreateSpriteVisual()?;
        sprite.SetBrush(&cover)?;
        root.Children()?.InsertAtTop(&sprite)?;
        Ok(root)
    };
    for _ in 0..3 {
        close_tree_keeping(&draw()?, std::slice::from_ref(&cover));
        assert!(cover.Surface().is_ok());
    }
    close_tree(&draw()?);
    assert!(draw().is_err(), "an unkept cover is closed with its tree");
    Ok(())
}

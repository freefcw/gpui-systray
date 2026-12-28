use crate::{TrayAnchor, WindowPosition};
use gpui::{Bounds, DevicePixels, Pixels, PlatformDisplay, Point, Size, point, px, size};
use std::rc::Rc;

/// Compute window bounds from a desired size and a semantic [`WindowPosition`].
///
/// Works cleanly across single- and multi-monitor layouts on macOS, Windows, and Linux:
/// - `TrayAnchored` centers the popup horizontally under the tray icon and clamps it
///   inside the display's `visible_bounds()` (so icons near screen edges stay visible
///   and icons in a bottom taskbar open above the panel).
pub fn compute_window_bounds(
    window_size: Size<Pixels>,
    position: &WindowPosition,
    displays: &[Rc<dyn PlatformDisplay>],
    primary_display: Option<&Rc<dyn PlatformDisplay>>,
) -> Bounds<Pixels> {
    match position {
        WindowPosition::Center => {
            if let Some(display) = primary_display {
                center_in(window_size, display.visible_bounds())
            } else {
                Bounds::new(Point::default(), window_size)
            }
        }
        WindowPosition::CenterOnDisplay(id) => {
            let display_bounds = displays
                .iter()
                .find(|d| d.id() == *id)
                .map(|d| d.visible_bounds());
            if let Some(bounds) = display_bounds {
                center_in(window_size, bounds)
            } else if let Some(display) = primary_display {
                center_in(window_size, display.visible_bounds())
            } else {
                Bounds::new(Point::default(), window_size)
            }
        }
        WindowPosition::TrayAnchored(anchor) => {
            let tray_bounds = anchor.bounds;
            let x = tray_bounds.origin.x + (tray_bounds.size.width - window_size.width) * 0.5;
            let y = tray_bounds.origin.y + tray_bounds.size.height;
            let local_position = point(x, y);
            let Some(display) = displays
                .iter()
                .find(|display| display.id() == anchor.display_id)
            else {
                return Bounds::new(local_position, window_size);
            };
            // On macOS, `display.bounds().origin` is (0, 0) and `visible_bounds()` is display-local.
            // On Windows and X11, `display.bounds().origin` is the monitor's global origin and
            // `visible_bounds()` is in global coordinates. Adding `display.bounds().origin` maps
            // display-local coordinates into the display's window coordinate space on every OS.
            let placed_origin = display.bounds().origin + local_position;
            keep_within(
                Bounds::new(placed_origin, window_size),
                display.visible_bounds(),
            )
        }
        WindowPosition::TopRight { margin } => {
            corner_position(window_size, primary_display, *margin, true, false)
        }
        WindowPosition::BottomRight { margin } => {
            corner_position(window_size, primary_display, *margin, true, true)
        }
        WindowPosition::TopLeft { margin } => {
            corner_position(window_size, primary_display, *margin, false, false)
        }
        WindowPosition::BottomLeft { margin } => {
            corner_position(window_size, primary_display, *margin, false, true)
        }
    }
}

/// Convenience helper that calls [`compute_window_bounds`] using `cx.displays()` and
/// `cx.primary_display()`.
pub fn compute_window_bounds_for_app(
    window_size: Size<Pixels>,
    position: &WindowPosition,
    cx: &gpui::App,
) -> Bounds<Pixels> {
    let displays = cx.displays();
    let primary = cx.primary_display();
    compute_window_bounds(window_size, position, &displays, primary.as_ref())
}

/// Build a synthetic [`TrayAnchor`] from a screen-space click position (e.g., Linux SNI
/// `activate(x, y)` or Windows `GetCursorPos`).
///
/// Locates the display containing `position` (falling back to `primary_display`) and
/// converts the click into a 1x1 display-local anchor rectangle suitable for
/// [`WindowPosition::TrayAnchored`].
pub fn tray_anchor_for_position(
    position: Point<DevicePixels>,
    scale_factor: f32,
    displays: &[Rc<dyn PlatformDisplay>],
    primary_display: Option<&Rc<dyn PlatformDisplay>>,
) -> Option<TrayAnchor> {
    let scale = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let logical = point(
        px(position.x.0 as f32 / scale),
        px(position.y.0 as f32 / scale),
    );
    let display = displays
        .iter()
        .find(|d| d.bounds().contains(&logical))
        .or(primary_display)?;
    let local_origin = logical - display.bounds().origin;
    Some(TrayAnchor {
        display_id: display.id(),
        bounds: Bounds::new(local_origin, size(px(1.0), px(1.0))),
    })
}

fn center_in(window_size: Size<Pixels>, display: Bounds<Pixels>) -> Bounds<Pixels> {
    let x = display.origin.x + (display.size.width - window_size.width) * 0.5;
    let y = display.origin.y + (display.size.height - window_size.height) * 0.5;
    Bounds::new(point(x, y), window_size)
}

/// Moves `window` inside `area`. A window larger than `area` keeps its
/// top-left corner at the top-left of `area`.
fn keep_within(window: Bounds<Pixels>, area: Bounds<Pixels>) -> Bounds<Pixels> {
    let max_x = (area.right() - window.size.width).max(area.left());
    let max_y = (area.bottom() - window.size.height).max(area.top());
    let x = window.origin.x.min(max_x).max(area.left());
    let y = window.origin.y.min(max_y).max(area.top());
    Bounds::new(point(x, y), window.size)
}

fn corner_position(
    window_size: Size<Pixels>,
    primary_display: Option<&Rc<dyn PlatformDisplay>>,
    margin: Pixels,
    right: bool,
    bottom: bool,
) -> Bounds<Pixels> {
    if let Some(display) = primary_display {
        let db = display.visible_bounds();
        let x = if right {
            db.origin.x + db.size.width - window_size.width - margin
        } else {
            db.origin.x + margin
        };
        let y = if bottom {
            db.origin.y + db.size.height - window_size.height - margin
        } else {
            db.origin.y + margin
        };
        Bounds::new(point(x, y), window_size)
    } else {
        Bounds::new(Point::default(), window_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use gpui::DisplayId;
    use std::time::Duration;
    use uuid::Uuid;

    #[derive(Debug)]
    struct FakeDisplay {
        id: DisplayId,
        bounds: Bounds<Pixels>,
        visible_bounds: Bounds<Pixels>,
    }

    impl PlatformDisplay for FakeDisplay {
        fn id(&self) -> DisplayId {
            self.id
        }

        fn uuid(&self) -> Result<Uuid> {
            Ok(Uuid::nil())
        }

        fn bounds(&self) -> Bounds<Pixels> {
            self.bounds
        }

        fn refresh_interval(&self) -> Option<Duration> {
            None
        }

        fn visible_bounds(&self) -> Bounds<Pixels> {
            self.visible_bounds
        }
    }

    fn display() -> Rc<dyn PlatformDisplay> {
        Rc::new(FakeDisplay {
            id: DisplayId::new(1),
            bounds: Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(800.))),
            visible_bounds: Bounds::new(point(px(0.), px(40.)), size(px(1000.), px(700.))),
        })
    }

    #[test]
    fn centers_windows_in_visible_bounds() {
        let display = display();
        let bounds = compute_window_bounds(
            size(px(200.), px(100.)),
            &WindowPosition::Center,
            std::slice::from_ref(&display),
            Some(&display),
        );

        assert_eq!(
            bounds,
            Bounds::new(point(px(400.), px(340.)), size(px(200.), px(100.)))
        );
    }

    #[test]
    fn corners_windows_in_visible_bounds() {
        let display = display();
        let bounds = compute_window_bounds(
            size(px(200.), px(100.)),
            &WindowPosition::BottomRight { margin: px(10.) },
            std::slice::from_ref(&display),
            Some(&display),
        );

        assert_eq!(
            bounds,
            Bounds::new(point(px(790.), px(630.)), size(px(200.), px(100.)))
        );
    }

    #[test]
    fn tray_anchors_use_the_selected_displays_window_coordinates() {
        for origin in [point(px(1920.), px(0.)), point(px(-1280.), px(-900.))] {
            let primary = display();
            let secondary: Rc<dyn PlatformDisplay> = Rc::new(FakeDisplay {
                id: DisplayId::new(2),
                bounds: Bounds::new(origin, size(px(1280.), px(900.))),
                visible_bounds: Bounds::new(origin, size(px(1280.), px(860.))),
            });
            let anchor = TrayAnchor {
                display_id: secondary.id(),
                bounds: Bounds::new(point(px(950.), px(30.)), size(px(24.), px(24.))),
            };

            let bounds = compute_window_bounds(
                size(px(200.), px(100.)),
                &WindowPosition::TrayAnchored(anchor),
                &[primary.clone(), secondary],
                Some(&primary),
            );

            assert_eq!(bounds.origin, origin + point(px(862.), px(54.)));
        }
    }

    #[test]
    fn tray_anchors_preserve_display_local_window_placement() {
        let display: Rc<dyn PlatformDisplay> = Rc::new(FakeDisplay {
            id: DisplayId::new(2),
            bounds: Bounds::new(Point::default(), size(px(1600.), px(1000.))),
            visible_bounds: Bounds::new(Point::default(), size(px(1600.), px(1000.))),
        });
        let anchor = TrayAnchor {
            display_id: display.id(),
            bounds: Bounds::new(point(px(950.), px(30.)), size(px(24.), px(24.))),
        };

        let bounds = compute_window_bounds(
            size(px(200.), px(100.)),
            &WindowPosition::TrayAnchored(anchor),
            std::slice::from_ref(&display),
            Some(&display),
        );

        assert_eq!(bounds.origin, point(px(862.), px(54.)));
    }

    fn tray_anchored(anchor_origin: Point<Pixels>) -> Bounds<Pixels> {
        let display = display();
        let anchor = TrayAnchor {
            display_id: display.id(),
            bounds: Bounds::new(anchor_origin, size(px(24.), px(24.))),
        };
        compute_window_bounds(
            size(px(200.), px(100.)),
            &WindowPosition::TrayAnchored(anchor),
            std::slice::from_ref(&display),
            Some(&display),
        )
    }

    #[test]
    fn tray_anchors_near_the_side_edges_stay_in_the_visible_bounds() {
        assert_eq!(
            tray_anchored(point(px(980.), px(16.))).origin,
            point(px(800.), px(40.))
        );
        assert_eq!(
            tray_anchored(point(px(4.), px(16.))).origin,
            point(px(0.), px(40.))
        );
    }

    #[test]
    fn tray_anchors_in_a_bottom_panel_open_above_it() {
        assert_eq!(
            tray_anchored(point(px(600.), px(760.))).origin,
            point(px(512.), px(640.))
        );
    }

    #[test]
    fn tray_anchors_keep_the_local_position_when_the_display_disappears() {
        let anchor = TrayAnchor {
            display_id: DisplayId::new(2),
            bounds: Bounds::new(point(px(950.), px(30.)), size(px(24.), px(24.))),
        };

        let bounds = compute_window_bounds(
            size(px(200.), px(100.)),
            &WindowPosition::TrayAnchored(anchor),
            &[],
            None,
        );

        assert_eq!(bounds.origin, point(px(862.), px(54.)));
    }

    #[test]
    fn resolves_click_position_to_matching_display_anchor() {
        let primary = display();
        let secondary: Rc<dyn PlatformDisplay> = Rc::new(FakeDisplay {
            id: DisplayId::new(2),
            bounds: Bounds::new(point(px(1000.), px(0.)), size(px(1920.), px(1080.))),
            visible_bounds: Bounds::new(point(px(1000.), px(0.)), size(px(1920.), px(1040.))),
        });

        let anchor = tray_anchor_for_position(
            point(DevicePixels(3200), DevicePixels(2080)),
            2.0,
            &[primary.clone(), secondary],
            Some(&primary),
        )
        .unwrap();

        assert_eq!(anchor.display_id, DisplayId::new(2));
        assert_eq!(anchor.bounds.origin, point(px(600.), px(1040.)));
    }
}

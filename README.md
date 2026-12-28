# gpui-systray

Zero-fork cross-platform system tray, menu bar title, and popover window positioner for official [GPUI](https://github.com/zed-industries/gpui) 0.3.

Extracted from [`fc-gpui`](https://github.com/freefcw/fc-gpui) and decoupled from GPUI's internal platform delegates so tray apps (such as menu-bar popovers and background utilities) can run directly on official crates.io `gpui` 0.3.

## Platform Support

| Feature | macOS (`AppKit`) | Linux (`ksni` 0.3.8 / SNI) | Windows (`Win32`) |
| --- | --- | --- | --- |
| Tray icon + tooltip | `NSStatusItem` (`Adaptive` template or `Original`) | ARGB32 `icon_pixmap` (PNG/ICO) | `Shell_NotifyIconW` (validated `.ico`) |
| Native context menu | `NSMenu` (actions, toggles, submenus, separators) | DBusMenu (`ksni::MenuItem`) | `TrackPopupMenu` |
| Panel mode (click-to-popover) | Detaches `NSMenu` + custom `NSObject` target + `show_context_menu()` | `MENU_ON_ACTIVATE = false` | Dedicated `HWND_MESSAGE` thread + `show_context_menu()` |
| Menu-bar title text | `TrayTitleSupport::Supported` (monospaced-digit system font) | `TrayTitleSupport::HostDependent` (`XAyatanaLabel`) | `TrayTitleSupport::Unsupported` |
| Popover positioning | `icon_anchor()` with validated `menu_bar_item_bounds` + `compute_window_bounds` | `click_position` + `tray_anchor_for_position` + `compute_window_bounds` | `click_position` + `tray_anchor_for_position` + `compute_window_bounds` |

## Usage

```toml
[dependencies]
gpui = "0.3"
gpui-systray = { git = "https://github.com/freefcw/gpui-systray" }
```

```rust,no_run
use gpui::{App, Global, px, size};
use gpui_systray::{
    TrayEvent, TrayManager, TrayMenuItem, WindowPosition, compute_window_bounds_for_app,
};

struct AppTray(TrayManager);
impl Global for AppTray {}

fn init_tray(cx: &mut App) -> Result<(), gpui_systray::TrayError> {
    let mut tray = TrayManager::with_gpui(cx, |event, cx| match event {
        TrayEvent::IconClick(click) => {
            if let Some(anchor) = click.anchor {
                let bounds = compute_window_bounds_for_app(
                    size(px(360.0), px(480.0)),
                    &WindowPosition::TrayAnchored(anchor),
                    cx,
                );
                println!("Open popover at {bounds:?}");
            }
        }
        TrayEvent::MenuAction(id) if id == "quit" => cx.quit(),
        TrayEvent::MenuAction(_) => {}
    })?;
    tray.set_tooltip("My App");
    tray.set_title(Some("12"));
    tray.set_panel_mode(true);
    tray.set_menu(vec![TrayMenuItem::action("Quit", "quit")]);
    cx.set_global(AppTray(tray));
    Ok(())
}
```

## License

Apache-2.0. See [LICENSE-APACHE](LICENSE-APACHE).

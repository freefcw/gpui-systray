use gpui::{
    App, AppContext, Bounds, Context, Global, IntoElement, ParentElement, Render, Styled, Window,
    WindowBounds, WindowOptions, div, px, rgb, size,
};
use gpui_systray::{
    TrayEvent, TrayIconEvent, TrayManager, TrayMenuItem, WindowPosition,
    compute_window_bounds_for_app, tray_anchor_for_position,
};

struct TrayGlobal(TrayManager);
impl Global for TrayGlobal {}

struct PopoverView {
    message: String,
}

impl Render for PopoverView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x18181b))
            .text_color(rgb(0xf4f4f5))
            .child(self.message.clone())
    }
}

fn open_anchored_window(anchor: Option<gpui_systray::TrayAnchor>, cx: &mut App) {
    let position = match anchor {
        Some(anchor) => WindowPosition::TrayAnchored(anchor),
        None => WindowPosition::Center,
    };
    let bounds = compute_window_bounds_for_app(size(px(320.0), px(200.0)), &position, cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        },
        |_window, cx| {
            cx.new(|_| PopoverView {
                message: "Anchored via gpui-systray!".to_string(),
            })
        },
    )
    .detach();
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        if let Ok(mut tray) = TrayManager::with_gpui(cx, |event, cx| match event {
            TrayEvent::IconClick(click) => match click.kind {
                TrayIconEvent::LeftClick | TrayIconEvent::DoubleClick => {
                    let anchor = click.anchor.or_else(|| {
                        let pos = click.click_position?;
                        let displays = cx.displays();
                        let primary = cx.primary_display();
                        tray_anchor_for_position(pos, 1.0, &displays, primary.as_ref())
                    });
                    open_anchored_window(anchor, cx);
                }
                TrayIconEvent::RightClick => {
                    if cx.has_global::<TrayGlobal>() {
                        cx.global_mut::<TrayGlobal>().0.show_context_menu();
                    }
                }
            },
            TrayEvent::MenuAction(id) if id == "quit" => cx.quit(),
            TrayEvent::MenuAction(id) => println!("Selected tray menu action: {id}"),
        }) {
            tray.set_tooltip("gpui-systray demo");
            tray.set_title(Some("99"));
            tray.set_panel_mode(true);
            tray.set_menu(vec![
                TrayMenuItem::action("Open Popover", "open"),
                TrayMenuItem::toggle("Auto-refresh", true, "toggle_refresh"),
                TrayMenuItem::separator(),
                TrayMenuItem::action("Quit", "quit"),
            ]);
            cx.set_global(TrayGlobal(tray));
        }

        let bounds = Bounds::centered(None, size(px(360.0), px(140.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_window, cx| {
                cx.new(|_| PopoverView {
                    message: "Tray icon active — check your menu bar / system tray".to_string(),
                })
            },
        )
        .detach();
    });
}

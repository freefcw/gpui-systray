//! Zero-fork cross-platform system tray, menu bar title, and popover window positioner
//! for official [GPUI](https://github.com/zed-industries/gpui) 0.3.
//!
//! Extracted from [`fc-gpui`](https://github.com/freefcw/fc-gpui) and decoupled from
//! GPUI's internal platform delegates:
//!
//! - **macOS**: Standalone `NSStatusItem` + custom `objc2::define_class!` `NSObject`
//!   target with monospaced-digit menu-bar title, adaptive/original icon rendering,
//!   panel mode, right-click menu popups, and validated `menu_bar_item_bounds` anchoring
//! - **Linux**: StatusNotifierItem via `ksni` 0.3.8 (`async-io` + `ayatana` `XAyatanaLabel`)
//! - **Windows**: Dedicated `HWND_MESSAGE` worker thread with `Shell_NotifyIconW`,
//!   strict ICO header validation, and Win32 `TrackPopupMenu` context menus
//! - **Window Positioner**: Multi-monitor `TrayAnchor` & `WindowPosition` calculations
//!
//! # GPUI Quick Start
//!
//! ```rust,no_run
//! use gpui::{App, Global};
//! use gpui_systray::{TrayEvent, TrayManager, TrayMenuItem};
//!
//! struct AppTray(TrayManager);
//! impl Global for AppTray {}
//!
//! fn setup_tray(cx: &mut App) -> Result<(), gpui_systray::TrayError> {
//!     let mut tray = TrayManager::with_gpui(cx, |event, cx| match event {
//!         TrayEvent::IconClick(click) => println!("Tray clicked: {:?}", click.kind),
//!         TrayEvent::MenuAction(id) if id == "quit" => cx.quit(),
//!         TrayEvent::MenuAction(id) => println!("Menu action: {id}"),
//!     })?;
//!     tray.set_tooltip("My GPUI App");
//!     tray.set_title(Some("42"));
//!     tray.set_menu(vec![
//!         TrayMenuItem::action("Open", "open"),
//!         TrayMenuItem::separator(),
//!         TrayMenuItem::action("Quit", "quit"),
//!     ]);
//!     cx.set_global(AppTray(tray));
//!     Ok(())
//! }
//! ```

mod positioner;
mod types;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "windows"
)))]
mod unsupported;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "windows"
)))]
use unsupported as platform;
#[cfg(target_os = "windows")]
use windows as platform;

pub use positioner::{
    compute_window_bounds, compute_window_bounds_for_app, tray_anchor_for_position,
};
pub use types::{
    TrayAnchor, TrayError, TrayEvent, TrayIconClickEvent, TrayIconEvent, TrayIconRenderingMode,
    TrayMenuItem, TrayTitleSupport, WindowPosition,
};

use gpui::{Bounds, Pixels};

/// Cross-platform system tray handle that cleans up its native icon on [`Drop`].
///
/// Store this handle inside a GPUI `Global` or root view to keep the tray icon alive.
pub struct TrayManager {
    backend: platform::Backend,
    rendering_mode: TrayIconRenderingMode,
}

impl TrayManager {
    /// Create a new tray icon and its event receiver channel.
    ///
    /// On macOS, this must be called on the main thread (such as inside `Application::run`).
    pub fn new() -> Result<(Self, async_channel::Receiver<TrayEvent>), TrayError> {
        let (tx, rx) = async_channel::unbounded();
        let backend = platform::Backend::new(tx)?;
        Ok((
            Self {
                backend,
                rendering_mode: TrayIconRenderingMode::Adaptive,
            },
            rx,
        ))
    }

    /// Create a tray icon whose clicks and menu actions are delivered directly onto GPUI's
    /// foreground executor.
    pub fn with_gpui(
        cx: &mut gpui::App,
        mut on_event: impl FnMut(TrayEvent, &mut gpui::App) + 'static,
    ) -> Result<Self, TrayError> {
        let (manager, rx) = Self::new()?;
        cx.spawn(async move |cx: &mut gpui::AsyncApp| {
            while let Ok(event) = rx.recv().await {
                cx.update(|cx| on_event(event, cx));
            }
        })
        .detach();
        Ok(manager)
    }

    /// Set or clear the tray icon image bytes.
    ///
    /// - **macOS**: PNG/TIFF/PDF/ICO bytes supported by `NSImage::initWithData`.
    /// - **Linux**: PNG or ICO bytes decoded into ARGB32 pixmaps.
    /// - **Windows**: Valid `.ico` payload bytes.
    pub fn set_icon(&mut self, icon_data: Option<&[u8]>) {
        self.backend.set_icon(icon_data, self.rendering_mode);
    }

    /// Configure whether the icon adapts to menu bar appearance (`Adaptive`, macOS template image)
    /// or preserves full color (`Original`).
    pub fn set_icon_rendering_mode(&mut self, mode: TrayIconRenderingMode) {
        self.rendering_mode = mode;
        self.backend.set_icon_rendering_mode(mode);
    }

    /// Set or clear the short text label displayed beside the tray icon.
    ///
    /// - **macOS**: Rendered in the monospaced-digit system menu bar font.
    /// - **Linux**: Published via `XAyatanaLabel` (visible on Ayatana/AppIndicator panels).
    /// - **Windows**: No-op (`title_support()` returns [`TrayTitleSupport::Unsupported`]).
    pub fn set_title(&mut self, title: Option<&str>) {
        self.backend.set_title(title);
    }

    /// Report whether this platform supports displaying a tray title beside the icon.
    pub fn title_support(&self) -> TrayTitleSupport {
        platform::Backend::title_support()
    }

    /// Set the tooltip text shown when hovering over the tray icon.
    pub fn set_tooltip(&mut self, tooltip: &str) {
        self.backend.set_tooltip(tooltip);
    }

    /// Replace the native context menu items attached to the tray icon.
    pub fn set_menu(&mut self, items: Vec<TrayMenuItem>) {
        self.backend.set_menu(items);
    }

    /// Enable or disable panel mode.
    ///
    /// When enabled on macOS, the native `NSMenu` is detached from the status item so left,
    /// right, and double clicks are delivered via [`TrayEvent::IconClick`]; callers can still
    /// open the stored menu manually via [`Self::show_context_menu`].
    pub fn set_panel_mode(&mut self, enabled: bool) {
        self.backend.set_panel_mode(enabled);
    }

    /// Programmatically display the stored context menu (useful on right-click in panel mode).
    pub fn show_context_menu(&mut self) {
        self.backend.show_context_menu();
    }

    /// Return the current display-local anchor rectangle for the tray icon, if available
    /// immediately from the OS (macOS menu bar).
    pub fn icon_anchor(&self) -> Option<TrayAnchor> {
        self.backend.icon_anchor()
    }

    /// Return the display-local bounds of the tray icon, if available.
    pub fn icon_bounds(&self) -> Option<Bounds<Pixels>> {
        self.icon_anchor().map(|anchor| anchor.bounds)
    }
}

use gpui::{Bounds, DevicePixels, DisplayId, Pixels, Point, SharedString};
use thiserror::Error;

/// Click kind delivered when the user activates the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconEvent {
    /// Primary (left) click on the tray icon.
    LeftClick,
    /// Secondary (right / alternate) click on the tray icon.
    RightClick,
    /// Double left click on the tray icon.
    DoubleClick,
}

/// Tray icon click event with optional anchor geometry or click coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrayIconClickEvent {
    /// Which click gesture triggered this event.
    pub kind: TrayIconEvent,
    /// Display-local tray icon bounds when immediately available (macOS menu bar).
    pub anchor: Option<TrayAnchor>,
    /// Screen-space pointer/activation position in device pixels when reported by the OS
    /// (Linux SNI `activate(x, y)` and Windows `GetCursorPos`).
    pub click_position: Option<Point<DevicePixels>>,
}

/// Unified event emitted by [`crate::TrayManager`].
#[derive(Debug, Clone, PartialEq)]
pub enum TrayEvent {
    /// The tray icon itself was clicked (in panel mode on macOS, or on left/right click on Linux/Windows).
    IconClick(TrayIconClickEvent),
    /// A menu item with the given action `id` was activated.
    MenuAction(SharedString),
}

/// How the tray icon image should be rendered by the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayIconRenderingMode {
    /// macOS template image: adapts automatically to light/dark menu bar appearance.
    #[default]
    Adaptive,
    /// Full-color original bitmap without template recoloring.
    Original,
}

/// Whether the current platform can display text directly beside the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayTitleSupport {
    /// Native status bar title is always supported (macOS `NSStatusItem`).
    Supported,
    /// Published via `XAyatanaLabel` on Linux SNI; rendering depends on the desktop panel/extension.
    HostDependent,
    /// Not supported by the OS tray protocol (Windows `NOTIFYICONDATAW`).
    Unsupported,
}

/// Item in a native system tray context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayMenuItem {
    /// Standard clickable menu item.
    Action {
        /// Visible label.
        label: SharedString,
        /// Stable action identifier returned in [`TrayEvent::MenuAction`].
        id: SharedString,
    },
    /// Visual divider line.
    Separator,
    /// Nested submenu.
    Submenu {
        /// Visible submenu label.
        label: SharedString,
        /// Child menu items.
        items: Vec<TrayMenuItem>,
    },
    /// Checkable toggle menu item.
    Toggle {
        /// Visible label.
        label: SharedString,
        /// Whether the item currently shows a checkmark.
        checked: bool,
        /// Stable action identifier returned in [`TrayEvent::MenuAction`].
        id: SharedString,
    },
}

impl TrayMenuItem {
    /// Create a clickable action item.
    pub fn action(label: impl Into<SharedString>, id: impl Into<SharedString>) -> Self {
        Self::Action {
            label: label.into(),
            id: id.into(),
        }
    }

    /// Create a menu separator.
    pub fn separator() -> Self {
        Self::Separator
    }

    /// Create a nested submenu.
    pub fn submenu(label: impl Into<SharedString>, items: Vec<TrayMenuItem>) -> Self {
        Self::Submenu {
            label: label.into(),
            items,
        }
    }

    /// Create a checkable toggle item.
    pub fn toggle(
        label: impl Into<SharedString>,
        checked: bool,
        id: impl Into<SharedString>,
    ) -> Self {
        Self::Toggle {
            label: label.into(),
            checked,
            id: id.into(),
        }
    }
}

/// Anchor rectangle for a system tray icon on a specific display.
///
/// `bounds` is expressed in display-local coordinates (top-left origin of the
/// display identified by `display_id`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrayAnchor {
    /// The display on which the tray icon currently lives.
    pub display_id: DisplayId,
    /// Display-local bounding box of the tray icon.
    pub bounds: Bounds<Pixels>,
}

/// Semantic placement policy for positioning a GPUI window relative to a display or tray icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WindowPosition {
    /// Center on the primary display's visible area.
    Center,
    /// Center on the specified display's visible area (falls back to primary display).
    CenterOnDisplay(DisplayId),
    /// Anchor beneath (or above, for bottom panels) a [`TrayAnchor`], clamped inside visible bounds.
    TrayAnchored(TrayAnchor),
    /// Pin to the top-right corner of the primary display's visible area.
    TopRight {
        /// Distance from the screen edges.
        margin: Pixels,
    },
    /// Pin to the bottom-right corner of the primary display's visible area.
    BottomRight {
        /// Distance from the screen edges.
        margin: Pixels,
    },
    /// Pin to the top-left corner of the primary display's visible area.
    TopLeft {
        /// Distance from the screen edges.
        margin: Pixels,
    },
    /// Pin to the bottom-left corner of the primary display's visible area.
    BottomLeft {
        /// Distance from the screen edges.
        margin: Pixels,
    },
}

/// Errors returned by system tray initialization or operations.
#[derive(Debug, Error)]
pub enum TrayError {
    /// macOS `NSStatusItem` must be created on the main thread.
    #[error("system tray must be initialized on the main thread")]
    MainThreadRequired,

    /// The current target OS is not supported.
    #[error("system tray is not supported on this platform ({0})")]
    UnsupportedPlatform(&'static str),

    /// A native OS tray API failed.
    #[error("platform error: {0}")]
    Platform(String),
}

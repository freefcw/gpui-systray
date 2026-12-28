use crate::{
    TrayAnchor, TrayError, TrayEvent, TrayIconClickEvent, TrayIconEvent, TrayIconRenderingMode,
    TrayMenuItem, TrayTitleSupport,
};
use gpui::{Bounds, DisplayId, Pixels, SharedString, point, px, size};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSApplication, NSCellImagePosition, NSControlStateValueOff, NSControlStateValueOn, NSEventMask,
    NSEventType, NSFont, NSFontAttributeName, NSFontWeightRegular, NSImage, NSMenu, NSMenuItem,
    NSScreen, NSStatusBar, NSStatusItem, NSVariableStatusItemLength, NSView,
};
use objc2_foundation::{
    NSAttributedString, NSAttributedStringKey, NSData, NSDictionary, NSNumber, NSPoint, NSRect,
    NSSize, NSString,
};

struct TrayTargetIvars {
    tx: async_channel::Sender<TrayEvent>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements and `GpuiSystrayTarget` does not
    // implement `Drop`; `define_class!` manages destruction of `TrayTargetIvars`.
    #[unsafe(super(NSObject))]
    #[ivars = TrayTargetIvars]
    struct GpuiSystrayTarget;

    unsafe impl NSObjectProtocol for GpuiSystrayTarget {}

    impl GpuiSystrayTarget {
        #[unsafe(method(handleTrayClick:))]
        fn handle_tray_click(&self, sender: Option<&AnyObject>) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let kind = current_tray_click_kind(mtm);
            let anchor = sender
                .and_then(|obj| obj.downcast_ref::<NSView>())
                .and_then(view_to_tray_anchor);
            let _ = self.ivars().tx.try_send(TrayEvent::IconClick(TrayIconClickEvent {
                kind,
                anchor,
                click_position: None,
            }));
        }

        #[unsafe(method(handleTrayMenuItem:))]
        fn handle_tray_menu_item(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else {
                return;
            };
            let Some(represented) = item.representedObject() else {
                return;
            };
            let Ok(id_ns) = represented.downcast::<NSString>() else {
                return;
            };
            let _ = self
                .ivars()
                .tx
                .try_send(TrayEvent::MenuAction(SharedString::from(id_ns.to_string())));
        }
    }
);

impl GpuiSystrayTarget {
    fn new(tx: async_channel::Sender<TrayEvent>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(TrayTargetIvars { tx });
        // SAFETY: `NSObject`'s `init` is its designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

pub(crate) struct Backend {
    mtm: MainThreadMarker,
    status_item: Retained<NSStatusItem>,
    target: Retained<GpuiSystrayTarget>,
    panel_mode: bool,
    stored_menu: Option<Retained<NSMenu>>,
    title: String,
    has_icon: bool,
}

impl Backend {
    pub(crate) fn new(tx: async_channel::Sender<TrayEvent>) -> Result<Self, TrayError> {
        let mtm = MainThreadMarker::new().ok_or(TrayError::MainThreadRequired)?;
        let status_bar = NSStatusBar::systemStatusBar();
        let status_item = status_bar.statusItemWithLength(NSVariableStatusItemLength);
        status_item.setVisible(true);
        let target = GpuiSystrayTarget::new(tx);

        let backend = Self {
            mtm,
            status_item,
            target,
            panel_mode: false,
            stored_menu: None,
            title: String::new(),
            has_icon: false,
        };
        backend.sync_title_layout();
        backend.wire_click_handler();
        Ok(backend)
    }

    pub(crate) fn title_support() -> TrayTitleSupport {
        TrayTitleSupport::Supported
    }

    fn wire_click_handler(&self) {
        if let Some(button) = self.status_item.button(self.mtm) {
            unsafe {
                button.setTarget(Some(self.target.as_ref()));
                button.setAction(Some(sel!(handleTrayClick:)));
            }
            button.sendActionOn(
                NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp | NSEventMask::OtherMouseUp,
            );
        }
    }

    pub(crate) fn set_icon(
        &mut self,
        icon_data: Option<&[u8]>,
        rendering_mode: TrayIconRenderingMode,
    ) {
        let Some(button) = self.status_item.button(self.mtm) else {
            return;
        };
        match icon_data {
            Some(data) => {
                let ns_data = NSData::with_bytes(data);
                if let Some(image) = NSImage::initWithData(NSImage::alloc(), &ns_data) {
                    image.setSize(NSSize {
                        width: 18.0,
                        height: 18.0,
                    });
                    apply_icon_rendering_mode(&image, rendering_mode);
                    button.setImage(Some(&image));
                    self.has_icon = true;
                }
            }
            None => {
                button.setImage(None);
                self.has_icon = false;
            }
        }
        self.sync_title_layout();
    }

    pub(crate) fn set_icon_rendering_mode(&mut self, rendering_mode: TrayIconRenderingMode) {
        if let Some(button) = self.status_item.button(self.mtm)
            && let Some(image) = button.image()
        {
            apply_icon_rendering_mode(&image, rendering_mode);
        }
    }

    pub(crate) fn set_title(&mut self, title: Option<&str>) {
        let next = title.unwrap_or("");
        if self.title == next {
            return;
        }
        self.title.clear();
        self.title.push_str(next);
        self.sync_title_layout();
    }

    fn sync_title_layout(&self) {
        let Some(button) = self.status_item.button(self.mtm) else {
            return;
        };
        let has_title = !self.title.is_empty();
        button.setAttributedTitle(&status_item_attributed_title(&self.title));
        let position = match (self.has_icon, has_title) {
            (true, true) => NSCellImagePosition::ImageLeft,
            (true, false) => NSCellImagePosition::ImageOnly,
            (false, _) => NSCellImagePosition::NoImage,
        };
        button.setImagePosition(position);
    }

    pub(crate) fn set_tooltip(&mut self, tooltip: &str) {
        if let Some(button) = self.status_item.button(self.mtm) {
            let ns_tooltip = NSString::from_str(tooltip);
            button.setToolTip(Some(&ns_tooltip));
        }
    }

    pub(crate) fn set_menu(&mut self, items: Vec<TrayMenuItem>) {
        self.wire_click_handler();
        let menu = NSMenu::new(self.mtm);
        menu.setAutoenablesItems(false);
        build_menu(
            self.mtm,
            &menu,
            &items,
            self.target.as_ref(),
            sel!(handleTrayMenuItem:),
        );
        self.stored_menu = Some(menu);
        if !self.panel_mode {
            self.status_item.setMenu(self.stored_menu.as_deref());
        }
    }

    pub(crate) fn set_panel_mode(&mut self, enabled: bool) {
        self.panel_mode = enabled;
        self.wire_click_handler();
        if enabled {
            self.status_item.setMenu(None);
        } else {
            self.status_item.setMenu(self.stored_menu.as_deref());
        }
    }

    pub(crate) fn show_context_menu(&mut self) {
        let Some(menu) = self.stored_menu.as_ref() else {
            return;
        };
        if let Some(button) = self.status_item.button(self.mtm) {
            let view: &NSView = button.as_ref();
            let _ = menu.popUpMenuPositioningItem_atLocation_inView(
                None,
                NSPoint::new(0.0, 0.0),
                Some(view),
            );
        }
    }

    pub(crate) fn icon_anchor(&self) -> Option<TrayAnchor> {
        let button = self.status_item.button(self.mtm)?;
        let view: &NSView = button.as_ref();
        view_to_tray_anchor(view)
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        if let Some(button) = self.status_item.button(self.mtm) {
            unsafe {
                button.setTarget(None);
                button.setAction(None);
            }
        }
        self.status_item.setMenu(None);
        if let Some(menu) = self.stored_menu.as_ref() {
            clear_menu_item_targets(menu);
        }
        let status_bar = NSStatusBar::systemStatusBar();
        status_bar.removeStatusItem(&self.status_item);
    }
}

fn apply_icon_rendering_mode(image: &NSImage, rendering_mode: TrayIconRenderingMode) {
    let is_template = matches!(rendering_mode, TrayIconRenderingMode::Adaptive);
    image.setTemplate(is_template);
}

fn clear_menu_item_targets(menu: &NSMenu) {
    for item in menu.itemArray().iter() {
        unsafe {
            item.setTarget(None);
        }
        if let Some(submenu) = item.submenu() {
            clear_menu_item_targets(&submenu);
        }
    }
}

fn configure_actionable_item(
    menu_item: &NSMenuItem,
    item_id: &str,
    target: &AnyObject,
    selector: Sel,
) {
    unsafe {
        menu_item.setTarget(Some(target));
        menu_item.setAction(Some(selector));
        let represented = NSString::from_str(item_id);
        menu_item.setRepresentedObject(Some(represented.as_ref()));
    }
    menu_item.setEnabled(true);
}

fn build_menu(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    items: &[TrayMenuItem],
    target: &AnyObject,
    selector: Sel,
) {
    for item in items {
        match item {
            TrayMenuItem::Action { label, id } => {
                let title = NSString::from_str(label.as_ref());
                let empty = NSString::from_str("");
                let menu_item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &title,
                        None,
                        &empty,
                    )
                };
                configure_actionable_item(&menu_item, id.as_ref(), target, selector);
                menu.addItem(&menu_item);
            }
            TrayMenuItem::Separator => {
                let separator = NSMenuItem::separatorItem(mtm);
                menu.addItem(&separator);
            }
            TrayMenuItem::Submenu {
                label,
                items: sub_items,
            } => {
                let title = NSString::from_str(label.as_ref());
                let empty = NSString::from_str("");
                let menu_item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &title,
                        None,
                        &empty,
                    )
                };
                let submenu = NSMenu::new(mtm);
                submenu.setAutoenablesItems(false);
                build_menu(mtm, &submenu, sub_items, target, selector);
                menu_item.setSubmenu(Some(&submenu));
                menu.addItem(&menu_item);
            }
            TrayMenuItem::Toggle { label, checked, id } => {
                let title = NSString::from_str(label.as_ref());
                let empty = NSString::from_str("");
                let menu_item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &title,
                        None,
                        &empty,
                    )
                };
                configure_actionable_item(&menu_item, id.as_ref(), target, selector);
                menu_item.setState(if *checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
                menu.addItem(&menu_item);
            }
        }
    }
}

fn status_item_attributed_title(title: &str) -> Retained<NSAttributedString> {
    let menu_bar_size = NSFont::menuBarFontOfSize(0.0).pointSize();
    unsafe {
        let font =
            NSFont::monospacedDigitSystemFontOfSize_weight(menu_bar_size, NSFontWeightRegular);
        let font_object: &AnyObject = font.as_ref();
        let attributes = NSDictionary::<NSAttributedStringKey, AnyObject>::from_slices(
            &[NSFontAttributeName],
            &[font_object],
        );
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &NSString::from_str(title),
            Some(&attributes),
        )
    }
}

fn screen_number(screen: &NSScreen) -> Option<u32> {
    let device_description = screen.deviceDescription();
    let key = NSString::from_str("NSScreenNumber");
    let value = device_description.objectForKey(&key)?;
    let number = value.downcast::<NSNumber>().ok()?;
    Some(number.unsignedIntValue())
}

fn view_to_tray_anchor(view: &NSView) -> Option<TrayAnchor> {
    let button_window = view.window()?;
    let frame = button_window.frame();
    let screen = button_window.screen()?;
    let display_id = DisplayId::new(u64::from(screen_number(&screen)?));
    let bounds = menu_bar_item_bounds(screen.frame(), frame)?;
    Some(TrayAnchor { display_id, bounds })
}

/// Converts a status item window frame to display-local bounds on its screen.
///
/// Until AppKit lays the status item out in the menu bar, its window can sit
/// anywhere on the screen (for example, at the bottom-left corner right after launch).
/// Only a frame at the top edge of the screen is accepted as a valid menu bar position;
/// a frame up to one item height above the top edge is accepted for an auto-hidden menu bar.
fn menu_bar_item_bounds(screen_frame: NSRect, frame: NSRect) -> Option<Bounds<Pixels>> {
    let width = frame.size.width;
    let height = frame.size.height;
    if width <= 0.0 || height <= 0.0 {
        return None;
    }

    let local_x = frame.origin.x - screen_frame.origin.x;
    let local_y = screen_frame.origin.y + screen_frame.size.height - frame.origin.y - height;
    let center_x = local_x + width / 2.0;
    let at_top_edge = (-height..=height).contains(&local_y);
    let within_screen = (0.0..=screen_frame.size.width).contains(&center_x);
    if !at_top_edge || !within_screen {
        return None;
    }

    Some(Bounds::new(
        point(px(local_x as f32), px(local_y as f32)),
        size(px(width as f32), px(height as f32)),
    ))
}

fn classify_tray_click(is_mouse_event: bool, button: isize, click_count: isize) -> TrayIconEvent {
    if is_mouse_event && button == 0 && click_count >= 2 {
        return TrayIconEvent::DoubleClick;
    }
    match (is_mouse_event, button) {
        (true, 1) => TrayIconEvent::RightClick,
        _ => TrayIconEvent::LeftClick,
    }
}

fn current_tray_click_kind(mtm: MainThreadMarker) -> TrayIconEvent {
    let Some(event) = NSApplication::sharedApplication(mtm).currentEvent() else {
        return TrayIconEvent::LeftClick;
    };
    let is_mouse_event = matches!(
        event.r#type(),
        NSEventType::LeftMouseDown
            | NSEventType::LeftMouseUp
            | NSEventType::RightMouseDown
            | NSEventType::RightMouseUp
            | NSEventType::OtherMouseDown
            | NSEventType::OtherMouseUp
    );
    classify_tray_click(is_mouse_event, event.buttonNumber(), event.clickCount())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_left_right_and_double_clicks() {
        assert_eq!(classify_tray_click(true, 0, 1), TrayIconEvent::LeftClick);
        assert_eq!(classify_tray_click(true, 1, 1), TrayIconEvent::RightClick);
        assert_eq!(classify_tray_click(true, 0, 2), TrayIconEvent::DoubleClick);
        assert_eq!(classify_tray_click(true, 0, 3), TrayIconEvent::DoubleClick);
        assert_eq!(classify_tray_click(true, 1, 2), TrayIconEvent::RightClick);
        assert_eq!(classify_tray_click(true, 2, 1), TrayIconEvent::LeftClick);
        assert_eq!(classify_tray_click(false, 1, 1), TrayIconEvent::LeftClick);
        assert_eq!(classify_tray_click(false, 0, 2), TrayIconEvent::LeftClick);
    }

    #[test]
    fn menu_bar_item_bounds_rejects_unplaced_bottom_left_frames() {
        let screen = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0));
        // Unplaced frame sitting at bottom-left right after launch.
        let unplaced = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(24.0, 24.0));
        assert!(menu_bar_item_bounds(screen, unplaced).is_none());

        // Valid frame inside top menu bar (AppKit origin is bottom-left).
        let valid = NSRect::new(NSPoint::new(1200.0, 876.0), NSSize::new(28.0, 24.0));
        let bounds = menu_bar_item_bounds(screen, valid).unwrap();
        assert_eq!(bounds.origin, point(px(1200.0), px(0.0)));
        assert_eq!(bounds.size, size(px(28.0), px(24.0)));
    }
}

use crate::{
    TrayAnchor, TrayError, TrayEvent, TrayIconClickEvent, TrayIconEvent, TrayIconRenderingMode,
    TrayMenuItem, TrayTitleSupport,
};
use gpui::{DevicePixels, point};
use ksni::blocking::TrayMethods as _;
use std::path::Path;

const DEFAULT_STATUS_NOTIFIER_ID: &str = "gpui-systray";

struct StatusNotifierTray {
    id: String,
    icon_data: Vec<u8>,
    tooltip: String,
    label: String,
    menu_items: Vec<TrayMenuItem>,
    tx: async_channel::Sender<TrayEvent>,
}

impl ksni::Tray for StatusNotifierTray {
    /// Left-click calls `activate()` instead of opening the menu.
    const MENU_ON_ACTIVATE: bool = false;

    fn id(&self) -> String {
        self.id.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        if self.icon_data.is_empty() {
            return vec![];
        }
        if let Ok(img) = image::load_from_memory(&self.icon_data) {
            let rgba = img.to_rgba8();
            let width = rgba.width() as i32;
            let height = rgba.height() as i32;
            let raw = rgba.as_raw();
            let mut argb_data = Vec::with_capacity(raw.len());
            for pixel in raw.as_chunks::<4>().0 {
                argb_data.push(pixel[3]);
                argb_data.push(pixel[0]);
                argb_data.push(pixel[1]);
                argb_data.push(pixel[2]);
            }
            vec![ksni::Icon {
                width,
                height,
                data: argb_data,
            }]
        } else {
            vec![]
        }
    }

    fn title(&self) -> String {
        self.tooltip.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.tooltip.clone(),
            ..Default::default()
        }
    }

    fn x_ayatana_label(&self) -> String {
        self.label.clone()
    }

    fn activate(&mut self, x: i32, y: i32) {
        let _ = self.tx.try_send(TrayEvent::IconClick(TrayIconClickEvent {
            kind: TrayIconEvent::LeftClick,
            anchor: None,
            click_position: Some(point(DevicePixels(x), DevicePixels(y))),
        }));
    }

    fn secondary_activate(&mut self, x: i32, y: i32) {
        let _ = self.tx.try_send(TrayEvent::IconClick(TrayIconClickEvent {
            kind: TrayIconEvent::RightClick,
            anchor: None,
            click_position: Some(point(DevicePixels(x), DevicePixels(y))),
        }));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        self.menu_items
            .iter()
            .map(|item| convert_menu_item(item, &self.tx))
            .collect()
    }
}

fn derive_status_notifier_id_from_path(path: &Path) -> Option<String> {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|name| name.to_string_lossy().trim().to_string())
        .filter(|name| !name.is_empty())
}

fn default_status_notifier_id() -> String {
    // GNOME AppIndicator hosts keep the item hidden until Id is non-empty.
    std::env::current_exe()
        .ok()
        .and_then(|path| derive_status_notifier_id_from_path(&path))
        .unwrap_or_else(|| DEFAULT_STATUS_NOTIFIER_ID.to_string())
}

fn convert_menu_item(
    item: &TrayMenuItem,
    tx: &async_channel::Sender<TrayEvent>,
) -> ksni::MenuItem<StatusNotifierTray> {
    match item {
        TrayMenuItem::Action { label, id } => {
            let id_clone = id.clone();
            let tx_clone = tx.clone();
            ksni::MenuItem::Standard(ksni::menu::StandardItem {
                label: label.to_string(),
                activate: Box::new(move |_tray: &mut StatusNotifierTray| {
                    let _ = tx_clone.try_send(TrayEvent::MenuAction(id_clone.clone()));
                }),
                ..Default::default()
            })
        }
        TrayMenuItem::Separator => ksni::MenuItem::Separator,
        TrayMenuItem::Submenu { label, items } => ksni::MenuItem::SubMenu(ksni::menu::SubMenu {
            label: label.to_string(),
            submenu: items.iter().map(|i| convert_menu_item(i, tx)).collect(),
            ..Default::default()
        }),
        TrayMenuItem::Toggle { label, checked, id } => {
            let id_clone = id.clone();
            let tx_clone = tx.clone();
            ksni::MenuItem::Standard(ksni::menu::StandardItem {
                label: label.to_string(),
                icon_name: if *checked {
                    "checkbox-checked-symbolic".to_string()
                } else {
                    String::new()
                },
                activate: Box::new(move |_tray: &mut StatusNotifierTray| {
                    let _ = tx_clone.try_send(TrayEvent::MenuAction(id_clone.clone()));
                }),
                ..Default::default()
            })
        }
    }
}

pub(crate) struct Backend {
    handle: Option<ksni::blocking::Handle<StatusNotifierTray>>,
    tx: async_channel::Sender<TrayEvent>,
    label: String,
}

impl Backend {
    pub(crate) fn new(tx: async_channel::Sender<TrayEvent>) -> Result<Self, TrayError> {
        Ok(Self {
            handle: None,
            tx,
            label: String::new(),
        })
    }

    pub(crate) fn title_support() -> TrayTitleSupport {
        TrayTitleSupport::HostDependent
    }

    fn ensure_started(&mut self) {
        if self.handle.is_some() {
            return;
        }
        let tray = StatusNotifierTray {
            id: default_status_notifier_id(),
            icon_data: Vec::new(),
            tooltip: String::new(),
            label: self.label.clone(),
            menu_items: Vec::new(),
            tx: self.tx.clone(),
        };
        match tray.spawn() {
            Ok(handle) => {
                self.handle = Some(handle);
            }
            Err(err) => {
                log::warn!(target: "gpui_systray", "Failed to start Linux tray service: {err}");
            }
        }
    }

    pub(crate) fn set_icon(&mut self, icon_data: Option<&[u8]>, _mode: TrayIconRenderingMode) {
        self.ensure_started();
        if let Some(handle) = &self.handle {
            let data = icon_data.unwrap_or(&[]).to_vec();
            if handle
                .update(move |tray: &mut StatusNotifierTray| {
                    tray.icon_data = data;
                })
                .is_none()
            {
                log::warn!(target: "gpui_systray", "Tray service has shut down, cannot update icon");
            }
        }
    }

    pub(crate) fn set_icon_rendering_mode(&mut self, _mode: TrayIconRenderingMode) {}

    pub(crate) fn set_title(&mut self, title: Option<&str>) {
        let next = title.unwrap_or("");
        if self.handle.is_none() && next.is_empty() {
            return;
        }
        if self.label == next && self.handle.is_some() {
            return;
        }
        self.label.clear();
        self.label.push_str(next);
        self.ensure_started();
        if let Some(handle) = &self.handle {
            let label = self.label.clone();
            if handle
                .update(move |tray: &mut StatusNotifierTray| {
                    tray.label = label;
                })
                .is_none()
            {
                log::warn!(target: "gpui_systray", "Tray service has shut down, cannot update title");
            }
        }
    }

    pub(crate) fn set_tooltip(&mut self, tooltip: &str) {
        self.ensure_started();
        if let Some(handle) = &self.handle {
            let tooltip = tooltip.to_string();
            if handle
                .update(move |tray: &mut StatusNotifierTray| {
                    tray.tooltip = tooltip;
                })
                .is_none()
            {
                log::warn!(target: "gpui_systray", "Tray service has shut down, cannot update tooltip");
            }
        }
    }

    pub(crate) fn set_menu(&mut self, items: Vec<TrayMenuItem>) {
        self.ensure_started();
        if let Some(handle) = &self.handle
            && handle
                .update(move |tray: &mut StatusNotifierTray| {
                    tray.menu_items = items;
                })
                .is_none()
        {
            log::warn!(target: "gpui_systray", "Tray service has shut down, cannot update menu");
        }
    }

    /// No-op on Linux SNI — `MENU_ON_ACTIVATE = false` is always active.
    pub(crate) fn set_panel_mode(&mut self, _enabled: bool) {}

    /// Linux SNI hosts display the exported DBusMenu on right-click natively.
    pub(crate) fn show_context_menu(&mut self) {}

    /// Linux SNI does not expose idle tray geometry; click events supply `click_position`.
    pub(crate) fn icon_anchor(&self) -> Option<TrayAnchor> {
        None
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown().wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_status_notifier_id_from_executable_stem() {
        assert_eq!(
            derive_status_notifier_id_from_path(Path::new("/opt/BananaTray/bin/bananatray")),
            Some("bananatray".to_string())
        );
    }

    #[test]
    fn drops_executable_suffix_when_deriving_status_notifier_id() {
        assert_eq!(
            derive_status_notifier_id_from_path(Path::new("/opt/BananaTray/bin/BananaTray.exe")),
            Some("BananaTray".to_string())
        );
    }

    #[test]
    fn returns_none_when_executable_name_is_missing() {
        assert_eq!(derive_status_notifier_id_from_path(Path::new("/")), None);
    }

    #[test]
    fn label_is_stored_separately_from_sni_title_and_tooltip() {
        let (tx, _rx) = async_channel::unbounded();
        let tray = StatusNotifierTray {
            id: "gpui-systray".into(),
            icon_data: Vec::new(),
            tooltip: "Test Tray App".into(),
            label: "07".into(),
            menu_items: Vec::new(),
            tx,
        };

        assert_eq!(ksni::Tray::title(&tray), "Test Tray App");
        assert_eq!(ksni::Tray::tool_tip(&tray).title, "Test Tray App");
        assert_eq!(ksni::Tray::x_ayatana_label(&tray), "07");
        assert!(ksni::Tray::icon_pixmap(&tray).is_empty());
    }

    #[test]
    fn empty_title_does_not_start_the_service() {
        let (tx, _rx) = async_channel::unbounded();
        let mut backend = Backend::new(tx).unwrap();
        backend.set_title(None);
        backend.set_title(Some(""));
        assert!(backend.handle.is_none());
        assert!(backend.label.is_empty());
    }
}

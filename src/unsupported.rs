use crate::{
    TrayAnchor, TrayError, TrayEvent, TrayIconRenderingMode, TrayMenuItem, TrayTitleSupport,
};

pub(crate) struct Backend;

impl Backend {
    pub(crate) fn new(_tx: async_channel::Sender<TrayEvent>) -> Result<Self, TrayError> {
        Err(TrayError::UnsupportedPlatform(std::env::consts::OS))
    }

    pub(crate) fn title_support() -> TrayTitleSupport {
        TrayTitleSupport::Unsupported
    }

    pub(crate) fn set_icon(&mut self, _icon_data: Option<&[u8]>, _mode: TrayIconRenderingMode) {}
    pub(crate) fn set_icon_rendering_mode(&mut self, _mode: TrayIconRenderingMode) {}
    pub(crate) fn set_title(&mut self, _title: Option<&str>) {}
    pub(crate) fn set_tooltip(&mut self, _tooltip: &str) {}
    pub(crate) fn set_menu(&mut self, _items: Vec<TrayMenuItem>) {}
    pub(crate) fn set_panel_mode(&mut self, _enabled: bool) {}
    pub(crate) fn show_context_menu(&mut self) {}
    pub(crate) fn icon_anchor(&self) -> Option<TrayAnchor> {
        None
    }
}

use crate::{
    TrayAnchor, TrayError, TrayEvent, TrayIconClickEvent, TrayIconEvent, TrayIconRenderingMode,
    TrayMenuItem, TrayTitleSupport,
};
use gpui::{DevicePixels, SharedString, point};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc;
use std::thread::JoinHandle;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, HICON,
    HMENU, HWND_MESSAGE, LR_DEFAULTCOLOR, LookupIconIdFromDirectoryEx, MF_CHECKED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP,
    WM_USER, WNDCLASSW,
};
use windows::core::PCWSTR;

const TRAY_ICON_ID: u32 = 1;
const ICON_RESOURCE_VERSION: u32 = 0x0003_0000;
const WM_GPUI_TRAY_ICON: u32 = WM_USER + 1;
const WM_GPUI_TRAY_COMMAND: u32 = WM_USER + 2;

enum Command {
    SetIcon(Option<Vec<u8>>),
    SetTooltip(String),
    SetMenu(Vec<TrayMenuItem>),
    SetPanelMode(bool),
    ShowContextMenu,
    Shutdown,
}

struct WorkerState {
    hwnd: HWND,
    tx: async_channel::Sender<TrayEvent>,
    icon_added: bool,
    current_icon: Option<HICON>,
    panel_mode: bool,
    menu_items: Vec<TrayMenuItem>,
    command_id_map: HashMap<u32, SharedString>,
}

thread_local! {
    static WORKER_STATE: RefCell<Option<WorkerState>> = const { RefCell::new(None) };
}

impl WorkerState {
    fn ensure_icon(&mut self) {
        if self.icon_added {
            return;
        }
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_SHOWTIP,
            uCallbackMessage: WM_GPUI_TRAY_ICON,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        self.icon_added = true;
    }

    fn set_icon(&mut self, icon_data: Option<&[u8]>) {
        self.ensure_icon();
        if let Some(old_icon) = self.current_icon.take() {
            unsafe {
                let _ = DestroyIcon(old_icon);
            }
        }
        let hicon = icon_data.and_then(create_hicon_from_bytes);
        self.current_icon = hicon;
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_ICON,
            hIcon: hicon.unwrap_or_default(),
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn set_tooltip(&mut self, tooltip: &str) {
        self.ensure_icon();
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_TIP,
            ..Default::default()
        };
        let wide: Vec<u16> = tooltip.encode_utf16().collect();
        let len = wide.len().min(nid.szTip.len() - 1);
        nid.szTip[..len].copy_from_slice(&wide[..len]);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn show_context_menu(&mut self) {
        if self.menu_items.is_empty() {
            return;
        }
        self.command_id_map.clear();
        unsafe {
            if let Ok(hmenu) = CreatePopupMenu() {
                let mut counter: u32 = 1;
                build_menu(
                    hmenu,
                    &self.menu_items,
                    &mut counter,
                    &mut self.command_id_map,
                );
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(self.hwnd);
                let _ = TrackPopupMenu(
                    hmenu,
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                    pt.x,
                    pt.y,
                    None,
                    self.hwnd,
                    None,
                );
                let _ = DestroyMenu(hmenu);
            }
        }
    }

    fn cleanup(&mut self) {
        if self.icon_added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.icon_added = false;
        }
        if let Some(icon) = self.current_icon.take() {
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
    }
}

fn cursor_position() -> Option<gpui::Point<DevicePixels>> {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        Some(point(DevicePixels(pt.x), DevicePixels(pt.y)))
    } else {
        None
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_GPUI_TRAY_ICON => {
            let event_msg = (lparam.0 & 0xffff) as u32;
            WORKER_STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    match event_msg {
                        WM_LBUTTONUP => {
                            let _ = state.tx.try_send(TrayEvent::IconClick(TrayIconClickEvent {
                                kind: TrayIconEvent::LeftClick,
                                anchor: None,
                                click_position: cursor_position(),
                            }));
                        }
                        WM_LBUTTONDBLCLK => {
                            let _ = state.tx.try_send(TrayEvent::IconClick(TrayIconClickEvent {
                                kind: TrayIconEvent::DoubleClick,
                                anchor: None,
                                click_position: cursor_position(),
                            }));
                        }
                        WM_RBUTTONUP => {
                            if !state.panel_mode && !state.menu_items.is_empty() {
                                state.show_context_menu();
                            } else {
                                let _ =
                                    state.tx.try_send(TrayEvent::IconClick(TrayIconClickEvent {
                                        kind: TrayIconEvent::RightClick,
                                        anchor: None,
                                        click_position: cursor_position(),
                                    }));
                            }
                        }
                        _ => {}
                    }
                }
            });
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd_id = (wparam.0 & 0xffff) as u32;
            WORKER_STATE.with(|slot| {
                if let Some(state) = slot.borrow().as_ref()
                    && let Some(action_id) = state.command_id_map.get(&cmd_id)
                {
                    let _ = state.tx.try_send(TrayEvent::MenuAction(action_id.clone()));
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(crate) struct Backend {
    hwnd_raw: isize,
    cmd_tx: mpsc::Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl Backend {
    pub(crate) fn new(tx: async_channel::Sender<TrayEvent>) -> Result<Self, TrayError> {
        let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<isize, TrayError>>(1);

        let worker = std::thread::Builder::new()
            .name("gpui-systray-win32".into())
            .spawn(move || {
                let class_name: Vec<u16> = "GpuiSystrayMessageWindow\0".encode_utf16().collect();
                let hinstance = match unsafe { GetModuleHandleW(None) } {
                    Ok(m) => HINSTANCE(m.0),
                    Err(err) => {
                        let _ = ready_tx.send(Err(TrayError::Platform(err.to_string())));
                        return;
                    }
                };

                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: hinstance,
                    lpszClassName: PCWSTR(class_name.as_ptr()),
                    ..Default::default()
                };
                unsafe {
                    let _ = RegisterClassW(&wc);
                }

                let hwnd = match unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(class_name.as_ptr()),
                        PCWSTR::null(),
                        WINDOW_STYLE(0),
                        0,
                        0,
                        0,
                        0,
                        Some(HWND_MESSAGE),
                        None,
                        Some(hinstance),
                        None,
                    )
                } {
                    Ok(hwnd) => hwnd,
                    Err(err) => {
                        let _ = ready_tx.send(Err(TrayError::Platform(err.to_string())));
                        return;
                    }
                };

                let mut state = WorkerState {
                    hwnd,
                    tx,
                    icon_added: false,
                    current_icon: None,
                    panel_mode: false,
                    menu_items: Vec::new(),
                    command_id_map: HashMap::new(),
                };
                state.ensure_icon();
                WORKER_STATE.with(|slot| *slot.borrow_mut() = Some(state));

                let _ = ready_tx.send(Ok(hwnd.0 as isize));

                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, None, 0, 0).as_bool() } {
                    if msg.message == WM_GPUI_TRAY_COMMAND {
                        while let Ok(cmd) = cmd_rx.try_recv() {
                            let mut should_quit = false;
                            WORKER_STATE.with(|slot| {
                                if let Some(state) = slot.borrow_mut().as_mut() {
                                    match cmd {
                                        Command::SetIcon(data) => {
                                            state.set_icon(data.as_deref());
                                        }
                                        Command::SetTooltip(tooltip) => {
                                            state.set_tooltip(&tooltip);
                                        }
                                        Command::SetMenu(items) => {
                                            state.menu_items = items;
                                        }
                                        Command::SetPanelMode(enabled) => {
                                            state.panel_mode = enabled;
                                        }
                                        Command::ShowContextMenu => {
                                            state.show_context_menu();
                                        }
                                        Command::Shutdown => {
                                            state.cleanup();
                                            should_quit = true;
                                        }
                                    }
                                }
                            });
                            if should_quit {
                                WORKER_STATE.with(|slot| *slot.borrow_mut() = None);
                                unsafe {
                                    let _ = DestroyWindow(hwnd);
                                    PostQuitMessage(0);
                                }
                            }
                        }
                    } else {
                        unsafe {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }

                WORKER_STATE.with(|slot| {
                    if let Some(mut state) = slot.borrow_mut().take() {
                        state.cleanup();
                    }
                });
            })
            .map_err(|err| {
                TrayError::Platform(format!("failed to spawn Win32 tray thread: {err}"))
            })?;

        let hwnd_raw = ready_rx
            .recv()
            .map_err(|_| TrayError::Platform("Win32 tray thread exited early".into()))??;

        Ok(Self {
            hwnd_raw,
            cmd_tx,
            worker: Some(worker),
        })
    }

    pub(crate) fn title_support() -> TrayTitleSupport {
        TrayTitleSupport::Unsupported
    }

    fn send(&self, cmd: Command) {
        if self.cmd_tx.send(cmd).is_ok() {
            let hwnd = HWND(self.hwnd_raw as *mut core::ffi::c_void);
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_GPUI_TRAY_COMMAND, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub(crate) fn set_icon(&mut self, icon_data: Option<&[u8]>, _mode: TrayIconRenderingMode) {
        self.send(Command::SetIcon(icon_data.map(|d| d.to_vec())));
    }

    pub(crate) fn set_icon_rendering_mode(&mut self, _mode: TrayIconRenderingMode) {}

    pub(crate) fn set_title(&mut self, _title: Option<&str>) {}

    pub(crate) fn set_tooltip(&mut self, tooltip: &str) {
        self.send(Command::SetTooltip(tooltip.to_string()));
    }

    pub(crate) fn set_menu(&mut self, items: Vec<TrayMenuItem>) {
        self.send(Command::SetMenu(items));
    }

    pub(crate) fn set_panel_mode(&mut self, enabled: bool) {
        self.send(Command::SetPanelMode(enabled));
    }

    pub(crate) fn show_context_menu(&mut self) {
        self.send(Command::ShowContextMenu);
    }

    pub(crate) fn icon_anchor(&self) -> Option<TrayAnchor> {
        None
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        self.send(Command::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

unsafe fn build_menu(
    hmenu: HMENU,
    items: &[TrayMenuItem],
    counter: &mut u32,
    id_map: &mut HashMap<u32, SharedString>,
) {
    for item in items {
        match item {
            TrayMenuItem::Action { label, id } => {
                let cmd_id = *counter;
                *counter += 1;
                id_map.insert(cmd_id, id.clone());
                let wide: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
                unsafe {
                    let _ = AppendMenuW(hmenu, MF_STRING, cmd_id as usize, PCWSTR(wide.as_ptr()));
                }
            }
            TrayMenuItem::Separator => unsafe {
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            },
            TrayMenuItem::Submenu {
                label,
                items: sub_items,
            } => {
                if let Ok(submenu) = unsafe { CreatePopupMenu() } {
                    unsafe { build_menu(submenu, sub_items, counter, id_map) };
                    let wide: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
                    unsafe {
                        let _ =
                            AppendMenuW(hmenu, MF_POPUP, submenu.0 as usize, PCWSTR(wide.as_ptr()));
                    }
                }
            }
            TrayMenuItem::Toggle { label, checked, id } => {
                let cmd_id = *counter;
                *counter += 1;
                id_map.insert(cmd_id, id.clone());
                let flags = if *checked {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let wide: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
                unsafe {
                    let _ = AppendMenuW(hmenu, flags, cmd_id as usize, PCWSTR(wide.as_ptr()));
                }
            }
        }
    }
}

fn create_hicon_from_bytes(data: &[u8]) -> Option<HICON> {
    if !is_valid_ico(data) {
        return None;
    }

    unsafe {
        let offset = LookupIconIdFromDirectoryEx(data.as_ptr(), true, 0, 0, LR_DEFAULTCOLOR);
        if offset <= 0 || (offset as usize) >= data.len() {
            return None;
        }
        let icon_data = &data[offset as usize..];
        CreateIconFromResourceEx(
            icon_data,
            true,
            ICON_RESOURCE_VERSION,
            0,
            0,
            LR_DEFAULTCOLOR,
        )
        .ok()
    }
}

fn is_valid_ico(data: &[u8]) -> bool {
    const ICONDIR_SIZE: usize = 6;
    const ICONDIRENTRY_SIZE: usize = 16;
    const ICO_RESERVED: [u8; 2] = [0, 0];
    const ICO_TYPE_ICON: [u8; 2] = [1, 0];

    if data.len() < ICONDIR_SIZE || data[0..2] != ICO_RESERVED || data[2..4] != ICO_TYPE_ICON {
        return false;
    }

    let image_count = u16::from_le_bytes([data[4], data[5]]) as usize;
    let directory_size = ICONDIR_SIZE + image_count.saturating_mul(ICONDIRENTRY_SIZE);
    if image_count == 0 || directory_size > data.len() {
        return false;
    }

    for entry_index in 0..image_count {
        let entry_start = ICONDIR_SIZE + entry_index * ICONDIRENTRY_SIZE;
        let entry = &data[entry_start..entry_start + ICONDIRENTRY_SIZE];
        let image_size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let image_offset =
            u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;

        if image_size == 0
            || image_offset < directory_size
            || image_offset
                .checked_add(image_size)
                .is_none_or(|end| end > data.len())
        {
            return false;
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_ico() -> Vec<u8> {
        let mut data = vec![
            0, 0, // reserved
            1, 0, // icon type
            1, 0, // image count
            1, 1, // width, height
            0, // color count
            0, // reserved
            1, 0, // color planes
            32, 0, // bits per pixel
            4, 0, 0, 0, // image size
            22, 0, 0, 0, // image offset
        ];
        data.extend_from_slice(&[1, 2, 3, 4]);
        data
    }

    #[test]
    fn rejects_non_ico_data() {
        assert!(!is_valid_ico(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn rejects_truncated_ico_directory() {
        let mut data = minimal_ico();
        data.truncate(10);
        assert!(!is_valid_ico(&data));
    }

    #[test]
    fn rejects_ico_entry_outside_input() {
        let mut data = minimal_ico();
        data[14..18].copy_from_slice(&100_u32.to_le_bytes());
        assert!(!is_valid_ico(&data));
    }

    #[test]
    fn accepts_ico_with_valid_directory_entry() {
        assert!(is_valid_ico(&minimal_ico()));
    }
}

//! Raw keyboard packet decoding, without visualizer state or mouse effects.
use windows::Win32::{UI::Input::*, UI::WindowsAndMessaging::RI_KEY_BREAK};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawKeyboardEvent {
    pub scan_code: u16,
    pub virtual_key: u16,
    pub released: bool,
    pub extended: bool,
}
/// Decode the WM_INPUT handle while processing its window message.
/// # Safety
/// `handle` must be a live HRAWINPUT supplied by Windows to the current WM_INPUT callback.
pub unsafe fn keyboard_packet(handle: HRAWINPUT) -> Result<Option<RawKeyboardEvent>, String> {
    let mut packet = RAWINPUT::default();
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    let copied = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            Some((&mut packet as *mut RAWINPUT).cast()),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if copied == u32::MAX {
        return Err("读取 Raw Input 键盘数据失败".into());
    }
    if packet.header.dwType != RIM_TYPEKEYBOARD.0 {
        return Ok(None);
    }
    let key = unsafe { packet.data.keyboard };
    Ok(Some(RawKeyboardEvent {
        scan_code: key.MakeCode,
        virtual_key: key.VKey,
        released: key.Flags & RI_KEY_BREAK as u16 != 0,
        extended: key.Flags & 2 != 0,
    }))
}

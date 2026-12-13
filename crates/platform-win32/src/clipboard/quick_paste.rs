use std::time::Duration;
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow},
    },
};
const PASTE_FOCUS_POLL_ATTEMPTS: usize = 12;
const PASTE_FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(15);
fn foreground() -> Option<(isize, u32)> {
    let mut pid = 0;
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    (pid != 0).then_some((hwnd.0 as isize, pid))
}

fn any_modifier_pressed() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0)
}

fn paste_to((raw, pid): (isize, u32)) -> bool {
    let target = HWND(raw as *mut _);
    let mut current_pid = 0;
    unsafe {
        GetWindowThreadProcessId(target, Some(&mut current_pid));
        if current_pid != pid || !SetForegroundWindow(target).as_bool() {
            return false;
        }
    }

    // Give Windows a short window to transfer focus and let the user release any modifier key.
    let mut ready = false;
    for _ in 0..PASTE_FOCUS_POLL_ATTEMPTS {
        if foreground() == Some((raw, pid)) && !any_modifier_pressed() {
            ready = true;
            break;
        }
        std::thread::sleep(PASTE_FOCUS_POLL_INTERVAL);
    }
    if !ready {
        return false;
    }

    let inputs = [
        (VK_CONTROL, false),
        (VK_V, false),
        (VK_V, true),
        (VK_CONTROL, true),
    ]
    .map(|(key, up)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    });
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickPaste {
    target: Option<(isize, u32)>,
}
impl QuickPaste {
    pub fn from_hwnd(hwnd: isize, pid: u32) -> Self {
        Self {
            target: (hwnd != 0 && pid != 0).then_some((hwnd, pid)),
        }
    }

    pub fn remember_target(&mut self) {
        self.target = foreground();
    }

    pub fn target_hwnd(&self) -> Option<isize> {
        self.target.map(|(hwnd, _)| hwnd)
    }

    pub fn has_target(&self) -> bool {
        self.target.is_some()
    }

    /// Returns false when copied successfully but focus cannot be restored: UI should offer manual paste.
    pub fn paste(&self, copy: impl FnOnce() -> Result<(), String>) -> Result<bool, String> {
        copy()?;
        Ok(self.target.is_some_and(paste_to))
    }
}

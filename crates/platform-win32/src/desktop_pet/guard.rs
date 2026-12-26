//! A minimal helper process restores session cursors even after a main-process crash.
use std::{
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*},
    core::PCWSTR,
};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if let Err(e) = unsafe { CloseHandle(self.0) } {
            tracing::warn!("关闭桌宠句柄失败：{e}");
        }
    }
}
fn restore() -> Result<(), String> {
    unsafe {
        SystemParametersInfoW(
            SPI_SETCURSORS,
            0,
            None,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .map_err(|e| format!("恢复系统指针失败：{e}"))
}
pub struct Guard {
    active: Handle,
    stop: Handle,
    ready: Handle,
    child: Child,
    owner: Handle,
    replaced: bool,
}
impl Guard {
    pub fn start() -> Result<Self, String> {
        unsafe {
            let name = wide("Local\\DockMapper.DesktopPet.PointerOwner");
            let owner = Handle(
                CreateMutexW(None, false, PCWSTR(name.as_ptr())).map_err(|e| e.to_string())?,
            );
            let acquired = WaitForSingleObject(owner.0, 0);
            if acquired != WAIT_OBJECT_0 && acquired != WAIT_ABANDONED {
                return Err("另一实例正在使用桌宠替换光标模式".into());
            }
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos();
            let prefix = format!("Local\\DockMapper.DesktopPet.{}.{nonce}", std::process::id());
            let event = |suffix: &str| -> Result<Handle, String> {
                let name = wide(&format!("{prefix}.{suffix}"));
                CreateEventW(None, true, false, PCWSTR(name.as_ptr()))
                    .map(Handle)
                    .map_err(|e| e.to_string())
            };
            let active = event("active")?;
            let ready = event("ready")?;
            let stop = event("stop")?;
            let child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
                .args([
                    "--desktop-pet-guard",
                    &std::process::id().to_string(),
                    &prefix,
                ])
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .map_err(|e| format!("启动指针守护失败：{e}"))?;
            let guard = Self {
                active,
                stop,
                ready,
                child,
                owner,
                replaced: false,
            };
            if WaitForSingleObject(guard.ready.0, 3000) != WAIT_OBJECT_0 {
                return Err("指针守护就绪超时，未替换系统指针".into());
            }
            Ok(guard)
        }
    }
    pub fn health(&mut self) -> Result<(), String> {
        if self.child.try_wait().map_err(|e| e.to_string())?.is_some() {
            self.restore()?;
            return Err("指针守护已退出，已停止替换光标".into());
        }
        Ok(())
    }
    pub fn replace(&mut self, resource_dir: &Path) -> Result<(), String> {
        if self.replaced {
            return self.health();
        }
        self.health()?;
        std::fs::create_dir_all(resource_dir).map_err(|e| e.to_string())?;
        let path = resource_dir.join("transparent.cur");
        std::fs::write(
            &path,
            include_bytes!("../../../../resources/desktop-pet/transparent.cur"),
        )
        .map_err(|e| e.to_string())?;
        let path = wide(&path.to_string_lossy());
        unsafe {
            // Mark active before the first mutation so the helper covers partial failures.
            SetEvent(self.active.0).map_err(|e| e.to_string())?;
            self.replaced = true;
            for id in [
                32512, 32513, 32514, 32515, 32516, 32642, 32643, 32644, 32645, 32646, 32648, 32649,
                32650, 32651,
            ] {
                let cursor =
                    LoadCursorFromFileW(PCWSTR(path.as_ptr())).map_err(|e| e.to_string())?;
                if let Err(e) = SetSystemCursor(cursor, SYSTEM_CURSOR_ID(id)) {
                    if let Err(close) = DestroyCursor(cursor) {
                        tracing::warn!("释放未应用指针失败：{close}");
                    }
                    self.restore()?;
                    return Err(format!("替换系统指针失败：{e}"));
                }
            }
        }
        Ok(())
    }
    pub fn restore(&mut self) -> Result<(), String> {
        if self.replaced {
            restore()?;
            unsafe { ResetEvent(self.active.0) }.map_err(|e| e.to_string())?;
            self.replaced = false;
        }
        Ok(())
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            tracing::error!("{e}");
        }
        if let Err(e) = unsafe { SetEvent(self.stop.0) } {
            tracing::warn!("停止指针守护失败：{e}");
        }
        // Wait before releasing ownership: an old helper must never restore a new session.
        if let Err(e) = self.child.wait() {
            tracing::warn!("等待指针守护退出失败：{e}");
        }
        if let Err(e) = unsafe { ReleaseMutex(self.owner.0) } {
            tracing::warn!("释放指针所有权失败：{e}");
        }
    }
}
pub fn helper_exit_code_from_args(args: impl IntoIterator<Item = String>) -> Option<i32> {
    let mut args = args.into_iter().skip(1);
    if args.next().as_deref() != Some("--desktop-pet-guard") {
        return None;
    }
    let result = (|| -> Result<(), String> {
        let pid = args
            .next()
            .ok_or("缺少父进程")?
            .parse::<u32>()
            .map_err(|e| e.to_string())?;
        let prefix = args.next().ok_or("缺少握手事件")?;
        if !prefix.starts_with(&format!("Local\\DockMapper.DesktopPet.{pid}.")) {
            return Err("无效守护参数".into());
        }
        unsafe {
            let parent =
                Handle(OpenProcess(PROCESS_SYNCHRONIZE, false, pid).map_err(|e| e.to_string())?);
            let event = |suffix: &str| -> Result<Handle, String> {
                let name = wide(&format!("{prefix}.{suffix}"));
                OpenEventW(
                    SYNCHRONIZATION_SYNCHRONIZE | EVENT_MODIFY_STATE,
                    false,
                    PCWSTR(name.as_ptr()),
                )
                .map(Handle)
                .map_err(|e| e.to_string())
            };
            let active = event("active")?;
            let stop = event("stop")?;
            let ready = event("ready")?;
            SetEvent(ready.0).map_err(|e| e.to_string())?;
            let result = WaitForMultipleObjects(&[parent.0, stop.0], false, u32::MAX);
            if result == WAIT_FAILED {
                return Err("等待父进程失败".into());
            }
            if WaitForSingleObject(active.0, 0) == WAIT_OBJECT_0 {
                restore()?;
            }
        }
        Ok(())
    })();
    Some(if result.is_ok() { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helper_dispatch_rejects_incomplete_args_before_touching_cursors() {
        assert_eq!(helper_exit_code_from_args(["dockmapper".into()]), None);
        assert_eq!(
            helper_exit_code_from_args(["dockmapper".into(), "--desktop-pet-guard".into()]),
            Some(1)
        );
        assert_eq!(
            helper_exit_code_from_args(["dockmapper".into(), "--other-helper".into()]),
            None
        );
    }
}

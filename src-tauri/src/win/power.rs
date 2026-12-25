//! 电源管理（设计文档 4.6 / FR-17）
//!
//! - `SetThreadExecutionState` 阻止休眠 + 屏幕常亮（Launcher 运行期间持续）；
//! - 电源按钮操作（PBUTTONACTION）通过 PowrProf 原生 API 设为「睡眠」，避免启动时同步拉起多个 `powercfg.exe` 子进程。

use std::ptr;

use windows::core::GUID;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::System::Power::{
    PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex, PowerSetActiveScheme,
    PowerWriteACValueIndex, PowerWriteDCValueIndex, SetThreadExecutionState, ES_CONTINUOUS,
    ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

const SUB_BUTTONS: GUID = GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347);
const PBUTTONACTION: GUID = GUID::from_u128(0x7648efa3_dd9c_4e3e_b566_50f929386280);

/// 启动前记录的原始电源按钮操作 (AC, DC)，退出时还原。
static ORIG_POWER_BUTTON: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();

struct SchemeGuidGuard(*mut GUID);

impl Drop for SchemeGuidGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                let _ = LocalFree(Some(HLOCAL(self.0 as *mut core::ffi::c_void)));
            }
        }
    }
}

unsafe fn active_scheme() -> Option<SchemeGuidGuard> {
    let mut ptr: *mut GUID = ptr::null_mut();
    if PowerGetActiveScheme(None, &mut ptr).0 != 0 || ptr.is_null() {
        return None;
    }
    Some(SchemeGuidGuard(ptr))
}

/// 阻止休眠 + 保持屏幕常亮（Launcher 运行期间持续）。
pub fn keep_awake() {
    unsafe {
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }
}

/// 恢复系统默认电源策略（仅清除 continuous 标志，让系统可正常休眠）。
pub fn restore_power() {
    unsafe {
        SetThreadExecutionState(ES_CONTINUOUS);
    }
}

/// 读取当前电源按钮操作（即使系统隐藏 PBUTTONACTION 设置项也可读取）。
fn read_power_button_action() -> Option<(u32, u32)> {
    unsafe {
        let guard = active_scheme()?;
        let scheme = Some(guard.0 as *const GUID);
        let mut ac = 0u32;
        let mut dc = 0u32;
        let r_ac = PowerReadACValueIndex(
            None,
            scheme,
            Some(&SUB_BUTTONS),
            Some(&PBUTTONACTION),
            &mut ac,
        );
        let r_dc = PowerReadDCValueIndex(
            None,
            scheme,
            Some(&SUB_BUTTONS),
            Some(&PBUTTONACTION),
            &mut dc,
        );
        if r_ac.0 == 0 && r_dc == 0 {
            Some((ac, dc))
        } else {
            None
        }
    }
}

/// 写入电源按钮操作 (AC, DC) 并重新激活当前方案使其立即生效。
fn write_power_button_action(ac: u32, dc: u32) -> bool {
    unsafe {
        let Some(guard) = active_scheme() else {
            return false;
        };
        let scheme_ptr = guard.0;
        let r_ac = PowerWriteACValueIndex(
            None,
            scheme_ptr,
            Some(&SUB_BUTTONS),
            Some(&PBUTTONACTION),
            ac,
        );
        let r_dc = PowerWriteDCValueIndex(
            None,
            scheme_ptr,
            Some(&SUB_BUTTONS),
            Some(&PBUTTONACTION),
            dc,
        );
        let r_active = PowerSetActiveScheme(None, Some(scheme_ptr as *const GUID));
        r_ac.0 == 0 && r_dc == 0 && r_active.0 == 0
    }
}

/// 设置电源按钮操作为「睡眠」（1），记录原始值供退出还原。返回是否成功。
pub fn set_power_button_sleep() -> bool {
    let Some((ac, dc)) = read_power_button_action() else {
        super::log::info("power", "读取电源按钮操作失败，跳过");
        return false;
    };
    let _ = ORIG_POWER_BUTTON.set((ac, dc));
    if ac == 1 && dc == 1 {
        return true;
    }
    let ok = write_power_button_action(1, 1);
    if ok {
        super::log::info(
            "power",
            &format!("电源按钮操作已设为睡眠（原 AC={ac} DC={dc}）"),
        );
    } else {
        super::log::info("power", "设置电源按钮睡眠失败");
    }
    ok
}

/// 还原电源按钮操作到启动前的原始值（退出时调用）。
pub fn restore_power_button() {
    if let Some(&(ac, dc)) = ORIG_POWER_BUTTON.get() {
        if ac != 1 || dc != 1 {
            if write_power_button_action(ac, dc) {
                super::log::info("power", &format!("已还原电源按钮操作 AC={ac} DC={dc}"));
            }
        }
    }
}

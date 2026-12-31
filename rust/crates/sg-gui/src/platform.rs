//! 平台相关的窗口外观处理：Windows 上启用亚克力（Acrylic）毛玻璃与圆角，其余平台为空操作。
//!
//! 通过动态加载系统 DLL（dwmapi / user32）调用相关 API，避免额外的链接依赖。

/// 对窗口应用系统级毛玻璃效果。`hwnd` 为窗口原生句柄（Windows 下即 HWND 值）。
#[cfg(not(target_os = "windows"))]
pub fn apply_window_effects(_hwnd: u64) {}

#[cfg(target_os = "windows")]
pub use windows::apply as apply_window_effects;

#[cfg(target_os = "windows")]
mod windows {
    use std::ffi::c_void;

    extern "system" {
        fn LoadLibraryA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    type DwmSetWindowAttributeFn = unsafe extern "system" fn(isize, u32, *const c_void, u32) -> i32;
    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(isize, *const WindowCompositionAttributeData) -> i32;

    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttributeData {
        attribute: u32,
        data: *mut c_void,
        size: usize,
    }

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;

    const DWMWCP_ROUND: u32 = 2;
    const DWMSBT_TRANSIENTWINDOW: u32 = 3; // 亚克力
    const DWMSBT_TABBEDWINDOW: u32 = 4; // Mica

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

    fn load_symbol(lib: &[u8], sym: &[u8]) -> *mut c_void {
        unsafe {
            let module = LoadLibraryA(lib.as_ptr());
            if module.is_null() {
                return std::ptr::null_mut();
            }
            GetProcAddress(module, sym.as_ptr())
        }
    }

    pub fn apply(hwnd: u64) {
        let hwnd = hwnd as isize;
        if hwnd == 0 {
            return;
        }
        unsafe {
            let dwm_ptr = load_symbol(b"dwmapi.dll\0", b"DwmSetWindowAttribute\0");
            let mut backdrop_ok = false;

            if !dwm_ptr.is_null() {
                let dwm_set: DwmSetWindowAttributeFn = std::mem::transmute(dwm_ptr);

                let dark: i32 = 1;
                let _ = dwm_set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as *const c_void, 4);

                let round: u32 = DWMWCP_ROUND;
                let _ = dwm_set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const u32 as *const c_void, 4);

                // 细描边颜色（COLORREF = 0x00BBGGRR）：暗蓝灰，勾勒玻璃边界
                let border: u32 = 0x0048_3c38;
                let _ = dwm_set(hwnd, DWMWA_BORDER_COLOR, &border as *const u32 as *const c_void, 4);

                // Windows 11 22H2+：优先用系统亚克力背景
                for backdrop in [DWMSBT_TRANSIENTWINDOW, DWMSBT_TABBEDWINDOW] {
                    let hr = dwm_set(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop as *const u32 as *const c_void, 4);
                    if hr >= 0 {
                        backdrop_ok = true;
                        break;
                    }
                }
            }

            // Windows 10 / 旧版 Windows 11：回退到 SetWindowCompositionAttribute 亚克力
            if !backdrop_ok {
                let comp_ptr = load_symbol(b"user32.dll\0", b"SetWindowCompositionAttribute\0");
                if !comp_ptr.is_null() {
                    let set_comp: SetWindowCompositionAttributeFn = std::mem::transmute(comp_ptr);
                    let policy = AccentPolicy {
                        state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
                        flags: 2,
                        gradient_color: 0x9917_0f0b, // 0xAABBGGRR：深蓝黑，约 60% 不透明
                        animation_id: 0,
                    };
                    let data = WindowCompositionAttributeData {
                        attribute: WCA_ACCENT_POLICY,
                        data: &policy as *const AccentPolicy as *mut c_void,
                        size: std::mem::size_of::<AccentPolicy>(),
                    };
                    let _ = set_comp(hwnd, &data);
                }
            }
        }
    }
}

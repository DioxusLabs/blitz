//! Queries for OS-level user preferences that are not exposed by `winit`.

use blitz_traits::shell::ReducedMotion;

/// Query the operating system's current reduced-motion preference.
pub(crate) fn system_reduced_motion() -> ReducedMotion {
    #[cfg(target_os = "macos")]
    {
        if objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            ReducedMotion::Reduce
        } else {
            ReducedMotion::NoPreference
        }
    }

    #[cfg(target_os = "ios")]
    {
        if objc2_ui_kit::UIAccessibilityIsReduceMotionEnabled() {
            ReducedMotion::Reduce
        } else {
            ReducedMotion::NoPreference
        }
    }

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };

        let mut enabled: i32 = 1;
        // SAFETY: `SystemParametersInfoW` with `SPI_GETCLIENTAREAANIMATION` writes a `BOOL`
        // (`i32`) into the `pvParam` out-pointer.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&raw mut enabled).cast::<core::ffi::c_void>(),
                0,
            )
        };
        if ok != 0 && enabled == 0 {
            ReducedMotion::Reduce
        } else {
            ReducedMotion::NoPreference
        }
    }

    #[cfg(target_arch = "wasm32")]
    {
        let reduce = web_sys::window()
            .and_then(|w| {
                w.match_media("(prefers-reduced-motion: reduce)")
                    .ok()
                    .flatten()
            })
            .is_some_and(|mql| mql.matches());
        if reduce {
            ReducedMotion::Reduce
        } else {
            ReducedMotion::NoPreference
        }
    }

    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "windows",
        target_arch = "wasm32"
    )))]
    {
        ReducedMotion::NoPreference
    }
}

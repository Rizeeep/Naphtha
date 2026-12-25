//! The engine handshake with Bogdy Menu (`logs/bogdy-menu-plan.md`): two
//! optional exports of the program, which the menu finds with
//! `GetProcAddress(GetModuleHandleW(nullptr), ...)`. `build.rs` exports
//! them (`/EXPORT:`); without them the menu works as a plain menu.

/// Nonzero while the layer's own F1 menu is open; Bogdy Menu then refuses
/// to open. Lock-free: the menu may ask from any thread.
#[unsafe(no_mangle)]
pub extern "C" fn bogdy_engine_menu_open() -> u32 {
    u32::from(bogdy_hle::engine_menu_open())
}

/// The input Bogdy Menu takes, as XInput button bits (d-pad 0x000F, A
/// 0x1000, B 0x2000, RB 0x0200) plus 0x8000_0000 for the keyboard's
/// navigation keys; 0 releases it (`bogdy_hle::menu_hold`).
#[unsafe(no_mangle)]
pub extern "C" fn bogdy_menu_hold(mask: u32) {
    bogdy_hle::menu_hold::set(mask);
}

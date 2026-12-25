//! The F10 menu's mouse: the cursor over the panel selects, a click acts
//! when the button is let go where it went down, the right button goes
//! back and the wheel moves. Polled with the pad; nothing is captured.

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use super::view::{Hit, Spot};
use super::{BACK, CONFIRM, Device, LEFT, RIGHT, State, act_on, close, draft, fov, mnk, overlay, row_count, step_row};
use crate::settings::RUN_OUTPUT;

#[derive(Default)]
pub(super) struct Mouse {
    /// Where the cursor was at the last poll.
    last: Option<[f32; 2]>,
    /// The buttons at the last poll; `None` before the first, so one held
    /// while the menu opens starts no click.
    held: Option<[bool; 2]>,
    /// What the left button went down on.
    pressed: Option<Hit>,
}

/// The cursor on the focused window of this process, normalized to its
/// client area.
fn cursor() -> Option<[f32; 2]> {
    let mut pid = 0;
    let mut point = POINT::default();
    let mut rect = RECT::default();
    // SAFETY: query only the foreground client of this process. All output
    // pointers refer to stack storage valid for the duration of each call.
    unsafe {
        let hwnd = wm::GetForegroundWindow();
        if hwnd.is_null()
            || wm::GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != std::process::id()
            || wm::GetClientRect(hwnd, &mut rect) == 0
            || rect.right <= 0
            || rect.bottom <= 0
            || wm::GetCursorPos(&mut point) == 0
            || ScreenToClient(hwnd, &mut point) == 0
        {
            return None;
        }
    }
    Some([point.x as f32 / rect.right as f32, point.y as f32 / rect.bottom as f32])
}

/// This poll's mouse. `true` if the panel is to be drawn again.
pub(super) fn poll(s: &mut State) -> bool {
    let output = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).size;
    let wheel = mnk::take_menu_wheel();
    let Some(point) = cursor().and_then(|p| overlay::scene_point(output, p)) else {
        s.menu.mouse = Mouse::default();
        return false;
    };
    // SAFETY: read the held bit of each button, never the press latch.
    let down = [VK_LBUTTON, VK_RBUTTON].map(|k| unsafe { GetAsyncKeyState(i32::from(k)) } < 0);
    step(s, point, down, wheel)
}

/// [`poll`] with the cursor at `point` (the panel's units).
pub(super) fn step(s: &mut State, point: [f32; 2], down: [bool; 2], wheel: i32) -> bool {
    let held = s.menu.mouse.held.replace(down).unwrap_or(down);
    let moved = s.menu.mouse.last.replace(point).is_some_and(|p| p != point);
    let device = s.menu.device;
    if moved || down[0] || wheel != 0 {
        s.menu.device = Device::Mouse;
    }
    if let Some(changed) = fov::mouse(s, point, down[0], held[0]) {
        return changed;
    }
    let mut changed = device != s.menu.device;
    if wheel != 0 && s.menu.dialog.is_none() {
        if s.menu.edit.is_some() {
            act_on(s, if wheel > 0 { RIGHT } else { LEFT });
        } else {
            // The rows alone: the actions are there to click.
            let page = s.menu.page;
            let last = row_count(s, page).saturating_sub(1);
            let at = s.menu.cursor[page];
            s.menu.cursor[page] = if wheel > 0 { at.saturating_sub(1) } else { (at + 1).min(last) };
            s.menu.bar = None;
        }
        changed = true;
    }
    let at = s.menu.layout().hit(point, s.menu.shown);
    if moved && s.menu.edit.is_none() {
        match at {
            Some(Hit::Row(slot, _)) => {
                let page = s.menu.page;
                let row = s.menu.top[page] + slot;
                if s.menu.cursor[page] != row || s.menu.bar.is_some() {
                    s.menu.cursor[page] = row;
                    s.menu.bar = None;
                    changed = true;
                }
            }
            Some(Hit::Action(i)) if s.menu.bar != Some(i) => {
                s.menu.bar = Some(i);
                changed = true;
            }
            Some(Hit::Button(i)) => {
                if let Some(d) = s.menu.dialog.as_mut().filter(|d| d.at != i) {
                    d.at = i;
                    changed = true;
                }
            }
            _ => {}
        }
    }
    if down[0] && !held[0] {
        s.menu.mouse.pressed = at;
    }
    if !down[0] && held[0] {
        let pressed = s.menu.mouse.pressed.take();
        if let Some(hit) = at.filter(|&h| pressed == Some(h)) {
            click(s, hit);
            changed = true;
        }
    }
    if !down[1] && held[1] {
        act_on(s, BACK);
        changed = true;
    }
    changed
}

fn click(s: &mut State, hit: Hit) {
    match hit {
        Hit::Close => close(s),
        Hit::Category(i) => {
            fov::cancel(s);
            s.menu.edit = None;
            s.menu.note = None;
            s.menu.bar = None;
            if let Some(&page) = super::shown_pages(s).get(i) {
                s.menu.page = page;
            }
        }
        Hit::Row(slot, spot) => {
            let page = s.menu.page;
            let row = s.menu.top[page] + slot;
            s.menu.bar = None;
            if s.menu.cursor[page] != row {
                // The value being chosen on another row is left.
                fov::cancel(s);
                s.menu.edit = None;
                s.menu.cursor[page] = row;
            }
            match spot {
                Spot::Body => act_on(s, CONFIRM),
                Spot::Previous => step_row(s, false),
                Spot::Next => step_row(s, true),
            }
        }
        Hit::Action(i) => {
            fov::cancel(s);
            s.menu.edit = None;
            s.menu.bar = None;
            draft::act(s, i);
        }
        Hit::Button(i) => draft::press(s, i),
    }
}

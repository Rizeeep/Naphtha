// Player model rendering patch. Modified from the upstream sources, December 2026 (GPL-3.0-or-later).

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoPropioV2(x: f32, y: f32, z: f32, heading: f32, pose: *const f32, count: u32) -> u32 {
    // SAFETY: the caller's.
    unsafe { DibujoPropioV3(0, x, y, z, heading, pose, count) }
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoHuecosV1() -> u32 {
    bogdy_gpu::propio::MANY as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoPropioV3(who: u32, x: f32, y: f32, z: f32, heading: f32, pose: *const f32, count: u32) -> u32 {
    let pose = if pose.is_null() || count == 0 || count > 256 {
        &[][..]
    } else {
        // SAFETY: the caller's.
        unsafe { std::slice::from_raw_parts(pose.cast::<[f32; 7]>(), count as usize) }
    };
    u32::from(bogdy_gpu::propio::place(who as usize, x, y, z, heading, pose))
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoLectorV1(read: Option<bogdy_gpu::propio::Reader>) {
    bogdy_gpu::propio::reader(read);
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoLectorV2(read: Option<bogdy_gpu::propio::ReaderOf>) {
    bogdy_gpu::propio::reader_of(read);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoPosadoV1(pose: *const f32, count: i32) {
    // SAFETY: the caller's.
    unsafe { DibujoPosadoV2(0, pose, count) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoPosadoV2(who: u32, pose: *const f32, count: i32) {
    if !pose.is_null() && (1..=256).contains(&count) {
        // SAFETY: the caller's.
        bogdy_gpu::propio::posed(who as usize, unsafe { std::slice::from_raw_parts(pose.cast::<[f32; 7]>(), count as usize) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoManosV1(pose: *const f32, count: i32, to: *mut f32) -> u32 {
    if pose.is_null() || to.is_null() || !(1..=256).contains(&count) {
        return 0;
    }
    // SAFETY: the caller's.
    let Some(hands) = bogdy_gpu::propio::hands(unsafe { std::slice::from_raw_parts(pose.cast::<[f32; 7]>(), count as usize) }) else {
        return 0;
    };
    // SAFETY: the caller's.
    unsafe { to.cast::<[[f32; 3]; 2]>().write_unaligned(hands) };
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoModoV1(mode: u32, holds: u32) {
    bogdy_gpu::propio::mode(mode, holds != 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoBocaV1(jaw: f32, read: u32, speaks: u32) {
    DibujoBocaV2(0, jaw, read, speaks);
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoBocaV2(who: u32, jaw: f32, read: u32, speaks: u32) {
    bogdy_gpu::propio::mouth(who as usize, (read != 0).then_some(jaw), speaks != 0);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoCaraV1(weights: *const f32, count: u32, much: f32, what: u32) {
    if weights.is_null() || count != 14 {
        return bogdy_gpu::propio::face(&[], 0.0, what);
    }
    // SAFETY: the caller's.
    bogdy_gpu::propio::face(unsafe { std::slice::from_raw_parts(weights, count as usize) }, much, what);
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoLuzV1(shadow: u32, which: u32) {
    bogdy_gpu::propio::light(shadow != 0, which);
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoPruebaV1(which: i32, value: i32) -> i32 {
    bogdy_gpu::propio::trial(which, value)
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoBrisaV1(who: u32, much: f32) {
    bogdy_gpu::propio::blow(who as usize, much);
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoLlanoV1(who: u32, plain: u32) {
    bogdy_gpu::propio::plain(who as usize, plain != 0);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoModeloV1(path: *const std::ffi::c_char) -> u32 {
    // SAFETY: the caller's.
    unsafe { DibujoModeloV2(0, path, 1.0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoModeloV2(who: u32, path: *const std::ffi::c_char, scale: f32) -> u32 {
    if path.is_null() {
        return 0;
    }
    // SAFETY: the caller's.
    let path = unsafe { std::ffi::CStr::from_ptr(path) };
    u32::from(path.to_str().is_ok_and(|path| bogdy_gpu::propio::choose(who as usize, path, scale)))
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoModeloEstadoV1() -> u32 {
    DibujoModeloEstadoV2(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoModeloEstadoV2(who: u32) -> u32 {
    bogdy_gpu::propio::chosen(who as usize)
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoArmaV1(which: u32) -> u32 {
    bogdy_gpu::propio::arms(which)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoArmaModeloV1(path: *const std::ffi::c_char) -> u32 {
    if path.is_null() {
        return 0;
    }
    // SAFETY: the caller's.
    let path = unsafe { std::ffi::CStr::from_ptr(path) };
    u32::from(path.to_str().is_ok_and(bogdy_gpu::propio::choose_arm))
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoRayosV1(pass: u32) {
    bogdy_gpu::propio::rays(pass != 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoLadoV1(right: f32, ahead: f32) -> u32 {
    u32::from(bogdy_gpu::propio::beside(right, ahead))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoHuesosV1(ids: *mut u32, room: u32) -> u32 {
    let wanted = bogdy_gpu::propio::bones();
    if ids.is_null() || wanted.len() > room as usize {
        return 0;
    }
    for (i, id) in wanted.iter().enumerate() {
        // SAFETY: inside the caller's room.
        unsafe { ids.add(i).write(*id) };
    }
    wanted.len() as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn DibujoRatonV1(ask: u32, moved: *mut i32) -> u32 {
    let lent = if ask != 0 {
        bogdy_hle::mouselook::lend()
    } else {
        bogdy_hle::mouselook::give_back();
        None
    };
    if !moved.is_null() {
        let [right, down] = lent.unwrap_or_default();
        // SAFETY: the caller's room for two.
        unsafe {
            moved.write_unaligned(right);
            moved.add(1).write_unaligned(down);
        }
    }
    u32::from(lent.is_some())
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoCamaraNuestraV1(on: i32) {
    bogdy_hle::vehicle::say_mod_camera(on != 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoCamaraV1(x: f32, y: f32, z: f32) -> i32 {
    bogdy_gpu::propio::ask_camera(false, [x, y, z]);
    i32::from(crate::first_person_fov::lowers())
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoOjosV1(down: f32) -> i32 {
    bogdy_gpu::propio::ask_camera(true, [0.0, 0.0, -down.max(0.0)]);
    i32::from(crate::first_person_fov::lowers())
}

#[unsafe(no_mangle)]
pub extern "C" fn DibujoPrimeraV1() -> i32 {
    i32::from(crate::first_person_fov::through_eyes())
}

use std::path::Path;

use anyhow::{Context, Result};

use crate::{Console, Unimplemented};

#[path = "gi_ultra.rs"]
mod gi_ultra;

pub fn run(
    exe: &Path,
    unimplemented: Unimplemented,
    strict: bool,
    execute: bool,
    console: Console,
    stream_budget: Option<u64>,
    card_budget: Option<u64>,
    title_args: &[String],
) -> Result<()> {
    use std::sync::Arc;
    use bogdy_hle::{HleResolver, HostPolicy};
    use bogdy_loader::{BindReport, UnimplementedPolicy, WithTitleDlls};

    // A title that relaunched itself: the old process must be gone first.
    bogdy_hle::modules::lifecycle::wait_for_previous();
    let cfg = bogdy_core::Config::load()?;
    // After a run that lost the card: this one with the safest settings, before anything reads a switch.
    if execute && let Some(said) = bogdy_gpu::safestart::begin(&cfg.cache_subdir("pipelines")?) {
        println!("{said}");
    }
    let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let mut prepared = bogdy_loader::prepare(&original)?;
    let hash = prepared.original_hash.to_hex();
    match bogdy_game::identify(&hash) {
        Some(build) => println!("build          {} ({hash})", build.label),
        None => println!("build          unknown ({hash})"),
    }
    // V2.7 (#82): said before the hooks' own lines, which name only what each misses.
    if bogdy_game::hooks::hooks(&hash).is_none() {
        tracing::warn!("build: {}", crate::pieces::unknown_build_text(&hash));
    }

    // Patch only the loader's private copy. The original hash selects the
    // supported image, and both ends of the table must be file-backed.
    if hash.as_str() == gi_ultra::BUILD {
        let start = prepared.info.rva_to_file_offset(gi_ultra::TABLE);
        let end = prepared.info.rva_to_file_offset(gi_ultra::TABLE + gi_ultra::SIZE as u32 - 1);
        let table = start.zip(end).and_then(|(lo, hi)| prepared.bytes.get_mut(lo as usize..=hi as usize));
        if table.is_some_and(gi_ultra::repair) {
            tracing::info!("reflections: restored finite Ultra GI ranges in the prepared image");
        } else {
            tracing::warn!("reflections: unrecognized GI table, leaving ranges unchanged");
        }
    }
    let images = cfg.cache_subdir("images")?;
    bogdy_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    // Our replacement shaders, before the title starts.
    bogdy_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    // DirectStorage's decoded results, beside the translations.
    bogdy_hle::modules::dstorage::use_cache(cfg.cache_subdir("dstorage")?);
    let image = bogdy_loader::load(&prepared, &images)?;
    // The title's watchdog is fed while a draw or dispatch waits for its
    // pipeline (`bogdy_gpu::pipeline`, "wait for every pipeline").
    if let Some(heartbeat) = bogdy_loader::watchdog_heartbeat(image.base(), &prepared.original_hash) {
        bogdy_hle::modules::d3d12x::feed_watchdog_at(heartbeat);
    }
    // The program is mapped from the copy `load` wrote: the file's bytes
    // and their patched copy are not read again, and were held for the
    // whole run (two blocks of 114.7 MB each for the title, in
    // physical memory: one run's memory map).
    drop(prepared);
    drop(original);
    bogdy_hle::runtime::set_main_image(image.base());
    bogdy_hle::runtime::set_image_path(image.base(), exe);
    bogdy_hle::modules::kernel::set_title_args(exe, title_args);
    println!(
        "mapped at      {:#x} (preferred {:#x})",
        image.base(),
        image.info().image_base
    );
    let resolver = HleResolver::new(if strict {
        HostPolicy::none()
    } else {
        HostPolicy::default()
    });
    let wanted = |dll: &str| title_dll(&resolver.host, dll);
    let title_dir = exe.parent().unwrap_or(Path::new("."));
    // A missing manifest leaves id 0 and no storage quota.
    let manifest =
        std::fs::read_to_string(title_dir.join("MicrosoftGame.config")).unwrap_or_default();
    let title = bogdy_hle::runtime::Title::from_manifest(&manifest);
    let storage = cfg.data_subdir(&format!("{:08X}/storage", title.id))?;
    println!(
        "title          {:08X}, storage {} ({} MB)",
        title.id,
        storage.display(),
        title.storage_bytes >> 20
    );
    // The console's fixed drives: the package as `G:`, temporary files `T:`.
    bogdy_hle::modules::files::mount_at('G', title_dir);
    let temp = cfg.data_subdir(&format!("{:08X}/temp", title.id))?;
    bogdy_hle::modules::files::mount_at('T', &temp);
    bogdy_hle::runtime::set_title(bogdy_hle::runtime::Title { storage, ..title });
    bogdy_hle::console::set(match console {
        Console::SeriesX => bogdy_hle::console::Console::SeriesX,
        Console::SeriesS => bogdy_hle::console::Console::SeriesS,
    });
    println!("console        {}", bogdy_hle::console::current().name());
    bogdy_hle::cardmem::ask(card_budget.map(|mb| mb << 20));
    let dlls = bogdy_loader::load_title_dlls(image.info(), title_dir, &images, &wanted)?;
    for (name, dll) in &dlls {
        println!("title dll      {name} at {:#x}", dll.base());
        bogdy_hle::runtime::set_image_path(dll.base(), &title_dir.join(name));
    }

    let policy = match unimplemented {
        Unimplemented::Trap => UnimplementedPolicy::Trap,
        Unimplemented::Zero => UnimplementedPolicy::ReturnZero,
    };
    let with_dlls = WithTitleDlls {
        inner: &resolver,
        dlls: &dlls,
    };
    // The title's Bink exports go through the intro skip
    // (`VICTORY_SKIP_INTRO`, read when a video opens; they only forward
    // while it is off).
    let with_dlls = bogdy_hle::modules::bink::SkipIntro { inner: &with_dlls };
    let show = |name: &str, report: BindReport| {
        println!(
            "bound          {name}: {} hle, {} host, {} title, {} missing",
            report.hle,
            report.host,
            report.title,
            report.missing.len()
        );
        for m in &report.missing {
            println!("  missing      {}!{}", m.dll, m.symbol);
        }
    };
    for (name, dll) in &dlls {
        show(name, dll.bind_imports(&with_dlls, policy)?);
    }
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy();
    show(&exe_name, image.bind_imports(&with_dlls, policy)?);
    if !execute {
        println!("not executing (pass --execute to start the title)");
        return Ok(());
    }
    // Host device creation (including upscaler setup) can map driver caches
    // before the title has a chance to reserve its 32-bit graphics heap.
    bogdy_hle::modules::xmem::reserve_low4g_cushion();
    // Issue #121 / #96: prevent Windows display sleep and screensavers while playing
    // (especially on gamepad / cutscenes where no mouse/keyboard events arrive).
    struct SleepInhibitGuard;
    impl Drop for SleepInhibitGuard {
        fn drop(&mut self) {
            unsafe extern "system" {
                fn SetThreadExecutionState(es_flags: u32) -> u32;
            }
            const ES_CONTINUOUS: u32 = 0x8000_0000;
            // SAFETY: resets this thread's execution-state request on exit.
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
        }
    }
    let _sleep_guard = {
        unsafe extern "system" {
            fn SetThreadExecutionState(es_flags: u32) -> u32;
        }
        const ES_CONTINUOUS: u32 = 0x8000_0000;
        const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
        const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
        // SAFETY: Win32 kernel32 call with valid documented flags.
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
        }
        SleepInhibitGuard
    };
    // On-screen button prompts (PC keyboard key caps, PlayStation, or stock Xbox):
    //   BOGDY_PROMPTS env var overrides (auto / kbm / playstation / xbox);
    //   otherwise `Prompts` in `bindings.ini`. `auto` follows the last device
    //   used, live, with hysteresis (`gameinput::note_input`).
    {
        use bogdy_game::prompts::Style;
        use bogdy_hle::modules::gameinput::mnk::{self, PromptMode};
        let env_style = std::env::var("BOGDY_PROMPTS")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase());
        enum SelectedPrompts {
            Auto,
            Fixed(Style),
            Off,
        }
        let selected = match env_style.as_deref() {
            Some("0" | "off" | "xbox" | "none") => SelectedPrompts::Off,
            Some("playstation" | "ps" | "dualsense") => SelectedPrompts::Fixed(Style::PlayStation),
            Some("keys" | "keycaps" | "keyboard" | "kb" | "kbm" | "mnk") => SelectedPrompts::Fixed(Style::KeyCaps),
            Some("auto") => SelectedPrompts::Auto,
            _ => match mnk::prompt_mode() {
                PromptMode::Auto => SelectedPrompts::Auto,
                PromptMode::Keys => SelectedPrompts::Fixed(Style::KeyCaps),
                PromptMode::PlayStation => SelectedPrompts::Fixed(Style::PlayStation),
                PromptMode::Xbox => SelectedPrompts::Off,
            },
        };
        if mnk::enabled() {
            bogdy_game::prompts::use_bound_keys(mnk::bound_keys());
        }
        if let Some(b) = bogdy_game::identify(&hash) {
            match selected {
                SelectedPrompts::Auto => {
                    let at_start = if bogdy_hle::modules::gameinput::playstation::connected() {
                        Some(Style::PlayStation)
                    } else if bogdy_hle::modules::gameinput::xinput_connected() {
                        None
                    } else if mnk::enabled() {
                        Some(Style::KeyCaps)
                    } else {
                        None
                    };
                    let pick: bogdy_game::prompts::hook::Pick = Box::new(move || {
                        use bogdy_hle::modules::gameinput::LastInput;
                        match bogdy_hle::modules::gameinput::last_input() {
                            None => at_start,
                            Some(LastInput::KeyboardMouse) => Some(Style::KeyCaps),
                            Some(LastInput::PlayStationPad) => Some(Style::PlayStation),
                            Some(LastInput::Pad) => None,
                        }
                    });
                    // SAFETY: image is mapped and no title threads run yet.
                    match unsafe {
                        bogdy_game::prompts::hook::install(
                            &image,
                            b.key_prompts,
                            vec![Style::KeyCaps, Style::PlayStation],
                            pick,
                        )
                    } {
                        Ok(()) => println!("prompts        live auto (KBM / PlayStation / Xbox): hook placed"),
                        Err(refused) => println!("prompts        live auto: {refused}"),
                    }
                }
                SelectedPrompts::Fixed(style) => {
                    let label = match style {
                        Style::PlayStation => "PlayStation symbols",
                        Style::KeyCaps => "Keyboard key caps",
                    };
                    let pick: bogdy_game::prompts::hook::Pick = Box::new(move || Some(style));
                    // SAFETY: image is mapped and no title threads run yet.
                    match unsafe {
                        bogdy_game::prompts::hook::install(&image, b.key_prompts, vec![style], pick)
                    } {
                        Ok(()) => println!("prompts        {label}: hook placed"),
                        Err(refused) => println!("prompts        {label}: {refused}"),
                    }
                }
                SelectedPrompts::Off => {}
            }
        }
    }
    // DualSense adaptive triggers, R2 notch, PS5 rumble curve, light bar and
    // USB haptics (ported from upstream #1525/#1380/#1672): hooks into
    // the title before it runs, and their release when `run` returns.
    bogdy_hle::modules::gameinput::install_dualsense_triggers();
    struct PadReleaseGuard;
    impl Drop for PadReleaseGuard {
        fn drop(&mut self) {
            bogdy_hle::modules::gameinput::shutdown();
        }
    }
    let _pad_release = PadReleaseGuard;
    // Which processors title threads run on, before anything starts one.
    bogdy_hle::modules::placement::start();
    // The settings file before the hooks that read it.
    bogdy_hle::settings::load(bogdy_hle::runtime::title().settings_file());
    bogdy_loader::report_crashes();
    // A crash leaves the pads as a quit does: motors still, triggers free.
    bogdy_loader::set_on_unhandled(bogdy_hle::modules::gameinput::shutdown_after_crash);
    // Both act only where the title is about to close with 0xC0000005, and only on the state they were
    // written for. Opt in (`1`/`on`/`true`/`yes`) until a round in the game has passed.
    let guard = |name: &str| bogdy_game::settings::opt_in(bogdy_core::switches::var(name).as_deref());
    if guard("BOGDY_PARACHUTE_GUARD") {
        if bogdy_loader::enable_parachute_guard(&hash, image.base()) {
            tracing::info!("parachute mission guard enabled");
        } else {
            tracing::warn!("parachute mission guard unavailable for this title image");
        }
    }
    // Two unchecked reads of the title's script interpreter (issues #27, #11, #126).
    if guard("BOGDY_SCRIPT_GUARD") {
        if bogdy_loader::enable_script_guard(&hash, image.base()) {
            tracing::info!("script guard enabled: two unchecked reads of the title's script interpreter end with an empty answer");
        } else {
            tracing::warn!("script guard unavailable for this title image");
        }
    }
    bogdy_loader::log_crashes_to(temp.with_file_name("crashes.log"));
    bogdy_hle::modules::kernel::report_host_aborts();
    bogdy_hle::modules::kernel::save_pipelines_on_console_close();
    bogdy_hle::runtime::use_console_timers();
    // Every thread's stack when the title stops for good (the stall observer).
    bogdy_hle::modules::d3d12x::stacks_at_stall(bogdy_loader::dump_stacks);
    #[cfg(feature = "diagnostics")]
    diagnostics();
    // Before any hook: it aims the title's instructions at moved arrays, and a detour's copy of some would not follow.
    crate::subrender::recording_threads(&hash, image.base());
    bvh_builder(&image, &hash)?;
    crate::hooks::constant_uploads(&hash, image.base());
    crate::hooks::fence_wait(&hash, image.base());
    crate::hooks::spatial_audio_init(&hash, image.base());
    // SAFETY: the image matches the original hash and the title has not started.
    unsafe { crate::hooks::audio_mix_unlock(&hash, image.base()) };
    crate::hooks::capacities(&hash, image.base());
    // SAFETY: this is the mapped image for this hash, before the title runs.
    unsafe { crate::hooks::range_allocator(&hash, image.base()) };
    crate::pieces::install(&hash, image.base()).map_err(|message| {
        // V2.7: an executable no table knows ends with its own exit code (the start scripts name it).
        if bogdy_game::hooks::hooks(&hash).is_none() {
            anyhow::Error::new(crate::ExitWith { code: crate::EXIT_UNKNOWN_BUILD, message })
        } else {
            anyhow::Error::msg(message)
        }
    })?;
    crate::hooks::stream_pager(&hash, image.base(), stream_budget.map(|mb| mb << 20)).map_err(anyhow::Error::msg)?;
    crate::mips::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::streamed_final(&hash, image.base());
    bogdy_hle::mouselook::install_for(&hash, image.base());
    bogdy_hle::vehicle::install_for(&hash, image.base());
    // V2.6, AMD only. Null-vtable child entity guard (0xC0000005 read 0x28; on by default,
    // BOGDY_CHILD_GUARD=0 turns it off; a child with a vtable runs as before).
    // SAFETY: the mapped title image; no title thread runs yet.
    unsafe { bogdy_hle::crashguard::install(&hash, image.base()) };
    {
        let size = image.info().size_of_image as usize;
        // 16-bit record-set overflow guard (byte-checked known build; BOGDY_RECORD_GUARD=report|on, off by default).
        let known = bogdy_game::hooks::hooks(&hash).is_some();
        // SAFETY: mapped title image of `size` bytes; no title thread runs yet.
        unsafe { bogdy_hle::recguard::install(image.base(), size, known) };
        // V2.8, AMD only: title fixes ported from PengVIn (atMemoryPool, ...), each behind its switch.
        // SAFETY: mapped title image of `size` bytes with this hash; no title thread runs yet.
        unsafe { bogdy_hle::pengvin::install(&hash, image.base(), size) };
        // Hair in the sun's tiled shadows with rt_local_shadows at Low (BOGDY_AMD_HAIR_SUN_SHADOW=1, off by default).
        crate::hair::install(image.base(), size);
    }
    // Waking the title's job workers at its main thread's task-graph joins
    // (`BOGDY_JOIN_WAKE`, opt-in, default off).
    // SAFETY: the mapped title image; no title thread runs yet.
    unsafe { bogdy_hle::joinwake::install(&hash, image.base()) };
    bogdy_hle::native_actions::install_for(&hash, image.base());
    crate::hooks::render_phases(&hash, image.base());
    crate::hooks::render_phases_create(&hash, image.base());
    crate::phase_queue::install(&hash, image.base());
    crate::hooks::frame_ticks(&hash, image.base());
    crate::hooks::global_tables(&hash, image.base());
    crate::hooks::descriptor_tables(&hash, image.base());
    crate::hooks::wcheap_final(&hash, image.base());
    dlss(&hash, &image)?;
    // The upscaler is optional. The GPU is required for CPU-addressed
    // textures, including the first water readback. Stop before spawn_main
    // with the original initialization error instead of aborting there.
    bogdy_gpu::require_gameplay_device().map_err(anyhow::Error::msg)?;
    // V2.7: the card's capabilities as a table, and a notice for each feature the layer goes
    // without on this card (log only; `main` names a failure above with its own exit code).
    bogdy_gpu::device::caps::report_at_start();
    apply_denoiser_patches(&hash, image.base());
    crate::hooks::view_pool_free(&hash, image.base());
    crate::hooks::stream_band_choice(&hash, image.base());
    crate::hooks::settings(&hash, image.base());
    crate::hooks::first_person(&hash, image.base());
    crate::hooks::turn_limit(&hash, image.base());
    crate::hooks::population(&hash, image.base());
    crate::hooks::aim_vignette(&hash, image.base());
    crate::hooks::rain_height_range(&hash, image.base());
    crate::weather::install(&hash, image.base());
    // VIctory Bogdy V2.2: `BOGDY_NO_SPEED_DROP=1`: the title keeps rising texture bands at speed (off by default).
    // SAFETY: the mapped title image; the hold only writes one f32 global of it.
    unsafe { bogdy_hle::speeddrop::install(&hash, image.base()) };
    crate::copyback::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    // V2.7 (log only): the title's global texture bias for the measurement line.
    crate::hooks::bias_watch(&hash, image.base());
    #[cfg(feature = "diagnostics")]
    crate::hooks::mip_counts(&hash, image.base());
    #[cfg(feature = "diagnostics")]
    crate::hooks::speech(&hash, image.base());
    crate::hooks::video_planes(&hash, image.base());
    crate::heap_events::heap_events(&hash, image.base());
    let late = LateDlls {
        host: resolver.host.clone(),
        title_dir: title_dir.to_owned(),
        cache_dir: images,
        policy,
        mapped: std::sync::Mutex::new(dlls.clone()),
        lock: LoaderLock::default(),
    };
    bogdy_hle::runtime::set_title_dll_loader(Box::new(move |file| {
        late.load(file, show).map_err(|e| format!("{e:#}"))
    }));
    // The start picture ("by Bogdy"), from the first present on.
    bogdy_gpu::overlay::splash::arm();
    // SAFETY: imports are bound; from here on we run title code.
    let main = unsafe { Arc::new(image).spawn_main(dlls, bogdy_hle::modules::placement::main_title_thread)? };
    let code = main
        .join()
        .map_err(|_| anyhow::anyhow!("title main thread panicked"))??;
    // A direct entry-point return bypasses the CRT exit hook. Drain before
    // the loader's atexit handler ends the other threads.
    bogdy_hle::modules::lifecycle::drain_saves();
    // V2.7: the pipelines refused for want of mesh shaders, counted once (none: nothing said).
    bogdy_gpu::device::caps::session_end_notice();
    println!("title exited with {code}");
    Ok(())
}

/// The title's calls into the console's ray-tracing structure builder
/// (`XboxBvhBuilder.dll`) go to `bogdy_gpu::bvh`, which answers the prebuild with the host's
/// sizes and the build, rehydrate and copy calls with host structures alone (the prebuild with
/// the DLL's own when the host has no ray tracing), and the title's structure memory is the
/// layer's buffers (`crate::hooks::bvh_memory`). Only if all four imports are there and both
/// memory functions are detoured; else no import is touched (a detour placed runs the function
/// as it was), and nothing builds the title's structures.
fn bvh_builder(image: &bogdy_loader::LoadedImage, hash: &str) -> Result<()> {
    use bogdy_hle::bvh;
    const DLL: &str = "xboxbvhbuilder";
    const PREBUILD: &str = "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@";
    let imports = [
        (PREBUILD, bvh::prebuild as *const () as usize),
        ("?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@", bvh::build as *const () as usize),
        ("?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@", bvh::rehydrate as *const () as usize),
        ("?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@", bvh::copy as *const () as usize),
    ];
    // All four first: one missing, or bound to nothing (the prebuild's is called without host
    // ray tracing), leaves every slot as it was.
    let bound = |symbol: &str| image.bound_import(DLL, symbol).is_some_and(|(_, at)| at != 0);
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| !bound(symbol)) {
        tracing::warn!("hook: none for the ray-tracing structure builder: no bound import {missing}");
        return Ok(());
    }
    if !crate::hooks::bvh_memory(hash, image.base()) {
        tracing::warn!("hook: none for the ray-tracing structure builder: its structure memory's functions are not detoured");
        return Ok(());
    }
    let mut console_prebuild = 0;
    for (symbol, entry) in imports {
        let original = image.hook_import(DLL, symbol, entry)?;
        if symbol == PREBUILD {
            console_prebuild = original.unwrap_or(0);
        }
        tracing::debug!("hook: {symbol} (host ray tracing)");
    }
    bvh::now_hooked(console_prebuild);
    Ok(())
}

/// Unless `BOGDY_UPSCALER=off`: the title's FidelityFX upscaler is answered
/// by FSR or XeSS (`bogdy_gpu::dlss`, `bogdy_gpu::fsr`, `bogdy_gpu::xess`):
/// the four FidelityFX imports go to the layer and the title's upscaler pick
/// is detoured to the FidelityFX path. Everything is checked first (the
/// build's hooks, the imports, AMD's and Intel's runtimes on the host
/// device); each one missing is said (DLSS always: AMD only), and with none
/// the title is left as it is.
fn dlss(hash: &str, image: &bogdy_loader::LoadedImage) -> Result<()> {
    use bogdy_hle::dlss;
    let mode = bogdy_game::hooks::hooks(hash).and_then(|h| h.upscaler_mode);
    if !dlss::wanted() {
        if let Some(mode) = mode {
            crate::hooks::upscaler_fallback(image.base(), &mode);
        }
        return Ok(());
    }
    let not_used = |why: &str| {
        println!("dlss           not used: {why}");
        dlss::not_used(why);
    };
    const DLL: &str = "amd_fidelityfx_loader_xbox";
    let Some(mode) = mode else {
        not_used("no hooks for this build (the upscaler's pick)");
        return Ok(());
    };
    let imports = [
        ("ffxCreateContext", dlss::create_context as *const () as usize),
        ("ffxDestroyContext", dlss::destroy_context as *const () as usize),
        ("ffxDispatch", dlss::dispatch as *const () as usize),
        ("ffxQuery", dlss::query as *const () as usize),
    ];
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| image.bound_import(DLL, symbol).is_none()) {
        not_used(&format!("no import {missing}"));
        return Ok(());
    }
    // Each upscaler readied by itself: one missing leaves the other.
    let mut ready = false;
    for (upscaler, name, prepared) in [
        (dlss::DLSS, "DLSS", dlss::prepare()),
        (dlss::FSR, "FSR", bogdy_hle::fsr::prepare()),
        (dlss::XESS, "XeSS", bogdy_hle::xess::prepare()),
    ] {
        match prepared {
            Ok(line) => {
                println!("dlss           {name}: {line}");
                ready = true;
            }
            Err(why) => {
                println!("dlss           {name} not there: {why}");
                dlss::missing(upscaler, &why);
            }
        }
    }
    if !ready {
        crate::hooks::upscaler_fallback(image.base(), &mode);
        not_used("none of DLSS, FSR and XeSS is there");
        return Ok(());
    }
    // The imports first: only the FidelityFX path calls them, and it is not
    // taken until the pick is detoured. The console's FidelityFX code is
    // never called.
    for (symbol, entry) in imports {
        image.hook_import(DLL, symbol, entry)?;
        tracing::debug!("hook: {symbol} (BOGDY_UPSCALER)");
    }
    let hooked = crate::hooks::upscaler_mode(image.base(), &mode);
    if hooked {
        // Frame generation goes by the upscaler dispatch's inputs.
        crate::hooks::camera_source(hash, image.base());
        // Each generator's answer: AMD's where its runtime loads
        // (`bogdy_hle::ffx::prepare`); DLSS's never (AMD only).
        for line in bogdy_hle::dlssfg::prepare() {
            println!("dlss           {line}");
        }
    }
    Ok(())
}

fn apply_denoiser_patches(hash: &str, base: usize) {
    let Some(build) = bogdy_game::identify(hash) else {
        return;
    };
    let setting = std::env::var("BOGDY_TITLE_DENOISERS").unwrap_or_default();
    let setting = setting.trim();
    // Keep the title's reflection & shadow denoisers intact by default:
    // disabling the reflection spatial filters causes car-window red/salmon
    // reflection artifacts and up to 16-34% reflective-scene GPU regressions
    // (PR #930 A/B). Explicit opt-in remains available via
    // `BOGDY_TITLE_DENOISERS=0` or `=reflections`.
    let (why, lists): (&str, &[&[bogdy_game::CodePatch]]) = if setting == "0" {
        ("BOGDY_TITLE_DENOISERS=0", &[build.denoiser_filters, build.denoiser_histories])
    } else if setting.eq_ignore_ascii_case("reflections") {
        ("BOGDY_TITLE_DENOISERS=reflections", &[build.denoiser_filters])
    } else {
        ("", &[])
    };
    let mut patched = 0usize;
    for list in lists {
        for p in *list {
            // SAFETY: checked `expect` bytes inside the mapped title image before title threads start.
            match unsafe { bogdy_loader::patch(base + p.rva, p.expect, p.write) } {
                Ok(()) => patched += 1,
                Err(e) => tracing::warn!(patch = p.name, rva = format_args!("{:#x}", p.rva), "{why}: denoiser patch skipped: {e}"),
            }
        }
    }
    if patched > 0 {
        println!("dlss           {why}: patched {patched} title denoiser site(s)");
    }
}

/// The debugging aids (README): scheduled stack dumps.
#[cfg(feature = "diagnostics")]
fn diagnostics() {
    bogdy_loader::dump_stacks_on_schedule();
    bogdy_hle::modules::audio::timing_probe();
}

/// DLLs the host or our runtime provide are never taken from the title.
fn title_dll(host: &bogdy_hle::HostPolicy, dll: &str) -> bool {
    !host.allows(dll) && !bogdy_hle::registry().iter().any(|m| m.serves(dll))
}

/// Title DLLs the title loads itself (`LoadLibrary`) that nothing imports,
/// e.g. The title's upscaler behind its FidelityFX loader.
struct LateDlls {
    host: bogdy_hle::HostPolicy,
    title_dir: std::path::PathBuf,
    cache_dir: std::path::PathBuf,
    policy: bogdy_loader::UnimplementedPolicy,
    /// Every title DLL mapped so far, to bind new ones against.
    mapped: std::sync::Mutex<Vec<(String, bogdy_loader::LoadedImage)>>,
    lock: LoaderLock,
}

impl LateDlls {
    /// Every `LoadLibrary` of the title comes here first. Returns a title
    /// image called `file`, mapping it and the title DLLs it needs first,
    /// binding them and running their `DllMain` on the calling thread, as
    /// the Windows loader would; `None` if `file` is no title image.
    fn load(
        &self,
        file: &str,
        show: impl Fn(&str, bogdy_loader::BindReport),
    ) -> Result<Option<usize>> {
        use bogdy_hle::runtime::{forget_image, image_named, set_image_path};
        // Waits while another thread initialises a DLL; a `DllMain` that
        // loads another DLL re-enters.
        self.lock.hold(|| {
            if let Some(base) = image_named(file) {
                return Ok(Some(base));
            }
            let new = {
                let mut mapped = self.mapped.lock().unwrap_or_else(|e| e.into_inner());
                let wanted = |dll: &str| title_dll(&self.host, dll) && image_named(dll).is_none();
                let new = bogdy_loader::load_title_dll(
                    file,
                    &self.title_dir,
                    &self.cache_dir,
                    &wanted,
                )?;
                let hle = bogdy_hle::HleResolver::new(self.host.clone());
                let old = bogdy_loader::WithTitleDlls {
                    inner: &hle,
                    dlls: &mapped,
                };
                let resolver = bogdy_loader::WithTitleDlls {
                    inner: &old,
                    dlls: &new,
                };
                // As at startup: Bink imports of DLLs loaded later too.
                let resolver = bogdy_hle::modules::bink::SkipIntro { inner: &resolver };
                for (name, dll) in &new {
                    println!(
                        "title dll      {name} at {:#x} (loaded by the title)",
                        dll.base()
                    );
                    show(name, dll.bind_imports(&resolver, self.policy)?);
                    set_image_path(dll.base(), &self.title_dir.join(name));
                }
                // Visible before their `DllMain`s run, which may load more.
                mapped.extend(new.iter().cloned());
                new
            };
            let failed = new.iter().enumerate().find_map(|(i, (name, dll))| {
                // SAFETY: bound above, dependencies attached first.
                let attached = unsafe { dll.attach() };
                attached
                    .err()
                    .map(|e| (i, e.context(format!("attaching {name}"))))
            });
            let Some((i, error)) = failed else {
                return Ok(new.last().map(|(_, dll)| dll.base()));
            };
            // As `LoadLibrary` does when a `DllMain` fails: detach what this
            // load attached (the failed one too) and unmap all of it.
            let bases: Vec<_> = new.iter().map(|(_, d)| d.base()).collect();
            self.mapped
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(_, d)| !bases.contains(&d.base()));
            for (_, done) in new[..=i].iter().rev() {
                // SAFETY: attached (or failing to) on this thread just now.
                unsafe { done.detach() };
            }
            for (_, dll) in new {
                forget_image(dll.base());
                // SAFETY: detached, and no title code holds it yet.
                unsafe { dll.unload() };
            }
            Err(error)
        })
    }
}

/// The Windows loader lock's shape: one thread at a time, re-entered by
/// the thread that holds it.
#[derive(Default)]
struct LoaderLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

impl LoaderLock {
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let me = std::thread::current().id();
        let lock = || self.owner.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut owner = lock();
            while owner.0.is_some_and(|o| o != me) {
                owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner());
            }
            *owner = (Some(me), owner.1 + 1);
        }
        let result = f();
        let mut owner = lock();
        owner.1 -= 1;
        if owner.1 == 0 {
            owner.0 = None;
            self.free.notify_one();
        }
        result
    }
}

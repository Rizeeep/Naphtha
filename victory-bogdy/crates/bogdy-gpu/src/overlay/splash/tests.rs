use super::*;

const SIZES: [(&str, u32, u32); 5] =
    [("1080p", 1920, 1080), ("1440p", 2560, 1440), ("2160p", 3840, 2160), ("3440x1440", 3440, 1440), ("5120x1440", 5120, 1440)];

const PREPARING: Stage = Stage::Shaders { count: Some((31_480, 94_148)), low: None };

/// The whole picture as a present puts it together.
pub(super) fn whole(width: u32, height: u32, stage: Stage, seconds: f32) -> Picture {
    let at = layout(width, height);
    let mut out = base(width, height).unwrap();
    let mut lay = |part: &Picture, rows: std::ops::Range<u32>, cols: std::ops::Range<u32>, x: u32, y: u32| {
        for (dy, row) in rows.enumerate() {
            for col in cols.clone() {
                let to = ((y + dy as u32) * width + x + col) as usize;
                out.pixels[to] = part.pixels[(row * part.width + col) as usize];
            }
        }
    };
    let (Spot { x, y, w, h }, bar) = (at.bar, bar(&at));
    let (from, to) = bar_part(stage, seconds);
    lay(&bar, 0..h, 0..w, x, y);
    lay(&bar, h..2 * h, (from * w as f32).round() as u32..(to * w as f32).round() as u32, x, y);
    let text = line(&at, &lines(stage));
    lay(&text, 0..text.height, 0..text.width, at.line.x, at.line.y);
    out
}

#[test]
fn every_part_stands_inside_the_output_and_below_the_one_before() {
    for (width, height) in [(1920, 1080), (2560, 1440), (3840, 2160), (3440, 1440), (5120, 1440), (1280, 720), (1280, 800), (640, 480), (320, 200), (1080, 1920), (2490, 1371)] {
        let at = layout(width, height);
        let what = format!("{width}x{height}: {at:?}");
        for s in [at.bar, at.line] {
            assert!(s.x + s.w <= width && s.y + s.h <= height, "{what}");
            let (left, right) = (s.x, width - s.x - s.w);
            assert!(left.abs_diff(right) <= 1, "in the middle, {what}");
        }
        assert!(at.bar.y + at.bar.h <= at.line.y, "{what}");
        assert!((at.line.y + at.line.h) as f32 <= at.version - 12.0 * at.scale, "{what}");
        assert!(at.version + 16.0 * at.scale <= height as f32, "{what}");
        let base = base(width, height).unwrap();
        assert_eq!((base.width, base.height), (width, height));
        let line = line(&at, &lines(PREPARING));
        assert_eq!((line.width, line.height), (at.line.w, at.line.h));
    }
}

#[test]
fn the_ground_under_the_bar_and_its_line_is_flat() {
    // Both are laid over it with a ground of their own.
    for (_, width, height) in SIZES {
        let at = layout(width, height);
        let base = base(width, height).unwrap();
        for s in [at.bar, at.line] {
            for y in s.y..s.y + s.h {
                let row = (y * width + s.x) as usize;
                assert!(base.pixels[row..row + s.w as usize].iter().all(|p| *p == neon::GROUND), "{width}x{height} row {y}");
            }
        }
    }
}

#[test]
fn the_bar_is_the_true_share_or_a_calm_quarter() {
    assert_eq!(bar_part(Stage::Shaders { count: Some((1, 4)), low: None }, 9.0), (0.0, 0.25));
    assert_eq!(bar_part(Stage::Shaders { count: Some((0, 0)), low: None }, 9.0), (0.0, 0.0));
    let mut last = bar_part(Stage::Loading, 0.0);
    for frame in 1..600 {
        let now = bar_part(Stage::Loading, frame as f32 / 60.0);
        assert!(now.0 >= 0.0 && now.1 <= 1.0001 && (now.1 - now.0 - 0.25).abs() < 1e-4, "{now:?}");
        assert!((now.0 - last.0).abs() < 0.012, "no jump: {last:?} {now:?}");
        last = now;
    }
}

#[test]
fn the_stage_follows_the_pipelines() {
    let none = Stage::Shaders { count: None, low: None };
    let count = |made, of| Stage::Shaders { count: Some((made, of)), low: None };
    // A whole start: listed, counted to the last one, then the title loads.
    let mut stage = Stage::Loading;
    for (made, waiting, listing, then) in [
        (0, 0, false, Stage::Loading),
        (3, 9, true, none),
        (3, 9_000, false, count(3, 9_003)),
        (9_002, 1, false, count(9_002, 9_003)),
        (9_003, 0, false, Stage::Loading),
        (0, 0, false, Stage::Loading),
    ] {
        stage = stage_of(stage, made, waiting, listing, None);
        assert_eq!(stage, then, "{made} made, {waiting} waiting");
    }
}

#[test]
fn a_few_late_shaders_do_not_change_the_picture() {
    // While the start's own are still counted, and after, when each batch
    // counts from nothing.
    for (made, waiting) in [(9_003, 1), (9_003, 9), (0, 1), (0, 9), (1, 8)] {
        assert_eq!(stage_of(Stage::Loading, made, waiting, false, None), Stage::Loading, "{made} {waiting}");
    }
    assert_eq!(stage_of(Stage::Loading, 0, 10, false, None), Stage::Shaders { count: Some((0, 10)), low: None });
}

#[test]
fn the_lines_say_the_count_and_keep_the_memory_warning() {
    let (line, below) = lines(Stage::Shaders { count: Some((94_147, 94_148)), low: Some((Low::Ram, 1)) });
    assert!(line.contains("94,147") && line.contains("99%") && !line.contains("100"), "{line}");
    assert_eq!(below.as_deref(), Some("Little RAM left: one thread at work"));
    assert_eq!(lines(Stage::Loading), (bogdy_core::i18n::text("splash.loading").to_owned(), None));
    assert_ne!(lines(Stage::Loading).0, "splash.loading", "in the catalogue");
}

#[test]
fn it_is_off_when_asked_and_only_then() {
    for off in ["0", "off", " OFF ", "false", "no"] {
        assert!(turned_off(Some(off)), "{off}");
    }
    for on in [None, Some("1"), Some("on"), Some("")] {
        assert!(!turned_off(on), "{on:?}");
    }
    // Nothing armed it: a present draws none, and to end it is no event.
    assert!(!up());
    end("a test");
    assert!(!up());
}

/// The sRGB colour an HDR10 word looks like at `white` nits.
fn seen(word: u32, white: f64) -> [u8; 3] {
    const M: (f64, f64) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
    const C: (f64, f64, f64) = (3424.0 / 4096.0, 2413.0 / 4096.0 * 32.0, 2392.0 / 4096.0 * 32.0);
    let light = [0, 10, 20].map(|shift| {
        let v = (f64::from(word >> shift & 0x3FF) / 1023.0).powf(1.0 / M.1);
        ((v - C.0).max(0.0) / (C.1 - C.2 * v)).powf(1.0 / M.0) * 10_000.0 / white
    });
    const BACK: [[f64; 3]; 3] = [[1.660_491, -0.587_641, -0.072_850], [-0.124_550, 1.132_900, -0.008_349], [-0.018_151, -0.100_579, 1.118_730]];
    BACK.map(|row| {
        let l: f64 = row.iter().zip(&light).map(|(a, b)| a * b).sum();
        (l.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
    })
}

#[test]
fn hdr_shows_the_same_colours_within_a_step_or_two() {
    for colour in [neon::GROUND, neon::ACCENT, neon::TEXT, neon::DIM, neon::AMBER, [46, 42, 47]] {
        let back = seen(crate::hdr::pq_word(colour, 150.0), 150.0);
        assert!(colour.iter().zip(&back).all(|(a, b)| a.abs_diff(*b) <= 3), "{colour:?} {back:?}");
    }
}

/// The picture at each size, moment and output, written to the folder
/// `BOGDY_UI_SNAPSHOT` in the language of `BOGDY_LANGUAGE`.
#[test]
fn snapshot_of_the_start_picture() {
    let Ok(dir) = std::env::var("BOGDY_UI_SNAPSHOT") else { return };
    bogdy_core::i18n::initialize(None);
    let language = bogdy_core::i18n::language();
    for (name, width, height) in SIZES {
        for (moment, stage) in [
            ("1-sombreadores", PREPARING),
            ("2-cargando", Stage::Loading),
            ("3-ultimos-sombreadores", Stage::Shaders { count: Some((94_147, 94_148)), low: None }),
            ("4-poca-ram", Stage::Shaders { count: Some((31_480, 94_148)), low: Some((Low::Ram, 2)) }),
        ] {
            if moment.starts_with('4') && height != 1080 {
                continue;
            }
            let sdr = whole(width, height, stage, 1.1);
            // What an HDR10 screen gets for each colour, turned back into
            // what the eye compares it with at the same paper white.
            let hdr = Picture {
                width,
                height,
                pixels: sdr.pixels.iter().map(|&p| seen(crate::hdr::pq_word(p, 150.0), 150.0)).collect(),
            };
            for (output, picture) in [("sdr", &sdr), ("hdr", &hdr)] {
                let file = std::path::Path::new(&dir).join(format!("entrada-{name}-{output}-{language}-{moment}.png"));
                std::fs::write(file, scene::png(picture)).unwrap();
            }
        }
    }
}

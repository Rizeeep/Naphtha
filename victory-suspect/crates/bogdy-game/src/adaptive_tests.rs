//! What `adaptive` recommends, held against the table of settings.

use crate::adaptive::*;
use crate::settings::choice;

fn pc(gpu: &str, vram_mb: u64, height: u32) -> Machine {
    Machine {
        gpu: format!("NVIDIA GeForce {gpu}"),
        nvidia: true,
        vram_mb,
        budget_mb: vram_mb * 9 / 10,
        laptop: gpu.contains("Laptop"),
        threads: 12,
        width: height * 16 / 9,
        height,
        ..Machine::default()
    }
}

fn value(p: &Plan, key: &str) -> &'static str {
    p.advice.iter().find(|a| a.key == key).map_or("", |a| a.value)
}

#[test]
fn should_put_each_card_in_its_physical_class() {
    use Tier::*;
    for (mb, tier) in [
        (2048, Essential),
        (3962, Essential),
        (5980, Performance),
        (7000, Performance),
        (8018, Balanced),
        (8192, Balanced),
        (10_053, BalancedPlus),
        (11_053, BalancedPlus),
        (12_072, Quality),
        (16_048, HighQuality),
        (20_470, Enthusiast),
        (24_142, Ultra),
        (32_000, UltraPlus),
        (48_000, UltraPlus),
    ] {
        assert_eq!(Tier::of(mb), tier, "{mb} MB");
    }
}

#[test]
fn should_go_by_the_budget_when_other_programs_hold_the_card() {
    assert_eq!(Tier::effective(8018, 7250), Tier::Balanced);
    assert_eq!(Tier::effective(8018, 0), Tier::Balanced);
    assert_eq!(Tier::effective(8018, 5200), Tier::Performance);
    assert_eq!(Tier::effective(16_048, 13_279), Tier::HighQuality);
    assert_eq!(Tier::effective(5980, 5155), Tier::Performance);
    let mut m = pc("RTX 3070", 8018, 1080);
    m.budget_mb = 5200;
    assert!(plan(&m, Preference::Balanced).notes.contains(&Note::BudgetTaken));
    m.budget_mb = 0;
    assert!(plan(&m, Preference::Balanced).notes.contains(&Note::NoBudget));
}

/// Memory and speed are two things: the 12 GB RTX 3060 keeps its textures
/// and is not asked for the distances of a faster card.
#[test]
fn should_tell_an_rtx_3060_with_12_gb_from_a_faster_card() {
    let slow = plan(&pc("RTX 3060", 12_072, 1080), Preference::Balanced);
    let fast = plan(&pc("RTX 4070 SUPER", 12_072, 1080), Preference::Balanced);
    assert_eq!((slow.tier, fast.tier), (Tier::Quality, Tier::Quality));
    assert_eq!((value(&slow, "texture_detail"), value(&fast, "texture_detail")), ("full", "full"));
    assert_eq!((value(&slow, "ray_tracing"), value(&fast, "ray_tracing")), ("off", "lite"));
    assert!(speed("RTX 3060", false) < speed("RTX 3070", false));
    assert!(speed("RTX 3070 Laptop GPU", true) < speed("RTX 3070", false));
    assert_eq!(speed("Quadro P2000", false), None);
}

#[test]
fn should_fit_the_cards_the_brief_names() {
    let p = plan(&pc("RTX 3060 Laptop GPU", 5980, 1080), Preference::Balanced);
    assert_eq!((p.tier, value(&p, "upscaler_mode"), value(&p, "ray_tracing")), (Tier::Performance, "performance", "off"));
    let p = plan(&pc("RTX 3070", 8018, 1080), Preference::Balanced);
    assert_eq!((p.tier, value(&p, "upscaler_mode"), value(&p, "texture_detail")), (Tier::Balanced, "balanced", "1 level down"));
    let p = plan(&pc("RTX 5070 Ti", 16_048, 1440), Preference::Balanced);
    assert_eq!((p.tier, value(&p, "upscaler_mode"), value(&p, "texture_detail")), (Tier::HighQuality, "quality", "full"));
    let p = plan(&pc("RTX 4090", 24_142, 2160), Preference::Ultra);
    assert_eq!((p.tier, value(&p, "ray_tracing")), (Tier::Ultra, "full"));
}

/// Every card, output and preference: values the table has, each row once,
/// nothing of the output size, and enough lines drawn.
#[test]
fn should_recommend_only_real_values_and_never_the_output_size() {
    let cards = [
        ("GTX 1650", 3962),
        ("RTX 2060", 5980),
        ("RTX 3060 Laptop GPU", 5980),
        ("RTX 3070", 8018),
        ("RTX 3080", 10_053),
        ("RTX 3060", 12_072),
        ("RTX 5070 Ti", 16_048),
        ("RTX A4500", 20_470),
        ("RTX 4090", 24_142),
        ("RTX 5090", 32_000),
    ];
    for (gpu, mb) in cards {
        for height in [0, 720, 900, 1080, 1440, 1600, 2160] {
            let mut before = None;
            for preference in PREFERENCES {
                let p = plan(&pc(gpu, mb, height), preference);
                for (i, a) in p.advice.iter().enumerate() {
                    assert!(choice(a.key, a.value).is_some(), "{gpu}: {}={}", a.key, a.value);
                    assert!(p.advice[i + 1..].iter().all(|b| b.key != a.key), "{} twice", a.key);
                    assert!(!["resolution", "picture_mode", "display_mode", "scaling_mode"].contains(&a.key));
                }
                let part = MODES.iter().find(|m| m.0 == value(&p, "upscaler_mode")).unwrap().1;
                let drawn = if height == 0 { p.tier.lines() } else { height } as f32 * part;
                assert!(drawn >= LEAST_LINES, "{gpu} at {height}: {drawn}");
                // A preference for quality never draws less than the one before it.
                assert!(before.is_none_or(|b| part >= b), "{gpu} at {height}: {preference:?}");
                before = Some(part);
            }
        }
    }
}

#[test]
fn should_ask_less_of_a_card_at_a_larger_output_and_on_battery() {
    let part = |p: &Plan| MODES.iter().find(|m| m.0 == value(p, "upscaler_mode")).unwrap().1;
    let small = plan(&pc("RTX 3070", 8018, 1080), Preference::Quality);
    let large = plan(&pc("RTX 3070", 8018, 2160), Preference::Quality);
    assert!(part(&large) < part(&small));
    assert!(large.notes.contains(&Note::HighOutput) && !small.notes.contains(&Note::HighOutput));
    let mut laptop = pc("RTX 4070 Laptop GPU", 8018, 1080);
    let mains = plan(&laptop, Preference::Balanced);
    laptop.on_battery = true;
    let battery = plan(&laptop, Preference::Balanced);
    assert!(part(&battery) <= part(&mains) && battery.notes.contains(&Note::OnBattery));
}

#[test]
fn should_leave_frame_generation_to_the_player_unless_it_hurts() {
    assert_eq!(value(&plan(&pc("RTX 5070 Ti", 16_048, 1440), Preference::Balanced), "frame_generation"), "");
    assert_eq!(value(&plan(&pc("RTX 5070 Ti", 16_048, 1440), Preference::Competitive), "frame_generation"), "off");
    assert_eq!(value(&plan(&pc("RTX 2060", 5980, 1080), Preference::Quality), "frame_generation"), "off");
}

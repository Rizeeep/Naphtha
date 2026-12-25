//! VIctory Adaptive Graphics: what the menu recommends for a PC. A pure
//! function of the hardware, the chosen output size and what the player
//! prefers; it changes nothing by itself. The menu shows the list, the player
//! reviews it, applies it and can undo it (`bogdy_hle::settings::menu`).
//!
//! Two things are looked at apart, because a card can have one and not the
//! other (an RTX 3060 has 12 GB and is slower than an RTX 3070 with 8):
//!
//! - the memory's class ([`Tier`]), by what the card has and what Windows
//!   lets the game use of it: it decides textures, ray tracing's structures
//!   and caches;
//! - the card's speed ([`speed`]), by its place in NVIDIA's own line-up: it
//!   decides the upscaler's mode, distances and ray tracing.
//!
//! They are starting points from those two facts, not measurements, and the
//! menu says so. The output size is the player's: it is never changed, only
//! taken into account.
//!
//! The launcher builds this same file (`launcher/src-tauri/src/lib.rs`): one
//! recommendation in both. It uses nothing of the crate for that; its tests are
//! in `adaptive_tests.rs`, against the table of settings.

/// A class of card by its memory. The physical ones: a card whose driver
/// declares a little less than its name is still of its class, one between
/// two is of the lower.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Essential,
    Performance,
    Balanced,
    BalancedPlus,
    Quality,
    HighQuality,
    Enthusiast,
    Ultra,
    UltraPlus,
}

/// Each class with its gigabytes, its name's text key and English, and the
/// lines of output it is comfortable at.
pub const TIERS: [(Tier, u32, &str, &str, u32); 9] = [
    (Tier::Essential, 4, "tier.essential", "Essential", 900),
    (Tier::Performance, 6, "tier.performance", "Performance", 1080),
    (Tier::Balanced, 8, "tier.balanced", "Balanced", 1080),
    (Tier::BalancedPlus, 10, "tier.balanced_plus", "Balanced Plus", 1440),
    (Tier::Quality, 12, "tier.quality", "Quality", 1440),
    (Tier::HighQuality, 16, "tier.high_quality", "High Quality", 1440),
    (Tier::Enthusiast, 20, "tier.enthusiast", "Enthusiast", 2160),
    (Tier::Ultra, 24, "tier.ultra", "Ultra", 2160),
    (Tier::UltraPlus, 32, "tier.ultra", "Ultra", 2160),
];

/// The share of its class's memory a card may fall short by: drivers declare
/// 2 to 4% less than the name.
const SHORT_BY: f64 = 0.92;
/// The share of the card Windows usually leaves a game. With less than this
/// of a class's memory, another program holds the rest.
const USUAL_BUDGET: f64 = 0.80;

impl Tier {
    /// The class of `mb` of memory.
    pub fn of(mb: u64) -> Tier {
        let gb = mb as f64 / 1024.0;
        TIERS.iter().rev().find(|t| gb >= f64::from(t.1) * SHORT_BY).map_or(Tier::Essential, |t| t.0)
    }

    /// The class the settings go by: the card's, or a lower one while other
    /// programs hold so much of it that Windows gives the game less. `budget`
    /// 0: not known.
    pub fn effective(vram_mb: u64, budget_mb: u64) -> Tier {
        let own = Tier::of(vram_mb);
        if budget_mb == 0 { own } else { own.min(Tier::of((budget_mb as f64 / USUAL_BUDGET) as u64)) }
    }

    fn row(self) -> &'static (Tier, u32, &'static str, &'static str, u32) {
        TIERS.iter().find(|t| t.0 == self).expect("every class is in the table")
    }

    pub fn gigabytes(self) -> u32 {
        self.row().1
    }

    /// The name's text key and its English.
    pub fn name(self) -> (&'static str, &'static str) {
        (self.row().2, self.row().3)
    }

    /// The most output lines the class is comfortable at.
    pub fn lines(self) -> u32 {
        self.row().4
    }
}

/// A card's place in NVIDIA's line-up, 0 (RTX 2050, GTX) to 6 (RTX 4090,
/// 5090), by its name; `None` for a name that does not say. An order, not a
/// measurement; a laptop card is one step under the desktop one of its name.
pub fn speed(name: &str, laptop: bool) -> Option<u8> {
    let upper = name.to_ascii_uppercase();
    let digits_after = |w: &str| {
        let at = upper.find(w)? + w.len();
        let n: String = upper[at..].trim_start().chars().take_while(char::is_ascii_digit).collect();
        (n.len() == 4).then(|| n.parse::<u32>().ok()).flatten()
    };
    let better = ["TI", "SUPER"].iter().any(|w| upper.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == *w));
    if digits_after("GTX").is_some() {
        return Some(0);
    }
    let n = digits_after("RTX")?;
    let (series, class) = (n / 1000, n % 100);
    let base = match (series, class) {
        (_, 50) => u8::from(series >= 4),
        (2, 60 | 70) => 1,
        (2, _) => 2,
        (3, 60) => 1 + u8::from(better),
        (3, 70) => 2,
        (3, 80) => 3,
        (3, _) => 4,
        (4, 60) => 2,
        (4, 70) => 3 + u8::from(better),
        (4, 80) => 5,
        (4, _) => 6,
        (5, 60) => 2 + u8::from(better),
        (5, 70) => 4,
        (5, 80) => 5,
        (5, _) => 6,
        // A generation not known yet: in the middle of the last one's.
        _ => 4,
    };
    Some(base.saturating_sub(u8::from(laptop)))
}

/// What the player prefers: the named profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    Competitive,
    Performance,
    Balanced,
    Quality,
    Ultra,
}

pub const PREFERENCES: [Preference; 5] =
    [Preference::Competitive, Preference::Performance, Preference::Balanced, Preference::Quality, Preference::Ultra];

impl Preference {
    /// The word of its files and text keys.
    pub fn key(self) -> &'static str {
        match self {
            Preference::Competitive => "competitive",
            Preference::Performance => "performance",
            Preference::Balanced => "balanced",
            Preference::Quality => "quality",
            Preference::Ultra => "ultra",
        }
    }

    fn step(self) -> i32 {
        match self {
            Preference::Competitive => -2,
            Preference::Performance => -1,
            Preference::Balanced => 0,
            Preference::Quality => 1,
            Preference::Ultra => 2,
        }
    }
}

/// The PC as the recommendations see it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Machine {
    pub gpu: String,
    pub nvidia: bool,
    /// The memory on the card, and what Windows lets the game use (0: not known).
    pub vram_mb: u64,
    pub budget_mb: u64,
    pub laptop: bool,
    pub on_battery: bool,
    pub threads: u32,
    /// The output size chosen by the player (0: not known).
    pub width: u32,
    pub height: u32,
}

/// Why a value is recommended ([`Why::key`] is its text key).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The card's memory.
    Memory,
    /// The card's speed at this output size.
    Speed,
    /// The processor: fewer people, cars and objects to prepare.
    Processor,
    /// Time from the input to the picture.
    Latency,
    /// A cache is given back before Windows moves memory; nothing seen changes.
    Cache,
}

impl Why {
    pub fn key(self) -> &'static str {
        match self {
            Why::Memory => "adapt.why.memory",
            Why::Speed => "adapt.why.speed",
            Why::Processor => "adapt.why.processor",
            Why::Latency => "adapt.why.latency",
            Why::Cache => "adapt.why.cache",
        }
    }
}

/// One value recommended for one row of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Advice {
    pub key: &'static str,
    pub value: &'static str,
    pub why: Why,
}

/// Something worth saying beside the list ([`Note::key`] is its text key).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// The output has more lines than the class is comfortable at.
    HighOutput,
    /// Other programs hold so much of the card that a lower class is used.
    BudgetTaken,
    /// Windows reported no budget: the card's own memory was used.
    NoBudget,
    OnBattery,
    /// The card's name says nothing of its speed: its memory was used.
    UnknownCard,
}

impl Note {
    pub fn key(self) -> &'static str {
        match self {
            Note::HighOutput => "adapt.note.high_output",
            Note::BudgetTaken => "adapt.note.budget_taken",
            Note::NoBudget => "adapt.note.no_budget",
            Note::OnBattery => "adapt.note.on_battery",
            Note::UnknownCard => "adapt.note.unknown_card",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub tier: Tier,
    pub advice: Vec<Advice>,
    pub notes: Vec<Note>,
}

/// The upscaler's modes from the fastest, with the part of each side that is
/// drawn.
pub const MODES: [(&str, f32); 5] =
    [("performance", 0.5), ("balanced", 0.58), ("quality", 2.0 / 3.0), ("ultra quality", 0.77), ("native", 1.0)];
/// No recommendation draws fewer lines than this: past it the picture falls
/// apart sooner than the rate grows.
pub const LEAST_LINES: f32 = 540.0;

/// What is recommended for `pc` and `preference`.
pub fn plan(pc: &Machine, preference: Preference) -> Plan {
    let tier = Tier::effective(pc.vram_mb, pc.budget_mb);
    let mut notes = Vec::new();
    if tier < Tier::of(pc.vram_mb) {
        notes.push(Note::BudgetTaken);
    }
    if pc.budget_mb == 0 {
        notes.push(Note::NoBudget);
    }
    let lines = if pc.height == 0 { tier.lines() } else { pc.height };
    if lines > tier.lines() {
        notes.push(Note::HighOutput);
    }
    let fast = speed(&pc.gpu, pc.laptop).unwrap_or_else(|| {
        notes.push(Note::UnknownCard);
        // By its memory: 4 GB the slowest, 24 the fastest.
        [0, 1, 2, 3, 3, 4, 5, 6, 6][tier as usize]
    });
    if pc.on_battery {
        notes.push(Note::OnBattery);
    }
    // The pixels of the output against 1080p's, in steps of the card's speed.
    let load = match lines {
        0..=900 => -1,
        901..=1200 => 0,
        1201..=1600 => 1,
        _ => 2,
    };
    let wide = i32::from(pc.height > 0 && pc.width * 9 > pc.height * 20);
    let q = (i32::from(fast) - load - wide - i32::from(pc.on_battery) + preference.step()).clamp(0, 8);

    let mut advice = Vec::new();
    let mut say = |key, value, why| advice.push(Advice { key, value, why });

    say("upscaler", "dlss", Why::Speed);
    let wished = [0, 0, 1, 2, 2, 3, 4, 4, 4][q as usize];
    let mode = MODES[wished..].iter().find(|m| m.1 * lines as f32 >= LEAST_LINES).unwrap_or(&MODES[4]);
    say("upscaler_mode", mode.0, Why::Speed);

    let full_textures = match tier {
        Tier::Essential | Tier::Performance => false,
        // 8 GB fills at 1080p with everything on: whole only for who asks for quality.
        Tier::Balanced => preference.step() > 0 && lines <= 1080,
        _ => true,
    };
    say("texture_detail", if tier == Tier::Essential { "2 levels down" } else if full_textures { "full" } else { "1 level down" }, Why::Memory);

    // Ray tracing: the card's speed and the room for its structures.
    let room = match tier {
        Tier::Essential | Tier::Performance | Tier::Balanced => 0,
        Tier::BalancedPlus | Tier::Quality => 1,
        _ => 2,
    };
    let quick = match q {
        0..=3 => 0,
        4..=5 => 1,
        _ => 2,
    };
    say("ray_tracing", ["off", "lite", "full"][room.min(quick)], if room < quick { Why::Memory } else { Why::Speed });

    say("draw_scale", ["40%", "50%", "60%", "80%", "100%", "100%", "100%", "125%", "125%"][q as usize], Why::Processor);
    say("fps_mode", if q <= 2 { "on" } else { "off" }, Why::Processor);
    if preference == Preference::Competitive {
        say("frame_generation", "off", Why::Latency);
        say("motion_blur", "off", Why::Latency);
        say("reflex", "boost", Why::Latency);
    } else {
        say("reflex", "on", Why::Latency);
        if tier <= Tier::Performance {
            say("frame_generation", "off", Why::Memory);
        }
    }
    if tier <= Tier::BalancedPlus {
        say("vram_zones", "standard", Why::Cache);
    }
    Plan { tier, advice, notes }
}

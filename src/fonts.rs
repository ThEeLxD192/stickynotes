//! Fonts: system fonts found with fontconfig.

use egui::FontData;
use egui::FontDefinitions;
use egui::FontFamily;
use egui::FontTweak;
use egui::epaint::text::HintingTarget;
use egui::epaint::text::SmoothHinting;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

pub const BOLD: &str = "bold";
/// Bold code (`**`code`**`).
pub const MONO_BOLD: &str = "mono-bold";

/// Path of the font fontconfig picks for `pattern`.
fn find_font(pattern: &str) -> Option<PathBuf> {
    let out = Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()?;
    let path = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
    path.is_file().then_some(path)
}

fn load(pattern: &str) -> Option<Vec<u8>> {
    let path = find_font(pattern)?;
    match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            log::warn!("could not read font {}: {e}", path.display());
            None
        }
    }
}

fn smooth(light: bool, symmetric_rendering: bool, preserve_linear_metrics: bool) -> HintingTarget {
    HintingTarget::Smooth(SmoothHinting {
        light,
        symmetric_rendering,
        preserve_linear_metrics,
    })
}

/// How every UI font is rendered ("Sharp", the option the user picked on a 1080p,
/// scale-1 monitor): stems snap to whole pixels both ways.
pub fn crisp() -> FontTweak {
    FontTweak {
        hinting_target: smooth(false, false, false),
        ..FontTweak::default()
    }
}

/// Noto Sans for text, JetBrains Mono for code, egui's built-in fonts as
/// fallback (they carry the icon and emoji glyphs). Found once: every
/// surface (the panel, each desktop note) has its own egui context.
pub fn definitions() -> FontDefinitions {
    static DEFINITIONS: std::sync::OnceLock<FontDefinitions> = std::sync::OnceLock::new();
    DEFINITIONS.get_or_init(build).clone()
}

fn build() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let fallback_proportional = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let add_first = |defs: &mut FontDefinitions, family: FontFamily, name: &str, data: FontData| {
        defs.font_data.insert(name.to_owned(), Arc::new(data));
        defs.families
            .entry(family)
            .or_default()
            .insert(0, name.to_owned());
    };

    if let Some(bytes) = load("Noto Sans:style=Regular") {
        add_first(&mut defs, FontFamily::Proportional, "noto-sans", FontData::from_owned(bytes).tweak(crisp()));
    }
    if let Some(bytes) = load("Noto Sans:style=Bold") {
        defs.font_data
            .insert("noto-sans-bold".to_owned(), Arc::new(FontData::from_owned(bytes).tweak(crisp())));
        let mut family = vec!["noto-sans-bold".to_owned()];
        family.extend(fallback_proportional.iter().cloned());
        defs.families.insert(FontFamily::Name(BOLD.into()), family);
    } else {
        defs.families
            .insert(FontFamily::Name(BOLD.into()), defs.families[&FontFamily::Proportional].clone());
    }
    if let Some(bytes) = load("JetBrains Mono:style=Regular") {
        add_first(&mut defs, FontFamily::Monospace, "jetbrains-mono", FontData::from_owned(bytes).tweak(crisp()));
    }
    let mut mono_bold = defs.families[&FontFamily::Monospace].clone();
    if let Some(bytes) = load("JetBrains Mono:style=Bold") {
        defs.font_data
            .insert("jetbrains-mono-bold".to_owned(), Arc::new(FontData::from_owned(bytes).tweak(crisp())));
        mono_bold.insert(0, "jetbrains-mono-bold".to_owned());
    }
    defs.families.insert(FontFamily::Name(MONO_BOLD.into()), mono_bold);

    defs
}

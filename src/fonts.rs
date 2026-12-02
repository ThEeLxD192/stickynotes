//! Fonts: system fonts found with fontconfig, plus the "font lab" variants
//! that render the same font with different hinting settings side by side.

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

/// One way of rendering the body font, shown in the font lab.
pub struct LabVariant {
    pub family: &'static str,
    pub label: &'static str,
    pub detail: &'static str,
    pub tweak: FontTweak,
}

fn smooth(light: bool, symmetric_rendering: bool, preserve_linear_metrics: bool) -> HintingTarget {
    HintingTarget::Smooth(SmoothHinting {
        light,
        symmetric_rendering,
        preserve_linear_metrics,
    })
}

/// How every UI font is rendered: lab variant D ("Nítido"), chosen by the
/// user on a 1080p, scale-1 monitor. Stems snap to whole pixels both ways.
pub fn crisp() -> FontTweak {
    FontTweak {
        hinting_target: smooth(false, false, false),
        ..FontTweak::default()
    }
}

pub fn lab_variants() -> Vec<LabVariant> {
    vec![
        LabVariant {
            family: "lab-a",
            label: "A · egui por defecto",
            detail: "hinting suave, sin ajuste horizontal",
            tweak: FontTweak::default(),
        },
        LabVariant {
            family: "lab-b",
            label: "B · Sin hinting",
            detail: "el contorno tal cual lo diseñó la fuente",
            tweak: FontTweak {
                hinting: Some(false),
                ..FontTweak::default()
            },
        },
        LabVariant {
            family: "lab-c",
            label: "C · Hinting ligero",
            detail: "solo ajusta en vertical (\"light\" de FreeType)",
            tweak: FontTweak {
                hinting_target: smooth(true, true, true),
                ..FontTweak::default()
            },
        },
        LabVariant {
            family: "lab-d",
            label: "D · Nítido (el de la app)",
            detail: "ajuste horizontal y vertical a píxeles",
            tweak: crisp(),
        },
        LabVariant {
            family: "lab-e",
            label: "E · Nítido, sin subpixel",
            detail: "como D, y cada letra empieza en un píxel entero",
            tweak: FontTweak {
                hinting_target: smooth(false, false, false),
                subpixel_binning: Some(false),
                ..FontTweak::default()
            },
        },
    ]
}

/// Noto Sans for text, JetBrains Mono for code, egui's built-in fonts as
/// fallback (they carry the icon and emoji glyphs).
pub fn definitions() -> FontDefinitions {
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

    let regular = load("Noto Sans:style=Regular");
    if let Some(bytes) = regular.clone() {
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

    // Every lab family must exist even without Noto Sans: egui panics on an
    // unknown family.
    for variant in lab_variants() {
        let mut family = Vec::new();
        if let Some(bytes) = &regular {
            let name = format!("noto-sans-{}", variant.family);
            defs.font_data.insert(
                name.clone(),
                Arc::new(FontData::from_owned(bytes.clone()).tweak(variant.tweak)),
            );
            family.push(name);
        }
        family.extend(fallback_proportional.iter().cloned());
        defs.families.insert(FontFamily::Name(variant.family.into()), family);
    }

    defs
}

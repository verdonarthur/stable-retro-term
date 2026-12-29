//! The bundled presets. A new preset is a TOML file in `assets/presets` and one entry here.

use super::{ConfigError, Layer};

pub const DEFAULT_PRESET: &str = "static-crt";
pub const PRESETS: [(&str, &str); 23] = [
    (
        "static-crt",
        include_str!("../../../../assets/presets/static-crt.toml"),
    ),
    (
        "plain",
        include_str!("../../../../assets/presets/plain.toml"),
    ),
    (
        "animated-crt",
        include_str!("../../../../assets/presets/animated-crt.toml"),
    ),
    (
        "default-amber",
        include_str!("../../../../assets/presets/default-amber.toml"),
    ),
    (
        "monochrome-green",
        include_str!("../../../../assets/presets/monochrome-green.toml"),
    ),
    (
        "deep-blue",
        include_str!("../../../../assets/presets/deep-blue.toml"),
    ),
    (
        "commodore-64",
        include_str!("../../../../assets/presets/commodore-64.toml"),
    ),
    (
        "commodore-pet",
        include_str!("../../../../assets/presets/commodore-pet.toml"),
    ),
    (
        "apple-ii",
        include_str!("../../../../assets/presets/apple-ii.toml"),
    ),
    (
        "atari-400",
        include_str!("../../../../assets/presets/atari-400.toml"),
    ),
    (
        "ibm-vga-8x16",
        include_str!("../../../../assets/presets/ibm-vga-8x16.toml"),
    ),
    (
        "ibm-3278-reborn",
        include_str!("../../../../assets/presets/ibm-3278-reborn.toml"),
    ),
    (
        "neon-cyan",
        include_str!("../../../../assets/presets/neon-cyan.toml"),
    ),
    (
        "ghost-terminal",
        include_str!("../../../../assets/presets/ghost-terminal.toml"),
    ),
    (
        "plasma",
        include_str!("../../../../assets/presets/plasma.toml"),
    ),
    (
        "boring",
        include_str!("../../../../assets/presets/boring.toml"),
    ),
    (
        "space-tug",
        include_str!("../../../../assets/presets/space-tug.toml"),
    ),
    (
        "digital-rain",
        include_str!("../../../../assets/presets/digital-rain.toml"),
    ),
    (
        "light-grid",
        include_str!("../../../../assets/presets/light-grid.toml"),
    ),
    (
        "war-room",
        include_str!("../../../../assets/presets/war-room.toml"),
    ),
    (
        "night-city",
        include_str!("../../../../assets/presets/night-city.toml"),
    ),
    (
        "cursed-tape",
        include_str!("../../../../assets/presets/cursed-tape.toml"),
    ),
    (
        "e-ink",
        include_str!("../../../../assets/presets/e-ink.toml"),
    ),
];

// The first entry is the legacy defaults name. Only presets with appearance values are selectable.
pub(crate) const SELECTABLE_PRESETS: &[(&str, &str)] = PRESETS.split_at(1).1;

pub(super) fn preset(name: &str) -> Result<Layer, ConfigError> {
    let (_, text) = PRESETS
        .iter()
        .find(|(known, _)| *known == name)
        .ok_or_else(|| ConfigError::UnknownPreset {
            name: name.into(),
            known: PRESETS.iter().map(|(known, _)| *known).collect(),
        })?;
    Layer::parse(text)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    #[test]
    fn presets_match_the_preset_files() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/presets");
        let mut files: Vec<(String, String)> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "toml")
            })
            .map(|path| {
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                (name, fs::read_to_string(path).unwrap())
            })
            .collect();
        files.sort();
        let mut presets: Vec<(String, String)> = PRESETS
            .iter()
            .map(|&(name, text)| (name.to_owned(), text.to_owned()))
            .collect();
        presets.sort();
        assert_eq!(presets, files);
        assert_eq!(
            PRESETS[0].0, DEFAULT_PRESET,
            "SELECTABLE_PRESETS skips the first entry"
        );
    }
}

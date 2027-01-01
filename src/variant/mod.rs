//! Variant folders: `variants/<id>/variant.json` plus, optionally, the blank
//! map `map.svg` and drawing sizes in `render.json`.

use std::path::Path;

use dorkplomacy_render::load_variant;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct VariantInfo {
    /// The folder name.
    pub id: String,
    pub name: String,
    pub powers: Vec<PowerInfo>,
    pub provinces: usize,
    pub supply_centers: usize,
    pub victory_centers: usize,
    /// Whether the folder has a map picture (otherwise a schematic is drawn).
    pub has_map: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct PowerInfo {
    pub key: String,
    pub name: String,
    pub color: Option<String>,
}

/// A variant id is a folder name; keep it to safe characters.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub fn info(variants: &Path, id: &str) -> Result<VariantInfo, String> {
    if !valid_id(id) {
        return Err(format!("no variant {id}"));
    }
    let dir = variants.join(id);
    let map = load_variant(&dir)?;
    Ok(VariantInfo {
        id: id.to_string(),
        name: map.name().to_string(),
        powers: map
            .playable_powers()
            .map(|p| {
                let info = map.power(p);
                PowerInfo {
                    key: info.key.clone(),
                    name: info.name.clone(),
                    color: info.color.clone(),
                }
            })
            .collect(),
        provinces: map.province_ids().count(),
        supply_centers: map.supply_centers().count(),
        victory_centers: map.victory_centers(),
        has_map: dorkplomacy_render::find_map_svg(&dir).is_some(),
    })
}

/// Every variant folder that loads; the ones that don't are reported on
/// stderr so whoever runs the server can fix them.
pub fn list(variants: &Path) -> Vec<VariantInfo> {
    let Ok(entries) = std::fs::read_dir(variants) else {
        return Vec::new();
    };
    let mut all: Vec<VariantInfo> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().join(dorkplomacy_render::VARIANT_JSON).exists())
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            info(variants, &id)
                .inspect_err(|err| eprintln!("variant {id}: {err}"))
                .ok()
        })
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

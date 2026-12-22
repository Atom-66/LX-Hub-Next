use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;

use lxhub_core::DeviceCategory;
use lxhub_devices::{DeviceDescriptor, Visual};
use serde::{Deserialize, Serialize};
use toml_edit::ImDocument;

const DEVICES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../devices");
type Error = Box<dyn std::error::Error>;

#[derive(Serialize)]
pub struct Model {
    id: String,
    name: String,
    file_path: String,
    visual: Visual,
}

fn models(dir: &Path) -> Result<Vec<Model>, Error> {
    let mut result = Vec::new();
    let mut ids = HashSet::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || path.extension().and_then(|s| s.to_str()) != Some("toml")
        {
            continue;
        }
        let descriptor: DeviceDescriptor = toml::from_str(&fs::read_to_string(&path)?)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if descriptor.category != DeviceCategory::Mouse {
            continue;
        }
        if !ids.insert(descriptor.id.clone()) {
            return Err(format!("Duplicate model id {}", descriptor.id).into());
        }
        result.push(Model {
            id: descriptor.id,
            name: descriptor.name,
            file_path: format!(
                "devices/{}",
                entry
                    .file_name()
                    .to_str()
                    .ok_or("Invalid descriptor filename")?
            ),
            visual: descriptor.visual.unwrap_or_default(),
        });
    }
    result.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(result)
}

#[tauri::command]
pub fn list_calibration_models() -> Result<Vec<Model>, String> {
    models(Path::new(DEVICES)).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
pub struct Position {
    button: u8,
    x: f64,
    y: f64,
    badge: [f64; 2],
}

fn update(source: &str, spots: &[Position]) -> Result<String, Error> {
    let doc = ImDocument::parse(source)?;
    let tables = doc
        .get("visual")
        .and_then(|v| v.get("spots"))
        .and_then(|s| s.as_array_of_tables())
        .ok_or("Missing visual.spots")?;
    let mut positions: HashMap<_, _> = spots.iter().map(|s| (s.button, s)).collect();
    if tables.len() != spots.len() || positions.len() != spots.len() {
        return Err("Spot list must match descriptor buttons".into());
    }
    let mut edits = Vec::new();
    for table in tables {
        let button = table
            .get("button")
            .and_then(|v| v.as_integer())
            .and_then(|v| u8::try_from(v).ok());
        let s = button
            .and_then(|id| positions.remove(&id))
            .ok_or("Unknown or duplicate button")?;
        if ![s.x, s.y, s.badge[1]]
            .iter()
            .all(|v| (0.0..=100.0).contains(v))
            || !s.badge[0].is_finite()
        {
            return Err("Invalid spot coordinates".into());
        }
        for (key, value) in [("x", s.x), ("y", s.y)] {
            let span = table
                .get(key)
                .and_then(|v| v.span())
                .ok_or("Missing coordinate")?;
            edits.push((span, format!("{value:.1}")));
        }
        if let Some(badge) = table.get("badge") {
            let pair = badge
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or("Invalid badge")?;
            for (value, coord) in pair.iter().zip(s.badge) {
                edits.push((
                    value.span().ok_or("Invalid badge coordinate")?,
                    format!("{coord:.1}"),
                ));
            }
        } else {
            let at = table
                .key("x")
                .and_then(|k| k.span())
                .ok_or("Missing x")?
                .start;
            let newline = if source.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            edits.push((
                at..at,
                format!("badge = [{:.1}, {:.1}]{newline}", s.badge[0], s.badge[1]),
            ));
        }
    }
    edits.sort_by_key(|(span, _)| span.start);
    let mut output = source.to_string();
    for (span, value) in edits.into_iter().rev() {
        output.replace_range(span, &value);
    }
    Ok(output)
}

fn save(dir: &Path, id: &str, spots: &[Position]) -> Result<String, Error> {
    let model = models(dir)?
        .into_iter()
        .find(|m| m.id == id)
        .ok_or("Unknown calibration model")?;
    let path = dir.join(
        Path::new(&model.file_path)
            .file_name()
            .ok_or("Invalid descriptor filename")?,
    );
    let output = update(&fs::read_to_string(&path)?, spots)?;
    let temp = path.with_extension(format!("toml.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.set_permissions(fs::metadata(&path)?.permissions())?;
        file.write_all(output.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &path)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(temp);
        return Err(e.into());
    }
    Ok(format!("Saved to {}", model.file_path))
}

#[tauri::command]
pub fn save_calibration_spots(model_id: String, spots: Vec<Position>) -> Result<String, String> {
    save(Path::new(DEVICES), &model_id, &spots).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_and_save_target_only_numeric_fields_of_selected_mouse() {
        let dir = std::env::temp_dir().join(format!("lxhub-calibration-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let other = "id = \"g502x\"\nname = \"Logitech G502 X\"\nvendor_id = 0x046d\nusb_pids = [0xc099]\nbutton_count = 1\n\n[visual]\nstatus = \"needs_asset\"\nreason = \"fixture\"\n";
        let source = "id = \"mx-vertical\"\nname = \"Logitech MX Vertical\"\nvendor_id = 0x046d\nusb_pids = [0xc08a]\nbutton_count = 2\n\n[visual]\nstatus = \"partial\"\nphoto_url = \"/devices/mx-vertical/photo.webp\"\nphoto_width = 900\nphoto_height = 1200\ncredit = { source = \"Wikimedia Commons\", author = \"A\", license = \"CC-BY-SA-4.0\", source_url = \"https://example.org/x\" }\n\n[[visual.spots]]\nbutton = 1\nlabel = \"Left Click\"\nx = 47.0 # anchor\ny = 20.0\nside = \"left\"\nbadge = [47.0, # gutter\n 24.3]\n\n[[visual.spots]]\nbutton = 2\nlabel = \"Right Click\"\nx = 60.0\ny = 20.0\nside = \"right\"\nbadge = [60.0, 24.3]\n";
        fs::write(dir.join("g502x.toml"), other).unwrap();
        let path = dir.join("mx-vertical.toml");
        fs::write(&path, source).unwrap();
        let list = models(&dir).unwrap();
        assert_eq!(list.len(), 2);
        let model = list.iter().find(|m| m.id == "mx-vertical").unwrap();
        assert_eq!(model.visual.spots.len(), 2);
        let mut positions: Vec<_> = model
            .visual
            .spots
            .iter()
            .map(|s| Position {
                button: s.button,
                x: s.x.into(),
                y: s.y.into(),
                badge: s
                    .badge
                    .map(|b| [b[0].into(), b[1].into()])
                    .unwrap_or([s.x.into(), s.y.into()]),
            })
            .collect();
        positions[0].x = 31.26;
        positions[0].badge = [-7.13, 19.04];
        assert!(save(&dir, "../mx-vertical", &positions).is_err());
        assert!(save(&dir, &model.id, &positions[1..]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
        assert_eq!(
            save(&dir, &model.id, &positions).unwrap(),
            "Saved to devices/mx-vertical.toml"
        );
        let expected = source
            .replace("47.0 # anchor", "31.3 # anchor")
            .replace("[47.0, # gutter\n 24.3]", "[-7.1, # gutter\n 19.0]");
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
        assert_eq!(fs::read_to_string(dir.join("g502x.toml")).unwrap(), other);
        fs::remove_dir_all(dir).unwrap();
    }
}

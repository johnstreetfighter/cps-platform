//! Shader look catalogue discovery, saved-look serialization, and temporary
//! `#reference` resolution.
//!
//! No shader files or game-specific preset lists live in `cps-platform`. Each
//! game supplies its own `BuiltIn` slice and keeps its vendored shaders and
//! look presets in its own repository.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Reserved id for no CRT Look (sharp picture).
pub const LOOK_OFF: &str = "off";
/// Prefix marking a look saved under the player's drop-in `saved/` folder.
pub const SAVED_PREFIX: &str = "saved/";
/// Maximum characters allowed in a saved look name.
pub const NAME_MAX: usize = 20;
/// Allowed characters in a saved look name (ASCII uppercase, digits, and safe punctuation).
pub const ENTRY_CHARS: &str = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-()'!+,";

const SAVED: &str = "saved";
const EXTENSION: &str = ".slangp";
const DROP_IN_DEPTH: usize = 6;
const BUILT_IN_REF: &str = "builtin:";
const TEMP_PREFIX: &str = "cps-looks-";
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

static TEMP_LOADS: AtomicUsize = AtomicUsize::new(0);

/// An id and display name pair for menus and settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookName {
    pub id: String,
    pub name: String,
}

/// Request to save parameter overrides under a name.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveLook {
    pub look: String,
    pub name: String,
    pub overrides: Vec<(String, f32)>,
}

/// A built-in look supplied by a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltIn {
    pub id: &'static str,
    pub name: &'static str,
    pub preset: &'static str,
}

pub fn is_saved(id: &str) -> bool {
    id.starts_with(SAVED_PREFIX)
}

fn tidy(text: &[char]) -> String {
    text.iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Validate a saved look name against length, characters, and Windows device names.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("GIVE IT A NAME")
    } else if name.chars().count() > NAME_MAX {
        Some("THAT NAME IS TOO LONG")
    } else if name != tidy(&name.chars().collect::<Vec<_>>())
        || !name.chars().all(|c| ENTRY_CHARS.contains(c))
        || RESERVED.contains(&name)
    {
        Some("THAT NAME CAN'T BE USED")
    } else {
        None
    }
}

/// Default `shaders/` folder beside the running executable.
pub fn shaders_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("shaders")
}

/// Player drop-in folder under `app_dir`.
pub fn drop_in_dir(app_dir: &Path) -> PathBuf {
    app_dir.join("shaders")
}

/// Find every `.slangp` under `dir` (excluding top-level `saved/`), sorted
/// case-insensitively with `/` separators.
pub fn find_drop_ins(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, rel: &str, depth: usize, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < DROP_IN_DEPTH && !(rel.is_empty() && name.eq_ignore_ascii_case(SAVED)) {
                    walk(&entry.path(), &path, depth + 1, out);
                }
            } else if Path::new(&name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("slangp"))
            {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, "", 0, &mut out);
    out.sort_by_key(|p| p.to_lowercase());
    out
}

fn menu_name(text: &str) -> String {
    let drawn: String = text
        .to_uppercase()
        .chars()
        .map(|c| if c == '_' { ' ' } else { c })
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || " .-/()'!?+:,".contains(*c))
        .collect();
    let name = drawn.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        "DROP-IN".to_owned()
    } else {
        name
    }
}

/// Find saved `.slangp` files directly inside `drop_ins/saved/`.
pub fn find_saved(drop_ins: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(drop_ins.join(SAVED)) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|k| k.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.len() > EXTENSION.len() && n.to_ascii_lowercase().ends_with(EXTENSION))
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// Base preset referenced by a saved look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Base {
    BuiltIn(String),
    DropIn(String),
}

/// Parsed contents of a saved `.slangp` preset.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedLook {
    pub base: Base,
    pub values: Vec<(String, f32)>,
}

fn param_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Serialize a [`SavedLook`] as RetroArch-compatible `.slangp` text.
pub fn slangp_text(look: &SavedLook) -> String {
    let reference = match &look.base {
        Base::BuiltIn(id) => format!("{BUILT_IN_REF}{id}"),
        Base::DropIn(rel) => format!("../{rel}"),
    };
    let mut out = format!("#reference \"{reference}\"\n\n# A look saved from the tuning screen.\n");
    for (id, value) in look
        .values
        .iter()
        .filter(|(id, v)| param_id(id) && v.is_finite())
    {
        out.push_str(&format!("{id} = \"{value}\"\n"));
    }
    out
}

/// Parse a saved look from `.slangp` text.
pub fn parse_slangp(text: &str) -> Result<SavedLook, String> {
    let mut base = None;
    let mut values: Vec<(String, f32)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("#reference") {
            let reference = rest.trim().trim_matches('"');
            if base.is_none() {
                base = Some(match reference.strip_prefix(BUILT_IN_REF) {
                    Some(id) if !id.is_empty() => Base::BuiltIn(id.to_owned()),
                    Some(_) => return Err("the #reference names no built-in look".to_owned()),
                    None => match reference.strip_prefix("../") {
                        Some(rel)
                            if !rel.is_empty()
                                && !rel
                                    .split('/')
                                    .any(|part| part == ".." || part.contains(':')) =>
                        {
                            Base::DropIn(rel.to_owned())
                        }
                        _ => {
                            return Err(format!(
                                "the #reference \"{reference}\" is not a built-in look or a path beside the saved folder"
                            ))
                        }
                    },
                });
            }
        } else if let Some((key, value)) = line.split_once('=').filter(|_| !line.starts_with('#')) {
            let (key, value) = (key.trim(), value.trim().trim_matches('"'));
            let number: f32 = value
                .parse()
                .map_err(|_| format!("\"{value}\" is not a number for {key}"))?;
            if !param_id(key) || !number.is_finite() {
                return Err(format!("{key} is not a parameter this game can save"));
            }
            match values.iter_mut().find(|(id, _)| id == key) {
                Some(set) => set.1 = number,
                None => values.push((key.to_owned(), number)),
            }
        }
    }
    base.map(|base| SavedLook { base, values })
        .ok_or_else(|| "no #reference".to_owned())
}

/// Save `request` under `drop_ins/saved/` and return its `saved/<file>` id.
pub fn save_look(
    drop_ins: &Path,
    built_ins: &[BuiltIn],
    request: &SaveLook,
) -> Result<String, String> {
    if let Some(problem) = name_problem(&request.name) {
        return Err(format!("\"{}\": {}", request.name, problem.to_lowercase()));
    }
    let (base, mut values) = if let Some(built) = built_ins.iter().find(|b| b.id == request.look) {
        (Base::BuiltIn(built.id.to_owned()), Vec::new())
    } else if is_saved(&request.look) {
        let path = drop_ins.join(&request.look);
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let tuned = parse_slangp(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        (tuned.base, tuned.values)
    } else if request.look == LOOK_OFF {
        return Err("OFF has no parameters to save".to_owned());
    } else {
        (Base::DropIn(request.look.clone()), Vec::new())
    };
    for (id, value) in &request.overrides {
        match values.iter_mut().find(|(have, _)| have == id) {
            Some(set) => set.1 = *value,
            None => values.push((id.clone(), *value)),
        }
    }
    let dir = drop_ins.join(SAVED);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let wanted = format!("{}{EXTENSION}", request.name);
    let file = find_saved(drop_ins)
        .into_iter()
        .find(|f| f.to_lowercase() == wanted.to_lowercase())
        .unwrap_or(wanted);
    let (path, partial) = (dir.join(&file), dir.join(format!("{}.part", request.name)));
    std::fs::write(&partial, slangp_text(&SavedLook { base, values }))
        .map_err(|e| format!("{}: {e}", partial.display()))?;
    std::fs::rename(&partial, &path).map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        format!("{}: {e}", path.display())
    })?;
    Ok(format!("{SAVED_PREFIX}{file}"))
}

/// Resolve a `builtin:<id>` `#reference` into a temporary file pointing at
/// `root/<preset>`. Other presets are returned unchanged. Call [`release`]
/// after loading.
pub fn loadable(preset: &Path, root: &Path, built_ins: &[BuiltIn]) -> Result<PathBuf, String> {
    let Ok(text) = std::fs::read_to_string(preset) else {
        return Ok(preset.to_path_buf());
    };
    let Some(first) = text
        .lines()
        .find(|l| l.trim_start().starts_with("#reference"))
    else {
        return Ok(preset.to_path_buf());
    };
    let Some(id) = first
        .trim_start()
        .strip_prefix("#reference")
        .and_then(|r| r.trim().trim_matches('"').strip_prefix(BUILT_IN_REF))
    else {
        return Ok(preset.to_path_buf());
    };
    let built = built_ins
        .iter()
        .find(|b| b.id == id)
        .ok_or_else(|| format!("{}: no built-in look \"{id}\"", preset.display()))?;
    let target = root.join(built.preset).to_string_lossy().replace('\\', "/");
    let resolved = text.replacen(first, &format!("#reference \"{target}\""), 1);
    let load = TEMP_LOADS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{TEMP_PREFIX}{}-{load}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(preset.file_name().unwrap_or_default());
    std::fs::write(&path, resolved).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Delete a temporary folder created by [`loadable`]. Ignores any other path.
pub fn release(preset: &Path) {
    let Some(dir) = preset.parent() else {
        return;
    };
    let ours = dir.parent() == Some(std::env::temp_dir().as_path())
        && dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(TEMP_PREFIX));
    if ours {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Remove stale temporary folders created by [`loadable`] older than `age`.
pub fn sweep_temp(temp: &Path, age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            e.file_name().to_string_lossy().starts_with(TEMP_PREFIX)
                && e.file_type().is_ok_and(|k| k.is_dir())
        })
        .filter(|e| {
            e.metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|old| old >= age))
        })
        .filter(|e| std::fs::remove_dir_all(e.path()).is_ok())
        .count()
}

/// One entry in a [`Catalogue`]. `preset` is `None` for `OFF`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub preset: Option<PathBuf>,
}

/// Ordered catalogue of `OFF`, built-in looks, saved looks, and drop-ins.
#[derive(Clone, Debug)]
pub struct Catalogue {
    looks: Vec<Entry>,
    built_in_count: usize,
    saved: usize,
    default_look: String,
}

impl Catalogue {
    pub fn built_in(root: &Path, built_ins: &[BuiltIn], default_look: &str) -> Catalogue {
        let mut looks = vec![Entry {
            id: LOOK_OFF.to_owned(),
            name: "OFF".to_owned(),
            preset: None,
        }];
        looks.extend(built_ins.iter().map(|b| Entry {
            id: b.id.to_owned(),
            name: b.name.to_owned(),
            preset: Some(root.join(b.preset)),
        }));
        Catalogue {
            looks,
            built_in_count: built_ins.len(),
            saved: 0,
            default_look: default_look.to_owned(),
        }
    }

    pub fn discover(
        root: &Path,
        drop_ins: &Path,
        built_ins: &[BuiltIn],
        default_look: &str,
    ) -> Catalogue {
        let mut catalogue = Catalogue::built_in(root, built_ins, default_look);
        for file in find_saved(drop_ins) {
            let stem = &file[..file.len() - EXTENSION.len()];
            let mut name = menu_name(stem);
            if catalogue.looks.iter().any(|l| l.name == name) {
                name = menu_name(&format!("{SAVED}/{stem}"));
            }
            catalogue.looks.push(Entry {
                id: format!("{SAVED_PREFIX}{file}"),
                name,
                preset: Some(drop_ins.join(SAVED).join(&file)),
            });
            catalogue.saved += 1;
        }
        let found = find_drop_ins(drop_ins);
        let stem = |rel: &str| {
            menu_name(
                Path::new(rel)
                    .file_stem()
                    .map_or(rel.into(), |s| s.to_string_lossy())
                    .as_ref(),
            )
        };
        let names: Vec<String> = found.iter().map(|rel| stem(rel)).collect();
        for (rel, name) in found.iter().zip(&names) {
            let taken = names.iter().filter(|n| *n == name).count() > 1
                || catalogue.looks.iter().any(|l| &l.name == name);
            let mut name = if taken {
                menu_name(&rel[..rel.len() - EXTENSION.len()])
            } else {
                name.clone()
            };
            let plain = name.clone();
            for n in 1.. {
                if !catalogue.looks.iter().any(|l| l.name == name) {
                    break;
                }
                name = if n == 1 {
                    format!("{plain} (DROP-IN)")
                } else {
                    format!("{plain} (DROP-IN {n})")
                };
            }
            catalogue.looks.push(Entry {
                id: rel.clone(),
                name,
                preset: Some(drop_ins.join(rel)),
            });
        }
        catalogue
    }

    pub fn saved(&self) -> Vec<&str> {
        self.looks
            .iter()
            .skip(1 + self.built_in_count)
            .take(self.saved)
            .map(|l| l.id.as_str())
            .collect()
    }

    pub fn drop_ins(&self) -> Vec<&str> {
        self.looks
            .iter()
            .skip(1 + self.built_in_count + self.saved)
            .map(|l| l.id.as_str())
            .collect()
    }

    pub fn looks(&self) -> &[Entry] {
        &self.looks
    }

    pub fn names(&self) -> Vec<LookName> {
        self.looks
            .iter()
            .map(|l| LookName {
                id: l.id.clone(),
                name: l.name.clone(),
            })
            .collect()
    }

    pub fn find(&self, id: &str) -> Option<&Entry> {
        self.looks.iter().find(|l| l.id == id)
    }

    pub fn known_or_default(&self, id: &str) -> (String, Option<String>) {
        if self.find(id).is_some() {
            return (id.to_owned(), None);
        }
        let line = format!(
            "crt_look \"{id}\" is not a known look; using \"{}\"",
            self.default_look
        );
        (self.default_look.clone(), Some(line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_BUILT_INS: [BuiltIn; 2] = [
        BuiltIn {
            id: "alpha",
            name: "ALPHA",
            preset: "looks/alpha.slangp",
        },
        BuiltIn {
            id: "beta",
            name: "BETA",
            preset: "looks/beta.slangp",
        },
    ];

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cps-host-shaders-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(dir: &Path, rel: &str) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "shaders = 1\n").unwrap();
    }

    #[test]
    fn discovers_orders_saves_and_resolves_presets() {
        let root = scratch("root");
        let drop_ins = scratch("drop");
        for b in TEST_BUILT_INS {
            touch(&root, b.preset);
        }
        touch(&drop_ins, "zebra.slangp");
        touch(&drop_ins, "sub/alpha.slangp");
        let save = SaveLook {
            look: "alpha".to_owned(),
            name: "MY LOOK".to_owned(),
            overrides: vec![("gain".to_owned(), 1.5)],
        };
        let id = save_look(&drop_ins, &TEST_BUILT_INS, &save).unwrap();
        assert_eq!(id, "saved/MY LOOK.slangp");

        let cat = Catalogue::discover(&root, &drop_ins, &TEST_BUILT_INS, "alpha");
        assert_eq!(cat.saved(), ["saved/MY LOOK.slangp"]);
        assert_eq!(cat.drop_ins(), ["sub/alpha.slangp", "zebra.slangp"]);
        assert_eq!(cat.known_or_default("missing").0, "alpha");

        let resolved = loadable(&drop_ins.join(&id), &root, &TEST_BUILT_INS).unwrap();
        let text = std::fs::read_to_string(&resolved).unwrap();
        assert!(text.contains("looks/alpha.slangp"));
        release(&resolved);
        assert!(!resolved.exists());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&drop_ins);
    }

    #[test]
    fn rejects_invalid_names_and_bad_references() {
        let drop_ins = scratch("bad");
        assert!(save_look(
            &drop_ins,
            &TEST_BUILT_INS,
            &SaveLook {
                look: "alpha".into(),
                name: "CON".into(),
                overrides: vec![],
            },
        )
        .is_err());
        assert!(parse_slangp("#reference \"../../escape.slangp\"\n").is_err());
        assert!(parse_slangp("gain = \"1.0\"\n").is_err());
        let _ = std::fs::remove_dir_all(&drop_ins);
    }
}

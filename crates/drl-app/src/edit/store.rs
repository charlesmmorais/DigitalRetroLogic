//! A project as the editor sees it: the `.drl` sources (the logic, as for
//! every other tool) and, next to them in `Layout/`, how each chip is
//! drawn and the editor's settings.
//!
//! A layout remembers a hash of its chip's text. When the text changed
//! since (edited by hand, by an AI model through MCP, or imported), the
//! drawing is made again from the text, keeping the positions of the parts
//! whose names did not change.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::boxes::{ChipLibrary, TTL_GROUP, default_collections};
use super::model::{ChipCollection, ChipDescription, ProjectDescription, StarredItem};
use super::text::{from_def, to_drl};

/// Folder of the layouts inside a project.
pub const LAYOUT: &str = "Layout";
const SETTINGS: &str = "editor.json";

#[derive(Serialize, Deserialize)]
struct Layout {
    source_hash: u64,
    chip: ChipDescription,
}

/// FNV-1a over the text, ignoring line-ending differences.
pub fn hash(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes().filter(|&b| b != b'\r') {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A file name for a chip's layout.
fn layout_file(chip: &str) -> String {
    let stem: String = chip
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{}.json", stem.to_ascii_uppercase())
}

/// An open project.
pub struct Project {
    /// The sources and their chips.
    pub drl: drl_format::Project,
    /// The boxes the editor can place.
    pub library: ChipLibrary,
    /// Editor settings and the bottom bar.
    pub description: ProjectDescription,
}

impl Project {
    /// Projects in `dir`.
    pub fn list(dir: &Path) -> Vec<String> {
        drl_format::project::list(dir)
    }

    /// Creates project `name` in `dir`.
    ///
    /// # Errors
    /// A bad or taken name, or I/O.
    pub fn create(dir: &Path, name: &str) -> io::Result<Project> {
        let p = drl_format::project::create(dir, name)?;
        Ok(Project::load(&p)?.0)
    }

    /// Opens the project in `dir`; also returns its sources' errors.
    ///
    /// # Errors
    /// Not a project, or I/O.
    pub fn load(dir: &Path) -> io::Result<(Project, Vec<String>)> {
        let drl = drl_format::Project::open(dir)?;
        let problems: Vec<String> = drl.errors().iter().map(|(f, e)| format!("{f}:{e}")).collect();
        let description = fs::read_to_string(dir.join(LAYOUT).join(SETTINGS))
            .ok()
            .and_then(|t| serde_json::from_str::<ProjectDescription>(&t).ok())
            .unwrap_or_else(|| {
                let mut d = ProjectDescription::default();
                d.chip_collections = default_collections()
                    .into_iter()
                    .map(|(n, v)| ChipCollection {
                        name: n.to_string(),
                        chips: v,
                        is_toggled_open: false,
                    })
                    .collect();
                d.starred_list = d
                    .chip_collections
                    .iter()
                    .map(|c| StarredItem {
                        name: c.name.clone(),
                        is_collection: true,
                    })
                    .collect();
                d
            });
        let library = ChipLibrary::new(&drl);
        let mut p = Project {
            drl,
            library,
            description,
        };
        p.ensure_bar();
        Ok((p, problems))
    }

    /// The project folder.
    pub fn dir(&self) -> &Path {
        &self.drl.dir
    }

    /// Project name.
    pub fn name(&self) -> String {
        self.drl.name()
    }

    fn layout_dir(&self) -> PathBuf {
        self.dir().join(LAYOUT)
    }

    /// Makes every box of the bottom bar available.
    fn ensure_bar(&mut self) {
        let keys: Vec<String> = self
            .description
            .chip_collections
            .iter()
            .flat_map(|c| c.chips.clone())
            .chain(
                self.description
                    .starred_list
                    .iter()
                    .filter(|s| !s.is_collection)
                    .map(|s| s.name.clone()),
            )
            .collect();
        for k in keys {
            self.library.ensure(&k);
        }
        // The 74LS chips have a group of their own, kept up to date.
        let ttl = self.library.system_names();
        match self
            .description
            .chip_collections
            .iter_mut()
            .find(|c| c.name == TTL_GROUP)
        {
            Some(c) => c.chips = ttl,
            None if !ttl.is_empty() => {
                self.description.chip_collections.push(ChipCollection {
                    name: TTL_GROUP.to_string(),
                    chips: ttl,
                    is_toggled_open: false,
                });
                if !self
                    .description
                    .starred_list
                    .iter()
                    .any(|s| s.is_collection && s.name == TTL_GROUP)
                {
                    self.description.starred_list.push(StarredItem {
                        name: TTL_GROUP.to_string(),
                        is_collection: true,
                    });
                }
            }
            None => {}
        }
        // Project chips not in any group go to the group of the project.
        let mine = self.name().to_ascii_uppercase();
        let names = self.library.custom_names();
        let grouped: Vec<String> = self
            .description
            .chip_collections
            .iter()
            .flat_map(|c| c.chips.iter().map(|k| k.to_ascii_uppercase()))
            .collect();
        let missing: Vec<String> = names.into_iter().filter(|n| !grouped.contains(n)).collect();
        if !missing.is_empty() {
            match self.description.chip_collections.iter_mut().find(|c| c.name == mine) {
                Some(c) => c.chips.extend(missing),
                None => {
                    self.description.chip_collections.push(ChipCollection {
                        name: mine.clone(),
                        chips: missing,
                        is_toggled_open: false,
                    });
                    self.description.starred_list.push(StarredItem {
                        name: mine,
                        is_collection: true,
                    });
                }
            }
        }
        // Chips that are gone leave their groups.
        let lib = &self.library;
        for c in &mut self.description.chip_collections {
            c.chips.retain(|k| lib.key(k).is_some());
        }
    }

    /// Reads the sources again (after they changed on disk).
    ///
    /// # Errors
    /// I/O.
    pub fn reload(&mut self) -> io::Result<Vec<String>> {
        let drl = drl_format::Project::open(self.dir())?;
        let problems = drl.errors().iter().map(|(f, e)| format!("{f}:{e}")).collect();
        self.library.refresh(&drl);
        self.drl = drl;
        self.ensure_bar();
        Ok(problems)
    }

    /// Saves the editor settings and the bottom bar.
    ///
    /// # Errors
    /// I/O.
    pub fn save_description(&self) -> io::Result<()> {
        fs::create_dir_all(self.layout_dir())?;
        let text = serde_json::to_string_pretty(&self.description).map_err(io::Error::other)?;
        fs::write(self.layout_dir().join(SETTINGS), text)
    }

    /// Saves a drawn chip: its `.drl` text where the chip lives, and its
    /// layout. Returns the source file's name.
    ///
    /// # Errors
    /// The text does not compile with the project, or I/O.
    pub fn save_chip(&mut self, chip: &ChipDescription) -> Result<String, String> {
        let name = chip.name.to_ascii_uppercase();
        let src = to_drl(chip, &self.library, &name);
        let file = self.drl.replace_chip(&name, &src)?;
        self.library.refresh(&self.drl);
        self.ensure_bar();
        let text = self.drl.chip_source(&name).unwrap_or(src);
        let layout = Layout {
            source_hash: hash(&text),
            chip: chip.clone(),
        };
        fs::create_dir_all(self.layout_dir()).map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(&layout).map_err(|e| e.to_string())?;
        fs::write(self.layout_dir().join(layout_file(&name)), json).map_err(|e| e.to_string())?;
        let _ = self.save_description();
        Ok(file)
    }

    /// The drawing of chip `name`: its saved layout if its text has not
    /// changed since, else one made from the text.
    ///
    /// # Errors
    /// Unknown chip, or one too big to draw.
    pub fn open_chip(&mut self, name: &str) -> Result<ChipDescription, String> {
        let up = name.to_ascii_uppercase();
        let def = self
            .drl
            .library
            .get(&up)
            .cloned()
            .ok_or_else(|| format!("no chip named {name}"))?;
        let saved: Option<Layout> = fs::read_to_string(self.layout_dir().join(layout_file(&up)))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let text = self.drl.chip_source(&up).unwrap_or_default();
        if let Some(l) = &saved
            && l.source_hash == hash(&text)
        {
            let mut c = l.chip.clone();
            for s in &c.sub_chips {
                self.library.ensure(&s.name);
            }
            c.name = up;
            return Ok(c);
        }
        let mut c = from_def(&def, &mut self.library, saved.as_ref().map(|l| &l.chip))?;
        c.name = up;
        Ok(c)
    }

    /// Removes a chip from its source (and its layout).
    ///
    /// # Errors
    /// Other chips use it, or I/O.
    pub fn delete_chip(&mut self, name: &str) -> Result<(), String> {
        self.drl.delete_chip(name)?;
        let _ = fs::remove_file(self.layout_dir().join(layout_file(name)));
        self.library.refresh(&self.drl);
        for c in &mut self.description.chip_collections {
            c.chips.retain(|k| !k.eq_ignore_ascii_case(name));
        }
        self.description
            .starred_list
            .retain(|s| s.is_collection || !s.name.eq_ignore_ascii_case(name));
        let _ = self.save_description();
        Ok(())
    }
}

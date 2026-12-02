//! Projects: a folder with a `drl-project.json` marker and the circuit
//! sources in `Circuits/` (`.drl`, or `.dbl` imported from DBL). The library
//! is whatever those sources compile to, so the sources are the only truth,
//! on top of the system chips every project can place: the 74LS logic
//! chips of `library/ttl74.drl`.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use drl_core::Library;

use crate::compile::{ChipSpan, Dialect, Unit, compile_units};
use crate::parse::{FormatError, MAX_SOURCE_BYTES};

/// Marker file of a project folder.
pub const PROJECT_FILE: &str = "drl-project.json";
/// Folder of circuit sources inside a project.
pub const CIRCUITS: &str = "Circuits";
/// Most circuit files a project loads.
pub const MAX_FILES: usize = 4096;
/// The 74LS logic chips (`SN74LS00`...), part of every project's library.
pub const TTL74: &str = include_str!("../../../library/ttl74.drl");

/// The system chips: [`TTL74`] compiled (once).
pub fn system_library() -> &'static Library {
    static LIB: OnceLock<Library> = OnceLock::new();
    LIB.get_or_init(|| {
        let mut lib = Library::new();
        for c in crate::compile::compile(TTL74, &Library::new(), Dialect::Drl).unwrap_or_default() {
            lib.insert(c);
        }
        lib
    })
}

/// The folder holding projects: `DRL_PROJECTS_DIR`, else
/// `Documents/DigitalRetroLogic/Projects` (Windows) or
/// `~/.local/share/DigitalRetroLogic/Projects`.
pub fn default_projects_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DRL_PROJECTS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(home)
                .join("Documents")
                .join("DigitalRetroLogic")
                .join("Projects");
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("DigitalRetroLogic")
            .join("Projects");
    }
    PathBuf::from("DigitalRetroLogic").join("Projects")
}

/// True if `name` is a usable project or file name (no paths).
pub fn is_plain_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.len() <= 64
        && n != "."
        && n != ".."
        && !n.starts_with('.')
        && !n.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !n.chars().any(char::is_control)
}

/// Names of the projects in `dir`, sorted.
pub fn list(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(PROJECT_FILE).is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    v.sort();
    v
}

/// Creates an empty project `name` in `dir`.
///
/// # Errors
/// `AlreadyExists` if it exists, `InvalidInput` for a bad name, or the I/O error.
pub fn create(dir: &Path, name: &str) -> io::Result<PathBuf> {
    if !is_plain_name(name) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a plain name"));
    }
    let p = dir.join(name.trim());
    if p.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "project exists"));
    }
    fs::create_dir_all(p.join(CIRCUITS))?;
    let escaped: String = name
        .trim()
        .chars()
        .flat_map(|c| match c {
            '"' | '\\' => vec!['\\', c],
            c => vec![c],
        })
        .collect();
    fs::write(
        p.join(PROJECT_FILE),
        format!("{{\n  \"name\": \"{escaped}\",\n  \"format\": \"drl\",\n  \"version\": 1\n}}\n"),
    )?;
    Ok(p)
}

/// A circuit file of a project.
#[derive(Clone, Debug)]
pub struct SourceFile {
    /// File name inside `Circuits/`.
    pub name: String,
    /// Its language.
    pub dialect: Dialect,
    /// Its text.
    pub text: String,
    /// Its chips.
    pub spans: Vec<ChipSpan>,
    /// Its errors.
    pub errors: Vec<FormatError>,
}

/// An open project.
#[derive(Clone, Debug)]
pub struct Project {
    /// Its folder.
    pub dir: PathBuf,
    /// Chips that compiled, with the system chips ([`system_library`])
    /// the sources do not define.
    pub library: Library,
    /// Circuit files, by name.
    pub files: Vec<SourceFile>,
    dialect_of: HashMap<String, Dialect>,
}

impl Project {
    /// Opens the project in `dir` and compiles its sources.
    ///
    /// # Errors
    /// If `dir` is not a project, or cannot be read.
    pub fn open(dir: &Path) -> io::Result<Project> {
        if !dir.join(PROJECT_FILE).is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "not a DigitalRetroLogic project",
            ));
        }
        let mut files = Vec::new();
        let mut entries: Vec<PathBuf> = fs::read_dir(dir.join(CIRCUITS))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        entries.sort();
        for path in entries.into_iter().take(MAX_FILES) {
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
                continue;
            };
            let Some(dialect) = Dialect::of_file(&name) else {
                continue;
            };
            if fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > MAX_SOURCE_BYTES as u64 {
                continue;
            }
            let text = fs::read_to_string(&path)?;
            files.push(SourceFile {
                name,
                dialect,
                text,
                spans: Vec::new(),
                errors: Vec::new(),
            });
        }
        let mut p = Project {
            dir: dir.to_path_buf(),
            library: Library::new(),
            files,
            dialect_of: HashMap::new(),
        };
        p.recompile();
        Ok(p)
    }

    /// Project name (its folder name).
    pub fn name(&self) -> String {
        self.dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string()
    }

    fn recompile(&mut self) {
        let units: Vec<Unit<'_>> = self
            .files
            .iter()
            .map(|f| Unit {
                dialect: f.dialect,
                text: &f.text,
            })
            .collect();
        let results = compile_units(&units, system_library());
        self.library = system_library().clone();
        self.dialect_of.clear();
        for (f, r) in self.files.iter_mut().zip(results) {
            f.spans = r.spans;
            f.errors = r.errors;
            for c in r.chips {
                self.dialect_of.insert(c.name.to_ascii_uppercase(), f.dialect);
                self.library.insert(c);
            }
        }
    }

    /// True if `chip` is a system chip (not one of the sources).
    pub fn is_system(&self, chip: &str) -> bool {
        self.find(chip).is_none() && system_library().get(chip).is_some()
    }

    /// The chips of the sources (the library without the system chips).
    pub fn own_chips(&self) -> impl Iterator<Item = &drl_core::ChipDef> {
        self.library.iter().filter(|c| !self.is_system(&c.name))
    }

    /// Every error, with its file.
    pub fn errors(&self) -> Vec<(String, FormatError)> {
        self.files
            .iter()
            .flat_map(|f| f.errors.iter().map(|e| (f.name.clone(), e.clone())))
            .collect()
    }

    /// The language a chip was written in.
    pub fn dialect_of(&self, chip: &str) -> Option<Dialect> {
        self.dialect_of.get(&chip.to_ascii_uppercase()).copied()
    }

    fn find(&self, chip: &str) -> Option<(usize, &ChipSpan)> {
        self.files.iter().enumerate().find_map(|(i, f)| {
            f.spans
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(chip))
                .map(|s| (i, s))
        })
    }

    /// The source text of a chip (with the comment lines just above it).
    pub fn chip_source(&self, chip: &str) -> Option<String> {
        let (fi, span) = self.find(chip)?;
        let f = self.files.get(fi)?;
        let (start, end) = block(&f.text, span);
        let lines: Vec<&str> = f.text.lines().collect();
        Some(lines.get(start..end).unwrap_or_default().join("\n") + "\n")
    }

    /// Saves `src` as `Circuits/<base>.<ext>`, replacing that file. Its
    /// chips must not be defined in another file. Returns the file name and
    /// the chips it defines.
    ///
    /// # Errors
    /// Compile errors (with the project), a chip defined elsewhere, or I/O.
    pub fn save_source(&mut self, base: &str, src: &str, dialect: Dialect) -> Result<(String, Vec<String>), String> {
        let ext = match dialect {
            Dialect::Drl => "drl",
            Dialect::Dbl => "dbl",
        };
        let stem: String = base
            .trim()
            .trim_end_matches(".drl")
            .trim_end_matches(".dbl")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(64)
            .collect();
        if stem.is_empty() {
            return Err("give a file name".into());
        }
        let file = format!("{stem}.{ext}");
        let mut files = self.files.clone();
        files.retain(|f| !f.name.eq_ignore_ascii_case(&file));
        files.push(SourceFile {
            name: file.clone(),
            dialect,
            text: src.to_string(),
            spans: Vec::new(),
            errors: Vec::new(),
        });
        let units: Vec<Unit<'_>> = files
            .iter()
            .map(|f| Unit {
                dialect: f.dialect,
                text: &f.text,
            })
            .collect();
        let results = compile_units(&units, system_library());
        let Some(mine) = results.last() else {
            return Err("nothing to save".into());
        };
        if !mine.errors.is_empty() {
            let lines: Vec<String> = mine.errors.iter().map(ToString::to_string).collect();
            return Err(format!("the circuit has errors:\n{}", lines.join("\n")));
        }
        if mine.spans.is_empty() {
            return Err("the source has no chips".into());
        }
        // Chips this file defines that another file defines too.
        for s in &mine.spans {
            if let Some(other) = files
                .iter()
                .take(files.len() - 1)
                .find(|f| f.spans.iter().any(|x| x.name == s.name))
            {
                return Err(format!(
                    "chip {} is already defined in {}; change it there or delete it first",
                    s.name, other.name
                ));
            }
        }
        let chips: Vec<String> = mine.spans.iter().map(|s| s.name.clone()).collect();
        fs::create_dir_all(self.dir.join(CIRCUITS)).map_err(|e| format!("cannot create Circuits: {e}"))?;
        fs::write(self.dir.join(CIRCUITS).join(&file), src).map_err(|e| format!("cannot write the file: {e}"))?;
        self.files = files;
        self.recompile();
        Ok((file, chips))
    }

    /// Removes a chip from its source file (and the file, if it was the
    /// last chip). Refuses if other chips use it.
    ///
    /// # Errors
    /// Unknown chip, chips that use it, or I/O.
    pub fn delete_chip(&mut self, chip: &str) -> Result<(), String> {
        let users = self.library.users_of(chip);
        if !users.is_empty() {
            return Err(format!("{chip} is used by {}; change those first", users.join(", ")));
        }
        let (fi, span) = self
            .find(chip)
            .ok_or_else(|| format!("no project chip named '{chip}'"))?;
        let span = span.clone();
        let Some(f) = self.files.get_mut(fi) else {
            return Err("no such file".into());
        };
        let (start, end) = block(&f.text, &span);
        let mut lines: Vec<&str> = f.text.lines().collect();
        if end <= lines.len() {
            lines.drain(start..end);
        }
        let text = lines.join("\n") + "\n";
        let path = self.dir.join(CIRCUITS).join(&f.name);
        let last = f.spans.len() <= 1;
        if last {
            fs::remove_file(&path).map_err(|e| format!("cannot remove the file: {e}"))?;
            self.files.remove(fi);
        } else {
            fs::write(&path, &text).map_err(|e| format!("cannot write the file: {e}"))?;
            f.text = text;
        }
        self.recompile();
        Ok(())
    }
}

impl Project {
    /// Saves `src`, the text of chip `chip` alone, where the chip lives: in
    /// place of its block in the file that defines it, or as
    /// `Circuits/<chip>.drl` for a new chip. Returns the file name.
    ///
    /// # Errors
    /// Compile errors (with the project), or I/O.
    pub fn replace_chip(&mut self, chip: &str, src: &str) -> Result<String, String> {
        let Some((fi, span)) = self.find(chip).map(|(i, s)| (i, s.clone())) else {
            return self.save_source(chip, src, Dialect::Drl).map(|(f, _)| f);
        };
        let Some(f) = self.files.get(fi) else {
            return Err("no such file".into());
        };
        if f.spans.len() <= 1 && f.dialect == Dialect::Drl {
            let stem = f.name.trim_end_matches(".drl").to_string();
            return self.save_source(&stem, src, Dialect::Drl).map(|(f, _)| f);
        }
        if f.dialect != Dialect::Drl {
            return Err(format!(
                "{chip} is in {}, a .dbl file; save it under another name",
                f.name
            ));
        }
        let (start, end) = block(&f.text, &span);
        let mut lines: Vec<String> = f.text.lines().map(str::to_string).collect();
        let end = end.min(lines.len());
        lines.splice(start..end, src.trim_end().lines().map(str::to_string));
        let text = lines.join("\n") + "\n";
        let mut files = self.files.clone();
        if let Some(x) = files.get_mut(fi) {
            x.text = text.clone();
        }
        let units: Vec<Unit<'_>> = files
            .iter()
            .map(|f| Unit {
                dialect: f.dialect,
                text: &f.text,
            })
            .collect();
        let results = compile_units(&units, system_library());
        if let Some(r) = results.get(fi)
            && !r.errors.is_empty()
        {
            let lines: Vec<String> = r.errors.iter().map(ToString::to_string).collect();
            return Err(format!("the circuit has errors:\n{}", lines.join("\n")));
        }
        let name = files.get(fi).map(|f| f.name.clone()).unwrap_or_default();
        fs::write(self.dir.join(CIRCUITS).join(&name), &text).map_err(|e| format!("cannot write the file: {e}"))?;
        self.files = files;
        self.recompile();
        Ok(name)
    }
}

/// Lines `[start, end)` (0-based) of a chip block and the comments above it.
fn block(text: &str, span: &ChipSpan) -> (usize, usize) {
    let lines: Vec<&str> = text.lines().collect();
    let mut start = span.first_line.saturating_sub(1);
    while start > 0 {
        let prev = lines.get(start - 1).map_or("", |l| l.trim());
        if prev.starts_with('#') || prev.starts_with("//") {
            start -= 1;
        } else {
            break;
        }
    }
    (start, span.end_line.min(lines.len()))
}

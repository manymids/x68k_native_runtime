//! The software that a person has put here, and the disks of the machines that
//! are made for it.
//!
//! The form is that of the apps for Windows and Android: a folder with `game.txt`
//! (an argument of `xnr play` on each line, and the program on the last), its
//! disk as `disk` or `disk.xdf`, `disk.2hd`, `disk.hdf` or `disk.hds`, and perhaps
//! `title.txt`. A file `cgrom.dat` beside these folders is the user's own font.
//!
//! What is here is only read. A machine has copies of its own. Nothing that goes
//! to a client says where on the host something is.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use xnr_platform::{is_plain_name, DriveAccess, SoftwareDrive, SoftwareSpec};

/// Kinds of disk images, in the order in which they are looked for.
const IMAGES: [&str; 4] = ["hdf", "hds", "xdf", "2hd"];
/// Bytes of a 2HD floppy disk, whose image has nothing else in it.
const FLOPPY: u64 = 1_261_568;
const MAX_TEXT: u64 = 64 << 10;
const FONT: &str = "cgrom.dat";
pub const DEFAULT_PROGRAM: &str = "COMMAND.X";

/// The folders that are looked through. A person adds to the first one.
pub struct Library {
    folders: Vec<PathBuf>,
}

/// A thing of the list.
struct Entry {
    id: String,
    title: String,
    hint: String,
    folder: PathBuf,
    recipe: Result<Recipe, String>,
}

/// What `game.txt` says, with the disks that it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Recipe {
    program: String,
    path: Option<String>,
    before: Vec<String>,
    devices: Vec<String>,
    /// `--cpu` and `--ext`, each with its value.
    machine: Vec<String>,
    memory_mb: Option<u32>,
    clock_mhz: Option<u32>,
    /// The letter, and the name in the folder of the software.
    drives: Vec<(char, String, DriveAccess)>,
}

/// What a machine needs to know of its software.
pub struct Chosen {
    recipe: Recipe,
    id: String,
    folder: PathBuf,
    pub memory_mb: Option<u32>,
    pub clock_mhz: Option<u32>,
}

impl Library {
    /// `named` are those of env.yaml. A build of a client can write in the
    /// workspace, and must not make software there.
    pub fn new(env_dir: &Path, named: &[String], workspace: &Path) -> Result<Self, String> {
        let mut folders = vec![env_dir.join("software")];
        for name in named {
            let folder = env_dir.join(name);
            let inside = |of: &Path| match (fs::canonicalize(&folder), fs::canonicalize(of)) {
                (Ok(folder), Ok(of)) => folder.starts_with(of),
                _ => folder.starts_with(of),
            };
            if inside(workspace) {
                return Err(format!(
                    "software_dirs: `{name}` is in workspace_root, where builds can write"
                ));
            }
            folders.push(folder);
        }
        Ok(Self { folders })
    }

    /// All there is, by title. Of two with the same name the first one is meant.
    fn entries(&self) -> Vec<Entry> {
        let mut found: BTreeMap<String, Entry> = BTreeMap::new();
        for folder in &self.folders {
            let Ok(inside) = fs::read_dir(folder) else {
                continue;
            };
            for one in inside.flatten() {
                let folder = one.path();
                let Ok(id) = one.file_name().into_string() else {
                    continue;
                };
                if id.starts_with('.') || !folder.join("game.txt").is_file() {
                    continue;
                }
                found
                    .entry(id.clone())
                    .or_insert_with(|| Entry::read(id, folder));
            }
        }
        let mut entries: Vec<Entry> = found.into_values().collect();
        entries.sort_by(|a, b| (&a.title, &a.id).cmp(&(&b.title, &b.id)));
        entries
    }

    pub fn list(&self) -> Vec<Value> {
        self.entries().iter().map(Entry::describe).collect()
    }

    pub fn choose(&self, id: &str) -> Result<Chosen, String> {
        let mut entries = self.entries().into_iter();
        let entry = entries
            .find(|entry| entry.id == id)
            .ok_or_else(|| format!("unknown software `{id}`; software.list has all there is"))?;
        let recipe = entry
            .recipe
            .map_err(|why| format!("software `{id}` can not be used: {why}"))?;
        Ok(Chosen {
            id: entry.id,
            folder: entry.folder,
            memory_mb: recipe.memory_mb,
            clock_mhz: recipe.clock_mhz,
            recipe,
        })
    }

    /// Makes software of a disk image, which stays where it is.
    pub fn add(
        &self,
        image: &Path,
        id: Option<&str>,
        title: Option<&str>,
        program: Option<&str>,
    ) -> Result<Value, String> {
        let meta = fs::metadata(image).map_err(|e| format!("the disk image: {e}"))?;
        if meta.is_dir() {
            return Err(
                "this is a folder; put it into `software` of the environment, or name the folder that it is in under `software_dirs` in env.yaml"
                    .into(),
            );
        }
        let kind = image
            .extension()
            .and_then(|kind| kind.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|kind| IMAGES.contains(&kind.as_str()))
            .ok_or("a disk image ends with .xdf, .2hd, .hdf or .hds")?;
        if ["xdf", "2hd"].contains(&kind.as_str()) && meta.len() != FLOPPY {
            return Err(format!(
                "a 2HD disk image has {FLOPPY} bytes, and this file has {}",
                meta.len()
            ));
        }
        let stem = image.file_stem().and_then(|stem| stem.to_str());
        let id = id.or(stem).unwrap_or_default().trim();
        if !is_good_id(id) {
            return Err(format!("`{id}` can not be the name of a folder"));
        }
        if self.entries().iter().any(|entry| same_name(&entry.id, id)) {
            return Err(format!("there is software `{id}` already"));
        }
        let (title, program) = (
            title.unwrap_or(id).trim(),
            program.unwrap_or(DEFAULT_PROGRAM),
        );
        let program = program.trim();
        if [title, program]
            .iter()
            .any(|text| text.contains(['\r', '\n']))
        {
            return Err("the title and the program are one line each".into());
        }
        let game = format!("{program}\n");
        read_recipe(&game, |_| true, format!("disk.{kind}"))?;

        let home = &self.folders[0];
        let place = home.join(id);
        if place.exists() {
            return Err(format!("there is a folder `{id}` already"));
        }
        // What was not finished begins with a dot, so it is never in the list.
        let new = home.join(format!(".new-{id}"));
        let made = (|| {
            if new.exists() {
                fs::remove_dir_all(&new)?;
            }
            fs::create_dir_all(&new)?;
            copy_file(image, &new.join(format!("disk.{kind}")))?;
            fs::write(new.join("game.txt"), game)?;
            fs::write(new.join("title.txt"), format!("{title}\n"))?;
            fs::rename(&new, &place)
        })();
        made.map_err(|e| {
            let _ = fs::remove_dir_all(&new);
            format!("copy the disk image: {e}")
        })?;
        Ok(json!({"id": id, "title": title, "program": program}))
    }

    /// Takes software out of the list. Its files stay in another folder, since
    /// they can be the only ones that the user has. Machines have their own.
    pub fn remove(&self, id: &str, now: u64) -> Result<Value, String> {
        let entries = self.entries();
        let entry = entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| format!("unknown software `{id}`"))?;
        let home = &self.folders[0];
        if entry.folder.parent() != Some(home.as_path()) {
            return Err(format!(
                "software `{id}` is in a folder of software_dirs in env.yaml; take it away there"
            ));
        }
        let kept = home.join(".removed").join(format!("{id}-{now}"));
        fs::create_dir_all(home.join(".removed"))
            .and_then(|()| fs::rename(&entry.folder, &kept))
            .map_err(|e| format!("move software `{id}`: {e}"))?;
        Ok(json!({"id": id, "removed": true, "kept_in": kept}))
    }
}

impl Entry {
    fn read(id: String, folder: PathBuf) -> Self {
        let title = read_text(&folder.join("title.txt")).unwrap_or_default();
        let mut lines = title.lines().map(str::trim);
        let title = lines.next().filter(|title| !title.is_empty());
        Self {
            title: title.unwrap_or(&id).to_string(),
            hint: lines.next().unwrap_or_default().to_string(),
            recipe: recipe_in(&folder),
            id,
            folder,
        }
    }

    fn describe(&self) -> Value {
        let mut item = json!({"id": self.id, "title": self.title, "hint": self.hint});
        match &self.recipe {
            Ok(recipe) => {
                item["usable"] = true.into();
                item["program"] = recipe.program.as_str().into();
                item["drives"] = recipe
                    .drives
                    .iter()
                    .map(|(letter, file, _)| (letter.to_string(), json!(file)))
                    .collect();
            }
            Err(why) => {
                item["usable"] = false.into();
                item["why"] = why.as_str().into();
            }
        }
        item
    }
}

impl Chosen {
    /// Copies the disks into `disks`, a new folder of a machine. If that fails,
    /// nothing is left of it.
    pub fn copy(self, disks: &Path) -> Result<SoftwareSpec, String> {
        let made = self.copy_all(disks);
        if made.is_err() {
            let _ = fs::remove_dir_all(disks);
        }
        made.map_err(|e| format!("copy the disks of software `{}`: {e}", self.id))
    }

    fn copy_all(&self, disks: &Path) -> io::Result<SoftwareSpec> {
        fs::create_dir_all(disks)?;
        let mut drives = Vec::new();
        for (letter, name, access) in &self.recipe.drives {
            let from = self.folder.join(name);
            let mut file = letter.to_ascii_lowercase().to_string();
            if let Some(kind) = from.extension().filter(|_| from.is_file()) {
                file = format!("{file}.{}", kind.to_string_lossy().to_ascii_lowercase());
            }
            // The disk itself may be a link, which the user has made.
            copy_tree(&fs::canonicalize(&from)?, &disks.join(&file))?;
            drives.push(SoftwareDrive {
                letter: *letter,
                file,
                access: *access,
            });
        }
        let font = self.folder.with_file_name(FONT);
        let own_font = font.is_file();
        if own_font {
            copy_file(&font, &disks.join(FONT))?;
        }
        let recipe = &self.recipe;
        Ok(SoftwareSpec {
            id: self.id.clone(),
            program: recipe.program.clone(),
            path: recipe.path.clone(),
            before: recipe.before.clone(),
            devices: recipe.devices.clone(),
            machine: recipe.machine.clone(),
            drives,
            own_font,
        })
    }
}

/// The font of a machine that has one of its own.
pub fn font_in(disks: &Path) -> PathBuf {
    disks.join(FONT)
}

fn recipe_in(folder: &Path) -> Result<Recipe, String> {
    let game = read_text(&folder.join("game.txt")).map_err(|why| format!("game.txt {why}"))?;
    let images = IMAGES.iter().map(|kind| format!("disk.{kind}"));
    let disk = std::iter::once("disk".to_string())
        .chain(images)
        .find(|name| {
            let path = folder.join(name);
            if name == "disk" {
                path.is_dir()
            } else {
                path.is_file()
            }
        })
        .ok_or("there is no `disk` folder, and no disk.hdf, disk.hds, disk.xdf or disk.2hd")?;
    read_recipe(&game, |name| folder.join(name).exists(), disk)
}

/// Reads `game.txt`. `has` says whether the folder has a file.
fn read_recipe(game: &str, has: impl Fn(&str) -> bool, disk: String) -> Result<Recipe, String> {
    let mut lines: Vec<&str> = game.lines().filter(|line| !line.is_empty()).collect();
    let program = lines
        .pop()
        .filter(|program| !program.trim().is_empty() && !program.starts_with("--"))
        .ok_or("the last line of game.txt is not the name of a program")?;
    let mut recipe = Recipe {
        program: program.trim().to_string(),
        path: None,
        before: Vec::new(),
        devices: Vec::new(),
        machine: Vec::new(),
        memory_mb: None,
        clock_mhz: None,
        drives: vec![('A', disk, DriveAccess::Rw)],
    };
    let mut lines = lines.into_iter();
    while let Some(flag) = lines.next() {
        if ![
            "--path",
            "--before",
            "--device",
            "--memory",
            "--clock",
            "--mount",
            "--cpu",
            "--ext",
            "--local-mem",
        ]
        .contains(&flag)
        {
            return Err(format!("`{flag}` in game.txt is not for the hub"));
        }
        // One that began like this would be taken for an option of the worker.
        let value = lines
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("`{flag}` in game.txt has no value"))?;
        let number = |least: u32, most: u32| {
            let number = value.trim().parse().ok();
            number
                .filter(|number| (least..=most).contains(number))
                .ok_or_else(|| {
                    format!("`{flag}` in game.txt takes a number from {least} to {most}")
                })
        };
        match flag {
            "--path" => recipe.path = Some(value.to_string()),
            "--before" => recipe.before.push(value.to_string()),
            "--device" => recipe.devices.push(value.to_string()),
            "--memory" => recipe.memory_mb = Some(number(1, 12)?),
            "--clock" => recipe.clock_mhz = Some(number(10, 100)?),
            "--cpu" | "--ext" | "--local-mem" => recipe
                .machine
                .extend([flag.to_string(), value.trim().to_string()]),
            _ => {
                let drive = read_mount(value)?;
                if recipe.drives.iter().any(|(letter, ..)| *letter == drive.0) {
                    return Err(format!("game.txt has the drive {}: twice", drive.0));
                }
                if !has(&drive.1) {
                    return Err(format!("there is no `{}` for {}:", drive.1, drive.0));
                }
                recipe.drives.push(drive);
            }
        }
    }
    Ok(recipe)
}

/// `B=NAME`, `B=NAME:ro` or `B=NAME:rw`, of something in the folder itself.
fn read_mount(text: &str) -> Result<(char, String, DriveAccess), String> {
    let wrong = || {
        format!(
            "`--mount {text}` in game.txt is not B=, C= or D= with something in the same folder"
        )
    };
    let (letter, rest) = text.split_once('=').ok_or_else(wrong)?;
    let letter = match letter.to_ascii_uppercase().as_str() {
        "B" => 'B',
        "C" => 'C',
        "D" => 'D',
        _ => return Err(wrong()),
    };
    let (name, access) = match rest.rsplit_once(':') {
        Some((name, "ro")) => (name, DriveAccess::Ro),
        Some((name, "rw")) => (name, DriveAccess::Rw),
        _ => (rest, DriveAccess::Ro),
    };
    if !is_plain_name(name) {
        return Err(wrong());
    }
    Ok((letter, name.to_string(), access))
}

/// The error says nothing of where the file is.
fn read_text(path: &Path) -> Result<String, String> {
    let mut text = String::new();
    let file = File::open(path).map_err(|e| format!("can not be read: {e}"))?;
    file.take(MAX_TEXT)
        .read_to_string(&mut text)
        .map_err(|_| "is no text in UTF-8".to_string())?;
    // The mark that some editors put before a text.
    Ok(text.trim_start_matches('\u{FEFF}').to_string())
}

pub fn same_name(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

pub fn is_good_id(id: &str) -> bool {
    let stem = id.split('.').next().unwrap_or_default().trim_end();
    let device = ["con", "prn", "aux", "nul"].contains(&&*stem.to_ascii_lowercase())
        || (stem.len() == 4
            && ["com", "lpt"].iter().any(|name| {
                stem.get(..3)
                    .is_some_and(|it| it.eq_ignore_ascii_case(name))
            }));
    is_plain_name(id)
        && id.chars().count() <= 64
        && !device
        && !id.starts_with('.')
        && !id.ends_with(['.', ' '])
        && !id.contains(['*', '?', '"', '<', '>', '|'])
        && !id.chars().any(char::is_control)
}

/// A new file that can be written, whatever the old one is.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    io::copy(&mut File::open(from)?, &mut File::create(to)?).map(drop)
}

/// A file or a folder with all that is in it, without links.
pub fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_file() {
        return copy_file(from, to);
    }
    if !kind.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy_tree(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(game: &str) -> Result<Recipe, String> {
        read_recipe(game, |name| name == "disk2.xdf", "disk".into())
    }

    #[test]
    fn a_recipe_is_that_of_the_apps() {
        let recipe = read(
            "--path\r\nA:\\;A:\\BIN\r\n--before\r\ncd X\r\n--before\r\nmusic -B256\r\n\r\n--device\r\nA:\\F.SYS\r\n--memory\r\n4\r\n--clock\r\n16\r\n--mount\r\nb=disk2.xdf:rw\r\nshoot -a\r\n",
        )
        .unwrap();
        assert_eq!(recipe.program, "shoot -a");
        assert_eq!(recipe.path.as_deref(), Some("A:\\;A:\\BIN"));
        assert_eq!(recipe.before, ["cd X", "music -B256"]);
        assert_eq!(recipe.devices, ["A:\\F.SYS"]);
        assert_eq!((recipe.memory_mb, recipe.clock_mhz), (Some(4), Some(16)));
        let drives = [
            ('A', "disk".to_string(), DriveAccess::Rw),
            ('B', "disk2.xdf".to_string(), DriveAccess::Rw),
        ];
        assert_eq!(recipe.drives, drives);
        assert_eq!(
            read("--mount\nC=disk2.xdf\nX").unwrap().drives[1].2,
            DriveAccess::Ro
        );
    }

    #[test]
    fn what_reaches_out_of_the_folder_or_to_the_worker_is_refused() {
        for game in [
            "",
            "--path",
            "--writable\nX.X",
            "--trace\nfile\nX.X",
            "--drive\nC:\\\nX.X",
            "--before\n--drive\nX.X",
            "--memory\n13\nX.X",
            "--clock\nfast\nX.X",
            "--mount\nA=disk2.xdf\nX.X",
            "--mount\nE=disk2.xdf\nX.X",
            "--mount\nB=..\nX.X",
            "--mount\nB=../disk2.xdf\nX.X",
            "--mount\nB=C:\\disk2.xdf\nX.X",
            "--mount\nB=C:\\disk2.xdf:ro\nX.X",
            "--mount\nB=sub\\disk2.xdf\nX.X",
            "--mount\nB=gone.xdf\nX.X",
            "--mount\nB=disk2.xdf\n--mount\nB=disk2.xdf\nX.X",
        ] {
            assert!(read(game).is_err(), "{game:?}");
        }
    }

    #[test]
    fn a_name_is_that_of_a_folder() {
        for good in ["遊び68K", "a b", "x.1", "console"] {
            assert!(is_good_id(good), "{good}");
        }
        for bad in [
            "", ".", "..", "a/b", "a\\b", "C:", "nul", "NUL.x", "com1", "a.", "a ", ".new-a", "a?",
        ] {
            assert!(!is_good_id(bad), "{bad}");
        }
    }
}

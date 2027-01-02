//! The window itself: its options, the games, and the loop of events.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::thread;
use std::time::{Duration, Instant};

use crate::child::{self, Message};
use crate::keys::{self, Keys};
use crate::x11::{Display, Event};

const USAGE: &str = "usage: xnr-window [--xnr PATH] [--games FOLDER] [--memory 1-12] [--clock 10-100] [--cpu 68000|68ec030|68ec030+fpu|68030|68040|68060|060turbo] [--local-mem 16|32|64|128] [--ext sylvia,olivia,mercury] [--size WIDTHxHEIGHT] [--shot FILE.ppm --frames N] [--play GAME | --run ARGUMENTS OF xnr play...]";

/// What the user asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    xnr: Option<PathBuf>,
    games: Option<PathBuf>,
    /// Arguments of `xnr play` for the machine: --memory, --clock, --cpu, --ext.
    machine: Vec<String>,
    size: Option<(u16, u16)>,
    /// A picture to keep after this many frames, after which it ends.
    shot: Option<(PathBuf, u32)>,
    play: Option<String>,
    run: Option<Vec<String>>,
}

fn read_options(words: &[String]) -> Option<Options> {
    let mut options = Options::default();
    let mut frames = None;
    let mut shot = None;
    let mut at = 0;
    while at < words.len() {
        if words[at] == "--run" {
            options.run = Some(words[at + 1..].to_vec());
            break;
        }
        let value = words.get(at + 1)?.clone();
        match words[at].as_str() {
            "--xnr" => options.xnr = Some(PathBuf::from(value)),
            "--games" => options.games = Some(PathBuf::from(value)),
            "--memory" | "--clock" | "--cpu" | "--local-mem" | "--ext" => {
                options.machine.push(words[at].clone());
                options.machine.push(value);
            }
            "--size" => {
                let (w, h) = value.split_once('x')?;
                options.size = Some((w.parse().ok()?, h.parse().ok()?));
            }
            "--shot" => shot = Some(PathBuf::from(value)),
            "--frames" => frames = Some(value.parse().ok()?),
            "--play" => options.play = Some(value),
            _ => return None,
        }
        at += 2;
    }
    match (shot, frames) {
        (Some(file), Some(frames)) => options.shot = Some((file, frames)),
        (None, None) => {}
        _ => return None,
    }
    Some(options)
}

/// Where this keeps the copies of the games and the states.
fn home() -> PathBuf {
    env::var_os("XDG_DATA_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(env::temp_dir)
        .join("xnr")
}

fn beside_me(name: &str) -> Option<PathBuf> {
    let me = env::current_exe().ok()?;
    let path = me.parent()?.join(name);
    path.exists().then_some(path)
}

/// The folder with the disk of a game, or the image of it, as windows/src/Game.cs has it.
fn disk(given: &Path) -> io::Result<PathBuf> {
    let folder = given.join("disk");
    if folder.is_dir() {
        return Ok(folder);
    }
    ["hdf", "hds", "xdf", "2hd"]
        .iter()
        .map(|kind| folder.with_extension(kind))
        .find(|image| image.is_file())
        .ok_or_else(|| {
            io::Error::other(
                "ゲームのフォルダーに disk も disk.hdf、disk.hds、disk.xdf、disk.2hd もありません",
            )
        })
}

fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_all(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// The game runs on a copy of its disk, which keeps what it saves. A copy that
/// was not finished has another name, so it is never played.
fn own(given: &Path, own: &Path) -> io::Result<PathBuf> {
    let disk = own.join(given.file_name().unwrap_or_default());
    if disk.exists() {
        return Ok(disk);
    }
    fs::create_dir_all(own)?;
    let unfinished = own.join(format!("unfinished-{}", std::process::id()));
    if given.is_file() {
        fs::copy(given, &unfinished)?;
        let mut permissions = fs::metadata(&unfinished)?.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&unfinished, permissions)?;
    } else {
        copy_all(given, &unfinished)?;
    }
    match fs::rename(&unfinished, &disk) {
        Ok(()) => Ok(disk),
        // Another window finished the same copy first.
        Err(_) if disk.exists() => {
            let _ = fs::remove_dir_all(&unfinished).or_else(|_| fs::remove_file(&unfinished));
            Ok(disk)
        }
        Err(fault) => Err(fault),
    }
}

/// The user's own font when it is there, or else the one that comes with XNR.
fn font(games: &Path) -> Vec<String> {
    let font = games.join("cgrom.dat");
    if font.is_file() {
        vec!["--cgrom".into(), font.display().to_string()]
    } else {
        vec!["--font".into(), "compat".into()]
    }
}

/// The arguments of `xnr play` for a game of the folder: game.txt has one on
/// each line and the program on the last.
fn game(games: &Path, name: &str) -> io::Result<(String, Vec<String>)> {
    let given = games.join(name);
    let text = fs::read_to_string(given.join("game.txt"))?;
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    let program = lines
        .pop()
        .ok_or_else(|| io::Error::other("game.txt にプログラムの名前がありません"))?;
    let copy = own(&disk(&given)?, &home().join("saves").join(name))?;
    lines.extend([
        "--drive".to_string(),
        copy.display().to_string(),
        "--writable".to_string(),
    ]);
    lines.extend(font(games));
    lines.push(program);
    let title = fs::read_to_string(given.join("title.txt"))
        .ok()
        .and_then(|title| {
            title
                .lines()
                .next()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| name.to_string());
    Ok((title, lines))
}

fn games_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join("game.txt").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A player of the host that takes raw samples of 16 bits, left and right, on its input.
fn player(rate: u32) -> Option<(Child, ChildStdin)> {
    let rate = rate.to_string();
    let tries: [(&str, Vec<String>); 3] = [
        (
            "pw-cat",
            [
                "--playback",
                "--rate",
                &rate,
                "--channels",
                "2",
                "--format",
                "s16",
                "-",
            ]
            .map(String::from)
            .to_vec(),
        ),
        (
            "pacat",
            vec![
                "--playback".into(),
                format!("--rate={rate}"),
                "--channels=2".into(),
                "--format=s16le".into(),
                "--latency-msec=80".into(),
            ],
        ),
        (
            "aplay",
            ["-q", "-t", "raw", "-f", "S16_LE", "-c", "2", "-r", &rate]
                .map(String::from)
                .to_vec(),
        ),
    ];
    for (program, arguments) in tries {
        let started = Command::new(program)
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = started {
            let input = child.stdin.take()?;
            eprintln!("xnr-window: the sound goes to {program}");
            return Some((child, input));
        }
    }
    None
}

/// Sound is handed to its own thread, and thrown away when the player is behind,
/// so that the pictures never wait for it.
fn speaker() -> SyncSender<(u32, Vec<u8>)> {
    let (send, take) = mpsc::sync_channel::<(u32, Vec<u8>)>(16);
    thread::spawn(move || {
        let mut playing: Option<(u32, Child, ChildStdin)> = None;
        let mut silent = false;
        for (rate, samples) in take {
            if silent {
                continue;
            }
            if playing.as_ref().map(|(at, _, _)| *at) != Some(rate) {
                if let Some((_, mut child, input)) = playing.take() {
                    drop(input);
                    let _ = child.wait();
                }
                match player(rate) {
                    Some((child, input)) => playing = Some((rate, child, input)),
                    None => {
                        eprintln!("xnr-window: no pw-cat, pacat or aplay, so there is no sound");
                        silent = true;
                        continue;
                    }
                }
            }
            if let Some((_, _, input)) = playing.as_mut() {
                if input.write_all(&samples).is_err() {
                    silent = true;
                }
            }
        }
    });
    send
}

/// What the threads tell the window.
enum Told {
    Window(Event),
    WindowGone,
    Picture(usize, usize, Vec<u16>),
    Kept(String),
    Ended(String),
}

fn start(
    xnr: &Path,
    arguments: &[String],
    told: Sender<Told>,
) -> io::Result<(Child, Sender<String>)> {
    let mut child = Command::new(xnr)
        .arg("play")
        .arg("--sound")
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("no input"))?;
    let output = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no output"))?;
    let errors = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("no errors"))?;
    // The pipe may be full, so the window does not write to it itself.
    let (lines, to_write) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in to_write {
            if writeln!(input, "{line}")
                .and_then(|()| input.flush())
                .is_err()
            {
                break;
            }
        }
    });
    let (said_send, said_take) = mpsc::channel::<String>();
    thread::spawn(move || {
        let mut said = String::new();
        for line in BufReader::new(errors).lines().map_while(Result::ok) {
            eprintln!("xnr: {line}");
            if said.len() < 2000 {
                said.push_str(&line);
                said.push('\n');
            }
        }
        let _ = said_send.send(said);
    });
    let sound = speaker();
    thread::spawn(move || {
        let mut why = None;
        let _ = child::read_all(output, |message| {
            match message {
                Message::Picture {
                    width,
                    height,
                    dots,
                } => return told.send(Told::Picture(width, height, dots)).is_ok(),
                Message::Sound { rate, samples } => {
                    if let Err(TrySendError::Disconnected(_)) = sound.try_send((rate, samples)) {
                        return false;
                    }
                }
                Message::Midi => {}
                Message::Kept(said) => return told.send(Told::Kept(said)).is_ok(),
                Message::End(said) => why = Some(said),
            }
            true
        });
        let said = said_take.recv().unwrap_or_default();
        let why = why.unwrap_or(if said.is_empty() {
            "xnr が途中で終わりました".to_string()
        } else {
            said
        });
        let _ = told.send(Told::Ended(why));
    });
    Ok((child, lines))
}

/// Keeps a picture as a file of PPM.
fn keep_picture(file: &Path, (width, height): (usize, usize), dots: &[u16]) -> io::Result<()> {
    let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
    for &dot in dots {
        let (r, g, b) = (dot >> 11, dot >> 5 & 63, dot & 31);
        bytes.extend([
            (r << 3 | r >> 2) as u8,
            (g << 2 | g >> 4) as u8,
            (b << 3 | b >> 2) as u8,
        ]);
    }
    fs::write(file, bytes)
}

fn run() -> Result<(), String> {
    let words: Vec<String> = env::args_os()
        .skip(1)
        .map(OsString::into_string)
        .collect::<Result<_, _>>()
        .map_err(|_| USAGE.to_string())?;
    let options = read_options(&words).ok_or_else(|| USAGE.to_string())?;
    let games = options
        .games
        .clone()
        .or_else(|| beside_me("games"))
        .unwrap_or_else(|| home().join("games"));
    let (title, mut arguments) = match (&options.play, &options.run) {
        (Some(name), _) => game(&games, name).map_err(|fault| format!("{name}: {fault}"))?,
        (None, Some(arguments)) if !arguments.is_empty() => ("XNR".to_string(), arguments.clone()),
        _ => {
            let names = games_in(&games);
            return Err(if names.is_empty() {
                format!("{USAGE}\n\nゲームは {} に置きます", games.display())
            } else {
                format!(
                    "{USAGE}\n\n{} のゲーム: {}",
                    games.display(),
                    names.join(", ")
                )
            });
        }
    };
    let mut all = options.machine.clone();
    all.append(&mut arguments);
    let xnr = options
        .xnr
        .clone()
        .or_else(|| beside_me("xnr"))
        .unwrap_or_else(|| PathBuf::from("xnr"));
    let (width, height) = options.size.unwrap_or((768, 576));
    let mut display = Display::open(&format!("{title} - XNR"), width, height)
        .map_err(|fault| format!("X11: {fault}"))?;
    let (told, hear) = mpsc::channel();
    let mut events = display.events().map_err(|fault| fault.to_string())?;
    let window = told.clone();
    thread::spawn(move || {
        while let Some(event) = events.next() {
            if window.send(Told::Window(event)).is_err() {
                return;
            }
        }
        let _ = window.send(Told::WindowGone);
    });
    let (mut child, lines) = start(&xnr, &all, told)
        .map_err(|fault| format!("{} を起動できません: {fault}", xnr.display()))?;
    let state = home()
        .join("states")
        .join(options.play.as_deref().unwrap_or("run"))
        .join("1.xst");
    let outcome = play(
        &mut display,
        &hear,
        &lines,
        (width, height),
        &options,
        &state,
    );
    let _ = lines.send("quit".to_string());
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return outcome;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    outcome
}

fn play(
    display: &mut Display,
    hear: &Receiver<Told>,
    lines: &Sender<String>,
    mut size: (u16, u16),
    options: &Options,
    state: &Path,
) -> Result<(), String> {
    let mut keys = Keys::default();
    let say = |said: Vec<String>| {
        for line in said {
            let _ = lines.send(line);
        }
    };
    let mut last: Option<(usize, usize, Vec<u16>)> = None;
    let mut frames = 0u32;
    // X tells of a key that is held as up and down again at the same time.
    let mut up: Option<(u8, u32)> = None;
    loop {
        let told = match hear.recv_timeout(Duration::from_millis(15)) {
            Ok(told) => Some(told),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        if let Some((code, time)) = up {
            let again = matches!(told, Some(Told::Window(Event::Key { code: c, down: true, time: t })) if c == code && t == time);
            if !again {
                up = None;
                if let Some(scan) = keys::scan_of(code) {
                    say(keys.up(scan));
                }
            }
        }
        let Some(told) = told else { continue };
        match told {
            Told::Window(Event::Key {
                code,
                down: false,
                time,
            }) => up = Some((code, time)),
            Told::Window(Event::Key {
                code,
                down: true,
                time,
            }) => {
                let repeat = up.take().is_some_and(|(c, t)| c == code && t == time);
                let Some(scan) = keys::scan_of(code) else {
                    continue;
                };
                match scan {
                    keys::F11 if !repeat => {
                        if let Some(folder) = state.parent() {
                            let _ = fs::create_dir_all(folder);
                        }
                        let _ = lines.send(format!("save {}", state.display()));
                    }
                    keys::F12 if !repeat => {
                        let _ = lines.send(format!("load {}", state.display()));
                    }
                    keys::SCROLL_LOCK if !repeat => {
                        say(keys.release());
                        keys.stick_is_keys = !keys.stick_is_keys;
                        eprintln!(
                            "xnr-window: {}",
                            if keys.stick_is_keys {
                                "カーソルキー、Z、X がジョイスティックです"
                            } else {
                                "カーソルキー、Z、X はキーです"
                            }
                        );
                    }
                    keys::F11 | keys::F12 | keys::SCROLL_LOCK => {}
                    _ => say(keys.down(scan)),
                }
            }
            Told::Window(Event::Unfocused) => {
                up = None;
                say(keys.release());
            }
            Told::Window(Event::Size { width, height }) => {
                if (width, height) != size {
                    size = (width, height);
                    if let Some((w, h, dots)) = &last {
                        display
                            .show(dots, (*w, *h), size)
                            .map_err(|fault| fault.to_string())?;
                    }
                }
            }
            Told::Window(Event::Exposed) => {
                if let Some((w, h, dots)) = &last {
                    display
                        .show(dots, (*w, *h), size)
                        .map_err(|fault| fault.to_string())?;
                }
            }
            Told::Window(Event::Close) | Told::WindowGone => return Ok(()),
            Told::Picture(mut width, mut height, mut dots) => {
                frames += 1;
                // Only the newest of the pictures that wait is shown.
                let mut more = Vec::new();
                while let Ok(next) = hear.try_recv() {
                    match next {
                        Told::Picture(w, h, d) => {
                            frames += 1;
                            (width, height, dots) = (w, h, d);
                        }
                        other => more.push(other),
                    }
                }
                display
                    .show(&dots, (width, height), size)
                    .map_err(|fault| fault.to_string())?;
                if let Some((file, wanted)) = &options.shot {
                    if frames >= *wanted {
                        keep_picture(file, (width, height), &dots)
                            .map_err(|fault| fault.to_string())?;
                        return Ok(());
                    }
                }
                last = Some((width, height, dots));
                for other in more {
                    if let Told::Ended(why) = other {
                        return ended(&why);
                    }
                    if let Told::Kept(said) = other {
                        eprintln!("xnr-window: {}", child::state_words(&said));
                    }
                }
            }
            Told::Kept(said) => eprintln!("xnr-window: {}", child::state_words(&said)),
            Told::Ended(why) => return ended(&why),
        }
    }
}

fn ended(why: &str) -> Result<(), String> {
    eprintln!("xnr-window: {}", why.trim_end());
    Ok(())
}

pub fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn the_options_are_those_of_the_window_of_windows_and_the_processor() {
        let options = read_options(&words(
            "--cpu 68030 --ext sylvia,olivia --clock 25 --play GAME",
        ))
        .unwrap();
        assert_eq!(
            options.machine,
            words("--cpu 68030 --ext sylvia,olivia --clock 25")
        );
        assert_eq!(options.play.as_deref(), Some("GAME"));
        let options = read_options(&words("--size 640x480 --run --drive d HELLO")).unwrap();
        assert_eq!(options.size, Some((640, 480)));
        assert_eq!(options.run, Some(words("--drive d HELLO")));
        assert!(read_options(&words("--shot a.ppm")).is_none());
        assert!(read_options(&words("--what 1")).is_none());
    }

    #[test]
    fn a_game_runs_on_a_copy_of_its_disk() {
        let folder = env::temp_dir().join(format!("xnr-window-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let given = folder.join("games/ONE");
        fs::create_dir_all(given.join("disk")).unwrap();
        fs::write(given.join("disk/GAME.X"), b"x").unwrap();
        fs::write(given.join("game.txt"), "--memory\n4\nGAME.X\n").unwrap();
        let copy = own(&disk(&given).unwrap(), &folder.join("saves/ONE")).unwrap();
        assert_eq!(fs::read(copy.join("GAME.X")).unwrap(), b"x");
        // A second time the same copy is used.
        fs::write(copy.join("SAVED"), b"s").unwrap();
        let again = own(&disk(&given).unwrap(), &folder.join("saves/ONE")).unwrap();
        assert_eq!(fs::read(again.join("SAVED")).unwrap(), b"s");
        assert_eq!(games_in(&folder.join("games")), ["ONE"]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_picture_is_kept_as_ppm() {
        let file = env::temp_dir().join(format!("xnr-window-{}.ppm", std::process::id()));
        keep_picture(&file, (2, 1), &[0xF800, 0x001F]).unwrap();
        let bytes = fs::read(&file).unwrap();
        assert_eq!(&bytes[bytes.len() - 6..], &[255, 0, 0, 0, 0, 255]);
        fs::remove_file(file).unwrap();
    }
}

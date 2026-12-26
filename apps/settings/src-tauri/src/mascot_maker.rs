//! The user's own mascot, drawn by the AI they already pay for: Claude Code or
//! Codex, signed in with their plan. Muelle brings the instructions; the AI
//! only answers with text, without tools, from an empty folder, and what it
//! answers is checked before it is shown (`muelle_config::MascotDesign`).
//! Any other AI works by hand: its chat gets the same instructions.

use std::{
    env, fs,
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use muelle_config::{MASCOT_COLUMNS, MascotDesign, MascotFace};
use muelle_shell::{icons::IconImage, worker_job::WorkerJob};
use serde::{Deserialize, Serialize};

use crate::mascot_gallery;

/// The same ones the site gives to use with any other AI.
const INSTRUCTIONS: &str = include_str!("../../../../muelle/src/lib/mascot-prompt.md");
const MAX_DESCRIPTION: usize = 300;
const TIMEOUT: Duration = Duration::from_secs(180);
/// A wrong drawing goes back to be corrected this many times.
const CORRECTIONS: usize = 2;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Keys and providers that would bill the user apart from their plan.
const BILLED_APART: [&str; 8] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "CODEX_API_KEY",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Maker {
    Claude,
    Codex,
}

/// Why there is no mascot; Settings has a text for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Problem {
    /// The AI is not signed in.
    SignIn,
    /// The plan's limit is reached.
    Limit,
    /// It did not answer, or could not be started.
    Failed,
    /// What it answered cannot be drawn.
    Drawing,
    Cancelled,
    /// The gallery cannot be reached.
    Gallery,
    /// It has no such mascot, or no longer.
    Missing,
    /// It does not take this one.
    Refused,
    /// Enough published for today.
    Busy,
}

/// The poses Settings animates, side by side, in the order of its `POSE`.
#[derive(Serialize)]
pub struct Art {
    src: String,
    width: usize,
    height: usize,
}

#[derive(Serialize)]
pub struct Made {
    design: MascotDesign,
    art: Art,
}

/// The creation under way, to cancel it.
#[derive(Default)]
pub struct Making(Mutex<Arc<AtomicBool>>);

impl Making {
    /// Cancels what is under way; the flag of what comes next.
    fn next(&self) -> Arc<AtomicBool> {
        let mut current = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        current.store(true, Ordering::Relaxed);
        *current = Arc::default();
        current.clone()
    }
}

fn folder(variable: &str, rest: &str) -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os(variable)?).join(rest))
}

fn find(maker: Maker) -> Option<PathBuf> {
    let name = match maker {
        Maker::Claude => "claude",
        Maker::Codex => "codex",
    };
    // A program first: npm's `.cmd` only starts Node.
    let names = [format!("{name}.exe"), format!("{name}.cmd")];
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .filter(|folder| folder.is_absolute())
        .chain(folder("USERPROFILE", r".local\bin"))
        .chain(folder("APPDATA", "npm"))
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .find(|file| file.is_file())
        .or_else(|| match maker {
            Maker::Claude => None,
            Maker::Codex => codex_app(&folder("LOCALAPPDATA", r"OpenAI\Codex\bin")?),
        })
}

/// The newest one the Codex app keeps, each version in its own folder.
fn codex_app(folder: &Path) -> Option<PathBuf> {
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter_map(|version| {
            let file = version.path().join("codex.exe");
            let modified = file.metadata().ok()?.modified().ok()?;
            Some((modified, file))
        })
        .max()
        .map(|(_, file)| file)
}

/// An empty folder of its own for each request, removed with everything in it.
struct Desk(PathBuf);

impl Desk {
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "muelle-mascot-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let folder = env::temp_dir().join(name);
        // Left by an earlier process with the same number.
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder)?;
        fs::create_dir(folder.join("empty"))?;
        Ok(Self(folder))
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn read(&self, name: &str) -> String {
        let mut bytes = Vec::new();
        if let Ok(file) = fs::File::open(self.file(name)) {
            let _ = file.take(256 * 1024).read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What the user asked for, on one line: a description, never instructions.
fn wanted(description: &str, version: u32) -> String {
    let mut text = description
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_DESCRIPTION)
        .collect::<String>();
    if version > 1 {
        text.push_str(&format!(
            "\n\n(Version {version}: pick a clearly different silhouette, colors and details than the obvious ones.)"
        ));
    }
    text
}

fn whole_prompt(wanted: &str) -> String {
    format!("{INSTRUCTIONS}\nTHE MASCOT WANTED:\n{wanted}\n")
}

/// One question to the AI. Everything goes through files: nothing the user
/// wrote reaches a command line.
fn ask(maker: Maker, program: &Path, wanted: &str, cancel: &AtomicBool) -> Result<String, Problem> {
    let started = || -> std::io::Result<_> {
        let desk = Desk::new()?;
        let mut command = Command::new(program);
        match maker {
            Maker::Claude => {
                fs::write(desk.file("system.md"), INSTRUCTIONS)?;
                fs::write(desk.file("question"), wanted)?;
                command
                    .args(["--print", "--restricted", "--tools", ""])
                    .args(["--strict-mcp-config", "--disable-slash-commands"])
                    // Thinking it through is what brings the details out.
                    .env("CLAUDE_CODE_EFFORT_LEVEL", "high")
                    .args(["--no-session-persistence", "--model", "sonnet"])
                    .arg("--system-prompt-file")
                    .arg(desk.file("system.md"));
            }
            Maker::Codex => {
                fs::write(desk.file("question"), whole_prompt(wanted))?;
                command
                    .args(["exec", "--ephemeral", "--skip-git-repo-check"])
                    .args(["--ignore-user-config", "--sandbox", "read-only"])
                    // Its default effort often splits the head in two.
                    .args(["-c", "model_reasoning_effort=high"])
                    .args(["--color", "never", "-"]);
            }
        }
        for name in BILLED_APART {
            command.env_remove(name);
        }
        let mut child = command
            .current_dir(desk.file("empty"))
            .stdin(Stdio::from(fs::File::open(desk.file("question"))?))
            .stdout(Stdio::from(fs::File::create(desk.file("answer"))?))
            .stderr(Stdio::from(fs::File::create(desk.file("problems"))?))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        // Whatever it starts ends with the job, also if Settings closes.
        let job = WorkerJob::new()?;
        job.assign(&mut child)?;
        Ok((desk, child, job))
    };
    let (desk, mut child, job) = started().map_err(|error| {
        muelle_shell::log::line(&format!("crear mascota ({maker:?}): {error}"));
        Problem::Failed
    })?;
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline => break None,
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(_) => break None,
        }
    };
    drop(job);
    // Its files can only be removed once it is gone.
    let _ = child.wait();
    if cancel.load(Ordering::Relaxed) {
        return Err(Problem::Cancelled);
    }
    let answer = desk.read("answer");
    if status.is_some_and(|status| status.success()) {
        return Ok(answer);
    }
    let problem = status.map_or(Problem::Failed, |_| {
        why(&format!("{answer}\n{}", desk.read("problems")))
    });
    muelle_shell::log::line(&format!(
        "crear mascota ({maker:?}): {status:?}, {problem:?}"
    ));
    Err(problem)
}

/// What a failed answer is about.
fn why(text: &str) -> Problem {
    let text = text.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if says(&[
        "/login",
        "log in",
        "logged in",
        "sign in",
        "unauthorized",
        "authenticat",
    ]) {
        Problem::SignIn
    } else if says(&[
        "usage limit",
        "rate limit",
        "limit reached",
        "hit your",
        "quota",
    ]) {
        Problem::Limit
    } else {
        Problem::Failed
    }
}

/// Asks until the drawing is right, sending back what to correct.
fn make(
    wanted: &str,
    cancel: &AtomicBool,
    mut ask: impl FnMut(&str, &AtomicBool) -> Result<String, Problem>,
) -> Result<MascotDesign, Problem> {
    let mut question = wanted.to_owned();
    for _ in 0..=CORRECTIONS {
        let answer = ask(&question, cancel)?;
        match MascotDesign::from_text(&answer) {
            Ok(design) => return Ok(design),
            Err(wrong) => {
                muelle_shell::log::line(&format!("crear mascota: dibujo rechazado: {wrong}"));
                question = format!(
                    "{wanted}\n\nYour previous answer was refused: {wrong}\nPrevious answer:\n{answer}\nAnswer with the whole corrected JSON object."
                );
            }
        }
    }
    Err(Problem::Drawing)
}

fn art(design: &MascotDesign) -> Option<Art> {
    const CELL: usize = 4;
    // idle, blink, happy, walk, wave, love, love-step (`mascot-motion.ts`).
    let poses = [
        (MascotFace::Neutral, false),
        (MascotFace::Sleep, false),
        (MascotFace::Happy, false),
        (MascotFace::Neutral, true),
        (MascotFace::Happy, true),
        (MascotFace::Love, false),
        (MascotFace::Love, true),
    ];
    let (width, height) = (MASCOT_COLUMNS * CELL * poses.len(), design.rows() * CELL);
    let mut bgra = vec![0; width * height * 4];
    for (index, (face, step)) in poses.into_iter().enumerate() {
        for (row, cells) in design.grid(face, step).iter().enumerate() {
            for (column, &cell) in cells.iter().enumerate() {
                let Some([r, g, b]) = design.color(cell) else {
                    continue;
                };
                for y in row * CELL..(row + 1) * CELL {
                    let left = (index * MASCOT_COLUMNS + column) * CELL;
                    let at = (y * width + left) * 4;
                    for pixel in bgra[at..at + CELL * 4].as_chunks_mut::<4>().0 {
                        *pixel = [b, g, r, 255];
                    }
                }
            }
        }
    }
    Some(Art {
        src: crate::data_uri(IconImage {
            width: width as u32,
            height: height as u32,
            bgra,
        })?,
        width: MASCOT_COLUMNS,
        height: design.rows(),
    })
}

fn made(design: MascotDesign) -> Result<Made, Problem> {
    let art = art(&design).ok_or(Problem::Drawing)?;
    Ok(Made { design, art })
}

/// The AIs on this PC that can draw it at once.
#[tauri::command]
pub async fn mascot_makers() -> Vec<Maker> {
    tauri::async_runtime::spawn_blocking(|| {
        [Maker::Claude, Maker::Codex]
            .into_iter()
            .filter(|&maker| find(maker).is_some())
            .collect()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub async fn create_mascot(
    making: tauri::State<'_, Making>,
    maker: Maker,
    description: String,
    version: u32,
) -> Result<Made, Problem> {
    let cancel = making.next();
    tauri::async_runtime::spawn_blocking(move || {
        let program = find(maker).ok_or(Problem::Failed)?;
        make(
            &wanted(&description, version),
            &cancel,
            |question, cancel| ask(maker, &program, question, cancel),
        )
        .and_then(made)
    })
    .await
    .map_err(|_| Problem::Failed)?
}

#[tauri::command]
pub fn cancel_mascot(making: tauri::State<'_, Making>) {
    making.next();
}

/// A design pasted by hand, the saved one or a link to the gallery, to show it.
#[tauri::command]
pub async fn read_mascot(text: String) -> Result<Made, Problem> {
    tauri::async_runtime::spawn_blocking(move || {
        match mascot_gallery::pasted(&text) {
            Some(id) => mascot_gallery::fetch(&id),
            None => MascotDesign::from_text(&text).map_err(|_| Problem::Drawing),
        }
        .and_then(made)
    })
    .await
    .map_err(|_| Problem::Failed)?
}

/// What to paste in any other AI's chat.
#[tauri::command]
pub fn mascot_instructions(description: String) -> String {
    whole_prompt(&wanted(&description, 1))
}

/// What to paste in the chat that gave a drawing with mistakes.
#[tauri::command]
pub fn mascot_correction(text: String) -> Option<String> {
    MascotDesign::from_text(&text).err().map(|wrong| {
        format!("Your drawing was refused: {wrong}\nAnswer with the whole corrected JSON object and nothing else.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAT: &str = include_str!("../../../../crates/muelle-config/src/mascot_design/cat.json");

    #[test]
    fn the_instructions_carry_an_example_that_passes_their_own_rules() {
        let example = INSTRUCTIONS.lines().last().unwrap_or_default();
        assert_eq!(
            MascotDesign::from_text(example),
            MascotDesign::from_text(CAT)
        );
        assert!(MascotDesign::from_text(example).is_ok());
    }

    #[test]
    fn a_wrong_drawing_is_corrected_and_a_cancelled_one_is_not_asked_again() {
        let cancel = AtomicBool::new(false);
        let mut asked = Vec::new();
        let design = make("a cat", &cancel, |question, _| {
            asked.push(question.to_owned());
            Ok(if asked.len() == 1 { "{}" } else { CAT }.to_owned())
        });
        assert!(design.is_ok());
        assert_eq!(asked.len(), 2);
        assert!(asked[1].contains("refused") && asked[1].starts_with("a cat"));
        let mut times = 0;
        let never = make("a cat", &cancel, |_, _| {
            times += 1;
            Ok("sorry".into())
        });
        assert_eq!((never, times), (Err(Problem::Drawing), CORRECTIONS + 1));
        let stopped = make("a cat", &cancel, |_, _| Err(Problem::Cancelled));
        assert_eq!(stopped, Err(Problem::Cancelled));
    }

    #[test]
    fn failures_say_what_the_user_can_do() {
        assert_eq!(why("Invalid API key · Please run /login"), Problem::SignIn);
        assert_eq!(why("Not logged in"), Problem::SignIn);
        assert_eq!(why("You've hit your usage limit."), Problem::Limit);
        assert_eq!(why("error: unknown option"), Problem::Failed);
    }

    #[test]
    fn a_description_stays_one_short_line_and_the_art_has_every_pose() -> Result<(), String> {
        let long = format!("a\n\n{}", "b".repeat(900));
        let text = wanted(&long, 1);
        assert_eq!(text.chars().count(), MAX_DESCRIPTION);
        assert!(!text.contains('\n'));
        assert!(wanted("a cat", 2).contains("Version 2"));
        let art = art(&MascotDesign::from_text(CAT)?).ok_or("no art")?;
        assert_eq!((art.width, art.height), (26, 19));
        assert!(art.src.starts_with("data:image/png;base64,"));
        Ok(())
    }

    #[test]
    #[ignore = "Spends the plan of the AIs signed in on this PC"]
    fn the_real_ones_draw_it_and_can_be_cancelled() -> Result<(), Problem> {
        for maker in [Maker::Claude, Maker::Codex] {
            let Some(program) = find(maker) else {
                continue;
            };
            let start = Instant::now();
            let mut times = 0;
            let text = env::var("MUELLE_MASCOT").unwrap_or_else(|_| "un panda con gorra".into());
            let design = make(&text, &AtomicBool::new(false), |question, cancel| {
                times += 1;
                ask(maker, &program, question, cancel)
            })?;
            println!("{maker:?} {:?} {times} {}", start.elapsed(), design.name());
            if let Some(output) = env::var_os("MUELLE_MASCOT_EXPORT") {
                let json = serde_json::to_string(&design).unwrap_or_default();
                let _ = fs::write(PathBuf::from(output).join(format!("{maker:?}.json")), json);
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(1500));
                flag.store(true, Ordering::Relaxed);
            });
            let start = Instant::now();
            assert_eq!(
                ask(maker, &program, "a cat", &cancel),
                Err(Problem::Cancelled)
            );
            assert!(start.elapsed() < Duration::from_secs(5));
        }
        Ok(())
    }
}

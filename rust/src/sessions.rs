//! Which folder a log belongs to, what its session is called, and whether it waits
//! for the person. Record types, times, folder names and titles are read; message
//! text is not.

use chrono::DateTime;
use memchr::memmem;
use nuri_api::{Activity, UNKNOWN};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const HEAD: u64 = 128 << 10;
const TAIL: u64 = 512 << 10;
/// Nothing written for this long means the turn was abandoned, not running.
const SILENT: i64 = 10 * 60_000;
/// A finished turn stops asking for attention after this long.
const PATIENCE: i64 = 3 * 3_600_000;

/// The session a log file belongs to; subagent logs belong to their parent.
pub fn session_of(path: &str) -> (&str, bool) {
    match path.split_once("/subagents/") {
        Some((parent, _)) => (parent, true),
        None => (path.strip_suffix(".jsonl").unwrap_or(path), false),
    }
}

/// A name for the session that outlives its log file: the id in the file name, which
/// stays the same when the log is moved, compressed or deleted.
pub fn session_key(path: &str) -> String {
    let (own, _) = session_of(path);
    let own = own.strip_suffix(".jsonl.zst").unwrap_or(own);
    let (folder, name) = own.rsplit_once('/').unwrap_or(("", own));
    if name.starts_with("rollout-") {
        if let Some(id) = name.len().checked_sub(36).and_then(|at| name.get(at..)) {
            return id.into();
        }
    }
    if name == "audit" {
        return folder.rsplit('/').next().unwrap_or(folder).into();
    }
    name.into()
}

/// The log of the session itself, also for one of its subagents.
pub fn main_log(path: &str) -> String {
    match session_of(path) {
        (parent, true) => format!("{parent}.jsonl"),
        _ => path.into(),
    }
}

/// Folders that hold projects, one folder each. `*` stands for any one name.
const PARENTS: [&str; 24] = [
    "~/Desktop",
    "~/Downloads",
    "~/Documents",
    "~/code",
    "~/Code",
    "~/dev",
    "~/Developer",
    "~/src",
    "~/git",
    "~/github",
    "~/GitHub",
    "~/repos",
    "~/projects",
    "~/Projects",
    "~/workspace",
    "~/Library/Mobile Documents/com~apple~CloudDocs",
    "~/Library/Mobile Documents/com~apple~CloudDocs/Documents",
    // Made by the apps of the same name.
    "~/Desktop/ChatGPT",
    "~/Desktop/Codex",
    "~/Downloads/ChatGPT",
    "~/Documents/ChatGPT",
    "~/Documents/Codex",
    "~/Library/Mobile Documents/com~apple~CloudDocs/Documents/ChatGPT",
    "~/.codex/worktrees/*",
];

/// Tells which project a working folder belongs to.
pub struct Places {
    pub home: String,
    parents: Vec<Vec<String>>,
}

impl Places {
    /// `own` adds folders of the person's own that hold projects.
    pub fn new(home: &Path, own: &[String]) -> Self {
        let home = compose(&home.to_string_lossy());
        let parents = PARENTS
            .into_iter()
            .chain(own.iter().map(String::as_str))
            .map(|path| {
                let path = compose(path.trim_end_matches('/'));
                let path = match path.strip_prefix('~') {
                    Some(rest) => format!("{home}{rest}"),
                    None => path,
                };
                path.split('/').map(str::to_string).collect()
            })
            .collect();
        Self { home, parents }
    }

    /// Display name and place of a working folder. Text only: looking at the folder
    /// itself would make macOS ask for access to it.
    pub fn project_of(&self, folder: Option<&str>) -> (String, String) {
        let Some(folder) = folder else {
            return (UNKNOWN.into(), String::new());
        };
        let folder = folder.split("/.claude/worktrees/").next().unwrap_or(folder);
        let folder = folder.trim_end_matches('/');
        if folder.is_empty()
            || folder.contains("/scratch-workspaces/")
            || folder.contains("/local-agent-mode-sessions/")
            || ["/private/tmp", "/tmp", "/private/var", "/var"]
                .iter()
                .any(|t| folder.starts_with(t))
        {
            return ("임시 작업 공간".into(), String::new());
        }
        // macOS stores some folder names with separated Korean letters.
        let folder = self.here(compose(folder));
        if folder == self.home {
            return ("홈 폴더".into(), "~".into());
        }
        let folder = self.root_of(&folder);
        let (place, name) = folder.rsplit_once('/').unwrap_or(("", folder));
        let place = match place.strip_prefix(&self.home) {
            Some(rest) => format!("~{rest}"),
            None => place.to_string(),
        };
        (name.into(), place)
    }

    /// A history from another computer names that computer's home folder.
    fn here(&self, folder: String) -> String {
        let rest = ["/Users/", "/home/"].iter().find_map(|homes| {
            let rest = folder.strip_prefix(homes)?;
            let user = rest.split('/').next()?;
            (user != "Shared").then(|| &rest[user.len()..])
        });
        match rest {
            Some(rest) => format!("{}{rest}", self.home),
            None => folder,
        }
    }

    /// A session opened in a subfolder still belongs to the project above it.
    fn root_of<'a>(&self, folder: &'a str) -> &'a str {
        let parts: Vec<&str> = folder.split('/').collect();
        let holds = |parent: &&Vec<String>| {
            parent.len() < parts.len() && parent.iter().zip(&parts).all(|(a, b)| a == "*" || a == b)
        };
        let deepest = self.parents.iter().filter(holds).map(Vec::len).max();
        // Elsewhere a visible folder in the home folder is a project itself.
        let in_home = || {
            let first = folder.strip_prefix(&self.home)?.strip_prefix('/')?;
            let settings = first.starts_with('.') || first.starts_with("Library/");
            (!settings).then(|| self.home.split('/').count())
        };
        match deepest.or_else(in_home) {
            Some(above) => {
                let length: usize = parts[..=above].iter().map(|p| p.len() + 1).sum();
                &folder[..length - 1]
            }
            None => folder,
        }
    }
}

/// Joins separated Hangul letters (NFD, as macOS file names have them).
pub fn compose(text: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    for c in text.chars() {
        let code = c as u32;
        let last = out.last().map_or(0, |c| *c as u32);
        let joined = match code {
            0x1161..=0x1175 if (0x1100..=0x1112).contains(&last) => {
                Some(0xac00 + ((last - 0x1100) * 21 + (code - 0x1161)) * 28)
            }
            0x11a8..=0x11c2
                if (0xac00..=0xd7a3).contains(&last) && (last - 0xac00).is_multiple_of(28) =>
            {
                Some(last + code - 0x11a7)
            }
            _ => None,
        };
        match joined.and_then(char::from_u32) {
            Some(joined) => *out.last_mut().unwrap() = joined,
            None => out.push(c),
        }
    }
    out.into_iter().collect()
}

/// The first working folder a log names. An escaped copy inside message text
/// reads `\"cwd\"` and does not match.
pub fn folder_in(path: &str) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut head = Vec::new();
    if path.ends_with(".zst") {
        let decoder = zstd::Decoder::new(file).ok()?;
        let _ = decoder.take(HEAD).read_to_end(&mut head);
    } else {
        file.take(HEAD).read_to_end(&mut head).ok()?;
    }
    folder_text(&head)
}

fn folder_text(head: &[u8]) -> Option<String> {
    let key = br#""cwd":"#;
    let at = memmem::find(head, key)? + key.len();
    serde_json::Deserializer::from_slice(&head[at..])
        .into_iter::<String>()
        .next()?
        .ok()
}

#[derive(Default)]
pub struct Folders(HashMap<String, Option<String>>);

impl Folders {
    pub fn of(&mut self, path: &str) -> Option<&str> {
        // A log that names no folder yet may do so later, so only a hit is kept.
        if self.0.get(path).is_none_or(Option::is_none) {
            self.0.insert(path.into(), folder_in(path));
        }
        self.0[path].as_deref()
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Line<'a> {
    #[serde(borrow)]
    r#type: Option<&'a str>,
    #[serde(borrow)]
    timestamp: Option<&'a str>,
    #[serde(borrow)]
    entrypoint: Option<&'a str>,
    #[serde(rename = "isSidechain")]
    side: bool,
    #[serde(rename = "isMeta")]
    meta: bool,
    #[serde(borrow)]
    message: Option<&'a RawValue>,
    #[serde(borrow)]
    payload: Option<&'a RawValue>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Inner<'a> {
    #[serde(borrow)]
    r#type: Option<&'a str>,
    #[serde(borrow)]
    stop_reason: Option<&'a str>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Turn {
    /// The agent finished at this time and a person started the session.
    Ended(i64),
    Running,
    Unknown,
}

fn millis(text: Option<&str>) -> Option<i64> {
    DateTime::parse_from_rfc3339(text?)
        .ok()
        .map(|t| t.timestamp_millis())
}

/// Reads backwards to the last record that says whose turn it is.
fn turn_in(tail: &[u8]) -> Turn {
    for raw in tail.rsplit(|b| *b == b'\n') {
        let Ok(line) = serde_json::from_slice::<Line>(raw) else {
            continue; // blank, or cut at the start of the tail
        };
        let inner = |raw: Option<&RawValue>| -> (String, String) {
            let inner: Inner = raw
                .and_then(|r| serde_json::from_str(r.get()).ok())
                .unwrap_or_default();
            let own = |t: Option<&str>| t.unwrap_or_default().to_string();
            (own(inner.r#type), own(inner.stop_reason))
        };
        if line.side || line.meta {
            continue;
        }
        match line.r#type {
            Some("assistant") => {
                let (_, stop) = inner(line.message);
                let ended = matches!(stop.as_str(), "end_turn" | "stop_sequence" | "max_tokens");
                let by_person = !line.entrypoint.is_some_and(|e| e.starts_with("sdk"));
                return match millis(line.timestamp) {
                    Some(at) if ended && by_person => Turn::Ended(at),
                    Some(_) if ended => Turn::Unknown,
                    _ => Turn::Running,
                };
            }
            Some("user") => return Turn::Running,
            Some("event_msg") => match inner(line.payload).0.as_str() {
                "task_complete" => {
                    return millis(line.timestamp).map_or(Turn::Unknown, Turn::Ended)
                }
                "task_started" | "user_message" => return Turn::Running,
                "turn_aborted" => return Turn::Unknown,
                _ => {}
            },
            _ => {}
        }
    }
    Turn::Unknown
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Named {
    custom_title: Option<String>,
    ai_title: Option<String>,
}

/// The last title in the log. A person's own title wins over a generated one. The
/// app repeats both every turn, and quotes inside message text are escaped, so a
/// plain search finds only real records.
fn title_in(tail: &[u8]) -> Option<String> {
    [r#""type":"custom-title""#, r#""type":"ai-title""#]
        .iter()
        .find_map(|key| {
            let at = memmem::rfind(tail, key.as_bytes())?;
            let start = memchr::memrchr(b'\n', &tail[..at]).map_or(0, |i| i + 1);
            let end = memchr::memchr(b'\n', &tail[at..]).map_or(tail.len(), |i| at + i);
            let named: Named = serde_json::from_slice(&tail[start..end]).ok()?;
            let title = named.custom_title.or(named.ai_title)?;
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            (!title.is_empty()).then_some(title)
        })
}

/// Codex keeps its titles in one index: session id -> latest name.
pub fn codex_titles(index: &Path) -> HashMap<String, String> {
    #[derive(Deserialize)]
    struct Entry {
        id: String,
        thread_name: String,
    }
    let text = std::fs::read_to_string(index).unwrap_or_default();
    text.lines()
        .filter_map(|line| serde_json::from_str::<Entry>(line).ok())
        .filter(|e| !e.thread_name.trim().is_empty())
        .map(|e| (e.id, e.thread_name.trim().to_string()))
        .collect()
}

pub struct Tail {
    pub turn: Turn,
    /// Time of the last write.
    pub written: i64,
    pub title: Option<String>,
}

pub fn tail_of(path: &Path) -> Option<Tail> {
    let mut file = File::open(path).ok()?;
    let info = file.metadata().ok()?;
    let written = info.modified().ok()?;
    let written = written
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as i64;
    let mut tail = Vec::new();
    file.seek(SeekFrom::Start(info.len().saturating_sub(TAIL)))
        .ok()?;
    file.take(TAIL).read_to_end(&mut tail).ok()?;
    Some(Tail {
        turn: turn_in(&tail),
        written,
        title: title_in(&tail),
    })
}

/// `helper_last` is the last request of any subagent.
pub fn activity(turn: Turn, written: i64, helper_last: Option<i64>, now: i64) -> Activity {
    let helping = helper_last.is_some_and(|at| now - at < 2 * 60_000);
    match turn {
        Turn::Ended(at) if helping && helper_last > Some(at) => Activity::Working,
        Turn::Ended(at) if now - at < PATIENCE => Activity::Waiting,
        Turn::Running if helping || now - written < SILENT => Activity::Working,
        _ => Activity::Quiet,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_become_projects() {
        let own = ["~/Desktop/작업", "~/Desktop/작업/products/"].map(String::from);
        let places = Places::new(Path::new("/Users/me"), &own);
        let name = |f: &str| places.project_of(Some(f));
        let shop = ("shop".to_string(), "~/code".to_string());
        assert_eq!(name("/Users/me/code/shop/.claude/worktrees/x/api"), shop);
        // The project's own folder and its subfolders are one project.
        for folder in ["shop", "shop/", "shop/api", "shop/web/src"] {
            assert_eq!(name(&format!("/Users/me/code/{folder}")), shop);
        }
        assert_eq!(name("/home/other/code/shop/api"), shop);
        assert_eq!(name("/Users/other").0, "홈 폴더");
        assert_eq!(name("/Users/Shared/shop").0, "shop");
        assert_eq!(name("/Users/me/shop/api"), ("shop".into(), "~".into()));
        assert_eq!(name("/Users/me/.config/tool").0, "tool");
        assert_eq!(name("/Volumes/disk/shop").0, "shop");
        assert_eq!(name("/Users/me").0, "홈 폴더");
        assert_eq!(
            name("/Users/me/Desktop/작업/products/shop/tests/x"),
            ("shop".into(), "~/Desktop/작업/products".into())
        );
        assert_eq!(
            name("/Users/me/Downloads/과제/06_코드"),
            ("과제".into(), "~/Downloads".into())
        );
        assert_eq!(name("/Users/me/Downloads").0, "Downloads");
        assert_eq!(name("/Users/me/Desktop/작업/blog/sub").0, "blog");
        assert_eq!(name("/Users/me/.codex/worktrees/0ff3/app/src").0, "app");
        assert_eq!(name("/").0, "임시 작업 공간");
        assert_eq!(name("/Users/me/Desktop/ChatGPT/메모/src").0, "메모");
        assert_eq!(name("/Users/me/Desktop/ChatGPT").0, "ChatGPT");
        assert_eq!(name("/private/tmp/a/b").0, "임시 작업 공간");
        // "사이트" as macOS stores it
        assert_eq!(
            name("/Users/me/\u{1109}\u{1161}\u{110b}\u{1175}\u{1110}\u{1173}").0,
            "사이트"
        );
        assert_eq!(compose("\u{1100}\u{1161}\u{11a8}a"), "각a");
        assert_eq!(places.project_of(None).0, "폴더 정보 없음");
    }

    #[test]
    fn a_quoted_folder_in_message_text_is_not_the_folder() {
        let head = br#"{"message":"say \"cwd\":\"/evil\" now"}
{"cwd":"/Users/me/a \"b\"","type":"user"}"#;
        assert_eq!(folder_text(head).as_deref(), Some("/Users/me/a \"b\""));
    }

    #[test]
    fn whose_turn_it_is() {
        let at = "2026-12-26T01:00:00Z";
        let ms = 1_798_246_800_000;
        let done = format!(
            r#"{{"type":"assistant","timestamp":"{at}","entrypoint":"cli","message":{{"stop_reason":"end_turn"}}}}"#
        );
        let tool = done.replace("end_turn", "tool_use");
        let user = r#"{"type":"user","message":{"content":"x"}}"#;
        let title = r#"{"type":"ai-title","title":"x"}"#;
        let codex = format!(
            r#"{{"type":"event_msg","timestamp":"{at}","payload":{{"type":"task_complete"}}}}"#
        );
        let turn = |lines: &[&str]| turn_in(lines.join("\n").as_bytes());
        assert_eq!(turn(&[user, &done, title, ""]), Turn::Ended(ms));
        assert_eq!(turn(&[&done, user]), Turn::Running);
        assert_eq!(turn(&[&done, &tool]), Turn::Running);
        assert_eq!(turn(&[&codex]), Turn::Ended(ms));
        assert_eq!(turn(&[&done.replace("cli", "sdk-py")]), Turn::Unknown);
        assert_eq!(turn(&[title]), Turn::Unknown);

        let minute = 60_000;
        let ended = Turn::Ended(ms);
        assert_eq!(activity(ended, ms, None, ms + minute), Activity::Waiting);
        assert_eq!(
            activity(ended, ms, Some(ms + minute), ms + 2 * minute),
            Activity::Working
        );
        assert_eq!(activity(ended, ms, None, ms + PATIENCE), Activity::Quiet);
        assert_eq!(
            activity(Turn::Running, ms, None, ms + 20 * minute),
            Activity::Quiet
        );
    }

    #[test]
    fn titles_prefer_the_persons_own() {
        let ai = r#"{"type":"ai-title","aiTitle":"처음 제목","sessionId":"x"}"#;
        let later = ai.replace("처음", "나중");
        let own = r#"{"type":"custom-title","customTitle":" 내  제목 ","sessionId":"x"}"#;
        let quoted = r#"{"type":"user","message":"\"type\":\"ai-title\",\"aiTitle\":\"가짜\""}"#;
        let title = |lines: &[&str]| title_in(lines.join("\n").as_bytes());
        assert_eq!(title(&[ai, &later, quoted]).as_deref(), Some("나중 제목"));
        assert_eq!(title(&[own, ai]).as_deref(), Some("내 제목"));
        assert_eq!(title(&[quoted]), None);
    }

    #[test]
    fn a_session_keeps_its_key_when_its_log_moves() {
        let id = "00000000-1111-7222-8333-444444444444";
        for path in [
            format!("/c/sessions/2026/01/02/rollout-2026-01-02T03-04-05-{id}.jsonl"),
            format!("/c/archived_sessions/rollout-2026-01-02T03-04-05-{id}.jsonl.zst"),
            format!("/p/-Users-me/{id}.jsonl"),
            format!("/p/-Users-me/{id}/subagents/agent-1.jsonl"),
            format!("/l/a/{id}/audit.jsonl"),
        ] {
            assert_eq!(session_key(&path), id, "{path}");
        }
        assert_eq!(main_log("/p/x/subagents/agent-1.jsonl"), "/p/x.jsonl");
    }

    #[test]
    fn subagents_belong_to_their_parent() {
        assert_eq!(session_of("/p/abc.jsonl"), ("/p/abc", false));
        assert_eq!(
            session_of("/p/abc/subagents/agent-1.jsonl"),
            ("/p/abc", true)
        );
    }
}

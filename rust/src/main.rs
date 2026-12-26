//! Local AI usage dashboard: serves the Nuri page and its data on loopback.

mod board;
mod index;
mod normalize;
mod pricing;
mod service;
mod sessions;
mod sync;
mod web;
mod year;

use board::{Boards, Input};
use chrono::{Duration as Span, Utc};
use index::{default_roots, schema, shown, UsageHistory, UsageIndex};
use nuri_api::{Board, Status, Year};
use pricing::Rates;
use serde_json::{json, Value};
use sessions::{Folders, Places};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use sync::CloudCopy;
use tiny_http::{Header, Method, Request, Response, Server};
use web::Web;

const REFRESH_EVERY: Duration = Duration::from_secs(4);
/// An incremental refresh is quick; waiting briefly returns it, not the last one.
const WAIT: Duration = Duration::from_secs(2);
/// Logs are read this often even when nobody opens the page: agents delete old ones.
const ALONE_EVERY: Duration = Duration::from_secs(3600);

struct State {
    board: Board,
    years: Vec<Year>,
    refreshing: bool,
    last: Option<Instant>,
}

/// The last board on disk, shown after a restart until the first refresh ends.
#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    index: String,
    board: Board,
}

struct Service {
    index: UsageIndex,
    history: Mutex<UsageHistory>,
    boards: Mutex<Boards>,
    rates: Rates,
    looked: Vec<String>,
    saved: PathBuf,
    sync: Option<Arc<CloudCopy>>,
    state: Mutex<State>,
    done: Condvar,
}

impl Service {
    fn new(
        index: UsageIndex,
        rates: Rates,
        sync: Option<Arc<CloudCopy>>,
        data: &Path,
        places: Places,
        looked: Vec<String>,
    ) -> Self {
        let saved = data.join("board.json");
        let board = std::fs::read(&saved)
            .ok()
            .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
            .filter(|s| s.index == schema(&rates))
            .map(|s| Board {
                status: Status::Loading,
                ..s.board
            });
        Self {
            index,
            history: Mutex::new(UsageHistory::new(data.join("usage-history.sqlite3"))),
            boards: Mutex::new(Boards::new(places)),
            rates,
            looked,
            saved,
            sync,
            state: Mutex::new(State {
                board: board.unwrap_or_default(),
                years: Vec::new(),
                refreshing: false,
                last: None,
            }),
            done: Condvar::new(),
        }
    }

    /// Starts a refresh when the last one is old, and waits for it up to `wait`.
    fn fresh(self: &Arc<Self>, force: bool, wait: Duration) -> MutexGuard<'_, State> {
        let mut state = self.state.lock().unwrap();
        if !state.refreshing && (force || state.last.is_none_or(|t| t.elapsed() > REFRESH_EVERY)) {
            state.refreshing = true;
            let service = Arc::clone(self);
            std::thread::spawn(move || service.refresh());
        }
        self.done
            .wait_timeout_while(state, wait, |s| s.refreshing)
            .unwrap()
            .0
    }

    fn refresh(&self) {
        let result = catch_unwind(AssertUnwindSafe(|| self.build()))
            .unwrap_or_else(|_| Err("panic during refresh".into()));
        let mut state = self.state.lock().unwrap();
        match result {
            Ok((board, years)) => (state.board, state.years) = (board, years),
            Err(e) => {
                eprintln!("{} refresh failed: {e}", Utc::now().to_rfc3339());
                state.board.status = Status::Stale;
            }
        }
        state.refreshing = false;
        state.last = Some(Instant::now());
        self.done.notify_all();
    }

    fn build(&self) -> index::Result<(Board, Vec<Year>)> {
        // A panic mid-refresh only loses the cache key; SQLite rolled back by itself.
        let mut history = self.history.lock().unwrap_or_else(|p| p.into_inner());
        history.take_back(&self.index, &self.rates)?;
        let (rows, counters, metrics) = self.index.refresh(&self.rates)?;
        let now = Utc::now();
        let recent = self
            .index
            .recent(&self.rates, now - Span::minutes(61), 20)?;
        history.save_if_due(&self.index, &self.rates, &mut Folders::default(), now)?;
        let input = Input {
            rows: &rows,
            recent: &recent,
            past: history.past(&self.rates)?,
            counters: &counters,
            metrics: &metrics,
            looked: &self.looked,
        };
        let mut boards = self.boards.lock().unwrap_or_else(|p| p.into_inner());
        let mut board = boards.build(&input, &self.index, &self.rates, now)?;
        if let Some(sync) = &self.sync {
            board.facts.cloud = sync.offer(&input.past.version, now.timestamp_millis());
        }
        // Session titles stay in memory: this file holds numbers and folder names.
        let saved = Saved {
            index: schema(&self.rates),
            board: Board {
                sessions: Vec::new(),
                ..board.clone()
            },
        };
        let temporary = self.saved.with_extension("tmp");
        sync::private(&temporary)?.write_all(&serde_json::to_vec(&saved)?)?;
        std::fs::rename(&temporary, &self.saved)?;
        Ok((board, boards.years()))
    }
}

type Reply = Response<std::io::Cursor<Vec<u8>>>;

fn reply(status: u16, mime: &str, body: Vec<u8>) -> Reply {
    let header = |k: &str, v: &str| Header::from_bytes(k, v).unwrap();
    Response::from_data(body)
        .with_status_code(status)
        .with_header(header("Content-Type", mime))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header(
            "Cache-Control",
            if mime.starts_with("application/json") {
                "no-store"
            } else {
                "no-cache"
            },
        ))
}

fn send_json(status: u16, value: &Value) -> Reply {
    reply(
        status,
        "application/json; charset=utf-8",
        value.to_string().into_bytes(),
    )
}

fn file(web: &Web, name: &str) -> Reply {
    match web.file(name) {
        Some((mime, body)) => reply(200, mime, body),
        None => send_json(404, &json!({"error": "not found"})),
    }
}

fn own_address(host: &str) -> bool {
    host == "127.0.0.1" || host == "localhost"
}

/// Blocks other sites' pages from reading usage through a rebound DNS name.
fn loopback_host(host: &str, port: u16) -> bool {
    let host = host.trim().to_ascii_lowercase();
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

fn route(request: &Request, service: &Arc<Service>, web: &Web, port: u16) -> Reply {
    if *request.method() != Method::Get {
        return send_json(405, &json!({"error": "method not allowed"}));
    }
    let (path, query) = request.url().split_once('?').unwrap_or((request.url(), ""));
    match path {
        "/" => file(web, "index.html"),
        "/api/health" => send_json(200, &json!({"ok": true})),
        "/api/board" | "/api/years" => {
            let host = request.headers().iter().find(|h| h.field.equiv("Host"));
            if !host.is_some_and(|h| loopback_host(h.value.as_str(), port)) {
                return send_json(403, &json!({"error": "forbidden"}));
            }
            let force = query.split('&').any(|p| p == "refresh=force");
            let state = service.fresh(force, WAIT);
            let body = if path == "/api/years" {
                serde_json::to_vec(&state.years)
            } else {
                serde_json::to_vec(&state.board)
            }
            .unwrap();
            drop(state);
            reply(200, "application/json; charset=utf-8", body)
        }
        // Bookmarks of the earlier versions.
        "/legacy" | "/v3" | "/v3/" | "/v4" | "/v4/" | "/v5" | "/v5/" | "/v6" | "/v6/" => {
            reply(302, "text/plain; charset=utf-8", Vec::new())
                .with_header(Header::from_bytes("Location", "/").unwrap())
        }
        _ => match path.strip_prefix("/static/") {
            Some(name) => file(web, name),
            None => send_json(404, &json!({"error": "not found"})),
        },
    }
}

const USAGE: &str = "\
ai-usage-dashboard [install] [선택 항목]

  install          macOS에 로그인할 때마다 저절로 켜지게 합니다
  --port 번호      기본은 8765
  --data-dir 폴더  기록을 둘 곳
  --root 폴더      화면 파일, 단가표, 설정을 이 폴더에서 읽습니다
  --once           집계 결과를 JSON으로 한 번 출력하고 끝냅니다";

/// Where this system keeps a program's own data.
fn usual_data(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Nuri")
    } else {
        home.join(".local/share/nuri")
    }
}

/// Folders of the person's own that hold projects, from `projects.json`.
fn own_places(settings: &Path) -> index::Result<Vec<String>> {
    let path = settings.join("projects.json");
    match std::fs::read(&path) {
        Ok(text) => {
            serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", path.display()).into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn run() -> index::Result<()> {
    let mut host = "127.0.0.1".to_string();
    let mut port = 8765u16;
    let mut root = None;
    let mut data = std::env::var_os("AI_USAGE_DATA_DIR").map(PathBuf::from);
    let (mut once, mut install) = (false, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} 뒤에 값이 필요합니다"));
        match arg.as_str() {
            // Kept for login items made earlier. There is no password, so no other
            // computer may ever connect.
            "--host" => host = value()?,
            "--port" => port = value()?.parse()?,
            "--root" => root = Some(PathBuf::from(value()?)),
            "--data-dir" => data = Some(value()?.into()),
            "--once" => once = true, // print one fresh snapshot and exit
            "install" => install = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(format!("모르는 선택 항목이에요: {arg}\n\n{USAGE}").into()),
        }
    }
    if !own_address(&host) {
        return Err(
            "이 컴퓨터에서만 볼 수 있어요. --host에는 127.0.0.1이나 localhost만 쓸 수 있습니다."
                .into(),
        );
    }
    // Started inside the project's own folder, it uses the files there.
    let here = Path::new("web/index.html").exists() && Path::new("rates.json").exists();
    let root = root.or_else(|| here.then(|| PathBuf::from(".")));
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
    let data = data.unwrap_or_else(|| {
        root.as_ref()
            .map_or_else(|| usual_data(&home), |r| r.join("data"))
    });
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&data)?;
    let data = std::fs::canonicalize(&data)?;
    if install {
        let mut arguments = vec!["--host".into(), host, "--port".into(), port.to_string()];
        for (name, path) in [("--data-dir", Some(&data)), ("--root", root.as_ref())] {
            if let Some(path) = path {
                let path = std::fs::canonicalize(path)?;
                arguments.extend([name.to_string(), path.to_string_lossy().into_owned()]);
            }
        }
        println!("{}", service::install(&home, &data, &arguments)?);
        return Ok(());
    }
    let settings = root.as_ref().unwrap_or(&data);
    let rates = Rates::load(settings)?;
    let places = Places::new(&home, &own_places(settings)?);
    // Printing one snapshot copies nothing.
    let sync = if once {
        None
    } else {
        CloudCopy::from(&settings.join("sync.json"), &data)?
    };
    let roots = default_roots(&home);
    let looked = shown(&roots, &home);
    let index = UsageIndex::new(data.join("usage-index.sqlite3"), roots);
    let service = Arc::new(Service::new(index, rates, sync, &data, places, looked));
    if once {
        println!("{}", serde_json::to_string(&service.build()?.0)?);
        return Ok(());
    }
    let server = Server::http((host.as_str(), port)).map_err(|e| {
        let busy = e
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::AddrInUse);
        if busy {
            format!(
                "{port}번 포트를 다른 프로그램이 쓰고 있어요. --port로 다른 번호를 골라 주세요."
            )
        } else {
            e.to_string()
        }
    })?;
    let (server, web) = (Arc::new(server), Arc::new(Web::new(root.as_deref())));
    println!("누리가 켜졌어요. 브라우저에서 http://{host}:{port} 를 여세요.");
    {
        let service = service.clone();
        std::thread::spawn(move || loop {
            drop(service.fresh(false, Duration::ZERO));
            std::thread::sleep(ALONE_EVERY);
        });
    }
    let workers: Vec<_> = (0..8)
        .map(|_| {
            let (server, service, web) = (server.clone(), service.clone(), web.clone());
            std::thread::spawn(move || loop {
                match server.recv() {
                    Ok(request) => {
                        let response = route(&request, &service, &web, port);
                        let _ = request.respond(response); // the browser may have left
                    }
                    Err(e) => eprintln!("accept failed: {e}"),
                }
            })
        })
        .collect();
    for worker in workers {
        let _ = worker.join();
    }
    Err("all workers stopped".into())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_hosts() {
        assert!(loopback_host("LocalHost:8765", 8765));
        assert!(!loopback_host("evil.example:8765", 8765));
        assert!(!loopback_host("127.0.0.1:80", 8765));
        assert!(own_address("127.0.0.1") && own_address("localhost"));
        for other in ["0.0.0.0", "::", "192.168.0.10", ""] {
            assert!(!own_address(other), "{other}");
        }
    }
}

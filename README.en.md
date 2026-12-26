# Nuri

[한국어](README.md)

Nuri is a dashboard for the usage records that Claude Code, Codex and Grok leave on your computer.
When a session is waiting for your answer, Nuri, the character in the middle, turns gold to let you know.
The server and the screens are written in Rust and run as a single program file.

![Nuri's first screen. On the left, a night sky where each star is one day of the past year, with a gold Nuri at its center. On the right, a line saying that two sessions are waiting for an answer, above today's cost](docs/now.webp)

The projects, sessions and amounts in these pictures are all invented.

- Everything is processed on your own computer. Nuri does not store your conversations, and it sends nothing anywhere except to a backup folder you set up yourself.
- It opens only on this computer. There is no password, so connections from other devices are refused.
- Past records stay even after an agent deletes its old logs.
- **The screens are in Korean only.** The [tables below](#screens) explain the words you will see.

## Getting started

Tested on macOS (Apple Silicon) with Rust 1.95. It has not been run on Linux yet, and Windows is not supported.

```bash
cargo install --git https://github.com/jaewon0502/ai-usage-dashboard ai-usage-dashboard
ai-usage-dashboard
```

Open <http://127.0.0.1:8765> in your browser. If you have a lot of logs, the first read takes about a minute.

| Command | What it does |
| --- | --- |
| `ai-usage-dashboard install` | Starts Nuri every time you log in to macOS, and prints the commands to start and stop it |
| `ai-usage-dashboard --port 9000` | Uses another port |
| `ai-usage-dashboard --once` | Prints the totals once as JSON |

## Screens

Press 1 to 6 to move between the screens.

| Key | Screen | What it shows |
| --- | --- | --- |
| 1 | 지금 (Now) | Nuri's sky, sessions waiting for you, working sessions, today's pace, the last 60 minutes, recent requests |
| 2 | 세션 (Sessions) | Sessions with their titles, grouped into your turn, working and resting, with 24 hours of activity |
| 3 | 흐름 (Flow) | A chart for the period you choose (also as a table), token breakdown, a calendar, use by weekday and hour |
| 4 | 프로젝트 (Projects) | Cost per working folder, 30-day trend, most used models, sessions from the last 24 hours |
| 5 | 모델 (Models) | Cost per model, average per million tokens, the prices applied, how things are counted |
| 6 | 결산 (Year in review) | A look back at each year: twelve months, the biggest jobs, projects, and how your models changed |

| Sessions | Projects |
| --- | --- |
| ![The sessions screen, a list split into two sessions waiting for you, two working and five resting](docs/sessions.webp) | ![The projects screen, with projects ordered by cost and the 30-day trend of the selected one](docs/projects.webp) |
| **Flow** | **Year in review** |
| ![The flow screen, with daily cost over seven days, token breakdown and a one-year calendar](docs/flow.webp) | ![The year in review, with the days worked and the cost in 2026, and twelve months drawn as moons](docs/years.webp) |

Words you will meet on the screens:

| Korean | Meaning |
| --- | --- |
| 내 차례 | Your turn: the session finished and is waiting for you |
| 일하는 중 | Working: the session is sending requests now |
| 쉬는 중 | Resting: it worked within the last 24 hours and has stopped |
| 평소 | Your usual cost by this time of day |
| 단가 없음 | No price known for this model |
| 만, 억 | Number units: 만 is 10,000 and 억 is 100 million, so 2,272만 is 22.72 million |

- **Nuri's sky** follows the layout of Cheonsang Yeolcha Bunyajido, a Korean star map from 1395. Each outer star is one
  day of the past year, and the seven circles run from Monday on the inside to Sunday on the outside. The inner ring is
  24 hours, and the moons are sessions.
- **Nuri turns gold only when something needs you**: a session is waiting for your answer, today's cost is above both
  1.5 times your usual and your usual plus $50, collection has stopped, a model with no known price was used, or the
  backup copy is more than a day behind.
- **Your usual (평소)** is the median cost by the same time of day, over the days with records in the last 14 days.
- **Your turn (내 차례)** means that the last entry in the log is the end of a turn, less than three hours ago. Nuri
  cannot tell whether you already archived the session in its app.

## How the numbers are made

- **The cost is not your bill.** It is the tokens in the logs multiplied by public API prices. Subscription fees, taxes
  and tool charges are not included.
- Nuri reads `~/.claude/projects`, `~/Library/Application Support/Claude/local-agent-mode-sessions`,
  `~/.codex/sessions`, `~/.codex/archived_sessions` and `~/.grok/logs`. It never changes the originals.
- A request is counted once, even if it was logged several times or its session was copied. Reasoning tokens and cached
  input are not added twice.
- Token counts look large because they include the cache that is read again on every request. The screens show it
  separately.
- Dates and times follow the time zone set on your computer.
- A model with no known price is marked 단가 없음 (no price) and is not counted as free.
- Usage on other devices and chats on the web or in apps are not included.

Price lists: [OpenAI](https://developers.openai.com/api/docs/pricing),
[Anthropic](https://platform.claude.com/docs/en/about-claude/pricing), [xAI](https://docs.x.ai/developers/pricing).

## Where the records are kept

On macOS, `~/Library/Application Support/Nuri`. On Linux, `~/.local/share/nuri`. You can change it with `--data-dir`.

| File | Contents |
| --- | --- |
| `usage-history.sqlite3` | Past records. Once the logs are gone, **this file is the only record**, so do not delete it |
| `usage-index.sqlite3`, `board.json` | Files that can be rebuilt from the logs |

The records hold token counts for each request, along with session titles and working folder names. They do not hold
your conversations. The server reads the logs every hour, even when no screen is open, and saves past records once a
day. Days older than seven days are frozen, so their totals do not shrink when the logs are deleted.

## Settings

All of these are optional. Put the file in the records folder (or the folder given with `--root`) and restart Nuri.

**`projects.json`**: the folders where you keep your projects. Common places such as `~/code`, `~/Desktop` and
`~/Documents` are already included. Each folder directly inside a listed folder counts as one project. `*` matches any
name.

```json
["~/work", "~/code/clients/*"]
```

**`sync.json`**: a folder for a copy of your records. If you name a Google Drive or iCloud folder, Nuri sends a copy
there once a day. A SQLite file that is in use can break inside a synced folder, so Nuri sends only a copy that has
passed a check. If the records are damaged or have shrunk, it sends nothing, so a good copy is never overwritten.

```json
{ "folder": "/Users/me/Library/CloudStorage/GoogleDrive-me@example.com/My Drive/Nuri backup" }
```

To restore, stop Nuri, put the copy in the records folder as `usage-history.sqlite3`, delete the `-wal` and `-shm` files
of the same name, and start Nuri again. This also works on a new computer, and brings back everything up to the day the
copy was made.

**`rates.json`**: the price list. Copy `rates.json` from this repository, edit it and update `verified_at`, and Nuri
recalculates all records with the new prices.

## Making changes

```bash
cd rust
cargo run --release -p nuri-pack           # tests, then builds the screens and the server into web/ and bin/
cargo run --release -p nuri-pack -- --ui   # screens only
```

Building the screens needs `rustup target add wasm32-unknown-unknown`.
A server started in this folder reads the files in `web/` directly, so after a change to the screens you only need to
reload the page.

| Location | Contents |
| --- | --- |
| `rust/src` | The server: reading logs (`index`, `normalize`), prices (`pricing`), sessions and folders (`sessions`), totals (`board`), year in review (`year`), copies (`sync`) |
| `rust/api` | Types shared by the server and the screens |
| `rust/ui` | The screens (Dioxus, WebAssembly). The sky is in `sky.rs` and Nuri is in `nuri.rs` |
| `rust/pack` | The build tool. It makes `web/nuri*.js` and `web/nuri_bg.wasm` |
| `web` | The files the browser receives. The styling is in `nuri.css` |

## License

MIT. The Nuri character comes from [orch](https://github.com/jaewon0502/agent-orchestrator).

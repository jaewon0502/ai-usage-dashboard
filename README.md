# 누리

[English](README.en.md)

Claude Code, Codex, Grok이 내 컴퓨터에 남긴 기록을 읽어 사용량을 보여 주는 대시보드입니다.
답을 기다리는 세션이 있으면 가운데의 누리가 금색으로 바뀌어 알려 줍니다.
서버와 화면을 모두 Rust로 만들었고, 프로그램 파일 하나로 실행됩니다.

![누리의 첫 화면. 왼쪽에는 지난 1년의 하루하루가 별로 박힌 하늘과 금색 누리가 있고, 오른쪽에는 세션 2개가 답을 기다린다는 말과 오늘 쓴 비용이 있다](docs/now.webp)

이 문서의 화면에 나오는 프로젝트, 세션, 금액은 모두 지어낸 것입니다.

- 모든 처리는 내 컴퓨터 안에서 합니다. 대화 내용은 저장하지 않고, 직접 설정한 백업 폴더 말고는 어디에도 보내지 않습니다.
- 이 컴퓨터에서만 열립니다. 비밀번호가 없어서 다른 기기의 접속은 받지 않습니다.
- 에이전트가 오래된 로그를 지워도 지난 기록은 남습니다.
- 화면은 한국어입니다.

## 시작하기

macOS(Apple Silicon)에서 Rust 1.95로 확인했습니다. Linux에서는 아직 실행해 보지 않았고, Windows는 지원하지 않습니다.

```bash
cargo install --git https://github.com/jaewon0502/ai-usage-dashboard ai-usage-dashboard
ai-usage-dashboard
```

브라우저에서 <http://127.0.0.1:8765>를 엽니다. 로그가 많으면 처음 읽는 데 1분쯤 걸립니다.

| 명령 | 하는 일 |
| --- | --- |
| `ai-usage-dashboard install` | macOS에 로그인할 때마다 켜지게 등록하고, 지금 켜고 끄는 명령을 알려 줍니다 |
| `ai-usage-dashboard --port 9000` | 다른 포트로 켭니다 |
| `ai-usage-dashboard --once` | 집계 결과를 JSON으로 한 번 출력합니다 |

## 화면

숫자 키 1~6으로 옮겨 다닙니다.

| 판 | 보여 주는 것 |
| --- | --- |
| 지금 | 누리의 하늘, 내 차례인 세션, 일하는 세션, 오늘의 속도, 최근 60분, 최근 요청 |
| 세션 | 제목이 붙은 세션을 내 차례, 일하는 중, 쉬는 중으로 나눈 목록과 24시간 활동 |
| 흐름 | 기간별 차트(표로도 볼 수 있음), 토큰 구성, 날짜별 달력, 요일과 시간별 사용 |
| 프로젝트 | 작업 폴더별 비용, 30일 추이, 많이 쓴 모델, 지난 24시간 세션 |
| 모델 | 모델별 비용과 100만 토큰당 평균, 적용한 단가, 집계 기준 |
| 결산 | 해마다 돌아보는 화면. 열두 달, 가장 큰 작업, 프로젝트, 모델이 바뀌어 온 길 |

| 세션 | 프로젝트 |
| --- | --- |
| ![세션 판. 내 차례 2개, 일하는 중 2개, 쉬는 중 5개로 나뉜 목록](docs/sessions.webp) | ![프로젝트 판. 비용이 큰 순서로 늘어놓은 프로젝트와 고른 프로젝트의 30일 추이](docs/projects.webp) |
| **흐름** | **결산** |
| ![흐름 판. 7일 동안의 날짜별 비용, 토큰 구성, 1년 달력](docs/flow.webp) | ![결산 판. 2026년에 함께 일한 날수와 비용, 달 모양으로 그린 열두 달](docs/years.webp) |

- **누리의 하늘**은 1395년의 별자리 지도 천상열차분야지도의 구성을 따릅니다. 바깥 별 하나가 지난 1년의 하루이고,
  일곱 동심원은 안쪽부터 월요일에서 일요일입니다. 안쪽 고리는 24시간이고, 달은 세션입니다.
- **누리는 볼 일이 있을 때만 금색**이 됩니다. 답을 기다리는 세션이 있을 때, 오늘 비용이 평소의 1.5배와 +$50을 모두
  넘을 때, 수집이 멈췄거나 단가 없는 모델을 썼을 때, 기록 사본이 하루 넘게 밀렸을 때입니다.
- **평소**는 최근 14일 가운데 기록이 있는 날들이 같은 시각까지 쓴 비용의 중앙값입니다.
- **내 차례**는 로그의 마지막 기록이 턴 종료이고 3시간이 지나지 않은 세션입니다. 앱에서 보관했는지는 알 수 없습니다.

## 숫자를 만드는 법

- **비용은 청구액이 아닙니다.** 로그에 남은 토큰에 공개 API 단가를 곱한 금액입니다. 구독료, 세금, 도구 사용료는 빠집니다.
- 읽는 곳은 `~/.claude/projects`, `~/Library/Application Support/Claude/local-agent-mode-sessions`,
  `~/.codex/sessions`, `~/.codex/archived_sessions`, `~/.grok/logs`입니다. 원본은 고치지 않습니다.
- 같은 요청이 여러 번 적히거나 세션을 복사해도 한 번만 셉니다. 추론 토큰과 캐시 입력을 이중으로 더하지 않습니다.
- 토큰에는 요청마다 다시 읽은 캐시가 들어 있어 숫자가 큽니다. 화면에서 나눠 보여 줍니다.
- 날짜와 시각은 컴퓨터에 설정된 시간대를 따릅니다.
- 단가를 모르는 모델은 0원으로 치지 않고 "단가 없음"으로 표시합니다.
- 다른 기기, 웹과 앱의 채팅은 들어 있지 않습니다.

가격표: [OpenAI](https://developers.openai.com/api/docs/pricing),
[Anthropic](https://platform.claude.com/docs/en/about-claude/pricing), [xAI](https://docs.x.ai/developers/pricing).

## 기록이 남는 곳

macOS는 `~/Library/Application Support/Nuri`, Linux는 `~/.local/share/nuri`입니다. `--data-dir`로 바꿀 수 있습니다.

| 파일 | 내용 |
| --- | --- |
| `usage-history.sqlite3` | 지난 기록. 로그가 지워진 뒤에는 **이 파일이 유일한 기록**이니 지우지 마세요 |
| `usage-index.sqlite3`, `board.json` | 로그에서 다시 만들 수 있는 파일 |

기록 파일에는 요청별 토큰 수와 함께 세션 제목과 작업 폴더 이름이 들어 있습니다. 대화 내용은 없습니다.
서버는 화면을 열지 않아도 한 시간마다 로그를 읽고, 하루에 한 번 지난 기록을 저장합니다.
7일이 지난 날짜는 고정해서 로그가 지워져도 합계가 줄지 않습니다.

## 설정

모두 선택 사항입니다. 기록 폴더(또는 `--root`로 준 폴더)에 파일을 두고 다시 켜면 됩니다.

**`projects.json`**: 프로젝트가 모여 있는 폴더 목록. `~/code`, `~/Desktop`, `~/Documents`처럼 흔한 곳은 이미 들어 있습니다.
여기 적은 폴더 바로 아래 폴더 하나를 프로젝트 하나로 봅니다. `*`는 아무 이름이나 뜻합니다.

```json
["~/회사", "~/code/clients/*"]
```

**`sync.json`**: 기록 사본을 둘 폴더. 구글 드라이브나 iCloud 폴더를 적으면 하루 한 번 사본을 보냅니다.
쓰는 중인 SQLite 파일을 동기화 폴더에 두면 깨질 수 있어 검사를 마친 사본만 보냅니다.
기록이 손상됐거나 줄었으면 보내지 않아 멀쩡한 사본을 덮어쓰지 않습니다.

```json
{ "folder": "/Users/me/Library/CloudStorage/GoogleDrive-me@example.com/내 드라이브/누리 백업" }
```

되살릴 때는 프로그램을 끄고, 사본을 기록 폴더에 `usage-history.sqlite3`로 넣고, 같은 이름의 `-wal`, `-shm` 파일을 지운 뒤 켭니다.
새 컴퓨터에서도 사본을 만든 날까지의 기록이 돌아옵니다.

**`rates.json`**: 단가표. 이 저장소의 `rates.json`을 복사해 고치고 `verified_at`도 바꾸면 모든 기록을 새 단가로 다시 계산합니다.

## 고치기

```bash
cd rust
cargo run --release -p nuri-pack           # 테스트, 화면과 서버 빌드. 결과는 web/과 bin/
cargo run --release -p nuri-pack -- --ui   # 화면만
```

화면을 빌드하려면 `rustup target add wasm32-unknown-unknown`이 필요합니다.
이 폴더에서 실행한 서버는 `web/`의 파일을 바로 읽으므로 화면만 고쳤을 때는 새로고침이면 됩니다.

| 위치 | 내용 |
| --- | --- |
| `rust/src` | 서버. 로그 읽기(`index`, `normalize`), 단가(`pricing`), 세션과 폴더(`sessions`), 집계(`board`), 결산(`year`), 사본(`sync`) |
| `rust/api` | 서버와 화면이 함께 쓰는 타입 |
| `rust/ui` | 화면(Dioxus, WebAssembly). 하늘은 `sky.rs`, 누리는 `nuri.rs` |
| `rust/pack` | 빌드 도구. `web/nuri*.js`와 `web/nuri_bg.wasm`은 이 도구가 만듭니다 |
| `web` | 브라우저가 받는 파일. 모양은 `nuri.css` |

## 라이선스

MIT. 누리 캐릭터는 [orch](https://github.com/jaewon0502/agent-orchestrator)에서 왔습니다.

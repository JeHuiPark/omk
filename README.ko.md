# omk (oh my knowledge)

[English](README.md) | **한국어**

AI 에이전트를 위한 독립형 로컬 지식 금고(Standalone Local Knowledge Vault) 스킬, MCP 볼트 서버(Vault Server), 세션 프록시(Session Proxy)입니다.

## 개요

`omk`는 AI 에이전트가 대화가 바뀌어도 로컬 지식을 저장, 검색, 재사용할 수 있게 돕습니다(**Proactive Grounding**). 외부 서드파티 패키지 의존성 없이 순수 Rust 표준 라이브러리와 OS 기본 `libsqlite3` 라이브러리만 링크해 단일 독립 바이너리로 빌드합니다. 사람이 직접 읽고 편집할 수 있는 Markdown 파일(단일 진실 공급원, SSOT)과 SQLite FTS5 검색 인덱스를 함께 사용합니다.

## 지원 플랫폼

- **macOS:** Apple Silicon (`aarch64-apple-darwin`) 및 Intel (`x86_64-apple-darwin`)
- **Linux:** x86_64 (`x86_64-unknown-linux-gnu`) 및 ARM64 (`aarch64-unknown-linux-gnu`)
- **Windows (WSL):** WSL 내부에서 Linux 바이너리를 사용하거나 소스에서 빌드할 수 있습니다. 네이티브 Windows는 지원하지 않습니다.

## 빠른 시작

### 방법 1: 사전 빌드 바이너리 사용 (권장)

[최신 GitHub Releases](https://github.com/JeHuiPark/omk/releases/latest)에서 본인 환경에 맞는 아카이브를 다운로드합니다.

릴리스 아카이브 파일명은 `omk-vX.Y.Z-<target>.tar.gz` 형식이며 다음 4개 타깃을 제공합니다:

- `aarch64-apple-darwin` (macOS Apple Silicon)
- `x86_64-apple-darwin` (macOS Intel)
- `x86_64-unknown-linux-gnu` (Linux x86_64)
- `aarch64-unknown-linux-gnu` (Linux ARM64)

`omk install`은 실행한 바이너리 경로를 MCP 설정에 기록합니다. 설치 명령을 실행하기 전에 `omk` 바이너리를 계속 보관할 디렉터리로 먼저 옮기십시오.

```bash
tar -xzf omk-vX.Y.Z-<target>.tar.gz
chmod +x ./omk
mkdir -p ~/.local/bin
mv ./omk ~/.local/bin/omk
~/.local/bin/omk install
```

### 방법 2: 소스에서 직접 빌드 (`make build`)

소스 빌드를 위해 다음 사전 도구를 먼저 설치합니다:

- Rust 및 Cargo `>= 1.78` (`Cargo.lock` v4 형식은 Cargo 1.78 이상 필요)
- `make`
- **macOS:** Xcode Command Line Tools (`xcode-select --install`)
- **Linux:** C 컴파일러 및 시스템 `libsqlite3` 개발 라이브러리 (Debian 또는 Ubuntu는 `build-essential`, `libsqlite3-dev`, `pkg-config`, Fedora 또는 RHEL은 `gcc`, `sqlite-devel`)

저장소를 복제한 뒤 릴리스 바이너리를 빌드하고 `omk install`을 실행합니다. `make build`는 컴파일 전에 `make doctor`를 자동으로 실행합니다.

```bash
git clone https://github.com/JeHuiPark/omk.git
cd omk
make build
./target/release/omk install
```

### 설치 확인

필요하면 `--harness` 옵션으로 특정 AI 하네스만 지정해 설치한 뒤, 로컬 금고와 데몬, 검색 불변식을 점검합니다:

```bash
# 선택 사항: 특정 하네스만 명시적으로 설치
# (claude-code, claude-desktop, cursor, gemini/antigravity, codex, opencode, windsurf, all)
omk install --harness claude-code,cursor

# 로컬 금고(Vault), 볼트 서버(omk daemon), 하네스 설정 점검
omk status
omk stats
omk bench --docs 3000 --turns 80
```

소스에서 빌드했고 `omk`를 `PATH`에 추가하지 않았다면 각 명령어 앞에 `./target/release/`를 붙여 실행합니다.

### `make build` 문제 해결

`make doctor`를 실행하면 OS, Cargo 버전, C 링커, 시스템 `libsqlite3` 라이브러리 상태를 점검합니다. 자주 발생하는 빌드 오류와 해결 방법은 다음과 같습니다:

- **`Cargo.lock` v4 오류 또는 구버전 Rust (`cargo < 1.78`):** `rustup update stable` 또는 `brew upgrade rust`로 Rust를 업그레이드합니다.
- **`cargo`를 찾을 수 없음:** [rustup.rs](https://rustup.rs)에서 `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`를 실행하거나, macOS에서는 `brew install rust`로 설치합니다.
- **macOS C 링커 누락 또는 Xcode Command Line Tools SDK 손상:** `xcode-select --install`을 실행합니다. macOS 업데이트 이후 오류가 발생했다면 `sudo xcode-select --reset`을 실행합니다.
- **Linux `cc` 또는 `libsqlite3` 누락:** Debian 또는 Ubuntu에서는 `sudo apt-get install -y build-essential libsqlite3-dev pkg-config`를, Fedora 또는 RHEL에서는 `sudo dnf install gcc sqlite-devel`을 실행합니다.

### 일상적인 사용 방식

1. **최초 1회 설치 (`omk install`).** 로컬에 설치된 AI 에이전트 하네스를 자동 감지해 기존 MCP 설정을 유지한 채 `omk` 서버를 병합하고 `SKILL.md`를 설치합니다.
2. **수동 CLI 호출 불필요.** 설치 이후에는 지식을 저장하거나 검색할 때 `omk` 명령을 직접 입력할 필요가 없습니다. AI 에이전트와 자연어로 대화하면 에이전트가 `~/.omk/vault` (`OMK_VAULT_DIR` 또는 `--vault <dir>`로 변경 가능)를 검색하고 새 의사결정을 저장합니다.
3. **언제든 상태 점검 및 유지보수.** `omk status`로 연동 상태를 확인하고, `omk stats`로 지연 시간과 검색 품질 지표를 조회합니다. `omk bench`로 9대 정적 불변식(`MET-STATIC-01..09`)과 워크로드 SLA를 검증하며, Markdown 파일을 직접 편집한 뒤에는 `omk reconcile`로 인덱스를 동기화합니다. 전체 CLI 옵션은 `omk --help`와 [`EPIC-CLI-01`](docs/requirements/features/EPIC-CLI-01.md), [`EPIC-OBS-01`](docs/requirements/features/EPIC-OBS-01.md), [`EPIC-PERF-01`](docs/requirements/features/EPIC-PERF-01.md)에서 확인할 수 있습니다.

## 문서 및 지식 맵

시스템 아키텍처, 프로토콜 규격, 세부 요구사항은 [`AGENTS.md`](AGENTS.md)에 등록된 단일 진실 공급원(SSOT) 문서를 참고하십시오:

- [`CONSTITUTION.md`](CONSTITUTION.md): 프로젝트 헌법, 핵심 설계 원칙, 거버넌스
- [`docs/architecture.md`](docs/architecture.md): Vault Server 및 Session Proxy IPC, CQRS 파이프라인, 스토리지 격리 아키텍처
- [`docs/protocol_spec.json`](docs/protocol_spec.json): MCP 및 JSON-RPC 2.0 도구 스키마와 에러 규격
- [`docs/requirements/index.md`](docs/requirements/index.md): 비즈니스 비전과 기능별 상세 요구사항(`EPIC-*`) 진입점

## 감사의 말

이 프로젝트는 [Andrej Karpathy의 LLM Wiki](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f) 아이디어에서 영감을 받았습니다.

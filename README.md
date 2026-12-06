# Task Board

A shared task board for a small team, written entirely in Rust. Members sign in with **passkeys** (no passwords) and work on one shared set of tasks: create, assign, comment, filter and sort. Each task can hold **Documents** and **Drawings** that its assignees edit together live, and that anyone can watch through a public share link.

Built with [Leptos](https://leptos.dev) 0.8 (server-side rendering with hydration) on [Axum](https://github.com/tokio-rs/axum) 0.8, with SQLite for storage.

## Features

- **Passkey sign-up and sign-in** with [webauthn-rs](https://github.com/kanidm/webauthn-rs). There are no passwords and no account recovery, so members can add a passkey for each device. Sessions are stored in SQLite and expire after 30 days without a visit.
- **Tasks** have a name, a description, a priority (Low, Medium or High), a status (New, Pending, In Progress or Complete), an optional due date and any number of assignees. A task that is past its due date and not Complete is marked **Overdue**.
- **One shared space:** every member sees every task. Only a task's creator can delete it.
- **Comments** on every task. Only the author can delete a comment, and nobody can edit one.
- **Filters and sort** by status, assignee (including "Me"), due date, priority and creation time. The view is kept in the page address, so it can be bookmarked or shared.
- **Artifacts:** each task can hold
  - **Documents**, written in Markdown, and
  - **Drawings**, whiteboard scenes whose shapes look drawn by hand in pencil.

  A task's assignees edit them together in real time (a [yrs](https://github.com/y-crdt/y-crdt) CRDT over WebSockets), and every member can watch. Documents download as `.md` and Drawings as `.png`.
- **Share links:** a public, read-only link to one artifact that anyone can watch live without signing in. Assignees can turn it off at any time.
- **Export:** any member can download a zip of every task, its comments and its artifacts.
- **Generated avatars** are drawn from the username in three styles (initials, a letter or a pattern) and several colors. There are no image uploads.
- **Responsive:** three columns on desktop, and one column on phones with a bottom bar. Nothing scrolls sideways down to 320 px wide.

## Tech stack

| Part | Choice |
| --- | --- |
| UI and server rendering | Leptos 0.8 (`ssr` and `hydrate`), compiled to WebAssembly for the browser |
| HTTP server | Axum 0.8, Tokio |
| Database | SQLite through sqlx 0.9, with migrations applied at startup |
| Sign-in | webauthn-rs (passkeys) and tower-sessions (sessions stored in SQLite) |
| Live editing | yrs (a Rust port of Yjs) over WebSockets |
| Drawing export | resvg, with a bundled handwriting font (Caveat) |
| Build tool | cargo-leptos 0.3.13 |

## Repository layout

```
code/                 the app (one crate, built for both server and browser)
  src/app/            pages and components (built for both sides)
  src/shared/         types and rules shared by both sides
  src/server/         server only: config, database, sessions, passkeys, services, live rooms
  migrations/         SQL migrations
  style/main.css      the stylesheet
  Dockerfile          multi-arch image (linux/amd64, linux/arm64)
  docker-compose.yml  example deployment stack
```

## Getting started

Requirements:

- Rust (stable) via [rustup](https://rustup.rs)
- GNU `make` (on Windows, the Makefile runs its recipes in PowerShell 7, `pwsh`)
- A browser that supports passkeys: a recent Chrome, Edge, Safari or Firefox

```sh
cd code
make setup   # installs the wasm target, rustfmt, clippy and cargo-leptos, and creates .env
make dev     # builds and serves with live reload
```

Open **http://localhost:3344** and sign up. Use `localhost`, not `127.0.0.1`, because passkeys are tied to the domain and the address must match `RP_ORIGIN` in `.env`. The database is created and migrated on the first start.

### Common commands (run in `code/`)

| Command | What it does |
| --- | --- |
| `make dev` | Runs the app with live reload |
| `make build` / `make run` | Builds the release version / builds and serves it |
| `make test` | Runs the service tests against an in-memory SQLite database |
| `make lint` | Checks formatting and runs clippy for both the server and browser builds; warnings are errors |
| `make db-reset` | Deletes the database, which is recreated on the next start |
| `make help` | Lists every target |

## Docker

```sh
cd code
make docker-local   # builds the image for this machine as andreytkach/task-board:local
make docker-run     # serves it at http://localhost:3344, with data in a Docker volume
```

The published image `andreytkach/task-board` runs on `linux/amd64` and `linux/arm64`. Keep `/data` (the SQLite database) on a volume. To serve the app on a real domain, use HTTPS and set `RP_ID`, `RP_ORIGIN` and `TZ`; see `code/docker-compose.yml` for an example.

## License

[MIT](LICENSE) © 2026 Andrii Tkach

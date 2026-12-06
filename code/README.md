# Task Board

A shared task board for a small team. Members sign in with **passkeys** (no passwords), and everyone works on one set of tasks: create, assign, comment, filter and sort. Each task can hold Documents and Drawings that its assignees edit together live. It's a full-stack Rust app: [Leptos](https://leptos.dev) renders pages on the server and hydrates them in the browser, on [Axum](https://github.com/tokio-rs/axum), with SQLite for storage.

## Features

- **Passkey sign-up and sign-in** with [webauthn-rs](https://github.com/kanidm/webauthn-rs). Sessions are stored in SQLite and last 30 days of inactivity. Every page except sign-in and sign-up needs a signed-in member, and the app returns you to the page you wanted after signing in.
- **Tasks** with a name, a description, a priority (Low, Medium, High), a status (New, Pending, In Progress, Complete) and an optional due date. Tasks past their due date and not Complete are marked **Overdue**. Any member can edit any task.
- **Assignees:** any number of members per task, shown as overlapping avatars in the list.
- **Comments** on each task, oldest first, showing how long ago each was posted. Only the author can delete a comment.
- **Deleting a task** is for its creator only, after a confirmation. The task's comments and assignments go with it.
- **Filters and sort:** filter by status and by assignee (including "Me"), and sort by newest, due date or priority. The view is kept in the page address, so it can be bookmarked or shared.
- **Profile:** your username and email, your avatar (drawn from your username in one of three styles and seven colors), and your passkeys. You can add a passkey for another device.
- **Artifacts:** a task can hold **Documents** (Markdown) and **Drawings** (whiteboard scenes whose shapes look drawn by hand in pencil). Only a task's assignees create, rename, edit or delete its artifacts. Every member can open them and watch changes arrive live.
- **Live editing:** each open artifact is a room on the server that holds a [yrs](https://github.com/y-crdt/y-crdt) CRDT document. Changes travel over a WebSocket, are applied and relayed to everyone else in the room, and are saved shortly afterwards. The room also shows who else has the artifact open.
- **Downloads:** a Document downloads as `.md`, and a Drawing is rendered to `.png` on the server with [resvg](https://github.com/linebender/resvg). Drawing text uses the bundled handwriting font Caveat, so the picture looks the same on every machine.
- **Share links:** an assignee can turn on a public, read-only link (`/s/{token}`) to one artifact. Anyone can watch it live without signing in, but can't edit or download it. Turning the link off disables that address permanently.
- **Export:** any member can download a zip of every task, with its comments and artifacts, as readable files. It's a snapshot to read and keep, not a backup to restore from.
- **Two layouts:** three columns on desktop, and a single column below 768 px with a bar at the bottom. Nothing scrolls sideways down to 320 px wide.

## Requirements

- Rust (stable, 1.88 or newer) via [rustup](https://rustup.rs)
- GNU `make`
- On Windows, PowerShell 7 (`pwsh`), which the Makefile uses there
- A browser with passkey support: a recent Chrome, Edge, Safari or Firefox

`make setup` installs the rest: the `wasm32-unknown-unknown` target, rustfmt, clippy and [cargo-leptos](https://github.com/leptos-rs/cargo-leptos) 0.3.13.

## Getting started

```sh
make setup   # tools, wasm target, and .env from .env.example
make dev     # build and serve with live reload
```

Open **http://localhost:3344**. Use `localhost`, not `127.0.0.1`: passkeys are tied to the domain and must match `RP_ORIGIN`. Then create an account on the sign-up page. Your browser will ask you to create a passkey.

The database is created and migrated on first start.

## Commands

Run these in this folder. `make help` lists them.

| Command | What it does |
| --- | --- |
| `make setup` | Install the tools and the wasm target; create `.env` from `.env.example` |
| `make dev` | Run with live reload (`cargo leptos watch`) |
| `make build` | Release build |
| `make run` | Build and serve the release build |
| `make test` | Run the tests (`cargo test --features ssr`) |
| `make lint` | Format check, plus clippy for the server and browser builds; warnings are errors |
| `make fmt` | Format the code |
| `make db-reset` | Delete the database; it's recreated on the next start. Stop the server first, because Windows keeps the file locked |
| `make clean` | Remove build output |

Run one test by name: `cargo test --features ssr <part of the name>`, for example `cargo test --features ssr passkey`.

A plain `cargo build` or `cargo check` builds neither side. Always pass `--features ssr` (server) or `--features hydrate --target wasm32-unknown-unknown` (browser).

## Configuration

Settings come from `.env`:

| Variable | Default | Meaning |
| --- | --- | --- |
| `DATABASE_PATH` | `data/task-board.db` | SQLite file; created with its folder if missing |
| `RP_ID` | `localhost` | Passkey domain (WebAuthn relying party id) |
| `RP_ORIGIN` | `http://localhost:3344` | The exact address browsers use |
| `LEPTOS_SITE_ADDR` | `127.0.0.1:3344` | Address and port the server listens on |
| `RUST_LOG` | `info,sqlx=warn` | Log filter |
| `TZ` | the machine's zone | Time zone of the `YYYYMMDD-HHMMSS-` prefix on downloads and exports, such as `Europe/Paris` |

To run anywhere other than `localhost`, serve over HTTPS and set `RP_ID` to the domain and `RP_ORIGIN` to the full address, such as `https://tasks.example.com`. Passkeys are bound to `RP_ID`, so changing it later makes existing passkeys stop working.

There is no account recovery: a member who loses every passkey can't sign in again. Add a second passkey from the profile page to be safe.

## Docker

The image `andreytkach/task-board` runs on `linux/amd64` and `linux/arm64` (a Raspberry Pi with a 64-bit OS). It needs Docker with Buildx; Docker Desktop has both. The build compiles everything on your machine's own architecture: the server binary is cross-compiled for arm64, so there's no slow emulated Rust build.

| Command | What it does |
| --- | --- |
| `make docker-build` | Builds for both platforms, tagged with the version from `Cargo.toml` and `latest`. Checks the build; keeps the result in the build cache only. |
| `make docker-local` | Builds for this machine only and loads it as `andreytkach/task-board:local`. |
| `make docker-run` | Runs the local image at http://localhost:3344, with its data in the `task-board-local` volume. |
| `make docker-push` | Builds for both platforms and pushes both tags. Run `docker login` first. |

In the container the database is `/data/task-board.db`: keep `/data` on a volume. Settings come only from environment variables (there is no `.env`). The image's defaults suit a local run; for a real domain set `RP_ID`, `RP_ORIGIN` and `TZ`.

`docker-compose.yml` is the stack for Portainer at https://tasks.devatk.org, served through a Cloudflare Tunnel that terminates HTTPS and points at the host's LAN IP on port 3344. The port is published on every interface for that reason, which serves plain HTTP on the LAN only; keep it closed on the router. To tighten it, run `cloudflared` as a container on a Docker network shared with the app, point the tunnel at `http://task-board:3344` and drop the published port. Passkeys made on `localhost` don't work on the real domain, so members sign up there again.

The image has a health check: `task-board --health-check` asks the running server's `/health` (which also queries the database) and exits 0 or 1, so `docker ps` and Portainer show healthy or unhealthy without curl in the image.

The Rust and Debian base images are pinned in the `Dockerfile` (`RUST_VERSION`, `DEBIAN_SLIM`), so rebuilding a commit gives the same image. Its comment says how to move them to newer tags.

## How it's built

One crate, compiled twice: with `ssr` for the server and with `hydrate` for the browser (WebAssembly).

```
src/
  main.rs       starts the server (server::run)
  lib.rs        the browser entry point (hydrate)
  app/          pages and components, built for both sides
  shared/       types and rules used by both sides
  server/       server only: config, database, sessions, passkeys, services
migrations/     SQL migrations, applied at startup
style/main.css  the stylesheet
public/         static files served as-is
```

- **Services** in `src/server/` (`members`, `tasks`, `comments`, `artifacts`) are plain async functions that take the database pool and the acting member. They hold all the rules: validation, who may delete what, and filtering. They know nothing about HTTP.
- **Server functions** in `src/app/` are thin wrappers. They check the session, call a service, and are served under `/api/...`.
- **Passkey steps** (sign-up, sign-in, add passkey) are start and finish pairs. The state in progress is kept in the visitor's server-side session.
- **Live rooms** (`server::rooms`) keep one yrs document in memory for each open artifact. They accept changes only from the task's current assignees and within size limits, then relay them and save them. `server::live` is the thin WebSocket adapter: `/api/artifacts/{id}/live` for members and `/api/share/{token}/live` for share-link viewers, who can only watch.
- **Plain HTTP routes:** `GET /api/artifacts/{id}/download` (`server::downloads`) and `GET /api/export` (`server::export`) save any open rooms first. Their file names start with a `YYYYMMDD-HHMMSS-` timestamp. `GET /health` checks the database.
- **Errors** are `shared::AppError`. Field errors show next to the form field. Internal errors are logged on the server and shown to the member only as a generic message.

## Tests

`make test` runs the service tests against a fresh in-memory SQLite database with the real migrations. The passkey flows run end to end with a software authenticator: sign-up, sign-in, adding a second passkey, and rejected or forged credentials. The live rooms are tested without sockets, through their connection channels: permissions, refused edits, relaying, saving, viewers and slow connections. There are also tests for artifact rules, downloads (including the PNG rendering) and the export zip. Pages and server functions aren't tested directly, since they only wrap the services.


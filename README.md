# App Runner

A lightweight Windows desktop launcher for Spring Boot (Maven) and TanStack Start apps.
Register a project folder as one app, give it one or more launch configurations (e.g. a Spring
Boot backend and a TanStack Start frontend, each with its own working sub-folder for monorepos,
settings and console), run them singly, all at once ("Run all"), or in cross-app groups, and
watch coloured, read-only console output. Stops every launched app when closed.

**Custom command** configurations run anything else from a project folder: a command line, a Python
module (`python -m quantengine.worker`) or script, or an npm/pnpm/yarn/bun script. They have a
working sub-folder, environment variables, an optional ready-regex, and a Python helper that finds
`.venv`/`venv` in the folder or its parents and activates it. On Windows each app runs in a job
object, so Stop (and closing the launcher) ends the whole process tree.

## Keeping apps running across restarts and updates
Off by default (apps stop when the launcher closes). Tick **Keep apps running** in the top bar and, after
the next launch, apps run in a small headless background host (`app-runner --host`, a copy of the exe kept
in `%APPDATA%\dev.apprunner.app\host`, so installing an update never hits a locked file). Closing the
launcher leaves them running; the next launch reattaches with their state and recent console output. The
update dialog then offers **Continue** (keep apps running) or **Terminate** (stop everything). The host
listens on a random loopback port with a token (`host.json`), exits by itself once idle, and is only
reused by launchers with the same protocol version; if a host of another version is found, the top bar
offers to terminate it (which stops its apps). One-off terminals are not kept. If the host crashes its
apps end with it and show as crashed.

## Stack
Tauri 2 (Rust) + React/TypeScript. Each app runs in a pseudo-terminal (ConPTY on Windows)
so Spring Boot and Vite colour themselves; output is rendered by xterm.js.

- `crates/runner-core` – data model, profiles, launch builder, config store, process manager (unit-tested, UI-free)
- `src-tauri` – thin Tauri shell exposing commands/events
- `src` – React UI

## Develop
Prerequisites: Rust, Node 20+, WebView2 (preinstalled on Windows 11).

```
npm install
npm run tauri dev      # run the app
cargo test -p runner-core
npm run tauri build    # NSIS installer in src-tauri/target/release/bundle
```

Config is stored in `%APPDATA%\dev.apprunner.app\apps.json`.

## Adding a profile
Profiles are data (`crates/runner-core/src/profiles.rs`): detection rules, launcher,
ready/URL regexes, default env and selector fields (port, select, multiselect, text, toggle),
each delivered to the app as an env var or a command-line argument.

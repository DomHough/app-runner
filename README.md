# App Runner

A lightweight Windows and macOS desktop launcher for Spring Boot (Maven) and TanStack Start apps.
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
the next launch, apps run in a small headless background host (`app-runner --host`, a copy of the launcher kept
in the app configuration directory, so installing an update can replace the launcher). Closing the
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
Prerequisites: Rust, Node 20+, WebView2 on Windows (preinstalled on Windows 11), and Xcode command-line tools on macOS.

```
npm install
npm run tauri dev      # run the app
cargo test -p runner-core
npm run tauri build    # optimized build and installer(s) in target/release/bundle
```

Config is stored in `%APPDATA%\dev.apprunner.app\apps.json` on Windows or `~/Library/Application Support/dev.apprunner.app/apps.json` on macOS.

## Adding a profile
Profiles are data (`crates/runner-core/src/profiles.rs`): detection rules, launcher,
ready/URL regexes, default env and selector fields (port, select, multiselect, text, toggle),
each delivered to the app as an env var or a command-line argument.


## Releases

Download the Windows x64 NSIS installer or universal macOS DMG from [GitHub Releases](https://github.com/DomHough/app-runner/releases).
The launcher defaults to **Production** releases. Select **Development** in the top bar if you want prereleases as well as production builds. Switching to Production from a development build offers the latest stable version, even when its version number is lower. Installation requires approval and a restart, with the same option to keep your background apps running.

The Release GitHub Actions workflow runs on pushes to the integration branch and builds and tests the exact pushed commit on Windows and macOS. It publishes a new version using the workflow run number:

- A feature or other branch merged into `main` (currently `master`) publishes `v0.1.<run>-dev` as a GitHub prerelease.
- The repository's `release` or `release/*` branch merged into `main`/`master` publishes `v0.1.<run>` as a production release.
- Direct pushes default to development. Use a pull request for promotion to production so GitHub records the source branch, including squash merges. You can also run the **Release** workflow manually on the default branch and select the channel.

Each release contains the installer, signed updater packages and a `latest.json` manifest for both platforms. A failed build never publishes a release. In-app updates use the manifest and verify each package and its version against the pinned Tauri public key. The workflow requires the repository secret `TAURI_SIGNING_PRIVATE_KEY` and, if the key has a password, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Keep a secure backup of the private key for future releases. Apple Developer ID signing and notarization can be configured separately for distribution outside this machine.

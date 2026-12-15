<p align="center">
  <img src="docs/assets/banner.jpg" width="100%" alt="Window Pinger: usage windows for your AI subscriptions, at a glance">
</p>

# Window Pinger

<p>
  <img alt="Windows" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows&logoColor=white">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-B7410E?logo=rust&logoColor=white">
  <img alt="Binary size" src="https://img.shields.io/badge/binary-~0.9%20MB-555">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-green">
</p>

**A tiny native Windows monitor for the 5-hour and weekly usage windows of your AI coding subscriptions.**

Subscriptions like ChatGPT (Codex), Claude and Google Antigravity give you rolling usage windows: a 5-hour window and a weekly one. The 5-hour window starts on your first message, so if you start it early you get a fresh window by the time you sit down to work. Window Pinger shows every window in one place, and with one click sends a tiny "reply OK" prompt to the accounts where that would help.

<p align="center">
  <img src="assets/monitor-preview.png" width="600" alt="Window Pinger showing remaining percentage and reset countdowns for Codex, Codex Proxy, Claude and Antigravity, with a Ping 2 accounts button">
  <br><sub>Demo mode (<code>--demo</code>): simulated readings, no network.</sub>
</p>

## Features

- **Four providers, one window**: Codex, Codex through a local [CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI) proxy, Claude Code, and Antigravity.
- **Remaining percentage and reset time** for both windows, as a countdown or as local clock times.
- **Opens instantly** with cached readings, then refreshes all four providers in parallel.
- **Ping only when it helps**: an account qualifies only if its 5-hour window is fresh or has at least 4h 45m left. Unknown, expired, exhausted or blocked readings never trigger a prompt.
- **Small and native**: Rust + Win32 GDI, about 0.9 MB, no tray service, no startup task, no web view.
- **Keyboard friendly**: Tab / Shift+Tab, Enter / Space, F5 to refresh, Esc to close.

## How it reads usage

```mermaid
flowchart LR
    W[Window Pinger] -->|app-server<br/>account/rateLimits/read| C[Codex CLI login]
    W -->|read-only HTTPS,<br/>pinned account| P[CLIProxyAPI :8317]
    W -->|get_usage<br/>control request| A[Claude Code login]
    W -->|agy usage --json| G[Antigravity CLI]
```

It reuses the sign-ins your CLIs already have. It never refreshes credentials, never follows redirects, and never writes account IDs or tokens to its cache. The display cache holds only percentages, timestamps and block flags, and readings older than a day are ignored.

## The ping rule

| 5-hour window | Ping? |
|---|---|
| Fresh (unused) | yes |
| Running, 4h 45m or more left | yes |
| Running, less than 4h 45m left | no: pinging would spend usage without moving the reset |
| Unknown, expired, exhausted or blocked | never |

The boundary is tested to the second ([`src/usage.rs`](src/usage.rs)). A 30-second guard stops duplicate runs, and a proxied ping is only sent when exactly one account owns the dedicated route, so a rate limit can never spill a request onto a different account (verified by [`tests/routing.py`](tests/routing.py)).

## Build and install

You need Rust (MSVC or GNU toolchain) and PowerShell 7.

```powershell
git clone https://github.com/sudoax0n/window-pinger.git
cd window-pinger
.\build.ps1      # cargo test + release build
.\install.ps1    # copies to %LOCALAPPDATA%\WindowPinger and adds a desktop shortcut
```

Command-line modes:

| Flag | What it does |
|---|---|
| `--monitor` (default) | Open the monitor |
| `--demo` | Fully simulated monitor, including the Ping button |
| `--check` | CLI readiness checks for every route |

Optional environment variables:

| Variable | Default |
|---|---|
| `WINDOW_PINGER_CODEX_EXE` | the Codex binary inside the global npm install |
| `WINDOW_PINGER_CPA_EXE` | any process named `cli-proxy-api.exe` listening on 127.0.0.1:8317 |

The proxy row is optional. [`pin-cpa.ps1`](pin-cpa.ps1) adds the dedicated `windowping/` model prefix to one CLIProxyAPI account and leaves every existing route untouched; `-Remove` undoes it.

## Tests

```powershell
cargo test                 # 12 unit tests, including the 4h 45m boundary
python tests/routing.py    # isolated CLIProxyAPI with fake keys: a 429 must not reroute
```

## Notes

- A ping is a real prompt and uses a little of your quota. The provider decides when a window starts.
- Existing provider terms, billing settings and limits still apply.
- Provider icons are from [Lobe Icons](https://github.com/lobehub/lobe-icons) under the MIT license ([`assets/icons/LICENSE`](assets/icons/LICENSE)).

## License

[MIT](LICENSE)

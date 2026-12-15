#![windows_subsystem = "windows"]
mod cpa;
mod monitor;
mod notice;
mod usage;

use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{JobObjects::*, Threading::*},
};
type Label = &'static str;
const NAMES: [Label; 4] = ["Codex", "Codex Proxy", "Claude", "Antigravity"];
const PROMPT: &str = "Hi. Reply only with OK. Do not use tools.";
const DONE: Label = "Replied OK";
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn read_json(path: &Path) -> Result<serde_json::Value, ()> {
    let bytes = fs::read(path).map_err(|_| ())?;
    serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes)).map_err(|_| ())
}
fn is_ok(msg: &str) -> bool {
    msg.trim()
        .trim_end_matches(['.', '!'])
        .eq_ignore_ascii_case("ok")
}
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn launch(cmd: &mut Command, limit: Duration) -> Result<String, Label> {
    run_child(cmd, limit, None)
}

// When speaking a control protocol, keep stdin open until the matching reply.
// The app server can discard pending requests on early EOF.
struct Control {
    input: String,
    matches: fn(&serde_json::Value) -> bool,
}
fn run_child(
    cmd: &mut Command,
    limit: Duration,
    control: Option<Control>,
) -> Result<String, Label> {
    let job = unsafe {
        let h = CreateJobObjectW(null(), null());
        if h.is_null() {
            return Err("Job unavailable");
        }
        let job = Handle(h);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&info) as u32,
        ) == 0
        {
            return Err("Job unavailable");
        }
        job
    };
    let mut child = cmd
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(if control.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not start")?;
    if unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle()) } == 0 {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Job unavailable");
    }
    let mut stdout = child.stdout.take().unwrap();
    let mut stdin = child.stdin.take();
    let reader = thread::spawn(move || {
        if let (Some(protocol), Some(mut pipe)) = (control, stdin.take()) {
            if pipe.write_all(protocol.input.as_bytes()).is_err() {
                return String::new();
            }
            let mut reply = String::new();
            for line in BufReader::new(stdout.by_ref().take(4 * 1024 * 1024))
                .lines()
                .map_while(Result::ok)
            {
                if serde_json::from_str(&line).is_ok_and(|v| (protocol.matches)(&v)) {
                    reply = line;
                    break;
                }
            }
            drop(pipe);
            let _ = std::io::copy(&mut stdout, &mut std::io::sink());
            return reply;
        }
        let mut data = vec![];
        let _ = stdout.by_ref().take(131072).read_to_end(&mut data);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        String::from_utf8_lossy(&data).into_owned()
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|_| "Process error")? {
            break status;
        }
        if start.elapsed() > limit {
            drop(job);
            let _ = child.wait();
            return Err("Timed out");
        }
        thread::sleep(Duration::from_millis(80));
    };
    drop(job);
    let text = reader.join().map_err(|_| "Read failed")?;
    if !status.success() {
        return Err("CLI failed");
    }
    Ok(text)
}
fn executable(i: usize, home: &Path) -> PathBuf {
    match i {
        0 => env::var_os("WINDOW_PINGER_CODEX_EXE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let npm = env::var_os("APPDATA")
                    .map(|a| PathBuf::from(a).join("npm"))
                    .unwrap_or_else(|| home.join("AppData/Roaming/npm"));
                npm.join(r"node_modules\@openai\codex\node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc\bin\codex.exe")
            }),
        2 => home.join(".local/bin/claude.exe"),
        _ => home.join("AppData/Local/agy/bin/agy.exe"),
    }
}
fn client(i: usize, home: &Path, dir: &Path) -> Command {
    let mut cmd = Command::new(executable(i, home));
    cmd.current_dir(dir).env("NO_COLOR", "1");
    for (name, _) in env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if [
            "ANTHROPIC_",
            "CLAUDE_",
            "OPENAI_",
            "CODEX_",
            "CLIPROXY_",
            "GROX_",
            "CPA_",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
        ]
        .iter()
        .any(|s| n.starts_with(s))
        {
            cmd.env_remove(name);
        }
    }
    if i == 0 {
        cmd.env("CODEX_HOME", home.join(".codex"));
    }
    if i == 2 {
        cmd.env("CLAUDE_CONFIG_DIR", home.join(".claude"));
    }
    cmd
}
fn args(i: usize) -> &'static [&'static str] {
    match i {
        0 => &[
            "exec",
            "--ignore-user-config",
            "--ignore-rules",
            "--ephemeral",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--color",
            "never",
            "-m",
            "gpt-6-luna",
            "-c",
            "model_reasoning_effort=\"low\"",
            "-c",
            "project_doc_max_bytes=0",
            "-c",
            "check_for_update_on_startup=false",
            PROMPT,
        ],
        2 => &[
            "--safe-mode",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--tools",
            "",
            "--model",
            "claude-haiku-5-5",
            "--effort",
            "low",
            "--output-format",
            "text",
            "--system-prompt",
            "Reply OK.",
            "-p",
            PROMPT,
        ],
        _ => &[
            "--model",
            "gemini-4-hydrogen-low",
            "--effort",
            "low",
            "--mode",
            "plan",
            "--disable-slash-commands",
            "--print-timeout",
            "55s",
            "--output-format",
            "text",
            "--print",
            PROMPT,
        ],
    }
}
fn route(
    i: usize,
    home: &Path,
    dir: &Path,
    verified: Option<&usage::Verified>,
) -> Result<Label, Label> {
    if i == 1 {
        return cpa::run(home, verified);
    }
    if !executable(i, home).is_file() {
        return Err("CLI missing");
    }
    if i == 0 {
        let data = read_json(&home.join(".codex/auth.json")).map_err(|_| "Sign in first")?;
        if verified.is_some_and(|v| data["tokens"]["account_id"] != v.account) {
            return Err("Account changed");
        }
        if data["auth_mode"] != "chatgpt" || !data["tokens"]["account_id"].is_string() {
            return Err("Check ChatGPT login");
        }
    }
    if i == 2 {
        let auth = launch(
            client(i, home, dir).args(["auth", "status", "--json"]),
            Duration::from_secs(30),
        )?;
        let v: serde_json::Value = serde_json::from_str(&auth).map_err(|_| "Check Claude login")?;
        if v["loggedIn"] != true
            || v["authMethod"] != "claude.ai"
            || v["apiProvider"] != "firstParty"
        {
            return Err("Check Claude login");
        }
    }
    if verified.is_none() {
        if i == 3 {
            let list = launch(client(i, home, dir).arg("models"), Duration::from_secs(60))?;
            if !list.contains("gemini-4-hydrogen-low") {
                return Err("Hydrogen unavailable");
            }
        }
        if i == 0 {
            let list =
                read_json(&home.join(".codex/models_cache.json")).map_err(|_| "No model cache")?;
            if !list["models"].as_array().is_some_and(|m| {
                m.iter().any(|v| {
                    v["slug"] == "gpt-6-luna"
                        && v["supported_reasoning_levels"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|x| x["effort"] == "low"))
                })
            }) {
                return Err("Luna not cached");
            }
        }
        return Ok("Ready");
    }
    verified.ok_or("Refresh needed")?.allow()?;
    let s = launch(client(i, home, dir).args(args(i)), Duration::from_secs(70))?;
    if is_ok(&s) {
        Ok(DONE)
    } else {
        Err("Unexpected reply")
    }
}
fn main() {
    let mode = env::args().nth(1).unwrap_or_default();
    if !matches!(
        mode.as_str(),
        "" | "--monitor" | "--ping" | "--check" | "--demo"
    ) {
        return;
    }
    let _lock = unsafe {
        let h = CreateMutexW(null(), 0, wide(r"Local\WindowPinger.SingleRun.1").as_ptr());
        if h.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            let wnd = windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(
                wide("WindowPingerMonitor").as_ptr(),
                null(),
            );
            if !wnd.is_null() {
                use windows_sys::Win32::UI::WindowsAndMessaging::*;
                ShowWindow(wnd, SW_RESTORE);
                SetForegroundWindow(wnd);
            }
            return;
        }
        Handle(h)
    };
    let Some(user) = env::var_os("USERPROFILE") else {
        return;
    };
    let home = PathBuf::from(user);
    let root = home.join("AppData/Local/WindowPinger");
    let dir = root.join("empty");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    if mode == "--check" {
        let report = thread::scope(|s| {
            let jobs = (0..4)
                .map(|i| {
                    let (h, d) = (&home, &dir);
                    s.spawn(move || {
                        format!(
                            "{}  {}\r\n",
                            NAMES[i],
                            route(i, h, d, None).unwrap_or_else(|e| e)
                        )
                    })
                })
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|j| j.join().unwrap_or_default())
                .collect::<String>()
        });
        let _ = fs::write(root.join("check.txt"), report);
        return;
    }
    monitor::run(&home, &root, &dir, mode == "--demo")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn billing_routes() {
        for (i, model) in [
            (0, "gpt-6-luna"),
            (2, "claude-haiku-5-5"),
            (3, "gemini-4-hydrogen-low"),
        ] {
            assert!(args(i).contains(&model));
            assert_eq!(args(i).last(), Some(&PROMPT));
            assert!(args(i).iter().any(|a| a.contains("low")));
        }
    }
    #[test]
    fn timeout_and_reply() {
        let mut command = Command::new("C:\\Windows\\System32\\cmd.exe");
        let r = launch(
            command.args(["/d", "/c", "echo OK"]),
            Duration::from_secs(5),
        )
        .unwrap();
        assert!(is_ok(&r));
        assert!(!is_ok("not OK"));
        let mut slow =
            Command::new("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        assert_eq!(
            launch(
                slow.args(["-NoProfile", "-Command", "Start-Sleep -Seconds 5"]),
                Duration::from_millis(300)
            ),
            Err("Timed out")
        )
    }
}

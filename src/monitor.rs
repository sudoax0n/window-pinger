use super::*;
use usage::{Reading, Window, now};

const WAIT: Label = "Checking…";
const SEND: Label = "Pinging…";
const PREVIEW: Label = "Demo OK";

#[derive(Default)]
pub struct Row {
    pub data: Option<Reading>,
    pub status: Option<Label>,
    pub live: bool,
    // Kept only in memory so a login switch cannot redirect a click.
    account: String,
}
impl Row {
    pub fn label(&self, t: i64) -> Label {
        if let Some(s) = self.status {
            return s;
        }
        if !self.live {
            return WAIT;
        }
        match self.data.map(|d| d.decision(t)) {
            Some(Ok(())) => "Ready",
            Some(Err(s)) => s,
            None => "Unavailable",
        }
    }
    fn eligible(&self, t: i64) -> bool {
        self.live && self.status.is_none() && self.data.is_some_and(|r| r.decision(t).is_ok())
    }
}
pub struct State {
    pub rows: [Row; 4],
    pub demo: bool,
    pub pending: usize,
    pub sending: bool,
    pub message: Option<Label>,
    pub cooldown: u64,
}
impl State {
    pub fn count(&self, t: i64) -> usize {
        self.rows.iter().filter(|r| r.eligible(t)).count()
    }
    pub fn can_ping(&self, t: i64) -> bool {
        self.pending == 0 && self.cooldown == 0 && self.count(t) > 0
    }
}
enum Event {
    Sending(usize, Reading),
    Finished(usize, Result<Reading, Label>, Option<Label>, String),
}

fn demo_reading(i: usize) -> Reading {
    let t = now();
    Reading {
        at: t,
        blocked: false,
        session: Window {
            remaining: [83., 97., 100., 64.][i],
            reset: [Some(t + 11680), Some(t + 17500), None, Some(t + 6600)][i],
        },
        weekly: Window {
            remaining: [61., 88., 37., 92.][i],
            reset: Some(t + [246000, 139000, 374500, 525600][i]),
        },
    }
}

fn start(state: &mut State, tx: &mpsc::Sender<Event>, home: &Path, dir: &Path, ping: bool) {
    let t = now();
    state.sending = ping;
    state.message = None;
    for (i, row) in state.rows.iter_mut().enumerate() {
        if ping && !row.eligible(t) {
            continue;
        }
        state.pending += 1;
        row.status = Some(WAIT);
        row.live = false;
        let (tx, home, dir, demo) = (tx.clone(), home.to_owned(), dir.to_owned(), state.demo);
        let expected = row.account.clone();
        thread::spawn(move || {
            if demo {
                thread::sleep(Duration::from_millis(280 + i as u64 * 95));
                let reading = demo_reading(i);
                if ping {
                    let _ = tx.send(Event::Sending(i, reading));
                    thread::sleep(Duration::from_millis(700));
                }
                let _ = tx.send(Event::Finished(
                    i,
                    Ok(reading),
                    ping.then_some(PREVIEW),
                    String::new(),
                ));
                return;
            }
            let (result, outcome, account) = match usage::fetch(i, &home, &dir) {
                Err(e) => (Err(e), None, String::new()),
                Ok(v) if ping && v.account != expected => {
                    (Err("Account changed"), None, String::new())
                }
                Ok(v) if !ping || v.allow().is_err() => (Ok(v.reading), None, v.account),
                Ok(v) => {
                    if tx.send(Event::Sending(i, v.reading)).is_err() {
                        return;
                    }
                    let status = route(i, &home, &dir, Some(&v)).unwrap_or_else(|e| e);
                    // Never retry an ambiguous prompt. Refresh numbers only after a definite reply.
                    let r = if status == DONE {
                        thread::sleep(Duration::from_millis(1200));
                        usage::fetch(i, &home, &dir).map(|v| v.reading)
                    } else {
                        Ok(v.reading)
                    };
                    (r, Some(status), v.account)
                }
            };
            let _ = tx.send(Event::Finished(i, result, outcome, account));
        });
    }
}
fn cooldown(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| 30u64.saturating_sub(t.elapsed().unwrap_or_default().as_secs()))
        .unwrap_or(0)
}
pub fn run(home: &Path, root: &Path, dir: &Path, demo: bool) {
    use notice::Action;
    let Some(mut panel) = notice::Panel::new(root) else {
        return;
    };
    let marker = root.join("last-start");
    let cache = root.join("usage.json");
    let cached: [Option<Reading>; 4] = if demo {
        [None; 4]
    } else {
        fs::read(&cache)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    };
    let mut state = State {
        rows: cached.map(|d| Row {
            data: d.filter(|v| (0..86400).contains(&now().saturating_sub(v.at))),
            ..Row::default()
        }),
        demo,
        pending: 0,
        sending: false,
        message: None,
        cooldown: if demo { 0 } else { cooldown(&marker) },
    };
    let (tx, rx) = mpsc::channel();
    start(&mut state, &tx, home, dir, false);
    let mut next = Instant::now();
    loop {
        let mut redraw = false;
        for event in rx.try_iter() {
            redraw = true;
            match event {
                Event::Sending(i, r) => {
                    state.rows[i].data = Some(r);
                    state.rows[i].status = Some(SEND);
                }
                Event::Finished(i, result, status, account) => {
                    let row = &mut state.rows[i];
                    row.account = account;
                    row.live = result.is_ok();
                    if let Ok(r) = result {
                        row.data = Some(r)
                    }
                    row.status = status.or_else(|| result.err());
                    state.pending -= 1;
                    if !demo {
                        // Cache contains only quota values and timestamps. It is display-only.
                        if let Ok(json) = serde_json::to_vec(&state.rows.each_ref().map(|r| r.data))
                        {
                            let _ = fs::write(&cache, json);
                        }
                    }
                    if state.pending == 0 && state.sending {
                        state.message = Some("Ping complete");
                        state.sending = false;
                        if !demo {
                            let report = state
                                .rows
                                .iter()
                                .enumerate()
                                .map(|(i, r)| format!("{}  {}\r\n", NAMES[i], r.label(now())))
                                .collect::<String>();
                            let _ = fs::write(root.join("last-run.txt"), report);
                        }
                    }
                }
            }
        }
        if Instant::now() >= next || redraw {
            if !demo {
                state.cooldown = cooldown(&marker)
            }
            panel.render(&state);
            next = Instant::now() + notice::next_change(&state, now());
        }
        match panel.pump(&state) {
            Action::Close => return,
            Action::Refresh if state.pending == 0 => {
                start(&mut state, &tx, home, dir, false);
                next = Instant::now();
            }
            Action::Ping if state.can_ping(now()) => {
                if !demo && (cooldown(&marker) > 0 || fs::write(&marker, b"").is_err()) {
                    state.message = Some("Ping blocked");
                } else {
                    start(&mut state, &tx, home, dir, true);
                }
                next = Instant::now();
            }
            _ => (),
        }
        let until_tick = next.saturating_duration_since(Instant::now());
        notice::wait(if state.pending > 0 {
            until_tick.min(Duration::from_millis(70))
        } else {
            until_tick
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_or_failed_rows_cannot_ping() {
        let mut row = Row {
            data: Some(demo_reading(2)),
            ..Row::default()
        };
        assert!(!row.eligible(now()));
        row.live = true;
        assert!(row.eligible(now()));
        row.status = Some(DONE);
        assert!(!row.eligible(now()));
    }
    #[test]
    fn refresh_and_cooldown_lock_the_button() {
        let mut state = State {
            rows: std::array::from_fn(|i| Row {
                data: Some(demo_reading(i)),
                live: true,
                ..Row::default()
            }),
            demo: false,
            pending: 0,
            sending: false,
            message: None,
            cooldown: 0,
        };
        assert!(state.can_ping(now()));
        state.pending = 1;
        assert!(!state.can_ping(now()));
        state.pending = 0;
        state.cooldown = 1;
        assert!(!state.can_ping(now()));
        state.cooldown = 0;
        assert!(!state.can_ping(now() + 301));
    }
    #[test]
    fn demo_pings_only_eligible_rows() {
        let mut state = State {
            rows: std::array::from_fn(|i| Row {
                data: Some(demo_reading(i)),
                live: true,
                status: None,
                account: String::new(),
            }),
            demo: true,
            pending: 0,
            sending: false,
            message: None,
            cooldown: 0,
        };
        let (tx, rx) = mpsc::channel();
        assert_eq!(state.count(now()), 2);
        start(&mut state, &tx, Path::new(""), Path::new(""), true);
        assert!(!state.can_ping(now()));
        assert_eq!(state.pending, 2);
        drop(tx);
        let mut ids: Vec<_> = rx
            .into_iter()
            .filter_map(|e| match e {
                Event::Finished(i, Ok(_), Some(PREVIEW), _) => Some(i),
                _ => None,
            })
            .collect();
        ids.sort();
        assert_eq!(ids, vec![1, 2]);
    }
}

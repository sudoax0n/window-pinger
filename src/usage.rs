use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const CUTOFF: i64 = 285 * 60;
const INVALID: Label = "No usage data";
pub fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct Window {
    pub remaining: f64,
    pub reset: Option<i64>,
}
#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct Reading {
    pub session: Window,
    pub weekly: Window,
    pub blocked: bool,
    pub at: i64,
}

// Only a provider read creates this type. A cached Reading can never authorize a prompt.
pub struct Verified {
    pub reading: Reading,
    pub account: String,
    received: Instant,
}
impl Verified {
    pub fn allow(&self) -> Result<(), Label> {
        if self.received.elapsed() > Duration::from_secs(60) {
            return Err("Refresh needed");
        }
        self.reading.decision(now())
    }
}
impl Reading {
    pub fn decision(&self, at: i64) -> Result<(), Label> {
        if self.weekly.remaining <= 0.0 {
            return Err("Weekly limit");
        }
        if self.blocked || self.session.remaining <= 0.0 {
            return Err("Limit reached");
        }
        if self.at > at || at - self.at > 300 {
            return Err("Refresh needed");
        }
        for (w, duration) in [(self.session, 18000), (self.weekly, 604800)] {
            if !(0.0..=100.0).contains(&w.remaining) {
                return Err(INVALID);
            }
            match w.reset {
                Some(t) if t <= at || t > at + duration + 60 => return Err("Refresh needed"),
                None if w.remaining != 100.0 => return Err(INVALID),
                _ => (),
            }
        }
        if self.session.reset.is_some_and(|t| t - at < CUTOFF) {
            return Err("Below 4h 45m");
        }
        Ok(())
    }
}

fn window(used: f64, reset: &Value) -> Result<Window, Label> {
    if !(0.0..=100.).contains(&used) {
        return Err(INVALID);
    }
    let reset = match reset {
        Value::Null if used == 0. => None,
        Value::String(s) => Some(
            OffsetDateTime::parse(s, &Rfc3339)
                .map_err(|_| INVALID)?
                .unix_timestamp(),
        ),
        _ => Some(reset.as_i64().filter(|t| *t > 0).ok_or(INVALID)?),
    };
    Ok(Window {
        remaining: 100. - used,
        reset,
    })
}
fn codex(data: &Value, proxy: bool) -> Result<Reading, Label> {
    let (limits, keys, width, percent, reset, scale) = if proxy {
        (
            &data["rate_limit"],
            ["primary_window", "secondary_window"],
            "limit_window_seconds",
            "used_percent",
            "reset_at",
            60,
        )
    } else {
        let group = &data["rateLimitsByLimitId"]["codex"];
        (
            if group.is_null() {
                &data["rateLimits"]
            } else {
                group
            },
            ["primary", "secondary"],
            "windowDurationMins",
            "usedPercent",
            "resetsAt",
            1,
        )
    };
    let bucket = |mins: i64| -> Result<Window, Label> {
        let b = keys
            .iter()
            .map(|k| &limits[*k])
            .find(|b| b[width].as_i64() == Some(mins * scale))
            .ok_or(INVALID)?;
        window(
            b[percent].as_f64().ok_or(INVALID)?,
            b.get(reset).ok_or(INVALID)?,
        )
    };
    let blocked = limits["allowed"] == false
        || limits["limit_reached"] == true
        || data["ordinaryUsageAllowed"] == false;
    Ok(Reading {
        session: bucket(300)?,
        weekly: bucket(10080)?,
        blocked,
        at: now(),
    })
}
fn claude(response: &Value) -> Result<Reading, Label> {
    let r = &response["response"]["response"];
    if r["rate_limits_available"] != true {
        return Err(INVALID);
    }
    let bucket = |key: &str| -> Result<Window, Label> {
        let b = &r["rate_limits"][key];
        window(
            b["utilization_precise"]
                .as_f64()
                .or_else(|| b["utilization"].as_f64())
                .ok_or(INVALID)?,
            b.get("resets_at").ok_or(INVALID)?,
        )
    };
    Ok(Reading {
        session: bucket("five_hour")?,
        weekly: bucket("seven_day")?,
        at: now(),
        blocked: ["five_hour", "seven_day"]
            .iter()
            .any(|k| !r["rate_limits"][*k]["locked_reason"].is_null()),
    })
}
fn antigravity(data: &Value) -> Result<Reading, Label> {
    if data["status"] != "SUCCESS" || data["command"]["name"] != "usage" {
        return Err(INVALID);
    }
    let groups = data["command"]["data"]["groups"]
        .as_array()
        .ok_or(INVALID)?;
    let bucket = |id: &str| -> Result<Window, Label> {
        let b = groups
            .iter()
            .filter_map(|g| g["buckets"].as_array())
            .flatten()
            .find(|b| b["id"] == id)
            .ok_or(INVALID)?;
        if b["disabled"] == true {
            return Err("Quota disabled");
        }
        window(
            100. - 100. * b["remaining_fraction"].as_f64().ok_or(INVALID)?,
            &b["reset_time"],
        )
    };
    Ok(Reading {
        session: bucket("gemini-5h")?,
        weekly: bucket("gemini-weekly")?,
        at: now(),
        blocked: false,
    })
}

fn control(
    cmd: &mut Command,
    requests: &[Value],
    matches: fn(&Value) -> bool,
) -> Result<Value, Label> {
    let input = requests.iter().map(|v| format!("{v}\n")).collect();
    let raw = run_child(
        cmd,
        Duration::from_secs(30),
        Some(Control { input, matches }),
    )?;
    serde_json::from_str(&raw).map_err(|_| INVALID)
}
pub fn fetch(i: usize, home: &Path, dir: &Path) -> Result<Verified, Label> {
    let (reading, account) = match i {
        0 => {
            let reply = control(
                client(0, home, dir).args([
                    "app-server",
                    "--listen",
                    "stdio://",
                    "-c",
                    "check_for_update_on_startup=false",
                ]),
                &[
                    json!({"method":"initialize","id":1,"params":{"clientInfo":{"name":"window_pinger","version":env!("CARGO_PKG_VERSION")}}}),
                    json!({"method":"initialized"}),
                    json!({"method":"account/rateLimits/read","id":2}),
                ],
                |v| v["id"] == 2,
            )?;
            let result = &reply["result"];
            let id = result["accountId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or("Check sign-in")?;
            (codex(result, false)?, id.to_owned())
        }
        1 => {
            let (data, id) = cpa::quota(home)?;
            (codex(&data, true)?, id)
        }
        2 => {
            let reply = control(
                client(2, home, dir).args([
                    "--safe-mode",
                    "--no-session-persistence",
                    "--strict-mcp-config",
                    "--tools",
                    "",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "-p",
                ]),
                &[
                    json!({"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}),
                    json!({"type":"control_request","request_id":"limits","request":{"subtype":"get_usage","skip_behaviors":true}}),
                ],
                |v| v["type"] == "control_response" && v["response"]["request_id"] == "limits",
            )?;
            (claude(&reply)?, String::new())
        }
        3 => {
            let raw = launch(
                client(3, home, dir).args(["usage", "--json"]),
                Duration::from_secs(60),
            )?;
            (
                antigravity(&serde_json::from_str(&raw).map_err(|_| INVALID)?)?,
                String::new(),
            )
        }
        _ => return Err(INVALID),
    };
    Ok(Verified {
        reading,
        account,
        received: Instant::now(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(seconds: i64) -> Reading {
        Reading {
            at: 100,
            session: Window {
                remaining: 80.,
                reset: Some(seconds + 100),
            },
            weekly: Window {
                remaining: 90.,
                reset: Some(500000),
            },
            blocked: false,
        }
    }
    #[test]
    fn exact_threshold() {
        for secs in [18000, 17940, 17400, 17100] {
            assert!(sample(secs).decision(100).is_ok())
        }
        for secs in [17099, 16900, 1, 0, -1] {
            assert!(sample(secs).decision(100).is_err())
        }
        assert!(sample(17100).decision(101).is_err());
        assert!(sample(18000).decision(401).is_err());
        let mut r = sample(18000);
        r.weekly.remaining = 0.;
        assert!(r.decision(100).is_err());
        r.weekly.remaining = 75.;
        r.blocked = true;
        assert!(r.decision(100).is_err());
        r.blocked = false;
        r.session.reset = None;
        assert!(r.decision(100).is_err());
        r.session.remaining = 100.;
        assert!(r.decision(100).is_ok());
    }
    #[test]
    fn direct_and_proxy_use_window_duration() {
        let a = json!({"rateLimits":{"secondary":{"usedPercent":7,"resetsAt":789,"windowDurationMins":300},"primary":{"usedPercent":20,"resetsAt":654,"windowDurationMins":10080}}});
        let b = json!({"rate_limit":{"primary_window":{"used_percent":7,"reset_at":789,"limit_window_seconds":18000},"secondary_window":{"used_percent":20,"reset_at":654,"limit_window_seconds":604800}}});
        for reading in [codex(&a, false), codex(&b, true)] {
            let r = reading.unwrap();
            assert_eq!(r.session.remaining, 93.);
            assert_eq!(r.weekly.remaining, 80.);
        }
        assert!(codex(&json!({}), true).is_err());
    }
    #[test]
    fn known_idle_vs_missing() {
        let mut a = json!({"response":{"response":{"rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":0,"resets_at":null},"seven_day":{"utilization":5,"resets_at":"2026-12-17T18:00:00.324509+00:00"}}}}});
        let r = claude(&a).unwrap();
        assert_eq!(r.session.reset, None);
        assert_eq!(r.weekly.reset, Some(1797530400));
        a["response"]["response"]["rate_limits"]["five_hour"] = json!({"utilization":0});
        assert!(claude(&a).is_err());
        assert!(window(0.1, &Value::Null).is_err());
        assert!(window(101., &json!(2)).is_err());
    }
    #[test]
    fn gemini_bucket_only() {
        let d = json!({"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"buckets":[
          {"id":"3p-5h","remaining_fraction":1},{"id":"gemini-5h","remaining_fraction":0.8,"reset_time":"2026-12-17T18:00:00Z"},{"id":"gemini-weekly","remaining_fraction":1}
        ]}]}}});
        assert_eq!(antigravity(&d).unwrap().session.remaining, 80.);
    }
}

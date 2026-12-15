use super::*;
use serde_json::{Value, json};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::CloseHandle,
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    },
    System::{Registry::*, Threading::*},
};
const ROUTE: &str = "windowping";
const MODEL: &str = "windowping/gpt-6-luna";
const URL: &str = "http://127.0.0.1:8317/v1";
const BLOCKED: &str = "Routing check failed";

fn key() -> Result<String, Label> {
    let mut buf = [0u16; 512];
    let mut n = std::mem::size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Environment").as_ptr(),
            wide("CLIPROXY_API_KEY").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut n,
        )
    };
    if status != 0 || n < 4 {
        return Err("Key unavailable");
    }
    String::from_utf16(&buf[..n as usize / 2 - 1]).map_err(|_| "Key unavailable")
}

// Never hand the Windows user key to an arbitrary server that happened to take port 8317.
fn listener() -> Result<u32, Label> {
    unsafe {
        let mut size = 0;
        GetExtendedTcpTable(null_mut(), &mut size, 0, 2, TCP_TABLE_OWNER_PID_LISTENER, 0);
        let mut table = vec![0u32; size as usize / 4 + 512];
        size = (table.len() * 4) as u32;
        if GetExtendedTcpTable(
            table.as_mut_ptr().cast(),
            &mut size,
            0,
            2,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        ) != 0
        {
            return Err("Port check failed");
        }
        let count = table[0] as usize;
        if count * std::mem::size_of::<MIB_TCPROW_OWNER_PID>() + 4 > size as usize {
            return Err(BLOCKED);
        }
        let rows =
            std::slice::from_raw_parts(table.as_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>(), count);
        let row = rows
            .iter()
            .find(|r| u16::from_be(r.dwLocalPort as u16) == 8317)
            .ok_or("Skipped · CPA off")?;
        if row.dwLocalAddr.to_ne_bytes() != [127, 0, 0, 1] {
            return Err("Unexpected listener");
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, row.dwOwningPid);
        if h.is_null() {
            return Err("Unknown listener");
        }
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 || !expected_server(&String::from_utf16_lossy(&path[..len as usize])) {
            return Err("Wrong server");
        }
        Ok(row.dwOwningPid)
    }
}

/// The listener on 8317 must be the CPA binary: the exact path in `WINDOW_PINGER_CPA_EXE`
/// when that is set, otherwise any executable named `cli-proxy-api.exe`.
fn expected_server(image: &str) -> bool {
    match std::env::var("WINDOW_PINGER_CPA_EXE") {
        Ok(want) if !want.trim().is_empty() => image.eq_ignore_ascii_case(want.trim()),
        _ => std::path::Path::new(image)
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("cli-proxy-api.exe")),
    }
}

fn pinned(records: &[Value], direct: &str) -> bool {
    let mut owners = records.iter().filter(|v| {
        v["prefix"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(ROUTE))
    });
    let Some(top) = owners.next() else {
        return false;
    };
    if owners.next().is_some()
        || top["type"] != "codex"
        || top["disabled"] != false
        || !top["account_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty() && id != direct)
    {
        return false;
    }
    let priority = |v: &Value| match &v["priority"] {
        Value::Null => Some(0),
        Value::String(s) => s.parse::<i64>().ok(),
        x => x.as_i64(),
    };
    priority(top) == Some(300)
        && records
            .iter()
            .filter(|v| v["type"] == "codex" && !std::ptr::eq(*v, top))
            .all(|v| priority(v).is_some_and(|n| n < 300))
}
fn owner(home: &Path) -> Result<Value, Label> {
    let dir = fs::read_dir(home.join(".cli-proxy-api")).map_err(|_| BLOCKED)?;
    let mut records = Vec::new();
    for item in dir {
        let path = item.map_err(|_| BLOCKED)?.path();
        if path
            .extension()
            .is_none_or(|x| !x.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let data = read_json(&path).map_err(|_| BLOCKED)?;
        records.push(data);
    }
    let direct = read_json(&home.join(".codex/auth.json")).ok();
    let id = direct
        .as_ref()
        .and_then(|v| v["tokens"]["account_id"].as_str())
        .unwrap_or("");
    if !id.is_empty() && pinned(&records, id) {
        records
            .into_iter()
            .find(|v| v["prefix"] == ROUTE)
            .ok_or(BLOCKED)
    } else {
        Err("Priority 300 unavailable")
    }
}
pub fn quota(home: &Path) -> Result<(Value, String), Label> {
    let pid = listener()?;
    let account = owner(home)?;
    let id = account["account_id"].as_str().ok_or(BLOCKED)?;
    let token = account["access_token"].as_str().ok_or("Check sign-in")?;
    let data = quota_get(id, token)?;
    if data["account_id"] != id || pid != listener()? || owner(home)?["account_id"] != id {
        return Err(BLOCKED);
    }
    Ok((data, id.to_owned()))
}

// Same per-account GET as CPA's usage page. No management password, token
// refresh, fallback account, redirects, browser cookies or configurable origin.
fn quota_get(id: &str, token: &str) -> Result<Value, Label> {
    use windows_sys::Win32::Networking::WinHttp::*;
    const ERR: Label = "Usage unavailable";
    if [id, token]
        .iter()
        .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_graphic()))
    {
        return Err(BLOCKED);
    }
    struct Http(HANDLE);
    impl Drop for Http {
        fn drop(&mut self) {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
    let handle = |h: HANDLE| if h.is_null() { Err(ERR) } else { Ok(Http(h)) };
    unsafe {
        let session = handle(WinHttpOpen(
            wide("WindowPinger/1.1").as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 8000) == 0 {
            return Err(ERR);
        }
        let conn = handle(WinHttpConnect(
            session.0,
            wide("chatgpt.com").as_ptr(),
            443,
            0,
        ))?;
        let request = handle(WinHttpOpenRequest(
            conn.0,
            wide("GET").as_ptr(),
            wide("/backend-api/wham/usage").as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let flags =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        let headers = wide(&format!(
            "Authorization: Bearer {token}\r\nChatGPT-Account-Id: {id}\r\nAccept: application/json\r\n"
        ));
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&flags as *const u32).cast(),
            4,
        ) == 0
            || WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                (headers.len() - 1) as u32,
                null(),
                0,
                0,
                0,
            ) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(ERR);
        }
        let mut status = 0u32;
        let mut size = 4;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return Err(ERR);
        }
        match status {
            200 => (),
            401 | 403 => return Err("Check sign-in"),
            429 => return Err("Rate limited"),
            _ => return Err(ERR),
        }
        let mut data = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut size = 0;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut size,
            ) == 0
            {
                return Err(ERR);
            }
            if size == 0 {
                break;
            }
            data.extend_from_slice(&buf[..size as usize]);
            if data.len() > 512 * 1024 {
                return Err(ERR);
            }
        }
        serde_json::from_slice(&data).map_err(|_| ERR)
    }
}
fn body() -> String {
    json!({"model":MODEL,"reasoning":{"effort":"low"},"stream":false,"store":false,
           "instructions":"Return just OK. Do not use tools.","input":[{"role":"user","content":[{"type":"input_text","text":"Hi"}]}]}).to_string()
}
fn answer(v: &Value) -> bool {
    v["status"] == "completed"
        && v["error"].is_null()
        && v["output"].as_array().is_some_and(|items| {
            items.iter().any(|i| {
                i["type"] == "message"
                    && i["content"].as_array().is_some_and(|parts| {
                        parts.iter().any(|p| {
                            p["type"] == "output_text" && p["text"].as_str().is_some_and(is_ok)
                        })
                    })
            })
        })
}
fn decode(mut r: ureq::http::Response<ureq::Body>) -> Result<Value, Label> {
    match r.status().as_u16() {
        200 => {}
        401 | 403 => return Err("Check sign-in"),
        429 => return Err("Rate limited"),
        _ => return Err("CPA request failed"),
    }
    let data = r
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| "Read failed")?;
    serde_json::from_str(&data).map_err(|_| "Unexpected reply")
}
pub fn run(home: &Path, checked: Option<&usage::Verified>) -> Result<Label, Label> {
    let pid = listener()?;
    let account = owner(home)?;
    let auth = format!("Bearer {}", key()?);
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_global(Some(Duration::from_secs(35)))
        .http_status_as_error(false)
        .build()
        .new_agent();
    let catalog = decode(
        agent
            .get(format!("{URL}/models"))
            .header("Authorization", &auth)
            .call()
            .map_err(|_| "CPA unavailable")?,
    )?;
    if !catalog["data"]
        .as_array()
        .is_some_and(|list| list.iter().any(|e| e["id"] == MODEL))
    {
        return Err("Pinned route missing");
    }
    let Some(checked) = checked else {
        return Ok("Route ready");
    };
    if pid != listener()?
        || account["account_id"] != checked.account
        || owner(home)?["account_id"] != checked.account
    {
        return Err(BLOCKED);
    }
    checked.allow()?;
    let v = decode(
        agent
            .post(format!("{URL}/responses"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .send(body().as_str())
            .map_err(|_| "No confirmation")?,
    )?;
    if answer(&v) {
        Ok("Replied OK")
    } else {
        Err("Unexpected reply")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fail_closed() {
        let a =
            json!({"prefix":ROUTE,"priority":300,"account_id":"a","type":"codex","disabled":false});
        let b = json!({"priority":"10","account_id":"b","type":"codex","disabled":false});
        assert!(pinned(&[a.clone(), b.clone()], "b"));
        assert!(!pinned(&[a.clone()], "a"));
        for (k, x) in [
            ("priority", json!(301)),
            ("priority", json!(300)),
            ("prefix", json!(ROUTE)),
            ("priority", json!("invalid")),
        ] {
            let mut other = b.clone();
            other[k] = x;
            assert!(!pinned(&[a.clone(), other], "b"));
        }
        let mut off = a.clone();
        off["disabled"] = json!(true);
        assert!(!pinned(&[off, b.clone()], "b"));
        assert!(!pinned(&[b], "b"));
    }
    #[test]
    fn fixed_route_and_reply() {
        let v: Value = serde_json::from_str(&body()).unwrap();
        assert_eq!(v["model"], "windowping/gpt-6-luna");
        assert_eq!(v["reasoning"]["effort"], "low");
        assert!(!answer(&json!({"status":"failed","output":[]})));
        assert!(answer(
            &json!({"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"OK"}]}]})
        ));
    }
}

use super::*;
use crate::{
    monitor::State,
    usage::{Window, now},
};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const W: i32 = 708;
const H: i32 = 444;
const ROW_START: i32 = 101;
const ROW_H: i32 = 67;
const BG: u32 = 0x161719;
const BAR: u32 = 0x131416;
const RULE: u32 = 0x2b2d2f;
const WHITE: u32 = 0xf0f1f1;
const TEXT: u32 = 0xc4c7ca;
const MUTED: u32 = 0x989ca2;
const FAINT: u32 = 0x777c83;
const GREEN: u32 = 0xc0f784;
const AMBER: u32 = 0xf3b579;
const MODELS: [Label; 4] = ["GPT-6 Luna", "Luna · CPA 300", "Haiku 5.5", "Hydrogen"];
#[derive(PartialEq, Eq, Clone, Copy, Default)]
pub enum Action {
    #[default]
    None,
    Refresh,
    Ping,
    Close,
    Minimize,
    Drag,
    TimeLeft,
    ResetAt,
    Row(usize),
}
use Action::*;
const CONTROLS: [(Action, i32, i32, i32, i32); 6] = [
    (Refresh, 549, 13, 34, 34),
    (Minimize, 601, 13, 40, 34),
    (Close, 646, 13, 40, 34),
    (TimeLeft, 24, 389, 92, 34),
    (ResetAt, 116, 389, 90, 34),
    (Ping, 505, 385, 179, 42),
];
const WM_MOUSELEAVE_ID: u32 = 0x02a3;

#[derive(Clone, Copy)]
enum Mark {
    Codex,
    Proxy,
    Claude,
    Antigravity,
    Signal,
    Broadcast,
    Refresh,
    Time,
    Close,
    Minimize,
    Ready,
    Skip,
    Done,
}
const MARKS: &[u8; 5 * 56 * 56 + 8 * 36 * 36] = include_bytes!("../assets/marks.bin");
const PROVIDERS: [Mark; 4] = [Mark::Codex, Mark::Proxy, Mark::Claude, Mark::Antigravity];
const TINT: [u32; 4] = [0xf0f2f4, 0x99bbff, 0xe88762, 0x7fb1fc];

#[derive(Clone, Copy)]
enum Style {
    Title,
    Heading,
    Name,
    Model,
    Percent,
    Timer,
    Status,
    Button,
}
const STYLES: [(i32, i32, &str); 8] = [
    (20, 600, "Segoe UI"),
    (11, 600, "Segoe UI"),
    (16, 600, "Segoe UI"),
    (13, 400, "Segoe UI"),
    (17, 600, "Segoe UI"),
    (12, 400, "JetBrainsMono NF"),
    (14, 500, "Segoe UI"),
    (15, 600, "Segoe UI"),
];

fn color(v: u32) -> u32 {
    v.swap_bytes() >> 8
}
fn mix(a: u32, b: u32, opacity: u8) -> u32 {
    let f = opacity as u32;
    let channel = |n: u32| ((((a >> n) & 255) * (255 - f) + ((b >> n) & 255) * f + 127) / 255) << n;
    channel(0) | channel(8) | channel(16)
}
fn local_time(sec: i64) -> Option<SYSTEMTIME> {
    let ticks = u64::try_from(sec.checked_add(11644473600)?)
        .ok()?
        .checked_mul(10000000)?;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
        {
            return Option::None;
        }
    }
    Some(local)
}
fn timer(w: Window, t: i64, absolute: bool) -> String {
    let Some(reset) = w.reset else {
        return "Fresh".into();
    };
    let sec = reset.saturating_sub(t);
    if sec <= 0 {
        return "Refresh".into();
    }
    if absolute && let Some(date) = local_time(reset) {
        let today = local_time(t).is_some_and(|d| {
            d.wDay == date.wDay && d.wMonth == date.wMonth && d.wYear == date.wYear
        });
        let day = if today {
            ""
        } else {
            ["Sun ", "Mon ", "Tue ", "Wed ", "Thu ", "Fri ", "Sat "][date.wDayOfWeek as usize]
        };
        return format!("{day}{:02}:{:02}", date.wHour, date.wMinute);
    }
    if sec >= 86400 {
        return format!("{}d {}h", sec / 86400, sec % 86400 / 3600);
    }
    if sec >= 3600 {
        return format!("{}h {:02}m", sec / 3600, sec % 3600 / 60);
    }
    if sec >= 60 {
        return format!("{}m", sec / 60);
    }
    format!("{sec}s")
}

// The clock advances only when a displayed minute, cooldown or decision can change.
pub fn next_change(state: &State, t: i64) -> Duration {
    let mut seconds = 60;
    if state.cooldown > 0 {
        return Duration::from_secs(1);
    }
    for row in &state.rows {
        let Some(r) = row.data else { continue };
        for deadline in [
            r.at.saturating_add(301),
            r.session
                .reset
                .unwrap_or(0)
                .saturating_sub(usage::CUTOFF - 1),
        ] {
            if deadline > t {
                seconds = seconds.min(deadline - t)
            }
        }
        if r.at <= t {
            seconds = seconds.min(60 - t.saturating_sub(r.at) % 60)
        }
        for reset in [r.session.reset, r.weekly.reset].into_iter().flatten() {
            let sec = reset.saturating_sub(t);
            if sec > 0 {
                seconds = seconds.min(if sec < 60 { 1 } else { sec % 60 + 1 })
            }
        }
    }
    Duration::from_secs(seconds as u64)
}
pub fn wait(duration: Duration) {
    // Wake promptly on mouse and keyboard input, even when the next timer is a minute away.
    unsafe {
        MsgWaitForMultipleObjectsEx(
            0,
            null(),
            duration.as_millis().clamp(1, 60000) as u32,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        );
    }
}
pub struct Panel {
    wnd: HWND,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    dpi: i32,
    w: i32,
    h: i32,
    fonts: [HFONT; 8],
    shown: bool,
    hover: Action,
    down: Action,
    focus: Action,
    absolute: bool,
    tracking: bool,
}
impl Panel {
    pub fn new(root: &Path) -> Option<Self> {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let mut rect = RECT::default();
            if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut rect as *mut RECT).cast(), 0) == 0 {
                return Option::None;
            }
            let dpi = (GetDpiForSystem() as i32)
                .min((rect.bottom - rect.top - 12) * 96 / H)
                .min((rect.right - rect.left - 12) * 96 / W)
                .max(48);
            let (w, h) = (W * dpi / 96, H * dpi / 96);
            let cls = wide("WindowPingerMonitor");
            let icon = LoadImageW(
                null_mut(),
                wide(&root.join("starlight.ico").to_string_lossy()).as_ptr(),
                IMAGE_ICON,
                64,
                64,
                LR_LOADFROMFILE,
            );
            let wc = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                lpszClassName: cls.as_ptr(),
                hIcon: icon,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                style: CS_DROPSHADOW,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Option::None;
            }
            let wnd = CreateWindowExW(
                WS_EX_APPWINDOW,
                cls.as_ptr(),
                wide("Window Pinger").as_ptr(),
                WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU,
                (rect.right + rect.left - w) / 2,
                (rect.bottom + rect.top - h) / 2,
                w,
                h,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            if wnd.is_null() {
                return Option::None;
            }
            SetWindowRgn(
                wnd,
                CreateRoundRectRgn(0, 0, w + 1, h + 1, dpi * 26 / 96, dpi * 26 / 96),
                0,
            );
            let display = GetDC(wnd);
            let dc = CreateCompatibleDC(display);
            let bmp = CreateCompatibleBitmap(display, w, h);
            ReleaseDC(wnd, display);
            let old = SelectObject(dc, bmp);
            SetBkMode(dc, TRANSPARENT as i32);
            SetStretchBltMode(dc, HALFTONE);
            let fonts = STYLES.map(|(size, weight, face)| {
                CreateFontW(
                    -((size * dpi + 48) / 96),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    wide(face).as_ptr(),
                )
            });
            Some(Self {
                wnd,
                dc,
                bmp,
                old,
                w,
                h,
                dpi,
                fonts,
                absolute: false,
                tracking: false,
                shown: false,
                hover: None,
                down: None,
                focus: None,
            })
        }
    }
    fn px(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    fn label(&self, s: &str, x: i32, y: i32, style: Style, ink: u32) {
        self.aligned(s, x, y, style, ink, DT_LEFT)
    }
    fn measure(&self, s: &str, style: Style) -> i32 {
        unsafe {
            let prev = SelectObject(self.dc, self.fonts[style as usize]);
            SetTextCharacterExtra(self.dc, 0);
            let mut sz = SIZE::default();
            let chars = wide(s);
            GetTextExtentPoint32W(self.dc, chars.as_ptr(), (chars.len() - 1) as i32, &mut sz);
            SelectObject(self.dc, prev);
            (sz.cx * 96 + self.dpi / 2) / self.dpi
        }
    }
    fn aligned(&self, s: &str, x: i32, y: i32, style: Style, ink: u32, align: u32) {
        unsafe {
            let prev = SelectObject(self.dc, self.fonts[style as usize]);
            let spacing = if matches!(style, Style::Heading) {
                self.px(1)
            } else {
                0
            };
            SetTextCharacterExtra(self.dc, spacing);
            SetTextColor(self.dc, color(ink));
            let mut r = RECT {
                top: self.px(y),
                bottom: self.h,
                left: if align == DT_LEFT { self.px(x) } else { 0 },
                right: if align == DT_LEFT {
                    self.w
                } else if align == DT_CENTER {
                    self.px(x) * 2
                } else {
                    self.px(x)
                },
            };
            let mut chars = wide(s);
            DrawTextW(
                self.dc,
                chars.as_mut_ptr(),
                -1,
                &mut r,
                DT_SINGLELINE | DT_NOPREFIX | align,
            );
            SelectObject(self.dc, prev);
        }
    }
    fn fill(&self, x: i32, y: i32, w: i32, h: i32, ink: u32) {
        unsafe {
            let brush = GetStockObject(DC_BRUSH);
            SetDCBrushColor(self.dc, color(ink));
            FillRect(
                self.dc,
                &RECT {
                    left: self.px(x),
                    top: self.px(y),
                    right: self.px(x + w),
                    bottom: self.px(y + h),
                },
                brush,
            );
        }
    }
    fn rounded(&self, x: i32, y: i32, w: i32, h: i32, r: i32, ink: u32) {
        unsafe {
            let brush = SelectObject(self.dc, GetStockObject(DC_BRUSH));
            SetDCBrushColor(self.dc, color(ink));
            let pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            RoundRect(
                self.dc,
                self.px(x),
                self.px(y),
                self.px(x + w) + 1,
                self.px(y + h) + 1,
                self.px(2 * r),
                self.px(2 * r),
            );
            SelectObject(self.dc, brush);
            SelectObject(self.dc, pen);
        }
    }
    fn mark(&self, id: Mark, x: i32, y: i32, size: i32, fg: u32, bg: u32) {
        let i = id as usize;
        let (n, offset) = if i < 5 {
            (56, i * 56 * 56)
        } else {
            (36, 5 * 56 * 56 + (i - 5) * 36 * 36)
        };
        let mut pixels = [0u32; 56 * 56];
        for (k, &a) in MARKS[offset..offset + n * n].iter().enumerate() {
            let ink = if matches!(id, Mark::Antigravity) {
                let u = (k % n) as i32;
                let stripe = [0x68a0ff, 0x68a0ff, 0x74db9d, 0xffd25d, 0xf0796a, 0xf0796a];
                let band = (u * 5 / 56) as usize;
                mix(
                    stripe[band],
                    stripe[band + 1],
                    (u * 5 % 56 * 255 / 56) as u8,
                )
            } else {
                fg
            };
            pixels[k] = mix(bg, ink, a)
        }
        let n = n as i32;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: n,
                biHeight: -n,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            StretchDIBits(
                self.dc,
                self.px(x),
                self.px(y),
                self.px(size),
                self.px(size),
                0,
                0,
                n,
                n,
                pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
    fn quota(&self, w: Option<Window>, x: i32, y: i32, t: i64, live: bool) {
        const WIDTH: i32 = 143;
        let ink = if live { WHITE } else { FAINT };
        let remaining = w.map(|v| v.remaining.clamp(0., 100.));
        let caption = match remaining {
            Some(n) if n > 0. && n < 1. => "<1%".into(),
            Some(n) if n < 100. && n > 99. => "99%".into(),
            Some(n) => format!("{n:.0}%"),
            _ => "—".into(),
        };
        let pct = remaining.unwrap_or_default();
        let low = pct < 15.0 && live;
        self.label(
            &caption,
            x,
            y - 22,
            Style::Percent,
            if low { AMBER } else { ink },
        );
        if let Some(w) = w {
            self.aligned(
                &timer(w, t, self.absolute),
                x + WIDTH,
                y - 17,
                Style::Timer,
                if live { MUTED } else { FAINT },
                DT_RIGHT,
            );
        }
        // A partial segment keeps small non-zero balances visible.
        let meter = if !live {
            0x56595e
        } else if low {
            AMBER
        } else {
            0xced2d5
        };
        for j in 0..36 {
            let coverage = (pct * 0.36 - j as f64).clamp(0., 1.);
            let intensity = if coverage > 0. {
                (coverage * 255.).round().max(70.) as u8
            } else {
                0
            };
            self.fill(x + 4 * j, y + 9, 3, 9, mix(0x36383d, meter, intensity));
        }
    }
    fn status(&self, s: Label, y: i32) {
        let (mark, ink, caption) = match s {
            "Ready" => (Mark::Ready, GREEN, s),
            "Demo OK" | DONE => (Mark::Done, GREEN, s),
            "Below 4h 45m" => (Mark::Skip, MUTED, "Skip"),
            "Checking…" | "Pinging…" => (Mark::Time, MUTED, s),
            "Skipped · CPA off" => (Mark::Skip, MUTED, "CPA off"),
            "Refresh needed" => (Mark::Refresh, AMBER, "Refresh"),
            "Priority 300 unavailable" | "Routing check failed" | "Pinned route missing" => {
                (Mark::Skip, AMBER, "Route off")
            }
            "Usage unavailable" | "No usage data" | "CPA unavailable" => {
                (Mark::Skip, AMBER, "Unavailable")
            }
            "Check sign-in" | "Sign in first" | "Check Claude login" | "Check ChatGPT login" => {
                (Mark::Skip, AMBER, "Sign in")
            }
            _ => (Mark::Skip, AMBER, s),
        };
        if self.measure(caption, Style::Status) <= 85 {
            self.mark(mark, 584, y - 6, 13, ink, BG);
            self.label(caption, 604, y - 10, Style::Status, ink);
        } else {
            self.label(caption, 574, y - 9, Style::Model, ink);
        }
    }
    fn button(&self, id: Action, state: &State, t: i64) {
        let (_, x, y, w, h) = CONTROLS.into_iter().find(|c| c.0 == id).unwrap();
        let enabled = match id {
            Refresh => state.pending == 0,
            Ping => state.can_ping(t),
            _ => true,
        };
        let hovered = self.hover == id && enabled;
        let pressed = self.down == id && hovered;
        let focus = self.focus == id;
        if focus {
            self.rounded(x - 2, y - 2, w + 4, h + 4, 9, 0x80a5c1)
        }
        match id {
            Ping => {
                let fill = if !enabled {
                    0x282b2e
                } else if pressed {
                    0xa5d970
                } else if hovered {
                    0xd2ffa7
                } else {
                    GREEN
                };
                self.rounded(x, y, w, h, 8, fill);
                let ink = if enabled { 0x182410 } else { MUTED };
                let count = state.count(t);
                let text: String = if state.sending {
                    "Pinging…".into()
                } else if state.cooldown > 0 {
                    format!("Wait {}s", state.cooldown)
                } else if state.pending > 0 {
                    "Checking…".into()
                } else if count == 0 {
                    "Ping".into()
                } else if count == 1 {
                    "Ping 1 account".into()
                } else {
                    format!("Ping {count} accounts")
                };
                let start = x + (w - 29 - self.measure(&text, Style::Button)) / 2;
                self.mark(Mark::Broadcast, start, y + 11, 20, ink, fill);
                self.label(&text, start + 29, y + 10, Style::Button, ink);
            }
            TimeLeft | ResetAt => {
                let active = (id == ResetAt) == self.absolute;
                let fill = if active {
                    0x34363a
                } else if hovered {
                    0x232527
                } else {
                    0x1b1d20
                };
                self.rounded(x, y, w, h, 6, fill);
                let label = if id == TimeLeft {
                    "Time left"
                } else {
                    "Resets at"
                };
                self.aligned(
                    label,
                    x + w / 2,
                    y + 7,
                    Style::Status,
                    if active || hovered { WHITE } else { MUTED },
                    DT_CENTER,
                );
            }
            _ => {
                let fill = if hovered && id == Close {
                    0xac3847
                } else if pressed {
                    0x44464a
                } else if hovered {
                    0x2c2e32
                } else {
                    BG
                };
                if hovered || focus {
                    self.rounded(x, y, w, h, 6, fill)
                }
                let (mark, size) = match id {
                    Refresh => (Mark::Refresh, 19),
                    Close => (Mark::Close, 17),
                    _ => (Mark::Minimize, 17),
                };
                self.mark(
                    mark,
                    x + (w - size) / 2,
                    y + (h - size) / 2,
                    size,
                    if hovered {
                        WHITE
                    } else if enabled {
                        TEXT
                    } else {
                        FAINT
                    },
                    fill,
                );
            }
        }
    }
    fn show(&self) {
        unsafe {
            let dc = GetDC(self.wnd);
            BitBlt(dc, 0, 0, self.w, self.h, self.dc, 0, 0, SRCCOPY);
            ReleaseDC(self.wnd, dc);
        }
    }
    pub fn render(&mut self, state: &State) {
        if self.shown && unsafe { IsIconic(self.wnd) != 0 } {
            return;
        }
        let t = now();
        self.fill(0, 0, W, H, BG);
        self.mark(Mark::Signal, 24, 16, 28, GREEN, BG);
        self.label("Window Pinger", 62, 15, Style::Title, WHITE);
        let last = state
            .rows
            .iter()
            .filter(|r| r.live)
            .filter_map(|r| r.data.map(|v| v.at))
            .max()
            .unwrap_or_default();
        let sub = if state.demo {
            "Demo data".into()
        } else if state.sending {
            "Pinging…".into()
        } else if state.pending > 0 {
            format!("{} of 4 checked", 4 - state.pending)
        } else if last == 0 {
            "Refresh to retry".into()
        } else if t - last < 60 {
            "Updated just now".into()
        } else {
            format!("Updated {} min ago", (t - last) / 60)
        };
        self.aligned(&sub, 537, 21, Style::Model, MUTED, DT_RIGHT);
        self.fill(592, 20, 1, 20, 0x35363a);
        self.fill(0, 60, W, 1, RULE);
        for (x, title) in [
            (26, "ACCOUNT"),
            (224, "5H REMAINING"),
            (403, "7D REMAINING"),
            (585, "PING"),
        ] {
            self.label(title, x, 76, Style::Heading, MUTED);
        }
        for (i, row) in state.rows.iter().enumerate() {
            let y = ROW_START + ROW_H * i as i32 + ROW_H / 2;
            if i > 0 {
                self.fill(25, y - ROW_H / 2, W - 50, 1, RULE)
            }
            self.mark(PROVIDERS[i], 26, y - 14, 28, TINT[i], BG);
            self.label(NAMES[i], 68, y - 23, Style::Name, WHITE);
            self.label(
                if !row.live && row.data.is_some() {
                    "Cached"
                } else {
                    MODELS[i]
                },
                68,
                y + 1,
                Style::Model,
                MUTED,
            );
            self.quota(row.data.map(|r| r.session), 224, y, t, row.live);
            self.quota(row.data.map(|r| r.weekly), 403, y, t, row.live);
            self.status(row.label(t), y);
        }
        self.fill(0, 369, W, 1, 0x303134);
        self.fill(0, 370, W, H - 370, BAR);
        self.rounded(22, 387, 186, 38, 8, 0x2c2e31);
        self.rounded(23, 388, 184, 36, 7, 0x1b1d20);
        let hint = if let Row(i) = self.hover {
            match state.rows[i].label(t) {
                "Ready" => "Will ping on Low",
                "Below 4h 45m" => "Skipped · Less than 4h 45m left",
                "Checking…" => "Looking up remaining usage…",
                "Pinging…" => "Waiting for a reply…",
                "Refresh needed" => "Refresh to check this window",
                status => status,
            }
        } else if self.hover == Refresh {
            "Refresh usage  ·  F5"
        } else if state.sending {
            "Rechecking eligible accounts…"
        } else if let Some(msg) = state.message {
            msg
        } else if self.absolute {
            "Local reset times"
        } else {
            "Fresh or at least 4h 45m left"
        };
        self.aligned(hint, 356, 397, Style::Model, MUTED, DT_CENTER);
        for (id, ..) in CONTROLS {
            self.button(id, state, t)
        }
        if !self.shown {
            unsafe {
                ShowWindow(self.wnd, SW_SHOW);
            }
            self.shown = true;
        }
        self.show();
    }
    fn hit(&self, l: LPARAM) -> Action {
        let (x, y) = (
            (l as i16 as i32) * 96 / self.dpi,
            ((l >> 16) as i16 as i32) * 96 / self.dpi,
        );
        for (id, left, top, w, h) in CONTROLS {
            if x >= left && x < left + w && y >= top && y < top + h {
                return id;
            }
        }
        if (ROW_START..ROW_START + 4 * ROW_H).contains(&y) && (20..W - 20).contains(&x) {
            return Row(((y - ROW_START) / ROW_H) as usize);
        }
        if y < 60 { Drag } else { None }
    }
    pub fn pump(&mut self, state: &State) -> Action {
        unsafe {
            let mut msg = MSG::default();
            if IsWindow(self.wnd) == 0 {
                return Close;
            }
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                let mut action = None;
                match msg.message {
                    WM_QUIT | WM_CLOSE => return Close,
                    WM_KEYDOWN => {
                        if (msg.lParam & (1 << 30)) != 0 {
                            continue;
                        }
                        match msg.wParam {
                            27 => return Close,
                            116 => return Refresh,
                            9 => {
                                let order = [Refresh, TimeLeft, ResetAt, Ping, Minimize, Close];
                                let at = order.iter().position(|id| *id == self.focus);
                                self.focus = if GetKeyState(VK_SHIFT as i32) < 0 {
                                    order[(at.unwrap_or(0) + order.len() - 1) % order.len()]
                                } else {
                                    order[at.map_or(0, |n| (n + 1) % order.len())]
                                };
                                self.render(state);
                            }
                            13 | 32 => action = self.focus,
                            _ => (),
                        }
                    }
                    WM_MOUSELEAVE_ID => {
                        self.tracking = false;
                        self.hover = None;
                        self.render(state);
                    }
                    WM_MOUSEMOVE => {
                        if !self.tracking {
                            let mut track = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: self.wnd,
                                dwHoverTime: 0,
                            };
                            self.tracking = TrackMouseEvent(&mut track) != 0;
                        }
                        let hit = self.hit(msg.lParam);
                        if hit != self.hover {
                            self.hover = hit;
                            self.render(state)
                        }
                        SetCursor(LoadCursorW(
                            null_mut(),
                            if matches!(hit, Refresh | Close | Minimize | Ping | TimeLeft | ResetAt)
                            {
                                IDC_HAND
                            } else {
                                IDC_ARROW
                            },
                        ));
                        continue;
                    }
                    WM_LBUTTONDOWN => {
                        self.focus = None;
                        self.down = match self.hit(msg.lParam) {
                            Ping if !state.can_ping(now()) => None,
                            Refresh if state.pending > 0 => None,
                            action => action,
                        };
                        if !matches!(self.down, None | Drag | Row(_)) {
                            SetCapture(self.wnd);
                        }
                        if self.down == Drag {
                            self.down = None;
                            SendMessageW(
                                self.wnd,
                                WM_NCLBUTTONDOWN,
                                HTCAPTION as usize,
                                GetMessagePos() as isize,
                            );
                        }
                        self.render(state);
                    }
                    WM_LBUTTONUP => {
                        ReleaseCapture();
                        if self.hit(msg.lParam) == self.down {
                            action = self.down
                        }
                        self.down = None;
                        self.render(state);
                    }
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                        if msg.message == WM_PAINT {
                            self.show()
                        }
                    }
                }
                if matches!(action, TimeLeft | ResetAt) {
                    self.absolute = action == ResetAt;
                    self.render(state);
                } else if action == Minimize {
                    ShowWindow(self.wnd, SW_MINIMIZE);
                } else if action != None {
                    return action;
                }
            }
        }
        None
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
            for font in self.fonts {
                DeleteObject(font);
            }
            DestroyWindow(self.wnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_handles_fresh_and_expired_readings() {
        let t = 1_797_174_500;
        let window = |reset| Window {
            remaining: 100.,
            reset,
        };
        assert_eq!(timer(window(Option::None), t, true), "Fresh");
        assert_eq!(timer(window(Some(t - 1)), t, false), "Refresh");
        assert_eq!(timer(window(Some(t + 17100)), t, false), "4h 45m");
        assert_eq!(timer(window(Some(t + 25)), t, false), "25s");
        let s = timer(window(Some(t + 86400)), t, true);
        assert_eq!(s.len(), 9);
        assert_eq!(&s[6..7], ":");
    }
}

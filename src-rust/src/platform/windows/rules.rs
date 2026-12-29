//! Decisions the Windows adapter makes, kept apart from the Windows calls so
//! `tests/windows_rules.rs` can check them on every platform.
use crate::model::Rect;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

/// What one top-level window says about itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Surface<'a> {
    pub own: bool,
    pub visible: bool,
    pub minimized: bool,
    pub cloaked: bool,
    pub click_through: bool,
    /// A tool window, or one that never takes focus.
    pub helper: bool,
    pub topmost: bool,
    pub class: &'a str,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Take,
    /// Use this window only when no ordinary window follows it.
    Spare,
    Skip,
}

/// Whether a window in the stacking order can be the one the user means.
/// `front` is the window that has focus. While Hover itself has focus, the
/// windows below it are read instead, and those start with the taskbar and
/// anything else that is always on top.
pub fn choose(s: &Surface, front: bool) -> Choice {
    let shell = matches!(
        s.class,
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
    );
    if s.own
        || !s.visible
        || s.minimized
        || s.cloaked
        || s.click_through
        || shell
        || s.width <= 96.
        || s.height <= 60.
    {
        Choice::Skip
    } else if front {
        Choice::Take
    } else if s.helper {
        Choice::Skip
    } else if s.topmost {
        Choice::Spare
    } else {
        Choice::Take
    }
}

/// Repeats `probe` until it has an answer or `limit` passes. It always asks
/// at least once.
pub fn poll<T>(limit: Duration, step: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + limit;
    loop {
        if let Some(found) = probe() {
            return Some(found);
        }
        if Instant::now() >= end {
            return None;
        }
        thread::sleep(step);
    }
}

/// Runs `read` again once when the first try failed only because a control
/// disappeared while it was being read.
pub fn reread<T, E>(
    gone: impl Fn(&E) -> bool,
    mut read: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    match read() {
        Err(e) if gone(&e) => read(),
        first => first,
    }
}

/// The order to read controls in, and whether any on the screen fall outside
/// `limit`. Controls on the screen come first, in tree order, then the ones
/// scrolled out of view.
pub fn reading_order(offscreen: &[bool], limit: usize) -> (Vec<usize>, bool) {
    let part = |hidden: bool| (0..offscreen.len()).filter(move |&i| offscreen[i] == hidden);
    let visible = offscreen.iter().filter(|hidden| !**hidden).count();
    (part(false).chain(part(true)).collect(), visible > limit)
}

/// Whether the control under the pointer is the one Hover chose. `Text field`
/// is the name Hover gives a field that has none.
pub fn same_control(label: &str, rect: Rect, name: &str, at: Rect) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() <= 1.5;
    let named = if name.trim().is_empty() {
        label == "Text field"
    } else {
        label.trim() == name.trim()
    };
    named
        && rect.valid()
        && at.valid()
        && near(rect.x, at.x)
        && near(rect.y, at.y)
        && near(rect.w, at.w)
        && near(rect.h, at.h)
}

/// Only the Notepad editor reported in #33. A writable document alone
/// does not identify a safe typing destination.
pub fn notepad_editor(
    app: &str,
    pid: u32,
    owner: i32,
    class: &str,
    read_only: Option<bool>,
) -> bool {
    app.eq_ignore_ascii_case("notepad.exe")
        && pid != 0
        && u32::try_from(owner) == Ok(pid)
        && class == "RichEditD2DPT"
        && read_only == Some(false)
}

/// Start with an empty document. If focus moves or another writer changes
/// the contents, the next check must stop the remaining keystrokes.
pub fn matches_typed_prefix(value: &[u16], text: &str, sent: usize) -> bool {
    value.len() == sent && value.iter().copied().eq(text.encode_utf16().take(sent))
}

/// A writable, keyboard-focusable UIA Document control owned by the foreground
/// window process. Typing into it still goes through Safety review.
pub fn writable_document(pid: u32, owner: i32, read_only: Option<bool>, focusable: bool) -> bool {
    pid != 0 && u32::try_from(owner) == Ok(pid) && read_only == Some(false) && focusable
}

/// Match result for typing into a blank or existing Notepad document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeltaMatch {
    Unchanged,
    At(usize),
}

/// Verify that typing `sent` UTF-16 units of `text` into a Notepad document
/// that started with `initial` produced `value` at one consistent insertion
/// offset, with no external edits or focus drift.
pub fn matches_typed_delta(
    initial: &[u16],
    value: &[u16],
    text: &str,
    sent: usize,
    locked_offset: Option<usize>,
) -> Option<DeltaMatch> {
    if sent == 0 {
        return (value == initial).then_some(DeltaMatch::Unchanged);
    }
    if initial.is_empty() && locked_offset.is_none_or(|k| k == 0) {
        return matches_typed_prefix(value, text, sent).then_some(DeltaMatch::At(0));
    }
    let inserted: Vec<u16> = text.encode_utf16().take(sent).collect();
    if inserted.len() != sent || value.len() != initial.len() + sent {
        return None;
    }
    let fits = |k: usize| {
        k <= initial.len()
            && value[..k] == initial[..k]
            && value[k..k + sent] == inserted[..]
            && value[k + sent..] == initial[k..]
    };
    if let Some(k) = locked_offset {
        return fits(k).then_some(DeltaMatch::At(k));
    }
    if fits(initial.len()) {
        return Some(DeltaMatch::At(initial.len()));
    }
    (0..initial.len()).find(|&k| fits(k)).map(DeltaMatch::At)
}

/// Convert a Windows HWND handle value into `LaunchInfo.window`.
pub fn launch_window_id(hwnd: u64) -> u32 {
    u32::try_from(hwnd).unwrap_or(0)
}

/// Whether a window found behind Hover may be reported as the launched target
/// before Hover yields focus to it. Never report a background app while a
/// different external application holds foreground focus.
pub fn launch_candidate_visible(
    fg_is_target: bool,
    fg_is_own: bool,
    target_minimized: bool,
) -> bool {
    fg_is_target || (fg_is_own && !target_minimized)
}

/// Only keep retrying `SetForegroundWindow` while foreground is transitioning
/// (null) or still belongs to Hover. If another user app took focus, stop.
pub fn retry_focus_on_foreground(fg_is_target: bool, fg_is_own: bool, fg_is_null: bool) -> bool {
    !fg_is_target && (fg_is_own || fg_is_null)
}

/// Keyboard-only gestures follow keyboard focus and must not be blocked by
/// Hover's bar or a small popup overlapping the center of the window.
pub fn needs_pointer(gesture: &crate::model::Gesture) -> bool {
    !matches!(
        gesture,
        crate::model::Gesture::Enter | crate::model::Gesture::Shortcut { .. }
    )
}

/// Convert Hover's 3-tier logical scroll units (small=2, normal=6, large=12)
/// into calibrated Win32 `MOUSEEVENTF_WHEEL` deltas (120 = 1 wheel notch).
pub fn scroll_wheel_delta(lines: i32) -> i32 {
    if lines == 0 {
        return 0;
    }
    let sign = lines.signum();
    let mag = lines.unsigned_abs();
    let delta = if mag <= 2 {
        120
    } else if mag <= 6 {
        360
    } else if mag <= 12 {
        720
    } else {
        (mag.min(24) as i32) * 60
    };
    sign * delta
}

/// `MOUSEEVENTF` down and up flags for the button that clicks. Input is sent
/// as a physical button, so a swapped mouse clicks with the right one.
pub fn primary_button(swapped: bool) -> (u32, u32) {
    if swapped {
        (0x0008, 0x0010)
    } else {
        (0x0002, 0x0004)
    }
}

/// Store apps draw inside a window that belongs to this process.
pub fn hosts_store_apps(process: &str) -> bool {
    process.eq_ignore_ascii_case("ApplicationFrameHost.exe")
}

/// Chromium builds the tree for a page only after something asks for it, so the
/// first read shows a toolbar around an empty page. `controls` are the
/// rectangles of everything read except the page itself.
pub fn page_pending(
    class: &str,
    document: Option<Rect>,
    mut controls: impl Iterator<Item = Rect>,
) -> bool {
    class.starts_with("Chrome_WidgetWin")
        && document.is_none_or(|page| !controls.any(|r| r.valid() && page.contains(r.center())))
}

/// How much to shrink a picture so its longest side fits `limit`.
pub fn shrink(width: u32, height: u32, limit: u32) -> f64 {
    let longest = width.max(height).max(1);
    if limit == 0 || longest <= limit {
        1.
    } else {
        limit as f64 / longest as f64
    }
}

/// Program names to try, in order, for one recognized application.
pub fn programs(exe: &str) -> Vec<&str> {
    match exe {
        // The current Teams. The older name is kept for machines that have it.
        "teams.exe" => vec!["ms-teams.exe", exe],
        _ => vec![exe],
    }
}

/// Start menu names for a recognized application that Windows cannot find by
/// its program name. Many apps installed for one user register only these.
fn shortcut_names(exe: &str) -> Vec<&str> {
    let stem = exe.strip_suffix(".exe").unwrap_or(exe);
    match stem {
        "chrome" => vec!["Google Chrome", "Chrome"],
        "msedge" => vec!["Microsoft Edge", "Edge"],
        "brave" => vec!["Brave", "Brave Browser"],
        "firefox" => vec!["Firefox", "Mozilla Firefox"],
        "vivaldi" => vec!["Vivaldi"],
        "opera" => vec!["Opera Browser", "Opera"],
        "zen" => vec!["Zen Browser", "Zen"],
        "code" => vec!["Visual Studio Code"],
        "slack" => vec!["Slack"],
        "discord" => vec!["Discord"],
        "notion" => vec!["Notion"],
        "obsidian" => vec!["Obsidian"],
        "cursor" => vec!["Cursor"],
        "antigravity" => vec!["Antigravity"],
        "zoom" => vec!["Zoom Workplace", "Zoom"],
        "teams" => vec!["Microsoft Teams"],
        _ => vec![stem],
    }
}

/// The Start menu shortcut for `exe` under `roots`, by exact name.
pub fn shortcut(roots: &[PathBuf], exe: &str) -> Option<PathBuf> {
    fn find(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
        let mut folders = Vec::new();
        for entry in std::fs::read_dir(dir).ok()?.flatten().take(512) {
            let (path, Ok(kind)) = (entry.path(), entry.file_type()) else {
                continue;
            };
            let is = |part: Option<&std::ffi::OsStr>, wanted: &str| {
                part.and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(wanted))
            };
            if kind.is_file() && is(path.extension(), "lnk") && is(path.file_stem(), name) {
                return Some(path);
            }
            if kind.is_dir() && depth > 0 {
                folders.push(path);
            }
        }
        folders.iter().find_map(|f| find(f, name, depth - 1))
    }
    shortcut_names(exe)
        .iter()
        .find_map(|name| roots.iter().find_map(|root| find(root, name, 2)))
}

/// Stable non-zero 64-bit identity derived from a Windows UIA `RuntimeId`.
pub fn runtime_id_hash(runtime_id: &[i32]) -> u64 {
    use sha2::{Digest, Sha256};
    if runtime_id.is_empty() {
        return 0;
    }
    let mut h = Sha256::new();
    for &part in runtime_id {
        h.update(part.to_le_bytes());
    }
    let digest = h.finalize();
    let val = u64::from_le_bytes(digest[..8].try_into().unwrap());
    if val == 0 {
        1
    } else {
        val
    }
}

/// Choose the display with the largest intersection area for `window`.
pub fn display_for_rect(window: Rect, screens: &[(u32, Rect)]) -> Option<u32> {
    if !window.valid() {
        return None;
    }
    let mut best = None;
    let mut largest = 0.0_f64;
    for &(id, screen) in screens {
        if !screen.valid() {
            continue;
        }
        let left = window.x.max(screen.x);
        let top = window.y.max(screen.y);
        let right = (window.x + window.w).min(screen.x + screen.w);
        let bottom = (window.y + window.h).min(screen.y + screen.h);
        if right > left && bottom > top {
            let area = (right - left) * (bottom - top);
            if area > largest {
                largest = area;
                best = Some(id);
            }
        }
    }
    best
}

/// Number of `Ctrl+Shift+PageUp` (negative) or `Ctrl+Shift+PageDown` (positive)
/// steps needed to move a tab from `from_index` to `to_index`.
pub fn tab_move_steps(from_index: usize, to_index: usize, len: usize) -> Option<(bool, usize)> {
    if len < 2 || from_index >= len || to_index >= len || from_index == to_index {
        return None;
    }
    if to_index > from_index {
        Some((true, to_index - from_index))
    } else {
        Some((false, from_index - to_index))
    }
}

/// Use physical pixels throughout, including negative desktop coordinates.
/// Give an odd spare pixel to the right half so the halves meet exactly.
pub fn tile_half(work: Rect, side: &str) -> Option<Rect> {
    if !work.valid() || work.w < 2. {
        return None;
    }
    let split = (work.w / 2.).floor();
    match side {
        "left" => Some(Rect { w: split, ..work }),
        "right" => Some(Rect {
            x: work.x + split,
            w: work.w - split,
            ..work
        }),
        _ => None,
    }
}

/// SetWindowPos takes the outer rectangle, including invisible resize borders.
/// Preserve each individual inset, as the title bar and bottom can differ.
pub fn tile_outer(half: Rect, visible: Rect, outer: Rect) -> Option<Rect> {
    if !half.valid() || !visible.valid() || !outer.valid() {
        return None;
    }
    let left = visible.x - outer.x;
    let top = visible.y - outer.y;
    let right = outer.w - visible.w - left;
    let bottom = outer.h - visible.h - top;
    if ![left, top, right, bottom]
        .into_iter()
        .all(|v| (0.0..=64.).contains(&v))
    {
        return None;
    }
    let r = Rect {
        x: half.x - left,
        y: half.y - top,
        w: half.w + left + right,
        h: half.h + top + bottom,
    };
    r.valid().then_some(r)
}

pub fn tile_matches(actual: Rect, half: Rect) -> bool {
    actual.valid()
        && half.valid()
        && (actual.x - half.x).abs() <= 2.
        && (actual.y - half.y).abs() <= 2.
        && (actual.x + actual.w - half.x - half.w).abs() <= 2.
        && (actual.y + actual.h - half.y - half.h).abs() <= 2.
}

/// Whether a UI Automation element's `IsPassword` state should restrict the whole window.
/// Visible password inputs always restrict. Hidden/offscreen password inputs and non-edit
/// elements whose `IsPassword` property could not be read do not lock out the entire window.
pub fn password_restricts_window(
    is_password: Option<bool>,
    is_edit: bool,
    offscreen: bool,
    bounds_in_window: bool,
) -> bool {
    match is_password {
        Some(true) => !offscreen && bounds_in_window,
        Some(false) => false,
        None => is_edit && !offscreen && bounds_in_window,
    }
}

/// Reject Start Menu shortcuts for shells, system/admin utilities, uninstallers, and help links.
pub fn blocked_start_menu_app(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower).trim();
    if stem.is_empty() {
        return true;
    }
    const EXACT_BLOCKED: &[&str] = &[
        "cmd",
        "command prompt",
        "powershell",
        "windows powershell",
        "pwsh",
        "terminal",
        "windows terminal",
        "wt",
        "regedit",
        "registry editor",
        "rundll32",
        "shutdown",
        "logoff",
        "task manager",
        "taskmgr",
        "control panel",
        "run",
        "wscript",
        "cscript",
        "mshta",
        "msiexec",
        "uninstall",
        "help",
        "readme",
        "documentation",
        "website",
        "license",
    ];
    if EXACT_BLOCKED.contains(&stem) {
        return true;
    }
    if stem.starts_with("remove ")
        || stem.starts_with("uninstall ")
        || stem.starts_with("uninstall-")
        || stem.starts_with("windows powershell")
        || stem.starts_with("command prompt")
        || stem.starts_with("developer command prompt")
        || stem.starts_with("developer powershell")
    {
        return true;
    }
    let words: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|w| {
        matches!(
            *w,
            "uninstall"
                | "uninstaller"
                | "powershell"
                | "regedit"
                | "rundll32"
                | "cmd"
                | "pwsh"
                | "wscript"
                | "cscript"
                | "mshta"
                | "msiexec"
                | "taskmgr"
                | "shutdown"
                | "logoff"
                | "readme"
                | "license"
        )
    }) || stem.ends_with(" documentation")
        || stem.ends_with(" website")
        || stem.ends_with(" help")
}

/// Index safe `.lnk` desktop app shortcuts from Start Menu roots (up to depth 3,
/// capped at 512 entries per directory). First match wins so per-user shortcuts
/// take precedence over `ProgramData`.
pub fn index_start_menu_shortcuts(roots: &[PathBuf]) -> HashMap<String, (String, PathBuf)> {
    fn walk(
        dir: &Path,
        depth: usize,
        index: &mut HashMap<String, (String, PathBuf)>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut folders = Vec::new();
        for entry in entries.flatten().take(512) {
            let (path, Ok(kind)) = (entry.path(), entry.file_type()) else {
                continue;
            };
            if kind.is_dir() && depth > 0 {
                folders.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let is_lnk = path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("lnk"));
            if !is_lnk {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let trimmed = stem.trim();
            let len = trimmed.chars().count();
            if !(2..=64).contains(&len) || blocked_start_menu_app(trimmed) {
                continue;
            }
            let label = trimmed.to_owned();
            let key = trimmed.to_ascii_lowercase();
            index.entry(key).or_insert_with(|| (label, path));
        }
        for folder in folders {
            walk(&folder, depth - 1, index);
        }
    }
    let mut index = HashMap::new();
    for root in roots {
        walk(root, 3, &mut index);
    }
    index
}

fn compact_alnum(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Safely look up a Start Menu shortcut by exact lowercase name or a unique
/// alphanumeric-normalized match (so `"open whispr"` finds `"OpenWhispr.lnk"`).
pub fn lookup_start_menu_shortcut(
    index: &HashMap<String, (String, PathBuf)>,
    query: &str,
) -> Option<(String, PathBuf)> {
    let trimmed = query.trim();
    if trimmed.is_empty()
        || trimmed.contains(['/', '\\', ':', '\0'])
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_control)
        || blocked_start_menu_app(trimmed)
    {
        return None;
    }
    let key = trimmed.to_ascii_lowercase();
    let key = key.strip_suffix(".exe").unwrap_or(&key).trim();
    if let Some(hit) = index.get(key) {
        return Some(hit.clone());
    }
    let wanted = compact_alnum(key);
    if wanted.len() < 3 {
        return None;
    }
    let mut found: Option<&(String, PathBuf)> = None;
    for (k, val) in index {
        if compact_alnum(k) == wanted {
            if found.is_some() {
                return None;
            }
            found = Some(val);
        }
    }
    found.cloned()
}

/// Center `visible` within `work`, clamping width and height when larger than `work`.
pub fn center_rect(work: Rect, visible: Rect) -> Option<Rect> {
    if !work.valid() || !visible.valid() {
        return None;
    }
    let w = visible.w.min(work.w);
    let h = visible.h.min(work.h);
    let x = work.x + ((work.w - w) / 2.).round();
    let y = work.y + ((work.h - h) / 2.).round();
    let out = Rect { x, y, w, h };
    out.valid().then_some(out)
}

/// Fit `visible` inside `target_work` (preserving size when it fits) and center it there.
pub fn move_to_display_rect(target_work: Rect, visible: Rect) -> Option<Rect> {
    center_rect(target_work, visible)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerHookAction {
    Move,
    Takeover,
    Ignore,
}

/// Classify a low-level Win32 mouse hook message. Button releases (`*BUTTONUP`)
/// are ignored so letting go after clicking Send or Resume does not pause Hover.
pub fn pointer_hook_action(msg: u32) -> PointerHookAction {
    match msg {
        0x0200 => PointerHookAction::Move, // WM_MOUSEMOVE
        0x0201 | 0x0204 | 0x0207 | 0x020B | 0x020A | 0x020E => PointerHookAction::Takeover, // *BUTTONDOWN, WM_MOUSE*WHEEL
        _ => PointerHookAction::Ignore,
    }
}

/// Convert physical Win32 pointer movement into 96-DPI logical units so HiDPI
/// micro-tremors match the macOS takeover threshold.
pub fn scale_pointer_delta(dx: i32, dy: i32, dpi: u32) -> (f64, f64) {
    let scale = (dpi.max(96) as f64) / 96.0;
    (dx as f64 / scale, dy as f64 / scale)
}

/// Ignore low-level mouse activity inside Hover's own windows (such as clicking
/// Send, Resume, Approve, or moving over the floating bar or Console), plus
/// brief pointer slide-off movement immediately after clicking a Hover UI
/// control. Clicks or scrolls outside Hover's windows always trigger takeover.
pub fn ignore_own_ui_pointer(
    over_own_window: bool,
    action: PointerHookAction,
    since_own_click_ms: Option<u64>,
) -> bool {
    if action == PointerHookAction::Ignore || over_own_window {
        return true;
    }
    action == PointerHookAction::Move && since_own_click_ms.is_some_and(|ms| ms <= 600)
}

fn alnum_count(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Fill empty labels on non-editable targets (such as ARIA grid rows/items in
/// WhatsApp Web or Slack) from child text spans inside the target rectangle,
/// drop empty wrapper `"row"` / `"item"` targets, and collapse nested ARIA
/// wrapper duplicates that share the same label and overlap.
pub fn label_unnamed_targets(
    targets: &mut Vec<crate::model::Target>,
    spans: &[crate::model::Span],
) {
    for t in targets.iter_mut() {
        if t.editable || !t.label.trim().is_empty() {
            continue;
        }
        let is_wrap = matches!(t.role.as_str(), "row" | "item");
        let mut inside: Vec<(f64, f64, &str)> = spans
            .iter()
            .filter_map(|s| {
                let text = s.text.trim();
                if text.is_empty()
                    || (is_wrap && alnum_count(text) < 2)
                    || !s.rect.valid()
                    || !t.rect.contains(s.rect.center())
                {
                    return None;
                }
                let (cx, cy) = s.rect.center();
                Some((cy, cx, text))
            })
            .collect();
        inside.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let mut picked: Vec<&str> = Vec::with_capacity(4);
        for (_, _, text) in inside {
            if !picked.contains(&text) {
                picked.push(text);
                if picked.len() >= 4 {
                    break;
                }
            }
        }
        if !picked.is_empty() {
            t.label = crate::model::short(picked[0], 140);
            if picked.len() > 1 && t.context.trim().is_empty() {
                t.context = crate::model::short(&picked[1..].join(" · "), 240);
            }
        }
    }
    targets.retain(|t| {
        t.editable
            || !t.label.trim().is_empty()
            || !matches!(t.role.as_str(), "row" | "item")
    });
    dedup_nested_targets(targets);
}

fn overlap_ratio(a: Rect, b: Rect) -> f64 {
    if !a.valid() || !b.valid() {
        return 0.0;
    }
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    if right <= left || bottom <= top {
        return 0.0;
    }
    let inter = (right - left) * (bottom - top);
    let smaller = (a.w * a.h).min(b.w * b.h);
    if smaller <= 0.0 {
        0.0
    } else {
        inter / smaller
    }
}

fn merge_context(target: &mut String, extra: &str) {
    let extra = extra.trim();
    if extra.is_empty() {
        return;
    }
    let existing_lower = target.to_lowercase();
    if existing_lower.contains(&extra.to_lowercase()) {
        return;
    }
    let joined = if target.trim().is_empty() {
        extra.to_owned()
    } else {
        format!("{} · {extra}", target.trim())
    };
    *target = crate::model::short(&joined, 240);
}

fn dedup_nested_targets(targets: &mut Vec<crate::model::Target>) {
    let is_wrapper = |role: &str| matches!(role, "row" | "item");
    let prefers_first = |a: &crate::model::Target, b: &crate::model::Target| -> bool {
        let a_wrap = is_wrapper(&a.role);
        let b_wrap = is_wrapper(&b.role);
        if a_wrap != b_wrap {
            return !a_wrap;
        }
        let area_a = a.rect.w * a.rect.h;
        let area_b = b.rect.w * b.rect.h;
        if (area_a - area_b).abs() > 1.0 {
            return area_a < area_b;
        }
        if a.role != b.role {
            return a.role == "row";
        }
        true
    };
    let len = targets.len();
    let mut dropped = vec![false; len];
    for i in 0..len {
        if dropped[i] || targets[i].editable {
            continue;
        }
        let mut label_i = targets[i].label.trim().to_lowercase();
        if label_i.is_empty() {
            continue;
        }
        for j in (i + 1)..len {
            if dropped[j] || targets[j].editable {
                continue;
            }
            let both_wrappers = is_wrapper(&targets[i].role) && is_wrapper(&targets[j].role);
            let any_wrapper = is_wrapper(&targets[i].role) || is_wrapper(&targets[j].role);
            let both_buttons = targets[i].role == "button" && targets[j].role == "button";
            if !any_wrapper && !both_buttons {
                continue;
            }
            let label_j = targets[j].label.trim().to_lowercase();
            if label_j.is_empty() {
                continue;
            }
            let overlap = overlap_ratio(targets[i].rect, targets[j].rect);
            if overlap < 0.80 {
                continue;
            }
            if label_i == label_j {
                // Case A: identical labels, collapse wrapper into native/innermost control
                // (also collapses nested Electron ListItem/TreeItem + inner Button duplicates
                // when they overlap >= 90%).
                if both_buttons && overlap < 0.90 {
                    continue;
                }
                let (keep, drop) = if prefers_first(&targets[i], &targets[j]) {
                    (i, j)
                } else {
                    (j, i)
                };
                let drop_ctx = targets[drop].context.clone();
                if targets[keep].context.trim().is_empty() && !drop_ctx.trim().is_empty() {
                    targets[keep].context = drop_ctx;
                }
                dropped[drop] = true;
                if drop == i {
                    break;
                }
                continue;
            }
            // Case B: nested ARIA/Electron wrappers for the same chat/channel row
            // (e.g., WhatsApp rows or Slack/Discord TreeItem with unread count wrapping
            // an inner clean-label item of nearly identical size).
            let area_i = targets[i].rect.w * targets[i].rect.h;
            let area_j = targets[j].rect.w * targets[j].rect.h;
            let same_sized_pair = any_wrapper
                && overlap >= 0.85
                && area_i.max(area_j) > 0.0
                && (area_i.min(area_j) / area_i.max(area_j)) >= 0.50;
            if !both_wrappers && !same_sized_pair {
                continue;
            }
            let alnum_i = alnum_count(&label_i);
            let alnum_j = alnum_count(&label_j);
            let title_match = (alnum_i >= 3 && label_j.contains(&label_i))
                || (alnum_j >= 3 && label_i.contains(&label_j));
            let ctx_i = targets[i].context.trim().to_lowercase();
            let ctx_j = targets[j].context.trim().to_lowercase();
            let preview_match_j_in_i = alnum_j >= 3 && ctx_i.contains(&label_j);
            let preview_match_i_in_j = alnum_i >= 3 && ctx_j.contains(&label_i);
            if !title_match && !preview_match_j_in_i && !preview_match_i_in_j {
                continue;
            }
            if title_match {
                let (keep, drop) = if !both_wrappers {
                    if !is_wrapper(&targets[i].role) {
                        (i, j)
                    } else {
                        (j, i)
                    }
                } else if area_i <= area_j {
                    (i, j)
                } else {
                    (j, i)
                };
                let (short_label, verbose_label) = if targets[i].label.trim().chars().count()
                    <= targets[j].label.trim().chars().count()
                {
                    (targets[i].label.clone(), targets[j].label.clone())
                } else {
                    (targets[j].label.clone(), targets[i].label.clone())
                };
                let drop_ctx = targets[drop].context.clone();
                targets[keep].label = short_label;
                merge_context(&mut targets[keep].context, &drop_ctx);
                merge_context(&mut targets[keep].context, &verbose_label);
                dropped[drop] = true;
                if drop == i {
                    break;
                }
                label_i = targets[i].label.trim().to_lowercase();
            } else {
                // Secondary preview sub-cell already summarized in the row's context:
                // keep the row's label and rect, and merge any extra context.
                let (keep, drop) = if preview_match_j_in_i { (i, j) } else { (j, i) };
                let drop_label = targets[drop].label.clone();
                let drop_ctx = targets[drop].context.clone();
                merge_context(&mut targets[keep].context, &drop_ctx);
                merge_context(&mut targets[keep].context, &drop_label);
                dropped[drop] = true;
                if drop == i {
                    break;
                }
            }
        }
    }
    let mut idx = 0usize;
    targets.retain(|_| {
        let keep = !dropped[idx];
        idx += 1;
        keep
    });
}

/// Whether a visible window sitting above the capture target in z-order can be
/// ignored without exposing a foreign or private window.
pub fn ignore_covering_window(
    own_process: bool,
    same_target_process: bool,
    owned_by_target: bool,
    helper: bool,
    class: &str,
    private_window: bool,
) -> bool {
    if own_process {
        return true;
    }
    if private_window {
        return false;
    }
    same_target_process
        && (owned_by_target || helper || class.eq_ignore_ascii_case("tooltips_class32"))
}

/// Map fixed Windows capture error strings to safe diagnostic suffixes for
/// `Frame.source` without ever leaking window titles, paths, or secrets.
pub fn capture_withheld_tag(err: &str) -> &'static str {
    match err {
        "Move covering windows away before screen capture" => " (pixels withheld: covered)",
        "Target unavailable" => " (pixels withheld: z-order)",
        "Keep the target window on one display" => " (pixels withheld: spanning)",
        "Display unavailable" => " (pixels withheld: display)",
        "Unsupported display rotation" => " (pixels withheld: rotation)",
        _ => {
            let lower = err.to_ascii_lowercase();
            if lower.contains("no desktop frame")
                || lower.contains("887a0027")
                || lower.contains("wait timeout")
            {
                " (pixels withheld: timeout)"
            } else {
                " (pixels withheld)"
            }
        }
    }
}

/// Whether a small topmost floating helper window (such as a voice-recorder
/// pill) overlapping the target window should be blacked out locally rather
/// than aborting the entire screenshot. Never masks private/vault windows or
/// large covering apps.
pub fn maskable_floating_overlay(
    other: Rect,
    target: Rect,
    topmost: bool,
    helper: bool,
    private_window: bool,
) -> bool {
    if private_window || !topmost || !helper || !other.valid() || !target.valid() {
        return false;
    }
    let left = other.x.max(target.x);
    let top = other.y.max(target.y);
    let right = (other.x + other.w).min(target.x + target.w);
    let bottom = (other.y + other.h).min(target.y + target.h);
    let iw = right - left;
    let ih = bottom - top;
    if iw <= 0.0 || ih <= 0.0 {
        return false;
    }
    let target_area = target.w * target.h;
    target_area > 0.0 && (iw * ih) <= target_area * 0.12
}

/// Fill any masked overlay rectangles with opaque black (BGRA `[0, 0, 0, 255]`)
/// inside a cropped capture buffer so zero overlay pixels leave the device.
pub fn mask_bgra_rects(
    pixels: &mut [u8],
    width: i32,
    height: i32,
    crop_x: i32,
    crop_y: i32,
    rects: &[Rect],
) {
    if width <= 0 || height <= 0 || rects.is_empty() {
        return;
    }
    let stride = (width as usize).saturating_mul(4);
    for r in rects {
        if !r.valid() {
            continue;
        }
        let x0 = ((r.x.floor() as i32) - crop_x).clamp(0, width);
        let y0 = ((r.y.floor() as i32) - crop_y).clamp(0, height);
        let x1 = ((r.x + r.w).ceil() as i32 - crop_x).clamp(0, width);
        let y1 = ((r.y + r.h).ceil() as i32 - crop_y).clamp(0, height);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        for y in y0 as usize..y1 as usize {
            let row_start = y * stride;
            for x in x0 as usize..x1 as usize {
                let idx = row_start + x * 4;
                if idx + 4 <= pixels.len() {
                    pixels[idx] = 0;
                    pixels[idx + 1] = 0;
                    pixels[idx + 2] = 0;
                    pixels[idx + 3] = 255;
                }
            }
        }
    }
}

/// Whether a single click on a Windows control can safely use UI Automation
/// (`SelectionItemPattern::Select`, `TogglePattern::Toggle`, or
/// `InvokePattern::Invoke`) without moving the physical mouse cursor.
/// Web/Electron document content (`inside_web_document == true`) and ARIA
/// rows/items keep using real pointer clicks so JS `mousedown`/`mouseup`
/// listeners fire reliably.
pub fn prefer_cursor_free_uia_click(
    role: &str,
    editable: bool,
    protected: bool,
    inside_web_document: bool,
) -> bool {
    if editable || protected || inside_web_document {
        return false;
    }
    matches!(
        role.to_ascii_lowercase().as_str(),
        "tab" | "button" | "menuitem" | "checkbox" | "radio"
    )
}

/// Whether a UIA List/Tree/Pane container name identifies a browser vertical
/// tab strip (such as Microsoft Edge Vertical Tabs, Vivaldi, or Zen).
pub fn is_vertical_tab_container(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "tabs" | "tab strip" | "tab bar" | "vertical tabs" | "tabs list" | "open tabs"
    ) {
        return true;
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|w| *w == "tab" || *w == "tabs")
        && words
            .iter()
            .any(|w| matches!(*w, "strip" | "bar" | "list" | "vertical"))
}

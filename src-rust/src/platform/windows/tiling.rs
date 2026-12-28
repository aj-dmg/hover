//! Current-monitor placement. Never send global shortcuts or retarget after review.
use super::*;
use ::windows::Win32::{
    Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL},
    UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    },
};

// Worker threads are pooled. Restore their previous DPI mode on every return.
pub(super) struct Dpi(DPI_AWARENESS_CONTEXT);
impl Dpi {
    pub(super) fn physical() -> Result<Self> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        ensure!(!previous.0.is_null(), "Could not determine display scale.");
        Ok(Self(previous))
    }
}
impl Drop for Dpi {
    fn drop(&mut self) {
        unsafe {
            let _ = SetThreadDpiAwarenessContext(self.0);
        }
    }
}

fn work_area(w: HWND) -> Result<(HMONITOR, Rect)> {
    let monitor = unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONULL) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    ensure!(
        !monitor.is_invalid() && unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool(),
        "Could not read the current monitor's work area."
    );
    Ok((monitor, rect(info.rcWork)))
}

#[cfg(test)]
mod fixture;

fn foreground_handle() -> HWND {
    #[cfg(test)]
    if let Some(w) = fixture::sample_window() {
        return w;
    }
    unsafe { GetForegroundWindow() }
}

// Hover may own focus while its bar or approval card is visible. Never
// skip a different app's focused dialog to reach a window behind it.
fn current_window(expected: Option<HWND>, require_resizable: bool) -> Result<WindowInfo> {
    unsafe {
        let fg = foreground_handle();
        ensure!(!fg.is_invalid(), "Focus a resizable window first.");
        let info = window_from(fg, expected)?;
        let w = hwnd(&info);
        ensure!(
            fg == w || pid(fg) == GetCurrentProcessId(),
            "Foreground window changed."
        );
        ensure!(!private_window(&info), "Protected window excluded.");
        let style = GetWindowLongW(w, GWL_STYLE) as u32;
        let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
        let resizable_ok = !require_resizable || (style & WS_THICKFRAME.0 != 0);
        ensure!(
            resizable_ok
                && style & (WS_CHILD.0 | WS_DISABLED.0) == 0
                && ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0
                && GetAncestor(w, GA_ROOT) == w
                && GetWindow(w, GW_OWNER).is_err()
                && !IsHungAppWindow(w).as_bool()
                && !IsIconic(w).as_bool()
                && !cloaked(w)
                && !click_through(w),
            "Choose a responsive, resizable app window, not a dialog."
        );
        ensure!(foreground_handle() == fg, "Foreground window changed.");
        Ok(info)
    }
}

fn current(expected: Option<HWND>) -> Result<WindowInfo> {
    current_window(expected, true)
}

fn current_window_for_state() -> Result<WindowInfo> {
    current_window(None, false)
}

pub(super) fn target() -> Result<Frame> {
    let _dpi = Dpi::physical()?;
    let win = current(None)?;
    let mut frame = unsafe { scan(&win) }.context("Could not inspect the window for tiling")?;
    ensure!(
        current(Some(hwnd(&win)))? == win,
        "Window changed during inspection."
    );
    annotate(&mut frame);
    Ok(frame)
}

pub(super) fn apply(win: &WindowInfo, side: &str, lock: &Interlock, ticket: u64) -> Result<()> {
    let _dpi = Dpi::physical()?;
    let w = hwnd(win);
    let area = work_area(w)?;
    let half = rules::tile_half(area.1, side).context("Choose the left or right half.")?;
    let checked = || -> Result<WindowInfo> {
        let now = current(Some(w))?;
        ensure!(
            same_window(&now, win) && now.app == win.app && now.title == win.title,
            "The selected window changed. Tiling stopped."
        );
        ensure!(
            work_area(w)? == area,
            "Display layout changed. Tiling stopped."
        );
        ensure!(
            lock.live(ticket) && RUNNING.load(Ordering::Acquire),
            "Window action stopped."
        );
        Ok(now)
    };
    let mut now = checked()?;
    ensure!(now.bounds == win.bounds, "Window moved before tiling.");
    if unsafe { IsZoomed(w) }.as_bool() {
        // Restoring can change the frame insets or return to a different display.
        ensure!(
            unsafe { ShowWindowAsync(w, SW_SHOWNOACTIVATE) }.as_bool(),
            "Could not restore the maximized window."
        );
        let deadline = Instant::now() + Duration::from_millis(900);
        loop {
            thread::sleep(Duration::from_millis(30));
            now = checked()?;
            if !unsafe { IsZoomed(w) }.as_bool() {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "Restore was not confirmed. Tiling stopped."
            );
        }
    }
    let mut outer = RECT::default();
    unsafe { GetWindowRect(w, &mut outer) }?;
    let target = rules::tile_outer(half, now.bounds, rect(outer))
        .context("Could not measure the window borders.")?;
    ensure!(
        checked()?.bounds == now.bounds,
        "Window changed before placement."
    );
    unsafe {
        SetWindowPos(
            w,
            None,
            target.x as i32,
            target.y as i32,
            target.w as i32,
            target.h as i32,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        )
    }
    .context("Windows refused to move this window")?;

    // The target may enforce its own minimum size. Never report success
    // from the return code alone, or keep resending a move it refused.
    let deadline = Instant::now() + Duration::from_millis(1200);
    let mut matched = false;
    loop {
        thread::sleep(Duration::from_millis(35));
        let actual = checked()?;
        let fits = rules::tile_matches(actual.bounds, half) && !unsafe { IsZoomed(w) }.as_bool();
        if fits && matched {
            return Ok(());
        }
        matched = fits;
        ensure!(
            Instant::now() < deadline,
            "Windows did not confirm the requested half. Check the window's minimum size."
        );
    }
}

unsafe fn monitor_work_areas() -> Vec<(u32, Rect, Rect)> {
    unsafe extern "system" fn collect(
        hmon: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> ::windows::core::BOOL {
        let out = &mut *(data.0 as *mut Vec<(u32, Rect, Rect)>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(
            hmon,
            (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>(),
        )
        .as_bool()
        {
            let id = (out.len() + 1) as u32;
            out.push((
                id,
                rect(info.monitorInfo.rcMonitor),
                rect(info.monitorInfo.rcWork),
            ));
        }
        ::windows::core::BOOL(1)
    }
    let mut out = Vec::new();
    let _ = EnumDisplayMonitors(
        None,
        None,
        Some(collect),
        LPARAM(&mut out as *mut Vec<(u32, Rect, Rect)> as isize),
    );
    out
}

pub(super) fn restore_if_zoomed(w: HWND) -> Result<()> {
    if !unsafe { IsZoomed(w) }.as_bool() {
        return Ok(());
    }
    ensure!(
        unsafe { ShowWindowAsync(w, SW_SHOWNOACTIVATE) }.as_bool(),
        "Could not restore the maximized window."
    );
    let deadline = Instant::now() + Duration::from_millis(900);
    loop {
        thread::sleep(Duration::from_millis(30));
        if !unsafe { IsZoomed(w) }.as_bool() {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "Restore was not confirmed. Window action stopped."
        );
    }
}

pub(super) fn move_hwnd_to_rect(w: HWND, target_visible: Rect) -> Result<Rect> {
    let visible = unsafe { frame_rect(w) }
        .map(rect)
        .context("Could not read window bounds.")?;
    let mut outer = RECT::default();
    unsafe { GetWindowRect(w, &mut outer) }?;
    let target_outer =
        rules::tile_outer(target_visible, visible, rect(outer)).unwrap_or(target_visible);
    unsafe {
        SetWindowPos(
            w,
            None,
            target_outer.x as i32,
            target_outer.y as i32,
            target_outer.w as i32,
            target_outer.h as i32,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        )
    }
    .context("Windows refused to move this window")?;
    let deadline = Instant::now() + Duration::from_millis(900);
    let mut last = visible;
    loop {
        thread::sleep(Duration::from_millis(35));
        let now = unsafe { frame_rect(w) }.map(rect).unwrap_or(last);
        if rules::tile_matches(now, target_visible) || (now == last && now != visible) {
            return Ok(now);
        }
        last = now;
        if Instant::now() >= deadline {
            return Ok(now);
        }
    }
}

pub(super) fn place_window_on_display(
    win_hwnd: HWND,
    expected_pid: u32,
    display_id: u32,
) -> Result<()> {
    let _dpi = Dpi::physical()?;
    unsafe {
        ensure!(
            IsWindowVisible(win_hwnd).as_bool() && pid(win_hwnd) == expected_pid,
            "Target window is no longer visible."
        );
    }
    let monitors = unsafe { monitor_work_areas() };
    let target_work = monitors
        .iter()
        .find(|(id, _, _)| *id == display_id)
        .map(|(_, _, work)| *work)
        .context("Requested display is unavailable.")?;
    let bounds_list: Vec<(u32, Rect)> = monitors.iter().map(|(id, b, _)| (*id, *b)).collect();
    let visible = unsafe { frame_rect(win_hwnd) }
        .map(rect)
        .context("Could not read window bounds.")?;
    if rules::display_for_rect(visible, &bounds_list) == Some(display_id) {
        return Ok(());
    }
    restore_if_zoomed(win_hwnd)?;
    let visible = unsafe { frame_rect(win_hwnd) }
        .map(rect)
        .context("Could not read window bounds.")?;
    let target = rules::move_to_display_rect(target_work, visible)
        .context("Could not fit this window on the requested display.")?;
    let actual = move_hwnd_to_rect(win_hwnd, target)?;
    ensure!(
        rules::display_for_rect(actual, &bounds_list) == Some(display_id),
        "Could not verify the window moved to the requested display."
    );
    Ok(())
}

pub(super) fn window_action(action: &str, display_id: Option<u32>) -> Result<String> {
    let _dpi = Dpi::physical()?;
    let win = match action {
        "minimize" | "maximize" => current_window_for_state()?,
        _ => current(None)?,
    };
    let w = hwnd(&win);
    match action {
        "maximize" => {
            unsafe {
                let _ = ShowWindowAsync(w, SW_MAXIMIZE);
            }
            let confirmed = rules::poll(Duration::from_millis(900), Duration::from_millis(30), || {
                unsafe { IsZoomed(w) }.as_bool().then_some(())
            });
            ensure!(
                confirmed.is_some(),
                "Windows did not confirm maximizing this window."
            );
            Ok(format!("Expanded {} to fill the screen.", win.app))
        }
        "minimize" => {
            unsafe {
                let _ = ShowWindowAsync(w, SW_MINIMIZE);
            }
            let confirmed = rules::poll(Duration::from_millis(900), Duration::from_millis(30), || {
                unsafe { IsIconic(w) }.as_bool().then_some(())
            });
            ensure!(
                confirmed.is_some(),
                "Windows did not confirm minimizing this window."
            );
            Ok(format!("Minimized {}.", win.app))
        }
        "center" => {
            let (_, work) = work_area(w)?;
            restore_if_zoomed(w)?;
            let visible = unsafe { frame_rect(w) }
                .map(rect)
                .context("Could not read window bounds.")?;
            let target =
                rules::center_rect(work, visible).context("Could not center this window.")?;
            let actual = move_hwnd_to_rect(w, target)?;
            ensure!(
                rules::tile_matches(actual, target),
                "Windows did not confirm centering this window. Check its minimum size."
            );
            Ok(format!("Centered {}.", win.app))
        }
        "move_display" => {
            let target_id = display_id.context("Specify which display to move this window to.")?;
            let monitors = unsafe { monitor_work_areas() };
            let target_work = monitors
                .iter()
                .find(|(id, _, _)| *id == target_id)
                .map(|(_, _, work)| *work)
                .context("Requested display is unavailable.")?;
            let bounds_list: Vec<(u32, Rect)> =
                monitors.iter().map(|(id, b, _)| (*id, *b)).collect();
            restore_if_zoomed(w)?;
            let visible = unsafe { frame_rect(w) }
                .map(rect)
                .context("Could not read window bounds.")?;
            let target = rules::move_to_display_rect(target_work, visible)
                .context("Could not fit this window on the requested display.")?;
            let actual = move_hwnd_to_rect(w, target)?;
            ensure!(
                rules::display_for_rect(actual, &bounds_list) == Some(target_id),
                "Windows did not confirm moving this window to the requested display."
            );
            Ok(format!("Moved {} to the requested display.", win.app))
        }
        "left" | "right" => {
            let (_, work) = work_area(w)?;
            let half = rules::tile_half(work, action).context("Choose the left or right half.")?;
            restore_if_zoomed(w)?;
            let actual = move_hwnd_to_rect(w, half)?;
            ensure!(
                rules::tile_matches(actual, half),
                "Windows did not confirm tiling this window."
            );
            Ok(format!("Tiled {} to the {action} half.", win.app))
        }
        _ => bail!("Unknown window action"),
    }
}

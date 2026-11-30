//! The on-screen character: a borderless, always-on-top layered window with per-pixel
//! alpha. Transparent pixels let clicks through; drag it anywhere, click to poke it,
//! right-click for a short menu, double-click for the settings window.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use resvg::tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetMonitorInfoW,
    HBITMAP, HDC, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, GetDpiForWindow,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::App;
use crate::animator::{Animator, Inputs};
use crate::character::{Character, Entry, PAD_SIDE, PAD_TOP, Pose};
use crate::locale::Ui;
use crate::voice::Status;

const TIMER: usize = 1;
/// Frame times in milliseconds while something moves, and while just breathing.
const FAST: u32 = 33;
const SLOW: u32 = 100;

/// The sidekick's size next to the main character's.
const SIDEKICK_SIZE: f32 = 0.6;
/// Seconds the sidekick stays to celebrate after the subagents finish.
const SIDEKICK_LINGER: f64 = 1.8;
const SIDEKICK_CLASS: &str = "AgentSnitchSidekick";

const ID_PREVIEW: usize = 1;
const ID_SETTINGS: usize = 2;
const ID_STATUS: usize = 4;
const ID_QUIT: usize = 5;

static APP: OnceLock<Arc<App>> = OnceLock::new();

thread_local! {
    static STAGE: RefCell<Option<Stage>> = const { RefCell::new(None) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Returns `false` when another copy is already running.
pub fn claim_single_instance() -> bool {
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide("Local\\AgentSnitchGecko").as_ptr());
        // The handle is kept open on purpose until the process exits.
        !mutex.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Premultiplied BGRA pixels in a DIB section, pushed to the window with UpdateLayeredWindow.
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Surface {
    fn new(width: i32, height: i32) -> Self {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut header: BITMAPINFO = std::mem::zeroed();
            header.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(dc, &header, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bitmap.is_null(), "could not create the drawing surface");
            SelectObject(dc, bitmap);
            Self {
                dc,
                bitmap,
                bits: bits as *mut u8,
                width,
                height,
            }
        }
    }

    /// Copy tiny-skia's premultiplied RGBA in as BGRA and show it.
    fn present(&mut self, window: HWND, pixmap: &Pixmap) {
        let length = self.width as usize * self.height as usize * 4;
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits, length) };
        let source = pixmap.data().as_chunks::<4>().0;
        for (out, rgba) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(source) {
            *out = [rgba[2], rgba[1], rgba[0], rgba[3]];
        }
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                window,
                null_mut(),
                null(),
                &size,
                self.dc,
                &origin,
                0,
                &blend,
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}

/// Everything the window draws with.
struct Stage {
    character: Character,
    canvas: Pixmap,
    surface: Surface,
    animator: Animator,
    dpi: u32,
    started: Instant,
    last: Option<Pose>,
    frame: u32,
    /// Set while the left button is down on the character: moved yet?
    moved: bool,
    dragging: bool,
    /// The little helper shown while a subagent works, made the first time it is needed.
    sidekick: Option<Sidekick>,
    /// The sidekick's character would not load; do not try again every frame.
    sidekick_failed: bool,
}

/// A second, smaller character in its own click-through window beside the main one.
struct Sidekick {
    window: HWND,
    character: Character,
    canvas: Pixmap,
    surface: Surface,
    animator: Animator,
    last: Option<Pose>,
    position: (i32, i32),
    visible: bool,
    /// When the subagents finished; it leaves once its goodbye has played.
    leaving: Option<f64>,
}

impl Drop for Sidekick {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

impl Stage {
    fn new(character: Character, dpi: u32) -> Self {
        let (width, height) = (character.width, character.height);
        Self {
            canvas: Pixmap::new(width, height).unwrap(),
            surface: Surface::new(width as i32, height as i32),
            character,
            animator: Animator::new(),
            dpi,
            started: Instant::now(),
            last: None,
            frame: 0,
            moved: false,
            dragging: false,
            sidekick: None,
            sidekick_failed: false,
        }
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

/// The chosen character, falling back to Gecko (and then any).
fn chosen_entry(app: &App) -> Entry {
    app.inner.lock().unwrap().character().clone()
}

/// Rasterise the chosen character for `dpi`. A broken user character must not take the
/// app down: report it in the menu and show the built-in Gecko instead.
fn load_stage(app: &App, dpi: u32) -> Stage {
    let entry = chosen_entry(app);
    let scale = dpi as f32 / 96.0;
    match Character::load(&entry, scale) {
        Ok(character) => Stage::new(character, dpi),
        Err(error) => {
            app.inner.lock().unwrap().problem = Some(format!("{}: {error}", entry.id));
            let (entries, _) = crate::character::list(None);
            let gecko = entries
                .into_iter()
                .find(|e| e.id == "gecko")
                .expect("built-in gecko");
            let character = Character::load(&gecko, scale).expect("built-in gecko loads");
            Stage::new(character, dpi)
        }
    }
}

fn work_area() -> RECT {
    let mut area = RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut RECT as *mut c_void, 0) };
    area
}

/// The saved position if it is still on a monitor, otherwise the bottom-right corner.
fn start_position(saved: Option<(i32, i32)>, width: i32, height: i32) -> (i32, i32) {
    if let Some((x, y)) = saved {
        let centre = POINT {
            x: x + width / 2,
            y: y + height / 2,
        };
        if !unsafe { MonitorFromPoint(centre, MONITOR_DEFAULTTONULL) }.is_null() {
            return (x, y);
        }
    }
    let area = work_area();
    (area.right - width - 32, area.bottom - height - 16)
}

fn window_rect(window: HWND) -> RECT {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe { GetWindowRect(window, &mut rect) };
    rect
}

/// Swap in a new stage, keeping the character's feet where they were.
fn replace_stage(window: HWND, stage: &mut Stage, next: Stage, anchor: Option<RECT>) {
    let old = anchor.unwrap_or_else(|| window_rect(window));
    let (width, height) = (next.character.width as i32, next.character.height as i32);
    let x = (old.left + old.right) / 2 - width / 2;
    let y = old.bottom - height;
    let (moved, dragging) = (stage.moved, stage.dragging);
    *stage = next;
    (stage.moved, stage.dragging) = (moved, dragging);
    unsafe {
        SetWindowPos(
            window,
            null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub fn run(app: Arc<App>) {
    let _ = APP.set(app.clone());
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let stage = load_stage(&app, unsafe { GetDpiForSystem() });
    let (width, height) = (stage.character.width as i32, stage.character.height as i32);
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = wide("AgentSnitchGecko");
        let window_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            style: CS_DBLCLKS,
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&window_class);
        let sidekick_class = wide(SIDEKICK_CLASS);
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: sidekick_class.as_ptr(),
            ..std::mem::zeroed()
        });

        let saved = app.inner.lock().unwrap().state.position;
        let (x, y) = start_position(saved, width, height);
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("Agent Snitch").as_ptr(),
            WS_POPUP,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        assert!(!window.is_null(), "could not create the window");
        STAGE.with_borrow_mut(|slot| {
            let stage = slot.insert(stage);
            // The window may sit on a monitor with other scaling than the primary one.
            let dpi = GetDpiForWindow(window);
            if dpi != 0 && dpi != stage.dpi {
                let next = load_stage(&app, dpi);
                replace_stage(window, stage, next, None);
            }
            tick(&app, window, stage);
        });
        ShowWindow(window, SW_SHOWNOACTIVATE);

        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            if crate::settings::handles(&message) {
                continue; // Tab, Esc and the like in the settings window.
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Advance the animation one frame and draw it if anything changed.
fn tick(app: &App, window: HWND, stage: &mut Stage) {
    if app.recharacter.swap(false, Ordering::SeqCst) {
        let next = load_stage(app, stage.dpi);
        replace_stage(window, stage, next, None);
    }
    let now = stage.now();
    let mut cursor = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut cursor) };
    let events: Vec<(String, bool)> = std::mem::take(&mut *app.reactions.lock().unwrap());
    // Whoever is speaking moves their mouth: the sidekick reports in its own voice.
    let loudness = app.voice.loudness();
    let side_talks = app.sidekick_talking.load(Ordering::SeqCst);
    let side_loudness = if side_talks { loudness } else { None };
    let side_lively = update_sidekick(app, window, stage, now, cursor, &events, side_loudness);
    let side_visible = stage.sidekick.as_ref().is_some_and(|s| s.visible);
    for (event, sub) in events {
        // A subagent's doings are the sidekick's to react to, while it is around.
        if !(sub && side_visible) {
            stage.animator.react(&stage.character.spec, &event, now);
        }
    }

    let rect = window_rect(window);
    let (eye_x, eye_y) = stage.character.eye_point();
    let inputs = Inputs {
        now,
        loudness: if side_talks && side_visible {
            None
        } else {
            loudness
        },
        pointer: (
            (cursor.x - rect.left) as f32 - eye_x,
            (cursor.y - rect.top) as f32 - eye_y,
        ),
        dragging: stage.dragging,
    };
    let (pose, lively) = stage.animator.pose(&stage.character.spec, inputs);
    if stage.last.as_ref() != Some(&pose) {
        stage.character.render(&pose, &mut stage.canvas);
        stage.surface.present(window, &stage.canvas);
        stage.last = Some(pose);
    }
    let frame = if lively || side_lively { FAST } else { SLOW };
    if frame != stage.frame {
        stage.frame = frame;
        unsafe { SetTimer(window, TIMER, frame, None) };
    }
}

/// Show, hide, place and draw the sidekick. Returns whether it needs a high frame rate.
fn update_sidekick(
    app: &App,
    main: HWND,
    stage: &mut Stage,
    now: f64,
    cursor: POINT,
    events: &[(String, bool)],
    loudness: Option<f32>,
) -> bool {
    let busy = app.sidekick.load(Ordering::SeqCst);
    if busy && stage.sidekick.is_none() && !stage.sidekick_failed {
        stage.sidekick = load_sidekick(app, stage.dpi);
        stage.sidekick_failed = stage.sidekick.is_none();
    }
    let main_character = &stage.character;
    let Some(side) = stage.sidekick.as_mut() else {
        return false;
    };
    let spec = &side.character.spec;
    if busy {
        side.leaving = None;
        if !side.visible {
            side.visible = true;
            side.last = None;
            side.animator.react(spec, "spawn", now);
        }
    } else if side.visible && side.leaving.is_none() {
        side.leaving = Some(now);
        side.animator.react(spec, "done", now);
    }
    if side
        .leaving
        .is_some_and(|since| now - since > SIDEKICK_LINGER)
    {
        side.leaving = None;
        side.visible = false;
        unsafe { ShowWindow(side.window, SW_HIDE) };
        return false;
    }
    if !side.visible {
        return false;
    }
    for (event, sub) in events {
        if *sub {
            side.animator.react(spec, event, now);
        }
    }

    let position = sidekick_position(main, main_character, &side.character);
    let shown = unsafe { IsWindowVisible(side.window) } != 0;
    if position != side.position || !shown {
        side.position = position;
        unsafe {
            SetWindowPos(
                side.window,
                HWND_TOPMOST,
                position.0,
                position.1,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    let (eye_x, eye_y) = side.character.eye_point();
    let inputs = Inputs {
        now,
        loudness,
        pointer: (
            (cursor.x - position.0) as f32 - eye_x,
            (cursor.y - position.1) as f32 - eye_y,
        ),
        dragging: false,
    };
    let (pose, lively) = side.animator.pose(spec, inputs);
    if side.last.as_ref() != Some(&pose) {
        side.character.render(&pose, &mut side.canvas);
        side.surface.present(side.window, &side.canvas);
        side.last = Some(pose);
    }
    if !shown {
        // Drawn first, so it never flashes up empty.
        unsafe { ShowWindow(side.window, SW_SHOWNOACTIVATE) };
    }
    lively
}

/// A click-through window with the sidekick character, hidden until needed.
fn load_sidekick(app: &App, dpi: u32) -> Option<Sidekick> {
    let entry = app.inner.lock().unwrap().sidekick().clone();
    let character = match Character::load(&entry, dpi as f32 / 96.0 * SIDEKICK_SIZE) {
        Ok(character) => character,
        Err(error) => {
            app.inner.lock().unwrap().problem = Some(format!("{}: {error}", entry.id));
            return None;
        }
    };
    let (width, height) = (character.width as i32, character.height as i32);
    let window = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            wide(SIDEKICK_CLASS).as_ptr(),
            wide("Agent Snitch sidekick").as_ptr(),
            WS_POPUP,
            0,
            0,
            width,
            height,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if window.is_null() {
        return None;
    }
    Some(Sidekick {
        window,
        canvas: Pixmap::new(character.width, character.height)?,
        surface: Surface::new(width, height),
        character,
        animator: Animator::new(),
        last: None,
        position: (i32::MIN, i32::MIN),
        visible: false,
        leaving: None,
    })
}

/// Beside the main character, feet on the same line: on its left, or on its right when
/// there is no room on the left of the screen.
fn sidekick_position(main: HWND, character: &Character, sidekick: &Character) -> (i32, i32) {
    let rect = window_rect(main);
    let art_left = rect.left + (character.art_width as f32 * PAD_SIDE).round() as i32;
    let art_right = art_left + character.art_width as i32;
    let feet = rect.top + (character.art_height as f32 * (1.0 + PAD_TOP)).round() as i32;
    let (width, height) = (sidekick.art_width as f32, sidekick.art_height as f32);
    let pad = (width * PAD_SIDE).round() as i32;
    let top = feet - (height * (1.0 + PAD_TOP)).round() as i32;
    let left = art_left - width.round() as i32 - pad;
    let area = unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut info);
        info.rcWork
    };
    if left + pad >= area.left {
        (left, top)
    } else {
        (art_right - pad, top)
    }
}

fn with_stage<T>(run: impl FnOnce(&mut Stage) -> T) -> Option<T> {
    STAGE.with_borrow_mut(|stage| stage.as_mut().map(run))
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(app) = APP.get() else {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        WM_TIMER => {
            with_stage(|stage| tick(app, window, stage));
            0
        }
        WM_LBUTTONDOWN => {
            with_stage(|stage| stage.moved = false);
            // Let Windows drag the window as if it had a title bar; returns on release.
            unsafe {
                ReleaseCapture();
                SendMessageW(window, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
            }
            if with_stage(|stage| !stage.moved).unwrap_or(false) {
                app.reactions.lock().unwrap().push(("poke".into(), false));
            }
            0
        }
        WM_MOVING => {
            with_stage(|stage| {
                stage.moved = true;
                stage.dragging = true;
            });
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_EXITSIZEMOVE => {
            let moved = with_stage(|stage| {
                stage.dragging = false;
                stage.moved
            });
            if moved == Some(true) {
                let rect = window_rect(window);
                app.save_position(rect.left, rect.top);
            }
            0
        }
        WM_DPICHANGED => {
            let dpi = (wparam & 0xffff) as u32;
            let suggested = unsafe { *(lparam as *const RECT) };
            with_stage(|stage| {
                if dpi != stage.dpi {
                    let next = load_stage(app, dpi);
                    replace_stage(window, stage, next, Some(suggested));
                }
            });
            0
        }
        WM_LBUTTONDBLCLK => {
            crate::settings::open(app);
            0
        }
        WM_RBUTTONUP => {
            show_menu(app, window);
            0
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

pub fn status_text(ui: &Ui, status: &Status) -> String {
    match status {
        Status::Preparing => ui.status_preparing.clone(),
        Status::Downloading(percent) => ui.status_downloading.replace("{n}", &percent.to_string()),
        Status::Loading => ui.status_loading.clone(),
        Status::Ready(name) => ui.status_ready.replace("{name}", name),
        Status::Sleeping(name) => ui.status_sleeping.replace("{name}", name),
        Status::Unsupported(name) => ui.status_unsupported.replace("{name}", name),
        Status::Failed(reason) => ui.status_failed.replace("{reason}", reason),
    }
}

fn show_menu(app: &Arc<App>, window: HWND) {
    let status = app.voice.status();
    let (ui, problem) = {
        let inner = app.inner.lock().unwrap();
        (inner.locale().ui.clone(), inner.problem.clone())
    };

    let chosen = unsafe {
        let menu = CreatePopupMenu();
        let add = |flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
            AppendMenuW(menu, flags, id, wide(text).as_ptr());
        };
        add(MF_STRING, ID_PREVIEW, &ui.preview);
        add(MF_STRING, ID_SETTINGS, &ui.settings);
        SetMenuDefaultItem(menu, ID_SETTINGS as u32, 0);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        add(MF_STRING | MF_GRAYED, ID_STATUS, &status_text(&ui, &status));
        if let Some(problem) = &problem {
            add(MF_STRING | MF_GRAYED, ID_STATUS, &format!("⚠ {problem}"));
        }
        add(MF_STRING, ID_QUIT, &ui.quit);

        let mut cursor = POINT { x: 0, y: 0 };
        GetCursorPos(&mut cursor);
        SetForegroundWindow(window);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            cursor.x,
            cursor.y,
            0,
            window,
            null(),
        ) as usize;
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        chosen
    };

    match chosen {
        ID_PREVIEW => app.demo.store(true, Ordering::SeqCst),
        ID_SETTINGS => crate::settings::open(app),
        ID_QUIT => unsafe {
            crate::settings::close();
            DestroyWindow(window);
        },
        _ => {}
    }
}

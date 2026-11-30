//! The on-screen character: a borderless, always-on-top layered window with per-pixel
//! alpha. Transparent pixels let clicks through; drag it anywhere, click to poke it,
//! right-click for the menu.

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
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    MONITOR_DEFAULTTONULL, MonitorFromPoint, SelectObject,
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
use crate::character::{Character, Entry, Pose};
use crate::locale::Ui;
use crate::transcript::Category;
use crate::voice::Status;

const TIMER: usize = 1;
/// Frame times in milliseconds while something moves, and while just breathing.
const FAST: u32 = 33;
const SLOW: u32 = 100;

const ID_PREVIEW: usize = 1;
const ID_OPEN_CONFIG: usize = 2;
const ID_RELOAD: usize = 3;
const ID_STATUS: usize = 4;
const ID_QUIT: usize = 5;
const ID_CATEGORY: usize = 10;
const ID_LANGUAGE_AUTO: usize = 100;
const ID_LANGUAGE: usize = 101;
const ID_CHARACTER: usize = 300;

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
    id: String,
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
}

impl Stage {
    fn new(id: String, character: Character, dpi: u32) -> Self {
        let (width, height) = (character.width, character.height);
        Self {
            id,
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
        }
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

/// The chosen character, falling back to Gecko (and then any).
fn chosen_entry(app: &App) -> Entry {
    let inner = app.inner.lock().unwrap();
    let wanted = &inner.state.character;
    inner
        .characters
        .iter()
        .find(|e| e.id == *wanted)
        .or_else(|| inner.characters.iter().find(|e| e.id == "gecko"))
        .or_else(|| inner.characters.first())
        .cloned()
        .expect("built-in characters are always present")
}

/// Rasterise the chosen character for `dpi`. A broken user character must not take the
/// app down: report it in the menu and show the built-in Gecko instead.
fn load_stage(app: &App, dpi: u32) -> Stage {
    let entry = chosen_entry(app);
    let scale = dpi as f32 / 96.0;
    match Character::load(&entry, scale) {
        Ok(character) => Stage::new(entry.id, character, dpi),
        Err(error) => {
            app.inner.lock().unwrap().problem = Some(format!("{}: {error}", entry.id));
            let (entries, _) = crate::character::list(None);
            let gecko = entries
                .into_iter()
                .find(|e| e.id == "gecko")
                .expect("built-in gecko");
            let character = Character::load(&gecko, scale).expect("built-in gecko loads");
            Stage::new(gecko.id, character, dpi)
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
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&window_class);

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
    let events: Vec<String> = std::mem::take(&mut *app.reactions.lock().unwrap());
    for event in events {
        stage.animator.react(&stage.character.spec, &event, now);
    }

    let mut cursor = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut cursor) };
    let rect = window_rect(window);
    let (eye_x, eye_y) = stage.character.eye_point();
    let inputs = Inputs {
        now,
        loudness: app.voice.loudness(),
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
    let frame = if lively { FAST } else { SLOW };
    if frame != stage.frame {
        stage.frame = frame;
        unsafe { SetTimer(window, TIMER, frame, None) };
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
                app.reactions.lock().unwrap().push("poke".into());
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

fn status_text(ui: &Ui, status: &Status) -> String {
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
    let current = with_stage(|stage| stage.id.clone()).unwrap_or_default();
    let (ui, enabled, language, languages, problem, characters) = {
        let inner = app.inner.lock().unwrap();
        let code = inner.locale().code.clone();
        let characters: Vec<(String, String)> = inner
            .characters
            .iter()
            .map(|c| (c.id.clone(), c.spec.display_name(&code).to_owned()))
            .collect();
        let languages: Vec<(String, String)> = inner
            .locales
            .list
            .iter()
            .map(|l| (l.code.clone(), l.meta.name.clone()))
            .collect();
        let enabled: Vec<bool> = Category::ALL
            .iter()
            .map(|c| inner.announcer.enabled.contains(c))
            .collect();
        (
            inner.locale().ui.clone(),
            enabled,
            inner.state.language.clone(),
            languages,
            inner.problem.clone(),
            characters,
        )
    };
    let label = |category: Category| match category {
        Category::Attention => &ui.attention,
        Category::Progress => &ui.progress,
        Category::Error => &ui.error,
        Category::Detail => &ui.detail,
        Category::Done => &ui.done,
    };

    let chosen = unsafe {
        let menu = CreatePopupMenu();
        let add = |menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
            AppendMenuW(menu, flags, id, wide(text).as_ptr());
        };
        let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        add(menu, MF_STRING, ID_PREVIEW, &ui.preview);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        for (index, category) in Category::ALL.into_iter().enumerate() {
            add(
                menu,
                MF_STRING | check(enabled[index]),
                ID_CATEGORY + index,
                label(category),
            );
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());

        let languages_menu = CreatePopupMenu();
        add(
            languages_menu,
            MF_STRING | check(language == "auto"),
            ID_LANGUAGE_AUTO,
            &ui.auto_language,
        );
        AppendMenuW(languages_menu, MF_SEPARATOR, 0, null());
        for (index, (code, name)) in languages.iter().enumerate() {
            add(
                languages_menu,
                MF_STRING | check(language == *code),
                ID_LANGUAGE + index,
                name,
            );
        }
        add(menu, MF_POPUP, languages_menu as usize, &ui.language);

        let characters_menu = CreatePopupMenu();
        for (index, (id, name)) in characters.iter().enumerate() {
            add(
                characters_menu,
                MF_STRING | check(current == *id),
                ID_CHARACTER + index,
                name,
            );
        }
        add(menu, MF_POPUP, characters_menu as usize, &ui.character);
        add(menu, MF_STRING, ID_OPEN_CONFIG, &ui.open_config);
        add(menu, MF_STRING, ID_RELOAD, &ui.reload);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        add(
            menu,
            MF_STRING | MF_GRAYED,
            ID_STATUS,
            &status_text(&ui, &status),
        );
        if let Some(problem) = &problem {
            add(
                menu,
                MF_STRING | MF_GRAYED,
                ID_STATUS,
                &format!("⚠ {problem}"),
            );
        }
        add(menu, MF_STRING, ID_QUIT, &ui.quit);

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
        DestroyMenu(menu); // also destroys the submenus
        chosen
    };

    match chosen {
        ID_PREVIEW => app.demo.store(true, Ordering::SeqCst),
        ID_OPEN_CONFIG => {
            let _ = std::fs::create_dir_all(app.data_dir.join("locales"));
            let _ = std::process::Command::new("explorer")
                .arg(&app.data_dir)
                .spawn();
        }
        ID_RELOAD => app.reload.store(true, Ordering::SeqCst),
        ID_QUIT => unsafe {
            DestroyWindow(window);
        },
        ID_LANGUAGE_AUTO => app.set_language("auto".into()),
        id if (ID_CATEGORY..ID_CATEGORY + Category::ALL.len()).contains(&id) => {
            app.toggle(Category::ALL[id - ID_CATEGORY]);
        }
        id if id >= ID_CHARACTER && id - ID_CHARACTER < characters.len() => {
            app.set_character(characters[id - ID_CHARACTER].0.clone());
        }
        id if id >= ID_LANGUAGE && id - ID_LANGUAGE < languages.len() => {
            app.set_language(languages[id - ID_LANGUAGE].0.clone());
        }
        _ => {}
    }
}

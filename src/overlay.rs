//! The on-screen gecko: a borderless, always-on-top layered window with per-pixel alpha.
//! Transparent pixels let clicks through; drag Gecko anywhere, right-click for the menu.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, HDC, MONITOR_DEFAULTTONULL,
    MonitorFromPoint, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::App;
use crate::locale::Ui;
use crate::transcript::Category;
use crate::voice::Status;

const SPRITE: &[u8] = include_bytes!("../assets/mascot-overlay.png");
/// Extra rows above the sprite so it has room to hop while talking.
const HOP: i32 = 6;
const HOP_FRAMES: [i32; 4] = [0, 3, 6, 3];
const TIMER: usize = 1;

const ID_PREVIEW: usize = 1;
const ID_OPEN_CONFIG: usize = 2;
const ID_RELOAD: usize = 3;
const ID_STATUS: usize = 4;
const ID_QUIT: usize = 5;
const ID_CATEGORY: usize = 10;
const ID_LANGUAGE_AUTO: usize = 100;
const ID_LANGUAGE: usize = 101;

static APP: OnceLock<Arc<App>> = OnceLock::new();

thread_local! {
    static CANVAS: RefCell<Option<Canvas>> = const { RefCell::new(None) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Returns `false` when another Gecko is already running.
pub fn claim_single_instance() -> bool {
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide("Local\\AgentSnitchGecko").as_ptr());
        // The handle is kept open on purpose until the process exits.
        !mutex.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Premultiplied BGRA pixels in a DIB section, pushed to the window with UpdateLayeredWindow.
struct Canvas {
    dc: HDC,
    bits: *mut u8,
    width: i32,
    height: i32,
    sprite: Vec<u8>,
    sprite_width: i32,
    sprite_height: i32,
    hop: i32,
}

impl Canvas {
    fn new() -> Self {
        let decoder = png::Decoder::new(std::io::Cursor::new(SPRITE));
        let mut reader = decoder.read_info().expect("mascot image is invalid");
        let mut rgba = vec![
            0;
            reader
                .output_buffer_size()
                .expect("mascot image is too large")
        ];
        let info = reader
            .next_frame(&mut rgba)
            .expect("mascot image is invalid");
        assert_eq!(
            info.color_type,
            png::ColorType::Rgba,
            "mascot image must be RGBA"
        );
        let sprite: Vec<u8> = rgba[..info.buffer_size()]
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let alpha = p[3] as u32;
                let scale = |c: u8| ((c as u32 * alpha + 127) / 255) as u8;
                [scale(p[2]), scale(p[1]), scale(p[0]), p[3]]
            })
            .collect();
        let (sprite_width, sprite_height) = (info.width as i32, info.height as i32);
        let (width, height) = (sprite_width, sprite_height + HOP);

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
                bits: bits as *mut u8,
                width,
                height,
                sprite,
                sprite_width,
                sprite_height,
                hop: -1,
            }
        }
    }

    fn draw(&mut self, window: HWND, hop: i32) {
        if hop == self.hop {
            return;
        }
        self.hop = hop;
        let stride = self.width as usize * 4;
        let pixels =
            unsafe { std::slice::from_raw_parts_mut(self.bits, stride * self.height as usize) };
        pixels.fill(0);
        let top = (HOP - hop) as usize;
        let row = self.sprite_width as usize * 4;
        for y in 0..self.sprite_height as usize {
            pixels[(top + y) * stride..][..row].copy_from_slice(&self.sprite[y * row..][..row]);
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

pub fn run(app: Arc<App>) {
    let _ = APP.set(app.clone());
    let canvas = Canvas::new();
    let (width, height) = (canvas.width, canvas.height);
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
        CANVAS.with_borrow_mut(|slot| {
            let canvas = slot.insert(canvas);
            canvas.draw(window, 0);
        });
        ShowWindow(window, SW_SHOWNOACTIVATE);
        SetTimer(window, TIMER, 70, None);

        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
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
            let hop = if app.voice.is_speaking() {
                let frame = (std::time::UNIX_EPOCH
                    .elapsed()
                    .unwrap_or_default()
                    .as_millis()
                    / 80) as usize;
                HOP_FRAMES[frame % HOP_FRAMES.len()]
            } else {
                0
            };
            CANVAS.with_borrow_mut(|canvas| {
                if let Some(canvas) = canvas {
                    canvas.draw(window, hop);
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            // Let Windows drag the window as if it had a title bar.
            unsafe {
                ReleaseCapture();
                SendMessageW(window, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
            }
            0
        }
        WM_EXITSIZEMOVE => {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { GetWindowRect(window, &mut rect) } != 0 {
                app.save_position(rect.left, rect.top);
            }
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
    let (ui, enabled, language, languages, problem) = {
        let inner = app.inner.lock().unwrap();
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
        )
    };
    let label = |category: Category| match category {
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
        DestroyMenu(menu); // also destroys the language submenu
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
        id if id >= ID_LANGUAGE && id - ID_LANGUAGE < languages.len() => {
            app.set_language(languages[id - ID_LANGUAGE].0.clone());
        }
        _ => {}
    }
}

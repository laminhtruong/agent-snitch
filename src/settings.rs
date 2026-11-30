//! The settings window: what the right-click menu used to hold (language, character,
//! what to speak about) plus the voice: model, speaker, speed and pitch, and adding a
//! sherpa-onnx model of your own. Every change applies at once; there is no OK button.
//!
//! It runs on the overlay's thread and shares its message loop.

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_WINDOW, CreateFontIndirectW, DeleteObject, GetMonitorInfoW, GetSysColorBrush, HBRUSH,
    HDC, HFONT, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, SetBkMode, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{
    BST_CHECKED, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, ICC_UPDOWN_CLASS, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, TB_THUMBTRACK, TBM_SETPAGESIZE, TBM_SETPOS, TBM_SETRANGE, TBS_NOTICKS,
    UDM_SETBUDDY, UDM_SETPOS32, UDM_SETRANGE32, UDS_ALIGNRIGHT, UDS_ARROWKEYS, UDS_SETBUDDYINT,
};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::App;
use crate::config::{BABBLE, SUPERTONIC, detect_model};
use crate::locale::Ui;
use crate::overlay::status_text;
use crate::transcript::Category;

const CLASS: &str = "AgentSnitchSettings";
const TIMER: usize = 1;
/// Fires once, after "Reload" has had time to read the files again.
const RELOADED: usize = 2;
/// Rebuild the controls once the message that asked for it is fully handled: a combo box
/// destroyed inside its own CBN_SELCHANGE (e.g. picking another language) still touches
/// itself afterwards and crashes.
const WM_REBUILD: u32 = WM_APP + 1;
const TBM_GETPOS: u32 = WM_USER;
/// Static control styles (in windows-sys they need the SystemServices feature).
const SS_LEFT: u32 = 0;
const SS_NOPREFIX: u32 = 0x80;

const ID_LANGUAGE: i32 = 101;
const ID_CHARACTER: i32 = 102;
const ID_CATEGORY: i32 = 110;
const ID_VOICE: i32 = 120;
const ID_ADD: i32 = 121;
const ID_REMOVE: i32 = 122;
const ID_SPEAKER: i32 = 123;
const ID_SPEED: i32 = 125;
const ID_PITCH: i32 = 127;
const ID_TEST: i32 = 129;
const ID_RESET: i32 = 130;
const ID_FOLDER: i32 = 140;
const ID_RELOAD: i32 = 141;
const ID_RESET_ALL: i32 = 142;
/// Esc sends IDCANCEL through `IsDialogMessageW`, so Close shares it.
const ID_CLOSE: i32 = IDCANCEL;

/// Window style, and the size of the area inside it in 96-DPI pixels.
const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const EX_STYLE: u32 = WS_EX_CONTROLPARENT;
const WIDTH: i32 = 480;
const HEIGHT: i32 = 564;

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
    static APP: RefCell<Option<Arc<App>>> = const { RefCell::new(None) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// The controls of the open window and what their list entries stand for.
struct View {
    app: Arc<App>,
    ui: Ui,
    dpi: u32,
    font: HFONT,
    children: Vec<HWND>,
    /// Locale codes, "auto" first.
    languages: Vec<String>,
    characters: Vec<String>,
    /// "" (config.toml), the built-ins, then saved model names.
    voices: Vec<String>,
    voice: HWND,
    remove: HWND,
    spin: HWND,
    speed: HWND,
    speed_value: HWND,
    pitch: HWND,
    pitch_value: HWND,
    status: HWND,
}

/// What to do once the view is no longer borrowed.
enum After {
    Nothing,
    Rebuild,
    Close,
}

/// Show the settings window, or bring it forward if it is open already.
pub fn open(app: &Arc<App>) {
    let existing = WINDOW.get();
    if !existing.is_null() {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        return;
    }
    APP.with_borrow_mut(|slot| *slot = Some(app.clone()));
    unsafe {
        let controls = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_BAR_CLASSES | ICC_UPDOWN_CLASS,
        };
        InitCommonControlsEx(&controls);
        let instance = GetModuleHandleW(null());
        let class = wide(CLASS);
        let window_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(instance, std::ptr::without_provenance(1)),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&window_class); // fails harmlessly when already registered
        let title = wide(&app.inner.lock().unwrap().locale().ui.settings_title);
        let window = CreateWindowExW(
            EX_STYLE,
            class.as_ptr(),
            title.as_ptr(),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WIDTH,
            HEIGHT,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return;
        }
        WINDOW.set(window);
        let dpi = GetDpiForWindow(window).max(96);
        build(window, app, dpi);
        // Centre on the monitor under the mouse.
        let (width, height) = outer_size(dpi);
        let mut cursor = std::mem::zeroed();
        GetCursorPos(&mut cursor);
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..std::mem::zeroed()
        };
        GetMonitorInfoW(
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        );
        let area = monitor.rcWork;
        SetWindowPos(
            window,
            null_mut(),
            (area.left + area.right - width) / 2,
            (area.top + area.bottom - height) / 2,
            width,
            height,
            SWP_NOZORDER,
        );
        SetTimer(window, TIMER, 500, None);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
    }
}

/// Close the window if it is open (when the app quits).
pub fn close() {
    let window = WINDOW.get();
    if !window.is_null() {
        unsafe { DestroyWindow(window) };
    }
}

/// Keyboard navigation for the window; `true` when the message was used up.
pub fn handles(message: &MSG) -> bool {
    let window = WINDOW.get();
    !window.is_null() && unsafe { IsDialogMessageW(window, message) } != 0
}

fn outer_size(dpi: u32) -> (i32, i32) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: scale(WIDTH, dpi),
        bottom: scale(HEIGHT, dpi),
    };
    unsafe { AdjustWindowRectExForDpi(&mut rect, STYLE, 0, EX_STYLE, dpi) };
    (rect.right - rect.left, rect.bottom - rect.top)
}

fn scale(value: i32, dpi: u32) -> i32 {
    value * dpi as i32 / 96
}

fn message_font(dpi: u32) -> HFONT {
    unsafe {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..std::mem::zeroed()
        };
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            &mut metrics as *mut _ as *mut _,
            0,
            dpi,
        );
        CreateFontIndirectW(&metrics.lfMessageFont)
    }
}

/// Collects controls as they are made.
struct Builder {
    window: HWND,
    dpi: u32,
    font: HFONT,
    children: Vec<HWND>,
}

impl Builder {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        class: &str,
        text: &str,
        style: u32,
        id: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> HWND {
        let s = |v| scale(v, self.dpi);
        let control = unsafe {
            CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                s(x),
                s(y),
                s(w),
                s(h),
                self.window,
                id as isize as HMENU,
                GetModuleHandleW(null()),
                null(),
            )
        };
        unsafe { SendMessageW(control, WM_SETFONT, self.font as usize, 1) };
        self.children.push(control);
        control
    }

    fn label(&mut self, text: &str, x: i32, y: i32, w: i32) -> HWND {
        self.add("STATIC", text, SS_LEFT, -1, x, y + 3, w, 20)
    }

    fn button(&mut self, text: &str, id: i32, x: i32, y: i32, w: i32) -> HWND {
        self.add(
            "BUTTON",
            text,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            id,
            x,
            y,
            w,
            26,
        )
    }

    fn group(&mut self, text: &str, y: i32, h: i32) {
        self.add("BUTTON", text, BS_GROUPBOX as u32, -1, 10, y, WIDTH - 20, h);
    }

    fn combo(
        &mut self,
        id: i32,
        x: i32,
        y: i32,
        w: i32,
        items: &[String],
        selected: usize,
    ) -> HWND {
        let combo = self.add(
            "COMBOBOX",
            "",
            WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
            id,
            x,
            y,
            w,
            240,
        );
        for item in items {
            unsafe { SendMessageW(combo, CB_ADDSTRING, 0, wide(item).as_ptr() as LPARAM) };
        }
        unsafe { SendMessageW(combo, CB_SETCURSEL, selected, 0) };
        combo
    }

    fn slider(&mut self, id: i32, x: i32, y: i32) -> (HWND, HWND) {
        let bar = self.add(
            "msctls_trackbar32",
            "",
            WS_TABSTOP | TBS_NOTICKS,
            id,
            x - 4,
            y,
            250,
            28,
        );
        unsafe {
            // 0.50 to 2.00, in hundredths.
            SendMessageW(bar, TBM_SETRANGE, 1, (50 | (200 << 16)) as LPARAM);
            SendMessageW(bar, TBM_SETPAGESIZE, 0, 10);
        }
        let value = self.add("STATIC", "", SS_LEFT, -1, x + 252, y + 4, 70, 20);
        (bar, value)
    }
}

/// Make every control from the current settings.
fn build(window: HWND, app: &Arc<App>, dpi: u32) {
    let (ui, language, languages, character, characters, enabled, models) = {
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
        let models: Vec<String> = inner.state.models.iter().map(|m| m.name.clone()).collect();
        (
            inner.locale().ui.clone(),
            inner.state.language.clone(),
            languages,
            inner.state.character.clone(),
            characters,
            enabled,
            models,
        )
    };
    unsafe { SetWindowTextW(window, wide(&ui.settings_title).as_ptr()) };
    let mut b = Builder {
        window,
        dpi,
        font: message_font(dpi),
        children: Vec::new(),
    };
    let (label_x, label_w, x, w) = (24, 104, 132, 324);

    // General.
    let top = 8;
    b.group(&ui.general, top, 176);
    let mut codes = vec!["auto".to_owned()];
    let mut names = vec![ui.auto_language.clone()];
    for (code, name) in languages {
        codes.push(code);
        names.push(name);
    }
    let selected = codes.iter().position(|c| *c == language).unwrap_or(0);
    b.label(&ui.language, label_x, top + 24, label_w);
    b.combo(ID_LANGUAGE, x, top + 24, w, &names, selected);

    let selected = characters
        .iter()
        .position(|(id, _)| *id == character)
        .unwrap_or(0);
    let names: Vec<String> = characters.iter().map(|(_, name)| name.clone()).collect();
    b.label(&ui.character, label_x, top + 58, label_w);
    b.combo(ID_CHARACTER, x, top + 58, w, &names, selected);

    b.label(&ui.speak_about, label_x, top + 94, label_w);
    for (index, category) in Category::ALL.into_iter().enumerate() {
        let text = match category {
            Category::Attention => &ui.attention,
            Category::Progress => &ui.progress,
            Category::Error => &ui.error,
            Category::Detail => &ui.detail,
            Category::Done => &ui.done,
        };
        let (column, row) = ((index % 2) as i32, (index / 2) as i32);
        let check = b.add(
            "BUTTON",
            text,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            ID_CATEGORY + index as i32,
            x + column * 164,
            top + 94 + row * 24,
            160,
            22,
        );
        if enabled[index] {
            unsafe { SendMessageW(check, BM_SETCHECK, BST_CHECKED as usize, 0) };
        }
    }

    // Voice.
    let top = 196;
    b.group(&ui.voice, top, 278);
    let mut voices = vec![String::new(), SUPERTONIC.to_owned(), BABBLE.to_owned()];
    let mut names = vec![
        ui.voice_default.clone(),
        ui.voice_builtin.clone(),
        ui.voice_babble.clone(),
    ];
    voices.extend(models.iter().cloned());
    names.extend(models);
    b.label(&ui.voice_model, label_x, top + 24, label_w);
    let voice = b.combo(ID_VOICE, x, top + 24, w, &names, 0);
    b.button(&ui.add_model, ID_ADD, x, top + 56, 130);
    let remove = b.button(&ui.remove_model, ID_REMOVE, x + 138, top + 56, 110);

    b.label(&ui.speaker, label_x, top + 94, label_w);
    let speaker = b.add(
        "EDIT",
        "",
        WS_TABSTOP | WS_BORDER | ES_NUMBER as u32,
        ID_SPEAKER,
        x,
        top + 94,
        70,
        24,
    );
    let spin = b.add(
        "msctls_updown32",
        "",
        UDS_SETBUDDYINT | UDS_ALIGNRIGHT | UDS_ARROWKEYS,
        -1,
        0,
        0,
        0,
        0,
    );
    unsafe {
        SendMessageW(spin, UDM_SETBUDDY, speaker as usize, 0);
        SendMessageW(spin, UDM_SETRANGE32, 0, 999);
    }

    b.label(&ui.speed, label_x, top + 128, label_w);
    let (speed, speed_value) = b.slider(ID_SPEED, x, top + 126);
    b.label(&ui.pitch, label_x, top + 162, label_w);
    let (pitch, pitch_value) = b.slider(ID_PITCH, x, top + 160);

    b.button(&ui.preview, ID_TEST, x, top + 196, 160);
    b.button(&ui.reset_voice, ID_RESET, x + 168, top + 196, 130);
    let status = b.add(
        "STATIC",
        "",
        SS_LEFT | SS_NOPREFIX,
        -1,
        label_x,
        top + 232,
        WIDTH - 2 * label_x,
        36,
    );

    // Bottom row.
    let y = HEIGHT - 78;
    b.button(&ui.open_config, ID_FOLDER, 10, y, 150);
    b.button(&ui.reload, ID_RELOAD, 168, y, 200);
    b.button(&ui.reset_all, ID_RESET_ALL, 10, y + 34, 150);
    b.button(&ui.close, ID_CLOSE, WIDTH - 100, y + 34, 90);

    let view = View {
        app: app.clone(),
        ui,
        dpi,
        font: b.font,
        children: b.children,
        languages: codes,
        characters: characters.into_iter().map(|(id, _)| id).collect(),
        voices,
        voice,
        remove,
        spin,
        speed,
        speed_value,
        pitch,
        pitch_value,
        status,
    };
    view.show_voice();
    view.show_status();
    VIEW.with_borrow_mut(|slot| *slot = Some(view));
}

/// Remove every control, e.g. to make them again in another language or size.
fn tear_down() {
    if let Some(view) = VIEW.with_borrow_mut(Option::take) {
        for child in view.children {
            unsafe { DestroyWindow(child) };
        }
        unsafe { DeleteObject(view.font) };
    }
}

fn rebuild(window: HWND, dpi: u32) {
    let Some(app) = APP.with_borrow(Clone::clone) else {
        return;
    };
    tear_down();
    build(window, &app, dpi);
}

impl View {
    /// Put the voice settings in force into the voice controls.
    fn show_voice(&self) {
        let (choice, voice, babble) = {
            let inner = self.app.inner.lock().unwrap();
            let voice = inner.voice_settings().0;
            let babble = voice.model.as_ref().is_some_and(|m| m.kind == "babble");
            (inner.state.voice.model.clone(), voice, babble)
        };
        let index = self.voices.iter().position(|v| *v == choice).unwrap_or(0);
        unsafe {
            SendMessageW(self.voice, CB_SETCURSEL, index, 0);
            EnableWindow(self.remove, (index >= 3) as i32);
            SendMessageW(self.spin, UDM_SETPOS32, 0, voice.speaker as LPARAM);
            SendMessageW(self.speed, TBM_SETPOS, 1, hundredths(voice.speed));
            SendMessageW(self.pitch, TBM_SETPOS, 1, hundredths(voice.pitch));
            // Babble has no recording to pitch: its speaker number sets the note.
            EnableWindow(self.pitch, (!babble) as i32);
            EnableWindow(self.pitch_value, (!babble) as i32);
        }
        self.show_value(self.speed_value, voice.speed);
        self.show_value(self.pitch_value, voice.pitch);
    }

    fn show_value(&self, label: HWND, value: f32) {
        let text = wide(&format!("{value:.2}×"));
        unsafe { SetWindowTextW(label, text.as_ptr()) };
    }

    fn show_status(&self) {
        let (status, problem) = (
            self.app.voice.status(),
            self.app.inner.lock().unwrap().problem.clone(),
        );
        let mut text = status_text(&self.ui, &status);
        if let Some(problem) = problem {
            text += &format!("\n⚠ {problem}");
        }
        let mut current = vec![0u16; 1024];
        let length =
            unsafe { GetWindowTextW(self.status, current.as_mut_ptr(), current.len() as i32) };
        if String::from_utf16_lossy(&current[..length.max(0) as usize]) != text {
            unsafe { SetWindowTextW(self.status, wide(&text).as_ptr()) };
        }
    }

    fn slider_value(bar: HWND) -> f32 {
        unsafe { SendMessageW(bar, TBM_GETPOS, 0, 0) as f32 / 100.0 }
    }

    fn command(&self, window: HWND, id: i32, code: u32, control: HWND) -> After {
        let app = &self.app;
        let selection = || unsafe { SendMessageW(control, CB_GETCURSEL, 0, 0) };
        match (id, code) {
            (ID_LANGUAGE, CBN_SELCHANGE) => {
                if let Some(code) = self.languages.get(selection() as usize) {
                    app.set_language(code.clone());
                    return After::Rebuild;
                }
            }
            (ID_CHARACTER, CBN_SELCHANGE) => {
                if let Some(id) = self.characters.get(selection() as usize) {
                    app.set_character(id.clone());
                }
            }
            (ID_VOICE, CBN_SELCHANGE) => {
                if let Some(choice) = self.voices.get(selection() as usize) {
                    app.update_voice(|state| state.voice.model = choice.clone());
                    self.show_voice();
                }
            }
            (ID_SPEAKER, EN_CHANGE) => {
                let mut text = [0u16; 16];
                let length =
                    unsafe { GetWindowTextW(control, text.as_mut_ptr(), text.len() as i32) };
                if let Ok(speaker) = String::from_utf16_lossy(&text[..length.max(0) as usize])
                    .trim()
                    .parse::<i32>()
                {
                    app.update_voice(|state| state.voice.speaker = Some(speaker));
                }
            }
            (ID_ADD, BN_CLICKED) => return self.add_model(window),
            (ID_REMOVE, BN_CLICKED) => {
                let index = unsafe { SendMessageW(self.voice, CB_GETCURSEL, 0, 0) } as usize;
                if index >= 3
                    && let Some(name) = self.voices.get(index)
                {
                    app.remove_model(name);
                    return After::Rebuild;
                }
            }
            (ID_TEST, BN_CLICKED) => app.demo.store(true, Ordering::SeqCst),
            (ID_RESET, BN_CLICKED) => {
                app.update_voice(|state| state.voice = Default::default());
                self.show_voice();
            }
            (ID_FOLDER, BN_CLICKED) => {
                let _ = std::fs::create_dir_all(app.data_dir.join("locales"));
                let _ = std::process::Command::new("explorer")
                    .arg(&app.data_dir)
                    .spawn();
            }
            (ID_RELOAD, BN_CLICKED) => {
                app.reload.store(true, Ordering::SeqCst);
                unsafe { SetTimer(window, RELOADED, 800, None) };
            }
            (ID_RESET_ALL, BN_CLICKED) => {
                let text = wide(&self.ui.reset_all_confirm);
                let caption = wide(&self.ui.reset_all);
                let answer = unsafe {
                    MessageBoxW(
                        window,
                        text.as_ptr(),
                        caption.as_ptr(),
                        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                };
                if answer == IDYES {
                    app.reset_settings();
                    unsafe { SetTimer(window, RELOADED, 800, None) };
                }
            }
            (ID_CLOSE, _) => return After::Close,
            (id, BN_CLICKED) if (ID_CATEGORY..ID_CATEGORY + 5).contains(&id) => {
                app.toggle(Category::ALL[(id - ID_CATEGORY) as usize]);
            }
            _ => {}
        }
        After::Nothing
    }

    fn add_model(&self, window: HWND) -> After {
        let mut path = vec![0u16; 1024];
        let filter: Vec<u16> = "ONNX (*.onnx)\0*.onnx\0\0".encode_utf16().collect();
        let title = wide(&self.ui.pick_model);
        let mut dialog = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: window,
            lpstrFilter: filter.as_ptr(),
            lpstrFile: path.as_mut_ptr(),
            nMaxFile: path.len() as u32,
            lpstrTitle: title.as_ptr(),
            Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            ..unsafe { std::mem::zeroed() }
        };
        if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
            return After::Nothing;
        }
        let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        let file = std::path::PathBuf::from(String::from_utf16_lossy(&path[..end]));
        match detect_model(&file) {
            Ok((name, model)) => {
                self.app.add_model(name, model);
                After::Rebuild
            }
            Err(error) => {
                let text = wide(&format!("{}\n\n{error}", file.display()));
                let caption = wide(&self.ui.add_model_failed);
                unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), MB_ICONWARNING) };
                After::Nothing
            }
        }
    }

    fn scroll(&self, bar: HWND, code: u32) {
        let (label, value) = (
            if bar == self.speed {
                self.speed_value
            } else if bar == self.pitch {
                self.pitch_value
            } else {
                return;
            },
            Self::slider_value(bar),
        );
        self.show_value(label, value);
        // Apply when the thumb is let go, or moved by the keyboard.
        if code != TB_THUMBTRACK {
            let speed = bar == self.speed;
            self.app.update_voice(|state| {
                if speed {
                    state.voice.speed = Some(value);
                } else {
                    state.voice.pitch = Some(value);
                }
            });
        }
    }
}

fn hundredths(value: f32) -> LPARAM {
    (value.clamp(0.5, 2.0) * 100.0).round() as LPARAM
}

/// Run `action` with the view, unless it is busy: then the message came from the view
/// changing its own controls (or from a dialog it opened) and is ignored.
fn with_view<T>(action: impl FnOnce(&View) -> T) -> Option<T> {
    VIEW.with(|cell| cell.try_borrow_mut().ok()?.as_ref().map(action))
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => unsafe {
            SetBkMode(wparam as HDC, TRANSPARENT as i32);
            GetSysColorBrush(COLOR_WINDOW) as LRESULT
        },
        WM_COMMAND => {
            let (id, code) = ((wparam & 0xffff) as i32, (wparam >> 16) as u32 & 0xffff);
            let after = with_view(|view| view.command(window, id, code, lparam as HWND));
            match after {
                Some(After::Rebuild) => unsafe {
                    PostMessageW(window, WM_REBUILD, 0, 0);
                },
                Some(After::Close) => unsafe {
                    PostMessageW(window, WM_CLOSE, 0, 0);
                },
                _ => {}
            }
            0
        }
        WM_HSCROLL => {
            with_view(|view| view.scroll(lparam as HWND, (wparam & 0xffff) as u32));
            0
        }
        WM_REBUILD => {
            let dpi = with_view(|view| view.dpi).unwrap_or(96);
            rebuild(window, dpi);
            0
        }
        WM_TIMER if wparam == RELOADED => {
            unsafe { KillTimer(window, RELOADED) };
            let dpi = with_view(|view| view.dpi).unwrap_or(96);
            rebuild(window, dpi);
            0
        }
        WM_TIMER => {
            with_view(View::show_status);
            0
        }
        WM_DPICHANGED => {
            let dpi = (wparam & 0xffff) as u32;
            let suggested = unsafe { *(lparam as *const RECT) };
            rebuild(window, dpi);
            let (width, height) = outer_size(dpi);
            unsafe {
                SetWindowPos(
                    window,
                    null_mut(),
                    suggested.left,
                    suggested.top,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            0
        }
        WM_DESTROY => {
            tear_down();
            WINDOW.set(null_mut());
            0
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

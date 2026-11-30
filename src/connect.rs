//! Janelinha "Conectar serviço": campo de chave (oculto) + Salvar/Cancelar.

use crate::providers::PROVIDERS;
use crate::util::wide;
use std::cell::Cell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

const ID_SAVE: usize = 1; // IDOK: Enter
const ID_CANCEL: usize = 2; // IDCANCEL: Esc
const ES_PASSWORD: u32 = 0x0020;
const ES_AUTOHSCROLL: u32 = 0x0080;
const BS_DEFPUSHBUTTON: u32 = 0x0001;

thread_local! {
    static DIALOG: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static EDIT: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static PROVIDER: Cell<usize> = const { Cell::new(0) };
    static FONT: Cell<HFONT> = const { Cell::new(HFONT(std::ptr::null_mut())) };
    static ON_SAVE: Cell<Option<fn(usize, String)>> = const { Cell::new(None) };
}

/// Janela aberta agora (para o loop de mensagens tratar Tab/Enter/Esc).
pub fn current() -> HWND {
    DIALOG.with(|d| d.get())
}

/// Abre a janela de conexão do serviço `idx`. `on_save` recebe a chave digitada.
pub fn open(idx: usize, dpi: u32, on_save: fn(usize, String)) {
    let old = current();
    if !old.0.is_null() {
        unsafe {
            let _ = DestroyWindow(old);
        }
    }
    let p = &PROVIDERS[idx];
    let help = p.key.as_ref().map(|k| k.help).unwrap_or("");
    let s = |v: i32| v * dpi as i32 / 96;
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        let class = w!("LimitesConnect");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut _),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc); // falha inofensiva se já registrada

        let (ww, wh) = (s(440), s(200));
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), Default::default());
        let x = (work.left + work.right - ww) / 2;
        let y = (work.top + work.bottom - wh) / 2;
        let title = wide(&format!("Conectar {}", p.caption));
        let Ok(dlg) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
            class,
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            x,
            y,
            ww,
            wh,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };

        let mut lf = LOGFONTW { lfHeight: -s(13), lfWeight: 400, lfQuality: CLEARTYPE_QUALITY, ..Default::default() };
        for (i, c) in "Segoe UI".encode_utf16().enumerate() {
            lf.lfFaceName[i] = c;
        }
        let font = CreateFontIndirectW(&lf);

        let mut rc = RECT::default();
        let _ = GetClientRect(dlg, &mut rc);
        let cw = rc.right;
        let child = |class: PCWSTR, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, id: usize| {
            let t = wide(text);
            let hwnd = CreateWindowExW(
                if class == w!("EDIT") { WS_EX_CLIENTEDGE } else { WINDOW_EX_STYLE(0) },
                class,
                PCWSTR(t.as_ptr()),
                WINDOW_STYLE(style) | WS_CHILD | WS_VISIBLE,
                x,
                y,
                w,
                h,
                dlg,
                HMENU(id as *mut _),
                hinst,
                None,
            )
            .unwrap_or_default();
            SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            hwnd
        };
        let m = s(16);
        child(w!("STATIC"), &format!("Cole a chave de API do {}:", p.caption), 0, m, s(14), cw - 2 * m, s(20), 0);
        child(w!("STATIC"), help, 0, m, s(36), cw - 2 * m, s(36), 0);
        let edit = child(
            w!("EDIT"),
            "",
            ES_PASSWORD | ES_AUTOHSCROLL | WS_TABSTOP.0,
            m,
            s(78),
            cw - 2 * m,
            s(26),
            100,
        );
        child(
            w!("STATIC"),
            "A chave fica cifrada (DPAPI) e só o seu usuário do Windows consegue ler.",
            0,
            m,
            s(108),
            cw - 2 * m,
            s(20),
            0,
        );
        let (bw, bh) = (s(96), s(28));
        child(w!("BUTTON"), "Salvar", BS_DEFPUSHBUTTON | WS_TABSTOP.0, cw - m - 2 * bw - s(8), rc.bottom - m - bh, bw, bh, ID_SAVE);
        child(w!("BUTTON"), "Cancelar", WS_TABSTOP.0, cw - m - bw, rc.bottom - m - bh, bw, bh, ID_CANCEL);

        DIALOG.with(|d| d.set(dlg));
        EDIT.with(|e| e.set(edit));
        PROVIDER.with(|p| p.set(idx));
        FONT.with(|f| f.set(font));
        ON_SAVE.with(|f| f.set(Some(on_save)));

        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = SetForegroundWindow(dlg);
        let _ = SetFocus(edit);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => {
                match wp.0 & 0xFFFF {
                    ID_SAVE => {
                        let edit = EDIT.with(|e| e.get());
                        let mut buf = vec![0u16; 1024];
                        let n = GetWindowTextW(edit, &mut buf).max(0) as usize;
                        let key = String::from_utf16_lossy(&buf[..n]).trim().to_string();
                        // Apaga o texto da memória do controle antes de fechar.
                        let _ = SetWindowTextW(edit, w!(""));
                        buf.iter_mut().for_each(|c| *c = 0);
                        if key.is_empty() {
                            return LRESULT(0);
                        }
                        let idx = PROVIDER.with(|p| p.get());
                        let cb = ON_SAVE.with(|f| f.get());
                        let _ = DestroyWindow(hwnd);
                        if let Some(cb) = cb {
                            cb(idx, key);
                        }
                    }
                    ID_CANCEL => {
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                DIALOG.with(|d| d.set(HWND::default()));
                let f = FONT.with(|f| f.replace(HFONT::default()));
                if !f.0.is_null() {
                    let _ = DeleteObject(f);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

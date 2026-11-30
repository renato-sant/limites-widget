//! Painel flutuante no estilo do widget (preto piano), usado como menu de opções
//! e como diálogo da primeira execução. Desenho próprio em janela em camadas,
//! com realce ao passar o mouse, chaves liga/desliga animadas, teclado e fade.

use crate::render::Canvas;
use crate::text::Font;
use crate::util::now_ms;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ACCENT: u32 = 0xD97757;
const C_TEXT: u32 = 0xF2F2F5;
const C_MUTED: u32 = 0x8E929C;
const C_DIM: u32 = 0x5C606A;
const C_DANGER: u32 = 0xE0675F;
const C_OFF: u32 = 0x24252B;
const WM_MOUSELEAVE: u32 = 0x02A3;
const T_ANIM: usize = 1;

pub enum Item {
    /// Título grande (diálogos).
    Title(String),
    /// Linha de texto secundária.
    Text(String),
    /// Rótulo de seção em maiúsculas.
    Header(String),
    Sep,
    Action { id: usize, label: String, hint: Option<String>, chevron: bool, danger: bool },
    Toggle { id: usize, label: String, hint: Option<String>, on: bool, color: u32 },
    /// Linha de botões: (id, texto, principal?).
    Buttons(Vec<(usize, String, bool)>),
}

impl Item {
    pub fn action(id: usize, label: &str) -> Item {
        Item::Action { id, label: label.into(), hint: None, chevron: false, danger: false }
    }
}

/// Chamado ao clicar: devolve `Some(itens)` para continuar aberto (com os itens
/// novos) ou `None` para fechar. O bool é o novo estado de uma chave liga/desliga.
pub type Handler = fn(usize, bool) -> Option<Vec<Item>>;

struct Popup {
    hwnd: HWND,
    items: Vec<Item>,
    /// Retângulo clicável de cada alvo: (rect, índice do item, botão dentro da linha).
    targets: Vec<(RECT, usize, usize)>,
    hover: Option<usize>,
    pressed: Option<usize>,
    handler: Option<Handler>,
    on_close: Option<fn()>,
    modal: bool,
    result: Option<usize>,
    closing: bool,
    done: bool,
    knobs: HashMap<usize, f32>,
    fade: f32,
    t0: u128,
    last: u128,
    dpi: u32,
    width: i32,
    /// Ponto de referência e para que lado abrir.
    at: POINT,
    open_left: bool,
    centered: bool,
    fonts: [Font; 5],
}

thread_local! {
    static POP: RefCell<Option<Popup>> = const { RefCell::new(None) };
}

fn with_pop<R>(f: impl FnOnce(&mut Popup) -> R) -> Option<R> {
    POP.with(|c| c.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub fn is_open() -> bool {
    POP.with(|c| c.borrow().as_ref().is_some_and(|p| !p.done))
}

fn fonts(dpi: u32) -> [Font; 5] {
    let k = dpi as f32 / 96.0;
    // label, dica, seção, título, botão
    [
        Font::text(13.0 * k, 400),
        Font::text(12.0 * k, 400),
        Font::text(10.5 * k, 600),
        Font::display(19.0 * k, 600),
        Font::text(13.0 * k, 600),
    ]
}
fn row_h(item: &Item) -> i32 {
    match item {
        Item::Title(_) => 34,
        Item::Text(_) => 22,
        Item::Header(_) => 26,
        Item::Sep => 11,
        Item::Action { hint, .. } | Item::Toggle { hint, .. } => {
            if hint.is_some() { 46 } else { 34 }
        }
        Item::Buttons(_) => 54,
    }
}

const PAD: i32 = 8;
const MARGIN: i32 = 18; // sombra

fn monitor_info(p: POINT) -> (RECT, u32) {
    unsafe {
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcWork, dx.max(96))
    }
}

impl Popup {
    fn s(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }

    fn render(&mut self) {
        let dpi = self.dpi as i32;
        let s = move |v: i32| v * dpi / 96;
        let m = s(MARGIN);
        let inner_h: i32 = self.items.iter().map(|i| s(row_h(i))).sum::<i32>() + 2 * s(PAD);
        let (pw, ph) = (s(self.width), inner_h);
        let (wc, hc) = (pw + 2 * m, ph + 2 * m);
        let mut cv = Canvas::new(wc, hc);
        let scale = self.dpi as f32 / 96.0;
        let panel = RECT { left: m, top: m, right: m + pw, bottom: m + ph };
        cv.panel(panel, s(16) as f32, scale);

        let (f_hint, f_header, f_title, f_button) = (self.fonts[1], self.fonts[2], self.fonts[3], self.fonts[4]);
        let full = (0, wc);
        let (l, r) = (m + s(16), m + pw - s(16));
        let mut y = m + s(PAD);
        let mut targets = Vec::new();
        for (idx, item) in self.items.iter().enumerate() {
            let h = s(row_h(item));
            let row = RECT { left: m + s(6), top: y + s(1), right: m + pw - s(6), bottom: y + h - s(1) };
            let hovered = self.hover == Some(targets.len());
            match item {
                Item::Title(t) => {
                    cv.text(t, RECT { left: l, top: y + s(4), right: r, bottom: y + h }, f_title, C_TEXT, DT_LEFT | DT_VCENTER, 1.0, full);
                }
                Item::Text(t) => {
                    cv.text(t, RECT { left: l, top: y, right: r, bottom: y + h }, f_hint, C_MUTED, DT_LEFT | DT_VCENTER, 1.0, full);
                }
                Item::Header(t) => {
                    cv.text(&t.to_uppercase(), RECT { left: l, top: y + s(8), right: r, bottom: y + h }, f_header, C_DIM, DT_LEFT | DT_VCENTER, 1.0, full);
                }
                Item::Sep => {
                    cv.rrect(RECT { left: l, top: y + h / 2, right: r, bottom: y + h / 2 + 1 }, 0.0, 0xFFFFFF, 0.06);
                }
                Item::Action { label, hint, chevron, danger, .. } => {
                    if hovered {
                        cv.rrect(row, s(10) as f32, 0xFFFFFF, if self.pressed.is_some() { 0.09 } else { 0.055 });
                    }
                    let color = if *danger { C_DANGER } else { C_TEXT };
                    self.label_hint(&mut cv, label, hint.as_deref(), l, r - s(18), y, h, color);
                    if *chevron {
                        cv.text("›", RECT { left: r - s(16), top: y, right: r, bottom: y + h }, f_button, C_MUTED, DT_RIGHT | DT_VCENTER, 1.0, full);
                    }
                    targets.push((row, idx, 0));
                }
                Item::Toggle { id, label, hint, color, .. } => {
                    if hovered {
                        cv.rrect(row, s(10) as f32, 0xFFFFFF, 0.055);
                    }
                    self.label_hint(&mut cv, label, hint.as_deref(), l, r - s(48), y, h, C_TEXT);
                    let k = self.knobs.get(id).copied().unwrap_or(0.0);
                    let (tw, th) = (s(34), s(20));
                    let tr = RECT { left: r - tw, top: y + (h - th) / 2, right: r, bottom: y + (h - th) / 2 + th };
                    cv.rrect(tr, th as f32 / 2.0, C_OFF, 1.0);
                    cv.rrect(tr, th as f32 / 2.0, *color, k);
                    let kx = tr.left as f32 + th as f32 / 2.0 + (tw - th) as f32 * k;
                    let ky = (tr.top + tr.bottom) as f32 / 2.0;
                    cv.disc(kx, ky + 1.0, th as f32 / 2.0 - s(3) as f32, 0x000000, 0.35);
                    cv.disc(kx, ky, th as f32 / 2.0 - s(3) as f32, if k > 0.5 { C_TEXT } else { 0xB8BCC6 }, 1.0);
                    targets.push((row, idx, 0));
                }
                Item::Buttons(bs) => {
                    let n = bs.len().max(1) as i32;
                    let gap = s(8);
                    let bw = (r - l - gap * (n - 1)) / n;
                    for (k, (_, text, primary)) in bs.iter().enumerate() {
                        let bx = l + k as i32 * (bw + gap);
                        let br = RECT { left: bx, top: y + s(10), right: bx + bw, bottom: y + h - s(8) };
                        let hov = self.hover == Some(targets.len());
                        if *primary {
                            cv.rrect(br, s(11) as f32, ACCENT, 1.0);
                            if hov {
                                cv.rrect(br, s(11) as f32, 0xFFFFFF, 0.12);
                            }
                        } else {
                            cv.rrect(br, s(11) as f32, 0xFFFFFF, if hov { 0.10 } else { 0.06 });
                        }
                        let tc = C_TEXT;
                        cv.text(text, br, f_button, tc, DT_CENTER | DT_VCENTER, 1.0, full);
                        targets.push((br, idx, k));
                    }
                }
            }
            y += h;
        }
        self.targets = targets;

        // Posição: ao lado do ponto pedido (ou centralizado), sempre dentro da tela.
        let (work, _) = monitor_info(self.at);
        let (mut x, mut yy) = if self.centered {
            ((work.left + work.right - wc) / 2, (work.top + work.bottom - hc) / 2)
        } else if self.open_left {
            (self.at.x - wc + m, self.at.y - m)
        } else {
            (self.at.x - m, self.at.y - m)
        };
        x = x.min(work.right - wc + m).max(work.left - m);
        yy = yy.min(work.bottom - hc + m).max(work.top - m);
        let e = ease(self.fade);
        let slide = ((1.0 - e) * s(8) as f32) as i32;
        unsafe {
            crate::present(self.hwnd, x, yy + slide, &cv, (e * 255.0) as u8);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn label_hint(&self, cv: &mut Canvas, label: &str, hint: Option<&str>, l: i32, r: i32, y: i32, h: i32, color: u32) {
        let full = (0, cv.w);
        match hint {
            Some(hn) => {
                let mid = y + h / 2;
                cv.text(label, RECT { left: l, top: mid - self.s(19), right: r, bottom: mid + self.s(1) }, self.fonts[0], color, DT_LEFT | DT_VCENTER, 1.0, full);
                cv.text(hn, RECT { left: l, top: mid + self.s(1), right: r, bottom: mid + self.s(17) }, self.fonts[1], C_MUTED, DT_LEFT | DT_VCENTER, 1.0, full);
            }
            None => {
                cv.text(label, RECT { left: l, top: y, right: r, bottom: y + h }, self.fonts[0], color, DT_LEFT | DT_VCENTER, 1.0, full);
            }
        }
    }

    fn sync_knobs(&mut self, snap: bool) {
        for it in &self.items {
            if let Item::Toggle { id, on, .. } = it {
                let t = if *on { 1.0 } else { 0.0 };
                let e = self.knobs.entry(*id).or_insert(t);
                if snap {
                    *e = t;
                }
            }
        }
    }

    /// Avança animações; devolve true se algo ainda está se mexendo.
    fn step(&mut self) -> bool {
        let t = now_ms();
        let dt = ((t - self.last) as f32).clamp(1.0, 50.0);
        self.last = t;
        let mut moving = false;
        let target = if self.closing { 0.0 } else { 1.0 };
        let speed = if self.closing { 1.0 / 90.0 } else { 1.0 / 140.0 };
        if (self.fade - target).abs() > 0.001 {
            self.fade = if self.closing { (self.fade - dt * speed).max(0.0) } else { (self.fade + dt * speed).min(1.0) };
            moving = true;
        }
        let ons: Vec<(usize, f32)> = self
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Toggle { id, on, .. } => Some((*id, if *on { 1.0 } else { 0.0 })),
                _ => None,
            })
            .collect();
        for (id, tgt) in ons {
            let k = self.knobs.entry(id).or_insert(tgt);
            let d = tgt - *k;
            if d.abs() > 0.002 {
                *k += d * (1.0 - (-dt / 45.0).exp());
                moving = true;
            } else {
                *k = tgt;
            }
        }
        moving
    }

    fn animate(&mut self) {
        self.last = now_ms();
        unsafe {
            SetTimer(self.hwnd, T_ANIM, 15, None);
        }
    }

    fn close(&mut self) {
        if !self.closing {
            self.closing = true;
            self.animate();
        }
    }

    fn target_at(&self, x: i32, y: i32) -> Option<usize> {
        self.targets.iter().position(|(r, _, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
    }
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Ativa o alvo `ti`. Fora do empréstimo de POP, porque o handler pode abrir janelas.
fn activate(ti: usize) {
    let Some((id, new_on, kind)) = with_pop(|p| {
        let (_, idx, sub) = *p.targets.get(ti)?;
        let r = match &mut p.items[idx] {
            Item::Action { id, .. } => Some((*id, false, 0)),
            Item::Toggle { id, on, .. } => {
                *on = !*on;
                Some((*id, *on, 1))
            }
            Item::Buttons(bs) => Some((bs.get(sub)?.0, false, 2)),
            _ => None,
        };
        if matches!(r, Some((_, _, 1))) {
            p.animate();
        }
        r
    })
    .flatten() else {
        return;
    };
    let (handler, modal) = with_pop(|p| (p.handler, p.modal)).unwrap_or((None, false));
    if modal && kind == 2 {
        with_pop(|p| {
            p.result = Some(id);
            p.close();
        });
        return;
    }
    if let Some(h) = handler {
        match h(id, new_on) {
            Some(items) => {
                with_pop(|p| {
                    p.items = items;
                    p.hover = None;
                    p.sync_knobs(false);
                    p.animate();
                    p.render();
                });
            }
            None => {
                with_pop(|p| p.close());
            }
        }
    } else {
        with_pop(|p| p.render());
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if wp.0 == T_ANIM => {
                let finished = with_pop(|p| {
                    let moving = p.step();
                    p.render();
                    if !moving {
                        let _ = KillTimer(hwnd, T_ANIM);
                    }
                    p.closing && p.fade <= 0.0
                })
                .unwrap_or(false);
                if finished {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                with_pop(|p| {
                    let h = p.target_at(x, y);
                    if h != p.hover {
                        p.hover = h;
                        p.render();
                    }
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_pop(|p| {
                    p.hover = None;
                    p.pressed = None;
                    p.render();
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                with_pop(|p| {
                    p.pressed = p.target_at(x, y);
                    p.render();
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                let hit = with_pop(|p| {
                    let t = p.target_at(x, y);
                    let ok = t.is_some() && t == p.pressed;
                    p.pressed = None;
                    if ok { t } else { None }
                })
                .flatten();
                if let Some(t) = hit {
                    activate(t);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let vk = VIRTUAL_KEY(wp.0 as u16);
                match vk {
                    VK_ESCAPE => {
                        with_pop(|p| p.close());
                    }
                    VK_DOWN | VK_UP | VK_TAB => {
                        with_pop(|p| {
                            let n = p.targets.len();
                            if n > 0 {
                                let back = vk == VK_UP;
                                p.hover = Some(match p.hover {
                                    None => if back { n - 1 } else { 0 },
                                    Some(h) => if back { (h + n - 1) % n } else { (h + 1) % n },
                                });
                                p.render();
                            }
                        });
                    }
                    VK_RETURN | VK_SPACE => {
                        if let Some(h) = with_pop(|p| p.hover).flatten() {
                            activate(h);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                // Menu fecha ao clicar fora; diálogo fica até escolher.
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    with_pop(|p| {
                        if !p.modal {
                            p.close();
                        }
                    });
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let cb = with_pop(|p| {
                    p.done = true;
                    p.on_close
                })
                .flatten();
                if let Some(cb) = cb {
                    cb();
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn create(items: Vec<Item>, width: i32, at: POINT, open_left: bool, centered: bool, modal: bool, handler: Option<Handler>, on_close: Option<fn()>) -> Option<HWND> {
    // Fecha um painel anterior, se houver.
    if let Some(old) = POP.with(|c| c.borrow().as_ref().filter(|p| !p.done).map(|p| p.hwnd)) {
        unsafe {
            let _ = DestroyWindow(old);
        }
    }
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        let class = w!("LimitesPopup");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("Limites"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            hinst,
            None,
        )
        .ok()?;
        let (_, dpi) = monitor_info(at);
        let mut p = Popup {
            hwnd,
            items,
            targets: Vec::new(),
            hover: None,
            pressed: None,
            handler,
            on_close,
            modal,
            result: None,
            closing: false,
            done: false,
            knobs: HashMap::new(),
            fade: 0.0,
            t0: now_ms(),
            last: now_ms(),
            dpi,
            width,
            at,
            open_left,
            centered,
            fonts: fonts(dpi),
        };
        p.sync_knobs(true);
        let _ = p.t0;
        POP.with(|c| *c.borrow_mut() = Some(p));
        with_pop(|p| {
            p.render();
            p.animate();
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        Some(hwnd)
    }
}

/// Abre o menu junto ao ponto `at` (para a esquerda se `open_left`).
pub fn show_menu(items: Vec<Item>, at: POINT, open_left: bool, handler: Handler, on_close: fn()) {
    create(items, 272, at, open_left, false, false, Some(handler), Some(on_close));
}

/// Diálogo centralizado que bloqueia até escolher um botão (ou Esc).
/// Devolve o id do botão e o estado final das chaves liga/desliga.
pub fn modal(items: Vec<Item>) -> (Option<usize>, Vec<(usize, bool)>) {
    let mut at = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut at);
    }
    if create(items, 360, at, false, true, true, None, None).is_none() {
        return (None, Vec::new());
    }
    unsafe {
        let mut msg = MSG::default();
        while is_open() && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    POP.with(|c| {
        let p = c.borrow_mut().take();
        match p {
            Some(p) => {
                let toggles = p
                    .items
                    .iter()
                    .filter_map(|it| match it {
                        Item::Toggle { id, on, .. } => Some((*id, *on)),
                        _ => None,
                    })
                    .collect();
                (p.result, toggles)
            }
            None => (None, Vec::new()),
        }
    })
}

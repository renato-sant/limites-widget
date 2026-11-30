//! Widget de canto de tela: uma "gota" preto piano grudada na lateral, com um anel
//! em relevo por limite (Claude 5H/7D, Codex, ElevenLabs, OpenRouter).
//! Passe o mouse e a gota se alarga mostrando os detalhes; arraste para trocar de lugar.

#![windows_subsystem = "windows"]

mod connect;
mod http;
mod install;
mod popup;
mod providers;
mod render;
mod store;
mod text;
mod util;

use popup::Item;
use providers::{Limit, PROVIDERS};
use render::{Canvas, Drop as Gota};
use std::cell::RefCell;
use text::Font;
use std::sync::Mutex;
use std::time::Instant;
use util::now;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------- Constantes ----------

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_APP_DATA: u32 = WM_APP + 1;

const T_POLL: usize = 1;
const T_COLLAPSE: usize = 2;
const T_TICK: usize = 3;
const T_ANIM: usize = 4;

// Medidas em pixels lógicos (96 DPI).
const COL: i32 = 66; // largura da coluna dos anéis
const DETAIL: i32 = 186; // largura extra quando aberta
const ROW: i32 = 66; // altura de cada item
const PAD_V: i32 = 8; // respiro em cima/embaixo dentro da gota
const RAMP: i32 = 18; // raio da rampinha que liga à borda
const RADIUS: i32 = 22; // cantos do lado de dentro
const SHADOW: i32 = 16; // margem para a sombra
const FLOAT: i32 = 16; // folga do lado da borda quando solta

// Tempo de acomodação das animações (ms): menor = mais rápido.
const TAU_OPEN: f32 = 55.0;
const TAU_ATTACH: f32 = 70.0;
const TAU_DRAG: f32 = 22.0;
const TAU_DOCK: f32 = 75.0;

// Cores (0xRRGGBB).
const C_TRACK: u32 = 0x1E1F24;
const C_TEXT: u32 = 0xF2F2F5;
const C_MUTED: u32 = 0x8E929C;
const C_STALE: u32 = 0x5C606A;
const C_WARN: u32 = 0xE5A04B;
const C_YELLOW: u32 = 0xFAC014;
const C_RED: u32 = 0xEB4646;

// ---------- Dados compartilhados com as threads de rede ----------

#[derive(Default)]
struct Source {
    limits: Vec<Limit>,
    plan: Option<String>,
    at: Option<i64>,
    err: Option<String>,
    busy: bool,
    tried: i64,
}

static DATA: Mutex<Vec<Source>> = Mutex::new(Vec::new());

fn data() -> std::sync::MutexGuard<'static, Vec<Source>> {
    let mut g = DATA.lock().unwrap_or_else(|e| e.into_inner());
    while g.len() < PROVIDERS.len() {
        g.push(Source::default());
    }
    g
}

/// Dispara consultas vencidas dos serviços `idxs`. `min_gap`: força consultar se a
/// última tentativa foi há pelo menos tantos segundos (None = intervalo normal).
fn poll(hwnd: HWND, idxs: &[usize], min_gap: Option<i64>) {
    let t = now();
    let mut d = data();
    for &i in idxs {
        let s = &mut d[i];
        if s.busy || t - s.tried < min_gap.unwrap_or(PROVIDERS[i].every) {
            continue;
        }
        s.busy = true;
        s.tried = t;
        let h = hwnd.0 as isize;
        std::thread::spawn(move || {
            let p = &PROVIDERS[i];
            let key = p.key.as_ref().and_then(|k| store::key(p.id, k.env));
            let r = (p.fetch)(key);
            {
                let mut d = data();
                let s = &mut d[i];
                s.busy = false;
                match r {
                    Ok((limits, plan)) => {
                        s.limits = limits;
                        s.plan = plan;
                        s.at = Some(now());
                        s.err = None;
                    }
                    Err(e) => s.err = Some(e),
                }
            }
            unsafe {
                let _ = PostMessageW(HWND(h as *mut _), WM_APP_DATA, WPARAM(0), LPARAM(0));
            }
        });
    }
}

// ---------- O que cada item mostra ----------

struct Tile {
    tag: String,
    caption: &'static str,
    pct: Option<f64>,
    color: u32,
    stale: bool,
    title: String,
    plan: Option<String>,
    value: String,
    reset: String,
    sub: String,
    sub_err: bool,
}

fn level_color(pct: f64, base: u32) -> u32 {
    if pct >= 90.0 {
        C_RED
    } else if pct >= 70.0 {
        C_YELLOW
    } else {
        base
    }
}

fn enabled_idx(cfg: &store::Config) -> Vec<usize> {
    (0..PROVIDERS.len()).filter(|&i| cfg.enabled.iter().any(|e| e == PROVIDERS[i].id)).collect()
}

fn tiles(cfg: &store::Config) -> Vec<Tile> {
    let d = data();
    let mut out = Vec::new();
    for i in enabled_idx(cfg) {
        let p = &PROVIDERS[i];
        let s = &d[i];
        if s.limits.is_empty() {
            out.push(Tile {
                tag: p.tag.into(),
                caption: p.caption,
                pct: None,
                color: p.color,
                stale: true,
                title: p.caption.into(),
                plan: None,
                value: "—".into(),
                reset: String::new(),
                sub: s.err.clone().unwrap_or_else(|| "carregando…".into()),
                sub_err: s.err.is_some(),
            });
            continue;
        }
        let ago = s.at.map(|t| format!("atualizado {}", util::fmt_ago(t))).unwrap_or_default();
        for l in &s.limits {
            let (sub, sub_err) = match (&s.err, &l.detail) {
                (Some(e), _) => (e.clone(), true),
                (None, Some(det)) => (det.clone(), false),
                (None, None) => (ago.clone(), false),
            };
            out.push(Tile {
                tag: l.tag.clone(),
                caption: p.caption,
                pct: l.pct,
                color: p.color,
                stale: s.err.is_some(),
                title: l.title.clone(),
                plan: s.plan.clone(),
                value: l.pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "—".into()),
                reset: l.resets.map(util::fmt_reset).unwrap_or_default(),
                sub,
                sub_err,
            });
        }
    }
    if out.is_empty() {
        out.push(Tile {
            tag: "+".into(),
            caption: "Adicionar",
            pct: None,
            color: C_MUTED,
            stale: true,
            title: "Nenhum serviço".into(),
            plan: None,
            value: String::new(),
            reset: String::new(),
            sub: "clique para escolher".into(),
            sub_err: false,
        });
    }
    out
}

// ---------- Estado da janela ----------

struct Fonts {
    tag: Font,
    caption: Font,
    title: Font,
    value: Font,
    small: Font,
}

impl Fonts {
    fn new(dpi: u32) -> Fonts {
        let k = dpi as f32 / 96.0;
        Fonts {
            tag: Font::display(13.5 * k, 600),
            caption: Font::text(11.0 * k, 500),
            title: Font::text(12.5 * k, 600),
            value: Font::display(17.0 * k, 600),
            small: Font::text(11.5 * k, 400),
        }
    }
}
struct Drag {
    start: POINT,
    moved: bool,
}

/// Valor animado que persegue um alvo com desaceleração suave.
#[derive(Clone, Copy)]
struct Anim {
    v: f32,
    target: f32,
}

impl Anim {
    fn new(v: f32) -> Anim {
        Anim { v, target: v }
    }
    /// Avança `dt` ms com constante de tempo `tau`; devolve true se ainda está se movendo.
    fn step(&mut self, dt: f32, tau: f32, eps: f32) -> bool {
        let d = self.target - self.v;
        if d.abs() <= eps {
            self.v = self.target;
            return false;
        }
        self.v += d * (1.0 - (-dt / tau).exp());
        true
    }
}

struct App {
    hwnd: HWND,
    cfg: store::Config,
    hovering: bool,
    tracking: bool,
    menu_open: bool,
    drag: Option<Drag>,
    dpi: u32,
    fonts: Fonts,
    flash: Option<(String, i64)>,
    // Animação.
    open: Anim,
    attach: Anim,
    /// Ponto de ancoragem na tela: x da borda da gota e y do topo do corpo.
    ax: Anim,
    ay: Anim,
    last_frame: Instant,
    animating: bool,
    // Última geometria desenhada (para saber se o mouse está sobre a gota).
    geo: Gota,
    origin: POINT,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Acesso ao estado; se já estiver em uso (mensagem reentrante), não faz nada.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| c.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

fn monitor_at(p: POINT) -> (HMONITOR, RECT) {
    unsafe {
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        (mon, mi.rcWork)
    }
}

/// Envia o bitmap BGRA pré-multiplicado para a janela em camadas.
pub(crate) unsafe fn present(hwnd: HWND, x: i32, y: i32, cv: &Canvas, alpha: u8) {
    let (w, h) = (cv.w, cv.h);
    let screen = GetDC(HWND::default());
    let mem = CreateCompatibleDC(screen);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
        let px = cv.to_bgra();
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
        let old = SelectObject(mem, bmp);
        let dst = POINT { x, y };
        let size = SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(hwnd, screen, Some(&dst), Some(&size), mem, Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
    }
    let _ = DeleteDC(mem);
    ReleaseDC(HWND::default(), screen);
}

impl App {
    fn s(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }
    fn sf(&self, v: i32) -> f32 {
        v as f32 * self.dpi as f32 / 96.0
    }

    /// Ajusta DPI/fontes para o monitor configurado e devolve a área útil dele.
    fn monitor(&mut self) -> RECT {
        let (mon, work) = monitor_at(POINT { x: self.cfg.mx, y: self.cfg.my });
        let (mut dx, mut dy) = (96u32, 96u32);
        unsafe {
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        }
        if dx != self.dpi && dx > 0 {
            self.dpi = dx;
            self.fonts = Fonts::new(dx);
        }
        work
    }

    fn body_h(&self, n: usize) -> f32 {
        self.sf(ROW) * n.max(1) as f32 + 2.0 * self.sf(PAD_V)
    }

    /// Para onde a âncora deve ir: grudada na borda, ou seguindo o cursor ao arrastar.
    fn anchor_target(&mut self, n: usize) -> (f32, f32) {
        let work = self.monitor();
        if self.drag.as_ref().is_some_and(|d| d.moved) {
            let p = cursor();
            let half = self.sf(COL) / 2.0;
            let x = if self.cfg.right { p.x as f32 + half } else { p.x as f32 - half };
            return (x, p.y as f32 - self.sf(ROW) / 2.0 - self.sf(PAD_V));
        }
        let x = if self.cfg.right { work.right } else { work.left } as f32;
        let ramp = self.sf(RAMP);
        let lo = work.top as f32 + ramp;
        let hi = work.bottom as f32 - ramp - self.body_h(n);
        (x, (self.cfg.y as f32).min(hi).max(lo))
    }

    /// Atualiza os alvos das animações e liga o relógio de quadros se preciso.
    fn retarget(&mut self) {
        let n = tiles(&self.cfg).len();
        let dragging = self.drag.as_ref().is_some_and(|d| d.moved);
        self.open.target = if self.hovering && !dragging && !self.menu_open { 1.0 } else { 0.0 };
        self.attach.target = if dragging { 0.0 } else { 1.0 };
        let (tx, ty) = self.anchor_target(n);
        self.ax.target = tx;
        self.ay.target = ty;
        if !self.animating {
            self.animating = true;
            self.last_frame = Instant::now();
            unsafe {
                SetTimer(self.hwnd, T_ANIM, 15, None);
            }
        }
        self.render();
    }

    /// Um quadro de animação.
    fn frame(&mut self) {
        let now_i = Instant::now();
        let dt = (now_i - self.last_frame).as_secs_f32() * 1000.0;
        self.last_frame = now_i;
        let dt = dt.clamp(1.0, 50.0);
        let n = tiles(&self.cfg).len();
        let (tx, ty) = self.anchor_target(n);
        self.ax.target = tx;
        self.ay.target = ty;
        let pos_tau = if self.drag.as_ref().is_some_and(|d| d.moved) { TAU_DRAG } else { TAU_DOCK };
        let mut moving = self.open.step(dt, TAU_OPEN, 0.002);
        moving |= self.attach.step(dt, TAU_ATTACH, 0.002);
        moving |= self.ax.step(dt, pos_tau, 0.4);
        moving |= self.ay.step(dt, pos_tau, 0.4);
        self.render();
        if !moving && self.drag.is_none() {
            self.animating = false;
            unsafe {
                let _ = KillTimer(self.hwnd, T_ANIM);
            }
        }
    }

    /// Desenha a gota no estado atual das animações e posiciona a janela.
    fn render(&mut self) {
        self.monitor();
        let tl = tiles(&self.cfg);
        let n = tl.len();
        let open = ease(self.open.v);
        let a = self.attach.v;

        let (shadow, ramp) = (self.sf(SHADOW), self.sf(RAMP));
        let pe = self.sf(FLOAT) * (1.0 - a);
        let pw = self.sf(COL) + self.sf(DETAIL) * open;
        let body_h = self.body_h(n);
        let top = ramp + shadow;
        let wc = (pe + pw + shadow).ceil();
        let hc = (top * 2.0 + body_h).ceil();
        let geo = Gota {
            right: self.cfg.right,
            wc,
            pe,
            pw,
            ramp,
            radius: self.sf(RADIUS),
            attach: a,
            top,
            bottom: top + body_h,
        };

        let mut cv = Canvas::new(wc as i32, hc as i32);
        let scale = self.dpi as f32 / 96.0;
        cv.drop(&geo, scale);

        // Faixa visível dos detalhes (revela conforme a gota abre).
        let (c0, c1) = {
            let (xa, xb) = (geo.x_of(self.sf(COL) - 4.0), geo.x_of(pw - self.sf(10)));
            (xa.min(xb) as i32, xa.max(xb) as i32)
        };
        let txt_alpha = smooth01((open - 0.35) / 0.65);
        for (i, t) in tl.iter().enumerate() {
            let row_top = geo.top + self.sf(PAD_V) + self.sf(ROW) * i as f32;
            self.draw_ring(&mut cv, &geo, t, row_top);
            if txt_alpha > 0.0 {
                self.draw_detail(&mut cv, &geo, t, row_top, i == 0, txt_alpha, (c0, c1));
            }
        }

        // Janela: a âncora (borda, topo do corpo) fica em (ax, ay).
        let x = if self.cfg.right { self.ax.v - (wc - pe) } else { self.ax.v - pe };
        let y = self.ay.v - top;
        let (x, y) = (x.round() as i32, y.round() as i32);
        unsafe {
            present(self.hwnd, x, y, &cv, 255);
        }
        self.geo = geo;
        self.origin = POINT { x, y };
    }

    fn draw_ring(&self, cv: &mut Canvas, geo: &Gota, t: &Tile, row_top: f32) {
        let cx = geo.x_of(self.sf(COL) / 2.0);
        let cy = row_top + self.sf(6) + self.sf(20);
        let thick = self.sf(5).max(3.0);
        let radius = self.sf(20) - thick / 2.0;
        let fg = match t.pct {
            Some(p) if !t.stale => level_color(p, t.color),
            _ => C_STALE,
        };
        // Relevo: sombra embaixo e brilho em cima, como se o anel saltasse da laca.
        cv.annulus(cx, cy + self.sf(2), radius, thick + self.sf(2), 0x000000, 0.75);
        cv.annulus(cx, cy - self.sf(1), radius, thick, 0xFFFFFF, 0.07);
        cv.ring(cx, cy, radius, thick, t.pct.map(|p| (p / 100.0) as f32), fg, C_TRACK);

        let tc = if t.stale && t.pct.is_none() { C_MUTED } else { C_TEXT };
        let (icx, icy) = (cx as i32, cy as i32);
        let tr = RECT { left: icx - self.s(18), top: icy - self.s(11), right: icx + self.s(18), bottom: icy + self.s(11) };
        cv.text(&t.tag, RECT { top: tr.top + 1, bottom: tr.bottom + 1, ..tr }, self.fonts.tag, 0x000000, DT_CENTER | DT_VCENTER, 0.6, (0, cv.w));
        cv.text(&t.tag, tr, self.fonts.tag, tc, DT_CENTER | DT_VCENTER, 1.0, (0, cv.w));
        let cr = RECT {
            left: icx - self.s(30),
            top: row_top as i32 + self.s(49),
            right: icx + self.s(30),
            bottom: row_top as i32 + self.s(63),
        };
        cv.text(t.caption, cr, self.fonts.caption, C_MUTED, DT_CENTER | DT_VCENTER, 1.0, (0, cv.w));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_detail(&self, cv: &mut Canvas, geo: &Gota, t: &Tile, row_top: f32, first: bool, alpha: f32, clip: (i32, i32)) {
        // Posição final (gota toda aberta), para o texto não "escorregar" durante a animação.
        let u0 = self.sf(COL) - 2.0;
        let u1 = self.sf(COL + DETAIL) - self.sf(14);
        let (xa, xb) = (geo.x_of(u0), geo.x_of(u1));
        let (l, r) = (xa.min(xb) as i32, xa.max(xb) as i32);
        let y = row_top as i32;
        let s = |v: i32| self.s(v);

        cv.text(&t.title, RECT { left: l, top: y + s(8), right: r - s(42), bottom: y + s(25) }, self.fonts.title, C_TEXT, DT_LEFT | DT_VCENTER, alpha, clip);
        if let Some(p) = &t.plan {
            cv.text(p, RECT { left: r - s(60), top: y + s(8), right: r, bottom: y + s(25) }, self.fonts.small, C_MUTED, DT_RIGHT | DT_VCENTER, alpha, clip);
        }
        let vc = match t.pct {
            Some(p) if !t.stale => level_color(p, t.color),
            _ => C_STALE,
        };
        cv.text(&t.value, RECT { left: l, top: y + s(25), right: l + s(56), bottom: y + s(46) }, self.fonts.value, vc, DT_LEFT | DT_VCENTER, alpha, clip);
        cv.text(&t.reset, RECT { left: l + s(52), top: y + s(25), right: r, bottom: y + s(46) }, self.fonts.small, C_MUTED, DT_RIGHT | DT_VCENTER, alpha, clip);
        let (sub, color) = match &self.flash {
            Some((msg, until)) if first && now() < *until => (msg.as_str(), C_TEXT),
            _ => (t.sub.as_str(), if t.sub_err { C_WARN } else { C_MUTED }),
        };
        cv.text(sub, RECT { left: l, top: y + s(46), right: r, bottom: y + s(62) }, self.fonts.small, color, DT_LEFT | DT_VCENTER, alpha, clip);
    }

    /// O cursor (coordenadas de tela) está sobre a gota?
    fn over(&self, p: POINT) -> bool {
        let (x, y) = ((p.x - self.origin.x) as f32 + 0.5, (p.y - self.origin.y) as f32 + 0.5);
        self.geo.sd(x, y) < 1.0
    }

    fn set_hovering(&mut self, on: bool) {
        if self.hovering == on {
            return;
        }
        self.hovering = on;
        unsafe {
            if on {
                SetTimer(self.hwnd, T_TICK, 1000, None);
            } else {
                let _ = KillTimer(self.hwnd, T_TICK);
            }
        }
        if on {
            poll(self.hwnd, &enabled_idx(&self.cfg), Some(60));
        }
        self.retarget();
    }

    fn check_collapse(&mut self) {
        if self.menu_open || self.drag.is_some() {
            return;
        }
        unsafe {
            let _ = KillTimer(self.hwnd, T_COLLAPSE);
        }
        if self.over(cursor()) {
            self.track();
        } else {
            self.set_hovering(false);
        }
    }

    fn track(&mut self) {
        if self.tracking {
            return;
        }
        let mut tme = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        unsafe {
            self.tracking = TrackMouseEvent(&mut tme).is_ok();
        }
    }

    fn mouse_move(&mut self) {
        let p = cursor();
        if let Some(d) = &mut self.drag {
            if !d.moved && ((p.x - d.start.x).abs() > 4 || (p.y - d.start.y).abs() > 4) {
                d.moved = true;
                self.hovering = false;
                unsafe {
                    let _ = KillTimer(self.hwnd, T_TICK);
                }
                self.retarget();
            }
            if self.drag.as_ref().is_some_and(|d| d.moved) {
                // Vira de lado ao cruzar o meio do monitor (a gota solta é simétrica).
                let (_, work) = monitor_at(p);
                let right = p.x > (work.left + work.right) / 2;
                if right != self.cfg.right {
                    let half = self.sf(COL);
                    self.cfg.right = right;
                    self.ax.v += if right { half } else { -half };
                }
                self.cfg.mx = p.x;
                self.cfg.my = p.y;
            }
            return;
        }
        unsafe {
            let _ = KillTimer(self.hwnd, T_COLLAPSE);
        }
        self.track();
        if self.over(p) {
            self.set_hovering(true);
        } else {
            unsafe {
                SetTimer(self.hwnd, T_COLLAPSE, 300, None);
            }
        }
    }

    fn lbutton_down(&mut self) {
        self.drag = Some(Drag { start: cursor(), moved: false });
        unsafe {
            SetCapture(self.hwnd);
        }
    }

    /// Devolve true se foi um clique (sem arrastar) no item "Adicionar".
    fn lbutton_up(&mut self) -> bool {
        let Some(d) = self.drag.take() else { return false };
        unsafe {
            let _ = ReleaseCapture();
        }
        if d.moved {
            // Gruda na borda mais próxima; a animação leva a gota até lá.
            let p = cursor();
            let (_, work) = monitor_at(p);
            self.cfg.right = p.x > (work.left + work.right) / 2;
            self.cfg.y = p.y - self.s(ROW) / 2 - self.s(PAD_V);
            self.cfg.mx = p.x;
            self.cfg.my = p.y;
            store::save(&self.cfg);
            self.hovering = self.over(p);
            self.retarget();
            false
        } else if enabled_idx(&self.cfg).is_empty() {
            true
        } else {
            poll(self.hwnd, &enabled_idx(&self.cfg), Some(5));
            self.flash("atualizando…");
            false
        }
    }

    fn flash(&mut self, msg: &str) {
        self.flash = Some((msg.to_string(), now() + 5));
        self.render();
    }

    fn set_enabled(&mut self, idx: usize, on: bool) {
        let id = PROVIDERS[idx].id;
        self.cfg.enabled.retain(|e| e != id);
        if on {
            self.cfg.enabled.push(id.into());
        }
        self.cfg.enabled.sort_by_key(|e| providers::index_of(e).unwrap_or(usize::MAX));
        store::save(&self.cfg);
        if on {
            poll(self.hwnd, &[idx], Some(0));
        }
        self.retarget();
    }

    fn has_key(&self, idx: usize) -> bool {
        let p = &PROVIDERS[idx];
        match &p.key {
            None => true,
            Some(k) => self.cfg.keys.contains_key(p.id) || std::env::var(k.env).is_ok_and(|v| !v.trim().is_empty()),
        }
    }
}

/// Desaceleração suave para a largura da gota.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn smooth01(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Chamado pela janela "Conectar" ao salvar.
fn on_key_saved(idx: usize, key: String) {
    with_app(|a| {
        let p = &PROVIDERS[idx];
        let valid = (8..=512).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic());
        if !valid {
            a.flash("chave inválida (espaços ou tamanho estranho)");
            return;
        }
        let Some(enc) = store::protect(&key) else {
            a.flash("não foi possível cifrar a chave");
            return;
        };
        a.cfg.keys.insert(p.id.into(), enc);
        data()[idx] = Source::default();
        a.set_enabled(idx, true);
    });
}

// ---------- Menu de opções (painel no estilo do widget) ----------

const CMD_REFRESH: usize = 1;
const CMD_AUTOSTART: usize = 2;
const CMD_EXIT: usize = 3;
const CMD_KEYS_PAGE: usize = 50;
const CMD_BACK: usize = 51;
const CMD_TOGGLE: usize = 100;
const CMD_CONNECT: usize = 200;
const CMD_REMOVE: usize = 300;

thread_local! {
    /// 0 = página principal, 1 = chaves de API.
    static MENU_PAGE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

fn menu_items() -> Vec<Item> {
    let Some((enabled, keys)) = with_app(|a| {
        let e = enabled_idx(&a.cfg);
        let k: Vec<bool> = (0..PROVIDERS.len()).map(|i| a.has_key(i)).collect();
        (e, k)
    }) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    if MENU_PAGE.with(|p| p.get()) == 1 {
        items.push(Item::Action { id: CMD_BACK, label: "‹  Voltar".into(), hint: None, chevron: false, danger: false });
        items.push(Item::Header("Chaves de API".into()));
        for (i, p) in PROVIDERS.iter().enumerate().filter(|(_, p)| p.key.is_some()) {
            let hint = if keys[i] { "conectada · clique para trocar" } else { "não conectada · clique para conectar" };
            items.push(Item::Action { id: CMD_CONNECT + i, label: p.caption.into(), hint: Some(hint.into()), chevron: true, danger: false });
            if keys[i] {
                items.push(Item::Action {
                    id: CMD_REMOVE + i,
                    label: format!("Remover chave do {}", p.caption),
                    hint: None,
                    chevron: false,
                    danger: true,
                });
            }
        }
        return items;
    }
    items.push(Item::Header("Mostrar no widget".into()));
    for (i, p) in PROVIDERS.iter().enumerate() {
        let what = p.menu.split('(').nth(1).map(|s| s.trim_end_matches(')')).unwrap_or("");
        let hint = match (&p.key, keys[i]) {
            (Some(_), false) => format!("{what} · precisa de chave"),
            _ => what.to_string(),
        };
        items.push(Item::Toggle { id: CMD_TOGGLE + i, label: p.caption.into(), hint: Some(hint), on: enabled.contains(&i), color: p.color });
    }
    items.push(Item::Sep);
    items.push(Item::Action { id: CMD_KEYS_PAGE, label: "Chaves de API".into(), hint: None, chevron: true, danger: false });
    items.push(Item::action(CMD_REFRESH, "Atualizar agora"));
    items.push(Item::Toggle { id: CMD_AUTOSTART, label: "Iniciar com o Windows".into(), hint: None, on: store::autostart_enabled(), color: popup::ACCENT });
    items.push(Item::Sep);
    items.push(Item::action(CMD_EXIT, "Sair"));
    items
}

/// Clique num item do menu. `Some` mantém o menu aberto com os itens atualizados.
fn on_menu(id: usize, on: bool) -> Option<Vec<Item>> {
    let n = PROVIDERS.len();
    match id {
        CMD_REFRESH => {
            with_app(|a| {
                poll(a.hwnd, &enabled_idx(&a.cfg), Some(5));
                a.flash("atualizando…");
            });
            None
        }
        CMD_AUTOSTART => {
            store::set_autostart(on);
            Some(menu_items())
        }
        CMD_EXIT => {
            if let Some(h) = with_app(|a| a.hwnd) {
                unsafe {
                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            None
        }
        CMD_KEYS_PAGE | CMD_BACK => {
            MENU_PAGE.with(|p| p.set(if id == CMD_KEYS_PAGE { 1 } else { 0 }));
            Some(menu_items())
        }
        c if (CMD_TOGGLE..CMD_TOGGLE + n).contains(&c) => {
            let i = c - CMD_TOGGLE;
            let has_key = with_app(|a| a.has_key(i)).unwrap_or(false);
            if on && !has_key {
                let dpi = with_app(|a| a.dpi).unwrap_or(96);
                connect::open(i, dpi, on_key_saved);
                return None;
            }
            with_app(|a| a.set_enabled(i, on));
            Some(menu_items())
        }
        c if (CMD_CONNECT..CMD_CONNECT + n).contains(&c) => {
            let dpi = with_app(|a| a.dpi).unwrap_or(96);
            connect::open(c - CMD_CONNECT, dpi, on_key_saved);
            None
        }
        c if (CMD_REMOVE..CMD_REMOVE + n).contains(&c) => {
            let i = c - CMD_REMOVE;
            with_app(|a| {
                a.cfg.keys.remove(PROVIDERS[i].id);
                data()[i] = Source::default();
                a.set_enabled(i, false);
            });
            Some(menu_items())
        }
        _ => None,
    }
}

fn menu_closed() {
    with_app(|a| {
        a.menu_open = false;
        a.retarget();
        unsafe {
            SetTimer(a.hwnd, T_COLLAPSE, 300, None);
        }
    });
}

unsafe fn context_menu(_hwnd: HWND) {
    let Some(right) = with_app(|a| {
        a.menu_open = true;
        a.retarget();
        a.cfg.right
    }) else {
        return;
    };
    MENU_PAGE.with(|p| p.set(0));
    popup::show_menu(menu_items(), cursor(), right, on_menu, menu_closed);
}

// ---------- Procedimento da janela ----------

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_DPICHANGED | WM_DISPLAYCHANGE | WM_APP_DATA => {
                with_app(|a| a.retarget());
                return LRESULT(0);
            }
            WM_TIMER => {
                match wp.0 {
                    T_ANIM => {
                        with_app(|a| a.frame());
                    }
                    T_POLL => {
                        with_app(|a| poll(hwnd, &enabled_idx(&a.cfg), None));
                    }
                    T_COLLAPSE => {
                        with_app(|a| a.check_collapse());
                    }
                    T_TICK => {
                        with_app(|a| {
                            if !a.animating {
                                a.render();
                            }
                        });
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                with_app(|a| a.mouse_move());
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                with_app(|a| {
                    a.tracking = false;
                    if a.drag.is_none() {
                        SetTimer(hwnd, T_COLLAPSE, 300, None);
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                with_app(|a| a.lbutton_down());
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if with_app(|a| a.lbutton_up()) == Some(true) {
                    context_menu(hwnd);
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                // Captura perdida no meio do arrasto: finaliza como se soltasse.
                with_app(|a| {
                    if a.drag.is_some() {
                        a.lbutton_up();
                    }
                });
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                context_menu(hwnd);
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

thread_local! {
    static MUTEX: std::cell::Cell<HANDLE> = const { std::cell::Cell::new(HANDLE(std::ptr::null_mut())) };
}

/// Solta o mutex de instância única (antes de abrir a cópia instalada).
pub(crate) fn release_single_instance() {
    let h = MUTEX.with(|m| m.replace(HANDLE::default()));
    if !h.0.is_null() {
        unsafe {
            let _ = CloseHandle(h);
        }
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // Primeira execução: oferece instalar (por usuário) e iniciar com o Windows.
        let mut cfg = store::load();
        if install::maybe_install(&mut cfg) {
            return; // a cópia instalada assumiu
        }

        // Instância única.
        let mutex = CreateMutexW(None, true, w!("Local\\LimitesWidget")).unwrap_or_default();
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        MUTEX.with(|m| m.set(mutex));

        let hinst: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        let class = w!("LimitesWidget");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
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
        ) else {
            return;
        };

        let dpi = GetDpiForWindow(hwnd).max(96);
        store::save(&cfg); // grava a migração do formato antigo, se houve
        let mut app = App {
            hwnd,
            cfg,
            hovering: false,
            tracking: false,
            menu_open: false,
            drag: None,
            dpi,
            fonts: Fonts::new(dpi),
            flash: None,
            open: Anim::new(0.0),
            attach: Anim::new(1.0),
            ax: Anim::new(0.0),
            ay: Anim::new(0.0),
            last_frame: Instant::now(),
            animating: false,
            geo: Gota::default(),
            origin: POINT::default(),
        };
        let n = tiles(&app.cfg).len();
        let (x, y) = app.anchor_target(n);
        app.ax = Anim::new(x);
        app.ay = Anim::new(y);
        APP.with(|c| *c.borrow_mut() = Some(app));
        with_app(|a| a.render());
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        SetTimer(hwnd, T_POLL, 15_000, None);
        with_app(|a| poll(hwnd, &enabled_idx(&a.cfg), Some(0)));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let dlg = connect::current();
            if !dlg.0.is_null() && IsDialogMessageW(dlg, &msg).as_bool() {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

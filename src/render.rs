//! Desenho em memória com antialiasing: a "gota" preto piano grudada na borda,
//! anéis de progresso com pontas redondas e texto.
//! O resultado é BGRA pré-multiplicado, pronto para UpdateLayeredWindow.

use crate::text::{Align, Font};
use std::f32::consts::TAU;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    /// RGBA pré-multiplicado, 0..1.
    px: Vec<[f32; 4]>,
}

pub fn rgbf(c: u32) -> [f32; 3] {
    [((c >> 16) & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0]
}

fn cover(sd: f32) -> f32 {
    (0.5 - sd).clamp(0.0, 1.0)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Distância com sinal até um retângulo arredondado (negativo = dentro).
fn sd_rrect(px: f32, py: f32, l: f32, t: f32, r: f32, b: f32, rad: f32) -> f32 {
    let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
    let (hw, hh) = ((r - l) / 2.0, (b - t) / 2.0);
    let rad = rad.min(hw).min(hh).max(0.0);
    let qx = (px - cx).abs() - (hw - rad);
    let qy = (py - cy).abs() - (hh - rad);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rad
}

/// Geometria da gota. `u` é a distância a partir da borda da tela (0 = borda),
/// crescendo para o centro; `x` é a coordenada no bitmap.
#[derive(Clone, Copy, Default)]
pub struct Drop {
    pub right: bool,
    pub wc: f32,
    /// Folga do lado da borda (só existe enquanto a gota está solta).
    pub pe: f32,
    /// Largura do corpo, a partir da borda.
    pub pw: f32,
    /// Raio da rampinha côncava que liga o corpo à borda.
    pub ramp: f32,
    /// Raio dos cantos do lado de dentro.
    pub radius: f32,
    /// 1 = grudada na borda; 0 = solta (arrastando).
    pub attach: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Drop {
    pub fn u_of(&self, x: f32) -> f32 {
        if self.right { self.wc - self.pe - x } else { x - self.pe }
    }

    pub fn x_of(&self, u: f32) -> f32 {
        if self.right { self.wc - self.pe - u } else { self.pe + u }
    }

    /// Distância com sinal até a borda da gota.
    pub fn sd(&self, x: f32, y: f32) -> f32 {
        let u = self.u_of(x);
        let a = self.attach;
        let body = sd_rrect(u, y, -self.radius * a, self.top, self.pw, self.bottom, self.radius);
        let f = self.ramp * a;
        if f < 0.5 {
            return body;
        }
        // Rampinha = quadrado encostado na borda menos um círculo: curva côncava
        // que nasce tangente à borda e chega horizontal no corpo.
        let fil = |y0: f32, y1: f32, cy: f32| {
            let bx = sd_rrect(u, y, -f, y0, f, y1, 0.0);
            let circ = ((u - f).powi(2) + (y - cy).powi(2)).sqrt() - f;
            bx.max(-circ)
        };
        // O quadrado avança `f` para dentro do corpo: assim a junção fica no interior
        // e não aparece emenda reta (nem filete de luz) entre rampinha e corpo.
        let top = fil(self.top - f, self.top + f, self.top - f);
        let bot = fil(self.bottom - f, self.bottom + f, self.bottom + f);
        body.min(top).min(bot)
    }
}

struct Lacquer {
    top: f32,
    bottom: f32,
    x0: f32,
    x1: f32,
    shadow_dy: f32,
    shadow_alpha: f32,
}

impl Canvas {
    /// Retângulo arredondado com cor sólida (realces, botões, chaves liga/desliga).
    pub fn rrect(&mut self, r: RECT, radius: f32, color: u32, alpha: f32) {
        let c = rgbf(color);
        let (l, t, rr, b) = (r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                let sd = sd_rrect(x as f32 + 0.5, y as f32 + 0.5, l, t, rr, b, radius);
                self.blend(x, y, c, cover(sd) * alpha);
            }
        }
    }

    /// Círculo cheio.
    pub fn disc(&mut self, cx: f32, cy: f32, radius: f32, color: u32, alpha: f32) {
        let c = rgbf(color);
        let ext = (radius + 1.0).ceil() as i32;
        for y in (cy as i32 - ext)..=(cy as i32 + ext) {
            for x in (cx as i32 - ext)..=(cx as i32 + ext) {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt() - radius;
                self.blend(x, y, c, cover(d) * alpha);
            }
        }
    }

    pub fn new(w: i32, h: i32) -> Canvas {
        let (w, h) = (w.max(1), h.max(1));
        Canvas { w, h, px: vec![[0.0; 4]; (w * h) as usize] }
    }

    fn blend(&mut self, x: i32, y: i32, c: [f32; 3], a: f32) {
        if a <= 0.0 || x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let p = &mut self.px[(y * self.w + x) as usize];
        for k in 0..3 {
            p[k] = c[k] * a + p[k] * (1.0 - a);
        }
        p[3] = a + p[3] * (1.0 - a);
    }

    /// A gota em preto piano (mais sombra quando está solta).
    pub fn drop(&mut self, d: &Drop, scale: f32) {
        let (xa, xb) = (d.x_of(0.0), d.x_of(d.pw));
        let lac = Lacquer {
            top: d.top,
            bottom: d.bottom,
            x0: xa.min(xb),
            x1: xa.max(xb),
            shadow_dy: 3.0 * scale * (2.0 - d.attach),
            shadow_alpha: 0.35 + 0.2 * (1.0 - d.attach),
        };
        self.lacquer(|x, y| d.sd(x, y), &lac, scale);
    }

    /// Painel em cor sólida (menus e diálogos): sombra suave, fundo liso e borda fina.
    pub fn panel(&mut self, r: RECT, radius: f32, scale: f32) {
        let (l, t, rr, b) = (r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
        let blur = 14.0 * scale;
        let dy = 4.0 * scale;
        let fill = rgbf(0x101114);
        for y in 0..self.h {
            for x in 0..self.w {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let ss = sd_rrect(fx, fy - dy, l, t, rr, b, radius);
                if ss < blur {
                    self.blend(x, y, [0.0; 3], (1.0 - ss.max(0.0) / blur).powi(2) * 0.45);
                }
                let sd = sd_rrect(fx, fy, l, t, rr, b, radius);
                let cov = cover(sd);
                if cov > 0.0 {
                    self.blend(x, y, fill, cov);
                    // Borda de 1px, discreta.
                    let k = (1.0 - (sd + 0.6 * scale).abs() / (0.8 * scale)).clamp(0.0, 1.0);
                    self.blend(x, y, [1.0; 3], 0.07 * k * cov);
                }
            }
        }
    }
    /// Preto piano: sombra, laca com degradê, reflexo no alto e filete de luz discreto.
    fn lacquer(&mut self, sdf: impl Fn(f32, f32) -> f32, lac: &Lacquer, scale: f32) {
        let blur = 12.0 * scale;
        let top_c = rgbf(0x141519);
        let mid_c = rgbf(0x050506);
        let bot_c = rgbf(0x09090B);
        let h = (lac.bottom - lac.top).max(1.0);
        let wspan = (lac.x1 - lac.x0).max(1.0);
        for y in 0..self.h {
            for x in 0..self.w {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let ss = sdf(fx, fy - lac.shadow_dy);
                if ss < blur {
                    let k = (1.0 - (ss.max(0.0) / blur)).powi(2);
                    self.blend(x, y, [0.0; 3], k * lac.shadow_alpha);
                }
                let sd = sdf(fx, fy);
                let cov = cover(sd);
                if cov <= 0.0 {
                    continue;
                }
                let t = ((fy - lac.top) / h).clamp(0.0, 1.0);
                let base = if t < 0.55 { mix(top_c, mid_c, smooth(0.0, 0.55, t)) } else { mix(mid_c, bot_c, smooth(0.55, 1.0, t)) };
                self.blend(x, y, base, cov);
                // Reflexo da laca: faixa clara no alto, levemente curva.
                let u = ((fx - lac.x0) / wspan).clamp(0.0, 1.0);
                let g = 0.40 - 0.06 * (u * std::f32::consts::PI).sin();
                if t < g {
                    let k = (1.0 - t / g).powi(2);
                    self.blend(x, y, [1.0; 3], 0.04 * k * cov);
                }
                // Filete de luz discreto no contorno, um pouco mais forte em cima.
                if sd > -1.8 * scale {
                    let k = (1.0 - ((sd + 0.7 * scale).abs() / (1.1 * scale))).clamp(0.0, 1.0);
                    self.blend(x, y, [1.0; 3], k * (0.025 + 0.08 * (1.0 - t)) * cov);
                }
            }
        }
    }

    /// Anel liso (para sombra e brilho do relevo).
    pub fn annulus(&mut self, cx: f32, cy: f32, radius: f32, thick: f32, color: u32, alpha: f32) {
        let c = rgbf(color);
        let half = thick / 2.0;
        let ext = (radius + half + 2.0).ceil() as i32;
        for y in (cy as i32 - ext)..=(cy as i32 + ext) {
            for x in (cx as i32 - ext)..=(cx as i32 + ext) {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let sd = ((dx * dx + dy * dy).sqrt() - radius).abs() - half;
                self.blend(x, y, c, cover(sd) * alpha);
            }
        }
    }

    /// Anel: trilha completa + arco de `frac` (0..1) a partir das 12h, sentido horário,
    /// com pontas arredondadas. `radius` é o raio da linha central.
    pub fn ring(&mut self, cx: f32, cy: f32, radius: f32, thick: f32, frac: Option<f32>, fg: u32, track: u32) {
        let (cf, ct) = (rgbf(fg), rgbf(track));
        let half = thick / 2.0;
        let frac = frac.map(|f| f.clamp(0.0, 1.0)).unwrap_or(0.0);
        let end = frac * TAU;
        let cap0 = (cx, cy - radius);
        let cap1 = (cx + radius * end.sin(), cy - radius * end.cos());
        let ext = (radius + half + 1.0).ceil() as i32;
        for y in (cy as i32 - ext)..=(cy as i32 + ext) {
            for x in (cx as i32 - ext)..=(cx as i32 + ext) {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let d = (dx * dx + dy * dy).sqrt();
                let sd_ring = (d - radius).abs() - half;
                let a_track = cover(sd_ring);
                if a_track <= 0.0 && frac <= 0.0 {
                    continue;
                }
                self.blend(x, y, ct, a_track);
                if frac <= 0.0 {
                    continue;
                }
                let sd_arc = if frac >= 1.0 {
                    sd_ring
                } else {
                    let mut ang = dx.atan2(-dy);
                    if ang < 0.0 {
                        ang += TAU;
                    }
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let dcap = |c: (f32, f32)| ((px - c.0).powi(2) + (py - c.1).powi(2)).sqrt() - half;
                    let caps = dcap(cap0).min(dcap(cap1));
                    if ang <= end { sd_ring.min(caps) } else { caps }
                };
                self.blend(x, y, cf, cover(sd_arc));
            }
        }
    }

    /// Texto (DirectWrite). Só pinta entre `clip.0` e `clip.1` em x
    /// (efeito de revelar conforme a gota abre). Alinhamento vem de `flags`.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, s: &str, r: RECT, font: Font, color: u32, flags: DRAW_TEXT_FORMAT, alpha: f32, clip: (i32, i32)) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 || s.is_empty() || alpha <= 0.0 {
            return;
        }
        let align = if flags.contains(DT_CENTER) {
            Align::Center
        } else if flags.contains(DT_RIGHT) {
            Align::Right
        } else {
            Align::Left
        };
        let Some(cov) = crate::text::coverage(s, w, h, font, align) else { return };
        let c = rgbf(color);
        for yy in 0..h {
            for xx in 0..w {
                let gx = r.left + xx;
                if gx < clip.0 || gx >= clip.1 {
                    continue;
                }
                self.blend(gx, r.top + yy, c, cov[(yy * w + xx) as usize] * alpha);
            }
        }
    }
    /// BGRA pré-multiplicado (formato de UpdateLayeredWindow).
    pub fn to_bgra(&self) -> Vec<u32> {
        self.px
            .iter()
            .map(|p| {
                let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
                (ch(p[3]) << 24) | (ch(p[0]) << 16) | (ch(p[1]) << 8) | ch(p[2])
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gota() -> Drop {
        Drop { right: true, wc: 100.0, pe: 0.0, pw: 60.0, ramp: 16.0, radius: 20.0, attach: 1.0, top: 40.0, bottom: 140.0 }
    }

    #[test]
    fn rampinha_nasce_na_borda() {
        let d = gota();
        // Junto à borda (u ~ 0), um pouco acima do corpo: dentro (é a rampinha).
        assert!(d.sd(d.x_of(0.5), 30.0) < 0.0);
        // Longe da borda na mesma altura: fora (a rampinha é côncava).
        assert!(d.sd(d.x_of(14.0), 26.0) > 0.0);
        // Acima da rampinha: fora.
        assert!(d.sd(d.x_of(0.5), 20.0) > 0.0);
        // Meio do corpo: dentro.
        assert!(d.sd(d.x_of(30.0), 90.0) < 0.0);
    }

    #[test]
    fn sem_emenda_entre_rampinha_e_corpo() {
        let d = gota();
        // Logo abaixo da linha do topo, no meio da rampinha: bem dentro da forma
        // (antes dava ~0, o que desenhava uma linha reta de luz ali).
        for u in [2.0, 6.0, 8.0] {
            assert!(d.sd(d.x_of(u), d.top + 0.3) < -1.8, "emenda em u={u}");
            assert!(d.sd(d.x_of(u), d.bottom - 0.3) < -1.8, "emenda embaixo em u={u}");
        }
    }

    #[test]
    fn solta_vira_pilula() {
        let mut d = gota();
        d.attach = 0.0;
        assert!(d.sd(d.x_of(0.5), 30.0) > 0.0);
        assert!(d.sd(d.x_of(1.0), 41.0) > 0.0); // canto arredondado do lado da borda
    }

    #[test]
    fn espelha_na_esquerda() {
        let mut d = gota();
        d.right = false;
        assert!(d.sd(0.5, 30.0) < 0.0);
        assert!(d.sd(99.0, 90.0) > 0.0);
    }
}

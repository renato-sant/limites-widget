//! Texto com DirectWrite + Direct2D: antialiasing de qualidade, posicionamento
//! subpixel e a fonte Segoe UI Variable (feita para tamanhos pequenos).
//! Desenha branco sobre transparente num DIB e devolve a cobertura (alfa) por pixel.

use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;

/// Estilo de texto em pixels físicos.
#[derive(Clone, Copy, PartialEq)]
pub struct Font {
    pub display: bool,
    pub size: f32,
    pub weight: i32,
}

impl Font {
    /// Texto corrido (otimizado para tamanhos pequenos).
    pub fn text(size: f32, weight: i32) -> Font {
        Font { display: false, size, weight }
    }
    /// Títulos e números grandes.
    pub fn display(size: f32, weight: i32) -> Font {
        Font { display: true, size, weight }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

struct Engine {
    dwrite: IDWriteFactory,
    rt: ID2D1DCRenderTarget,
    formats: HashMap<(bool, u32, i32, u8), (IDWriteTextFormat, IDWriteInlineObject)>,
    family_text: Vec<u16>,
    family_display: Vec<u16>,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

fn has_family(dw: &IDWriteFactory, name: &str) -> bool {
    unsafe {
        let mut col: Option<IDWriteFontCollection> = None;
        if dw.GetSystemFontCollection(&mut col, false).is_err() {
            return false;
        }
        let Some(col) = col else { return false };
        let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let (mut idx, mut exists) = (0u32, BOOL(0));
        col.FindFamilyName(PCWSTR(n.as_ptr()), &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

fn engine() -> Option<()> {
    ENGINE.with(|e| {
        if e.borrow().is_some() {
            return Some(());
        }
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = d2d.CreateDCRenderTarget(&props).ok()?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            // Texto claro sobre fundo escuro: um pouco mais de contraste deixa nítido.
            if let Ok(params) = dwrite.CreateCustomRenderingParams(1.8, 0.6, 0.0, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC) {
                rt.SetTextRenderingParams(&params);
            }
            let pick = |a: &str, b: &str| -> Vec<u16> {
                let name = if has_family(&dwrite, a) { a } else { b };
                name.encode_utf16().chain(Some(0)).collect()
            };
            let family_text = pick("Segoe UI Variable Text", "Segoe UI");
            let family_display = pick("Segoe UI Variable Display", "Segoe UI");
            *e.borrow_mut() = Some(Engine { dwrite, rt, formats: HashMap::new(), family_text, family_display });
        }
        Some(())
    })
}

/// Cobertura (0..1) de `s` desenhado num retângulo `w`×`h`, centralizado na vertical.
pub fn coverage(s: &str, w: i32, h: i32, font: Font, align: Align) -> Option<Vec<f32>> {
    engine()?;
    ENGINE.with(|e| {
        let mut g = e.borrow_mut();
        let eng = g.as_mut()?;
        unsafe {
            let key = (font.display, font.size.to_bits(), font.weight, align as u8);
            if !eng.formats.contains_key(&key) {
                let fam = if font.display { &eng.family_display } else { &eng.family_text };
                let fmt = eng
                    .dwrite
                    .CreateTextFormat(
                        PCWSTR(fam.as_ptr()),
                        None,
                        DWRITE_FONT_WEIGHT(font.weight),
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        font.size,
                        w!("pt-br"),
                    )
                    .ok()?;
                let _ = fmt.SetTextAlignment(match align {
                    Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                    Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                    Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                });
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let sign = eng.dwrite.CreateEllipsisTrimmingSign(&fmt).ok()?;
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = fmt.SetTrimming(&trim, &sign);
                eng.formats.insert(key, (fmt, sign));
            }
            let (fmt, _) = eng.formats.get(&key)?;

            let screen = GetDC(HWND::default());
            let dc = CreateCompatibleDC(screen);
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
            let mut out = None;
            if let Ok(bmp) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                let old = SelectObject(dc, bmp);
                let rc = RECT { left: 0, top: 0, right: w, bottom: h };
                if eng.rt.BindDC(dc, &rc).is_ok() {
                    eng.rt.BeginDraw();
                    eng.rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                    if let Ok(brush) = eng.rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None) {
                        let txt: Vec<u16> = s.encode_utf16().collect();
                        let layout = D2D_RECT_F { left: 0.0, top: 0.0, right: w as f32, bottom: h as f32 };
                        eng.rt.DrawText(&txt, fmt, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    if eng.rt.EndDraw(None, None).is_ok() {
                        let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
                        out = Some(px.iter().map(|p| (p >> 24) as f32 / 255.0).collect());
                    }
                }
                SelectObject(dc, old);
                let _ = DeleteObject(bmp);
            }
            let _ = DeleteDC(dc);
            ReleaseDC(HWND::default(), screen);
            out
        }
    })
}

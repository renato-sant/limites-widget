//! Funções pequenas sem dependência de UI: tempo, texto e números.

use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// Agora em segundos Unix.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Agora em milissegundos (para animações).
pub fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// String Rust -> UTF-16 terminada em zero.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Converte "2026-11-30T05:59:59.829669+00:00" (RFC 3339) em segundos Unix.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> { s.get(r)?.parse().ok() };
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    // Pula fração de segundo e acha o fuso.
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    let offset = match b.get(i) {
        None | Some(b'Z') | Some(b'z') => 0,
        Some(&sign) if sign == b'+' || sign == b'-' => {
            let oh = num(i + 1..i + 3)?;
            let om = num(i + 4..i + 6)?;
            let v = oh * 3600 + om * 60;
            if sign == b'+' { v } else { -v }
        }
        _ => return None,
    };
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - offset)
}

/// Dias desde 1970-01-01 (algoritmo de Howard Hinnant).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Segundos Unix -> data/hora local do Windows.
fn local_time(ts: i64) -> Option<SYSTEMTIME> {
    let ft64 = (ts as u64).checked_mul(10_000_000)?.checked_add(116_444_736_000_000_000)?;
    let ft = FILETIME { dwLowDateTime: ft64 as u32, dwHighDateTime: (ft64 >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(local)
}

/// "reseta em 4h 13m", "reseta ter 14:00" ou "reseta 05/12".
pub fn fmt_reset(ts: i64) -> String {
    let diff = ts - now();
    if diff <= 0 {
        return "reset a qualquer momento".into();
    }
    if diff < 24 * 3600 {
        let h = diff / 3600;
        let m = (diff % 3600) / 60;
        return if h > 0 { format!("reseta em {h}h {m:02}m") } else { format!("reseta em {m} min") };
    }
    let Some(t) = local_time(ts) else { return String::new() };
    if diff < 7 * 24 * 3600 {
        const DIAS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
        let dia = DIAS.get(t.wDayOfWeek as usize).copied().unwrap_or("");
        format!("reseta {dia} {:02}:{:02}", t.wHour, t.wMinute)
    } else {
        format!("reseta {:02}/{:02}", t.wDay, t.wMonth)
    }
}

/// "há 40 s", "há 3 min".
pub fn fmt_ago(ts: i64) -> String {
    let d = (now() - ts).max(0);
    if d < 60 {
        format!("há {d} s")
    } else if d < 3600 {
        format!("há {} min", d / 60)
    } else {
        format!("há {} h", d / 3600)
    }
}

/// 1234567 -> "1.234.567".
pub fn fmt_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("2026-11-30T05:59:59.829669+00:00"), Some(1_796_018_399));
        assert_eq!(parse_rfc3339("2026-11-30T02:59:59-03:00"), Some(1_796_018_399));
        assert_eq!(parse_rfc3339("lixo"), None);
    }

    #[test]
    fn milhares() {
        assert_eq!(fmt_thousands(0), "0");
        assert_eq!(fmt_thousands(999), "999");
        assert_eq!(fmt_thousands(12340), "12.340");
        assert_eq!(fmt_thousands(1_000_000), "1.000.000");
    }
}

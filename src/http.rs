//! GET HTTPS mínimo usando o WinHTTP do Windows (TLS nativo, sem crates C).

use crate::util::wide;
use std::ffi::c_void;
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::*;

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn check(h: *mut c_void, etapa: &str) -> Result<Handle, String> {
    if h.is_null() {
        Err(format!("falha de rede ({etapa})"))
    } else {
        Ok(Handle(h))
    }
}

/// Faz um GET em https://{host}{path} e devolve (status, corpo).
pub fn get(host: &str, path: &str, headers: &[(&str, &str)]) -> Result<(u32, String), String> {
    unsafe {
        let agent = wide("limites-widget/0.1");
        let session = check(
            WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ),
            "abrir",
        )?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 15_000);

        let host_w = wide(host);
        let conn = check(
            WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), INTERNET_DEFAULT_HTTPS_PORT, 0),
            "conectar",
        )?;

        let verb = wide("GET");
        let path_w = wide(path);
        let req = check(
            WinHttpOpenRequest(
                conn.0,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ),
            "requisição",
        )?;

        let mut hdr = String::from("Accept: application/json\r\n");
        for (k, v) in headers {
            hdr.push_str(k);
            hdr.push_str(": ");
            hdr.push_str(v);
            hdr.push_str("\r\n");
        }
        let hdr_w: Vec<u16> = hdr.encode_utf16().collect();

        WinHttpSendRequest(req.0, Some(&hdr_w), None, 0, 0, 0)
            .map_err(|_| "sem conexão com a internet".to_string())?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .map_err(|_| "servidor não respondeu".to_string())?;

        let mut status: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        let mut idx = 0u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut len,
            &mut idx,
        )
        .map_err(|_| "resposta inválida".to_string())?;

        let mut body = Vec::new();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut read)
                .map_err(|_| "leitura interrompida".to_string())?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
            if body.len() > 4 * 1024 * 1024 {
                return Err("resposta grande demais".into());
            }
        }
        Ok((status, String::from_utf8_lossy(&body).into_owned()))
    }
}

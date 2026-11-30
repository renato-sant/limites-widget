//! Configuração em disco, chaves cifradas com DPAPI e início com o Windows.

use crate::util::wide;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};
use windows::Win32::System::Registry::*;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// true = borda direita, false = borda esquerda.
    pub right: bool,
    /// Topo da janela (pixels físicos).
    pub y: i32,
    /// Um ponto dentro do monitor escolhido.
    pub mx: i32,
    pub my: i32,
    /// Ids dos serviços exibidos, na ordem.
    pub enabled: Vec<String>,
    /// Chaves de API cifradas com DPAPI (hex), por id de serviço.
    pub keys: BTreeMap<String, String>,
    /// Oferecer instalação na próxima execução fora da pasta instalada.
    pub ask_install: bool,
    /// Formato antigo (só ElevenLabs); migrado para `keys` ao carregar.
    #[serde(skip_serializing)]
    pub eleven_key: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            right: true,
            y: 300,
            mx: 0,
            my: 0,
            enabled: vec!["claude".into()],
            keys: BTreeMap::new(),
            ask_install: true,
            eleven_key: None,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join("limites-widget").join("config.json"))
}

pub fn load() -> Config {
    let mut cfg: Config = config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if let Some(k) = cfg.eleven_key.take() {
        cfg.keys.entry("elevenlabs".into()).or_insert(k);
        if !cfg.enabled.iter().any(|e| e == "elevenlabs") {
            cfg.enabled.push("elevenlabs".into());
        }
    }
    cfg
}

pub fn save(cfg: &Config) {
    let Some(p) = config_path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(s) = serde_json::to_string_pretty(cfg) {
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

// ---------- DPAPI ----------

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

pub fn protect(plain: &str) -> Option<String> {
    unsafe {
        let mut data = plain.as_bytes().to_vec();
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_mut_ptr() };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            .ok()?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(out.pbData as _));
        Some(hex(&bytes))
    }
}

pub fn unprotect(hexed: &str) -> Option<String> {
    let mut data = unhex(hexed)?;
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_mut_ptr() };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(out.pbData as _));
        String::from_utf8(bytes).ok()
    }
}

/// Chave de um serviço: config cifrada, senão variável de ambiente.
pub fn key(id: &str, env: &str) -> Option<String> {
    load()
        .keys
        .get(id)
        .and_then(|h| unprotect(h))
        .or_else(|| std::env::var(env).ok())
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_ida_e_volta() {
        let enc = protect("sk_teste_123").expect("cifrar");
        assert!(!enc.contains("sk_teste"));
        assert_eq!(unprotect(&enc).as_deref(), Some("sk_teste_123"));
        assert_eq!(unprotect("zz"), None);
    }

    #[test]
    fn migra_formato_antigo() {
        let mut cfg: Config = serde_json::from_str(r#"{"right":false,"y":10,"eleven_key":"ab"}"#).unwrap();
        assert_eq!(cfg.enabled, vec!["claude".to_string()]);
        if let Some(k) = cfg.eleven_key.take() {
            cfg.keys.insert("elevenlabs".into(), k);
        }
        assert_eq!(cfg.keys.get("elevenlabs").map(String::as_str), Some("ab"));
        assert!(!serde_json::to_string(&cfg).unwrap().contains("eleven_key"));
    }
}

// ---------- Iniciar com o Windows ----------

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "LimitesWidget";

fn open_run(access: REG_SAM_FLAGS) -> Option<HKEY> {
    let path = wide(RUN_KEY);
    let mut key = HKEY::default();
    let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), 0, access, &mut key) };
    r.is_ok().then_some(key)
}

pub fn autostart_enabled() -> bool {
    let Some(key) = open_run(KEY_READ) else { return false };
    let name = wide(RUN_VALUE);
    let r = unsafe { RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, None) };
    unsafe {
        let _ = RegCloseKey(key);
    }
    r.is_ok()
}

pub fn set_autostart(on: bool) {
    let exe = std::env::current_exe().ok();
    set_autostart_path(if on { exe.as_deref() } else { None });
}

/// Liga o início com o Windows apontando para `exe` (None = desliga).
pub fn set_autostart_path(exe: Option<&std::path::Path>) {
    let Some(key) = open_run(KEY_SET_VALUE) else { return };
    let name = wide(RUN_VALUE);
    unsafe {
        if let Some(exe) = exe {
            {
                let cmd = wide(&format!("\"{}\"", exe.display()));
                let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
                let _ = RegSetValueExW(key, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
        }
        let _ = RegCloseKey(key);
    }
}

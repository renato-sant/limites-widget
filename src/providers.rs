//! Serviços acompanhados. Cada um sabe buscar os próprios limites.

use crate::{http, util};
use serde_json::Value;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone)]
pub struct Limit {
    /// Texto curto no centro do anel ("5H", "7D", "EL").
    pub tag: String,
    /// Título do cartão de detalhes.
    pub title: String,
    /// 0 a 100; None = sem limite conhecido (anel vazio).
    pub pct: Option<f64>,
    pub resets: Option<i64>,
    pub detail: Option<String>,
}

pub type Fetched = Result<(Vec<Limit>, Option<String>), String>;

/// Serviço que exige chave de API.
pub struct KeyInfo {
    /// Variável de ambiente aceita como alternativa.
    pub env: &'static str,
    /// Onde criar a chave (mostrado na janela de conexão).
    pub help: &'static str,
}

pub struct Provider {
    pub id: &'static str,
    /// Nome no menu.
    pub menu: &'static str,
    /// Legenda curta embaixo do anel.
    pub caption: &'static str,
    /// Texto do anel enquanto não há dados.
    pub tag: &'static str,
    pub color: u32,
    /// Intervalo de consulta (segundos).
    pub every: i64,
    pub key: Option<KeyInfo>,
    pub fetch: fn(Option<String>) -> Fetched,
}

pub const PROVIDERS: [Provider; 5] = [
    Provider {
        id: "claude",
        menu: "Claude (assinatura Pro/Max)",
        caption: "Claude",
        tag: "C",
        color: 0xD97757,
        every: 180,
        key: None,
        fetch: fetch_claude,
    },
    Provider {
        id: "codex",
        menu: "Codex / ChatGPT (assinatura)",
        caption: "Codex",
        tag: "CX",
        color: 0x10A37F,
        every: 180,
        key: None,
        fetch: fetch_codex,
    },
    Provider {
        id: "antigravity",
        menu: "Antigravity (assinatura Google AI)",
        caption: "Antigravity",
        tag: "AG",
        color: 0x4FC3F7,
        every: 300,
        key: None,
        fetch: fetch_antigravity,
    },
    Provider {
        id: "elevenlabs",
        menu: "ElevenLabs (créditos)",
        caption: "ElevenLabs",
        tag: "EL",
        color: 0x8B7CF6,
        every: 300,
        key: Some(KeyInfo {
            env: "ELEVENLABS_API_KEY",
            help: "elevenlabs.io → Developers → API Keys. Permissão mínima: User → Read.",
        }),
        fetch: fetch_eleven,
    },
    Provider {
        id: "openrouter",
        menu: "OpenRouter (limite da chave)",
        caption: "OpenRouter",
        tag: "OR",
        color: 0x6E8BFF,
        every: 300,
        key: Some(KeyInfo {
            env: "OPENROUTER_API_KEY",
            help: "openrouter.ai → Settings → API Keys. Defina um limite de crédito na chave para ver o %.",
        }),
        fetch: fetch_openrouter,
    },
];

pub fn index_of(id: &str) -> Option<usize> {
    PROVIDERS.iter().position(|p| p.id == id)
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn money(v: f64) -> String {
    format!("US$ {v:.2}").replace('.', ",")
}

fn home_file(env_override: &str, rel: &[&str]) -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os(env_override) {
        return Some(p.into());
    }
    let mut p = std::path::PathBuf::from(std::env::var_os("USERPROFILE")?);
    for r in rel {
        p.push(r);
    }
    Some(p)
}

fn status_err(status: u32, relogin: &str) -> Result<(), String> {
    match status {
        200 => Ok(()),
        401 | 403 => Err(relogin.into()),
        429 => Err("muitas consultas · tentando depois".into()),
        s => Err(format!("erro HTTP {s}")),
    }
}

// ---------- Claude (assinatura) ----------

/// Lê o token do Claude Code (somente leitura: nunca renova nem grava).
fn fetch_claude(_: Option<String>) -> Fetched {
    let path = home_file("LIMITES_CLAUDE_CREDENTIALS", &[".claude", ".credentials.json"])
        .ok_or("perfil do usuário não encontrado")?;
    let raw = std::fs::read_to_string(&path).map_err(|_| "faça login no Claude Code".to_string())?;
    let cred: Value = serde_json::from_str(&raw).map_err(|_| "credencial ilegível".to_string())?;
    let o = &cred["claudeAiOauth"];
    let token = o["accessToken"].as_str().ok_or("faça login no Claude Code")?;
    if let Some(exp_ms) = o["expiresAt"].as_i64() {
        if exp_ms / 1000 < util::now() {
            return Err("login expirado · abra o Claude Code".into());
        }
    }
    let plan = o["subscriptionType"].as_str().map(capitalize);

    let auth = format!("Bearer {token}");
    let (status, body) = http::get(
        "api.anthropic.com",
        "/api/oauth/usage",
        &[("Authorization", &auth), ("anthropic-beta", "oauth-2025-04-20")],
    )?;
    status_err(status, "login expirado · abra o Claude Code")?;
    let v: Value = serde_json::from_str(&body).map_err(|_| "resposta ilegível".to_string())?;

    const CAMPOS: [(&str, &str, &str); 4] = [
        ("five_hour", "5H", "Claude · 5 horas"),
        ("seven_day", "7D", "Claude · semanal"),
        ("seven_day_opus", "OP", "Claude · semanal Opus"),
        ("seven_day_sonnet", "SN", "Claude · semanal Sonnet"),
    ];
    let limits: Vec<Limit> = CAMPOS
        .iter()
        .filter_map(|(key, tag, title)| {
            let obj = v.get(*key).filter(|x| x.is_object())?;
            Some(Limit {
                tag: (*tag).into(),
                title: (*title).into(),
                pct: Some(obj["utilization"].as_f64()?.clamp(0.0, 100.0)),
                resets: obj["resets_at"].as_str().and_then(util::parse_rfc3339),
                detail: None,
            })
        })
        .collect();
    if limits.is_empty() {
        return Err("formato de resposta mudou".into());
    }
    Ok((limits, plan))
}

// ---------- Codex / ChatGPT (assinatura) ----------

/// Rótulo da janela pelo tamanho: 18000 s -> "5H", 604800 s -> "7D".
fn window_tag(secs: Option<i64>, fallback: &str) -> String {
    match secs {
        Some(s) if s > 0 && s % 86400 == 0 => format!("{}D", s / 86400),
        Some(s) if s > 0 && s % 3600 == 0 => format!("{}H", s / 3600),
        _ => fallback.into(),
    }
}

fn parse_codex_window(w: &Value, fallback_tag: &str, now: i64) -> Option<Limit> {
    if !w.is_object() {
        return None;
    }
    let pct = w["used_percent"].as_f64()?.clamp(0.0, 100.0);
    let resets = match &w["reset_at"] {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => util::parse_rfc3339(s).or_else(|| s.parse().ok()),
        _ => None,
    }
    .or_else(|| w["reset_after_seconds"].as_i64().map(|s| now + s));
    let tag = window_tag(w["limit_window_seconds"].as_i64(), fallback_tag);
    let title = match tag.as_str() {
        "5H" => "Codex · 5 horas".to_string(),
        "7D" => "Codex · semanal".to_string(),
        t => format!("Codex · janela {t}"),
    };
    Some(Limit { tag, title, pct: Some(pct), resets, detail: None })
}

/// Usa o login do Codex CLI (~/.codex/auth.json). Endpoint não oficial.
fn fetch_codex(_: Option<String>) -> Fetched {
    let path = match std::env::var_os("CODEX_HOME") {
        Some(h) => std::path::PathBuf::from(h).join("auth.json"),
        None => home_file("LIMITES_CODEX_AUTH", &[".codex", "auth.json"]).ok_or("perfil não encontrado")?,
    };
    let raw = std::fs::read_to_string(&path).map_err(|_| "faça login no Codex CLI".to_string())?;
    let auth: Value = serde_json::from_str(&raw).map_err(|_| "credencial ilegível".to_string())?;
    let t = &auth["tokens"];
    let token = t["access_token"].as_str().ok_or("Codex sem login ChatGPT (só API key)")?;
    let auth_h = format!("Bearer {token}");
    let mut headers: Vec<(&str, &str)> = vec![("Authorization", &auth_h)];
    if let Some(acc) = t["account_id"].as_str() {
        headers.push(("ChatGPT-Account-Id", acc));
    }
    let (status, body) = http::get("chatgpt.com", "/backend-api/wham/usage", &headers)?;
    status_err(status, "login expirado · abra o Codex")?;
    let v: Value = serde_json::from_str(&body).map_err(|_| "resposta ilegível".to_string())?;
    let rl = &v["rate_limit"];
    let now = util::now();
    let limits: Vec<Limit> = [("primary_window", "5H"), ("secondary_window", "7D")]
        .iter()
        .filter_map(|(k, tag)| parse_codex_window(&rl[*k], tag, now))
        .collect();
    if limits.is_empty() {
        return Err("formato de resposta mudou".into());
    }
    Ok((limits, v["plan_type"].as_str().map(capitalize)))
}

// ---------- Antigravity (assinatura Google AI) ----------

/// Pergunta a cota ao CLI oficial (`agy usage`), que cuida do próprio login.
fn fetch_antigravity(_: Option<String>) -> Fetched {
    let (ok, out) = run_agy(Duration::from_secs(30))?;
    parse_antigravity(&out).map(|l| (l, None)).map_err(|e| {
        if ok { e } else { "sem resposta do agy · abra o agy e confira o login".into() }
    })
}

/// Executa `agy usage` sem janela e devolve (saiu com sucesso, stdout).
fn run_agy(timeout: Duration) -> Result<(bool, String), String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::var_os("LIMITES_AGY")
        .map(PathBuf::from)
        .or_else(|| {
            let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("agy").join("bin").join("agy.exe");
            p.exists().then_some(p)
        })
        .unwrap_or_else(|| "agy.exe".into());
    let mut child = Command::new(exe)
        // Log fixo, sobrescrito: sem isto o agy cria um arquivo novo a cada consulta.
        .arg("--log-file")
        .arg(std::env::temp_dir().join("limites-widget-agy.log"))
        .args(["usage", "--output-format", "json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "instale o Antigravity CLI (agy)".to_string())?;

    // Lê em outra thread para o prazo valer mesmo se o agy travar.
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut pipe) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
    }
    let Ok(buf) = rx.recv_timeout(timeout) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("o agy demorou a responder".into());
    };
    let ok = child.wait().is_ok_and(|s| s.success());
    Ok((ok, String::from_utf8_lossy(&buf).into_owned()))
}

/// % usado de uma janela. O agy informa a fração restante; se ela faltar mas houver
/// reset marcado, a cota está zerada (campo zero omitido).
fn agy_used(b: &Value) -> Option<f64> {
    let left = match b["remaining_fraction"].as_f64() {
        Some(f) => f,
        None if b["reset_time"].is_string() => 0.0,
        None => return None,
    };
    Some(((1.0 - left) * 100.0).clamp(0.0, 100.0))
}

/// Os modelos Gemini e os de terceiros (Claude/GPT) têm cotas separadas: os anéis
/// mostram a do Gemini e o detalhe, a de terceiros na mesma janela.
fn parse_antigravity(out: &str) -> Result<Vec<Limit>, String> {
    let v: Value = serde_json::from_str(out.trim()).map_err(|_| "resposta ilegível".to_string())?;
    let buckets: Vec<&Value> = v["command"]["data"]["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| g["buckets"].as_array())
        .flatten()
        .collect();
    let find = |id: &str| buckets.iter().copied().find(|b| b["id"].as_str() == Some(id));

    let limits: Vec<Limit> = [
        ("gemini-5h", "3p-5h", "5H", "Antigravity · 5 horas"),
        ("gemini-weekly", "3p-weekly", "7D", "Antigravity · semanal"),
    ]
    .iter()
    .filter_map(|(gemini, third, tag, title)| {
        let b = find(gemini)?;
        Some(Limit {
            tag: (*tag).into(),
            title: (*title).into(),
            pct: Some(agy_used(b)?),
            resets: b["reset_time"].as_str().and_then(util::parse_rfc3339),
            detail: find(third).and_then(agy_used).map(|p| format!("Gemini · Claude/GPT: {p:.0}%")),
        })
    })
    .collect();
    if limits.is_empty() {
        return Err("formato de resposta mudou".into());
    }
    Ok(limits)
}

// ---------- ElevenLabs ----------

fn fetch_eleven(key: Option<String>) -> Fetched {
    let key = key.ok_or("sem chave · botão direito → Conectar")?;
    let (status, body) =
        http::get("api.elevenlabs.io", "/v1/user/subscription", &[("xi-api-key", &key)])?;
    status_err(status, "chave inválida ou sem permissão User: Read")?;
    let v: Value = serde_json::from_str(&body).map_err(|_| "resposta ilegível".to_string())?;
    let used = v["character_count"].as_u64().ok_or("formato de resposta mudou")?;
    let limit = v["character_limit"].as_u64().ok_or("formato de resposta mudou")?;
    let pct = if limit > 0 { (used as f64 / limit as f64 * 100.0).clamp(0.0, 100.0) } else { 100.0 };
    Ok((
        vec![Limit {
            tag: "EL".into(),
            title: "ElevenLabs · créditos".into(),
            pct: Some(pct),
            resets: v["next_character_count_reset_unix"].as_i64(),
            detail: Some(format!("{} / {}", util::fmt_thousands(used), util::fmt_thousands(limit))),
        }],
        v["tier"].as_str().map(capitalize),
    ))
}

// ---------- OpenRouter ----------

fn fetch_openrouter(key: Option<String>) -> Fetched {
    let key = key.ok_or("sem chave · botão direito → Conectar")?;
    let auth = format!("Bearer {key}");
    let (status, body) = http::get("openrouter.ai", "/api/v1/key", &[("Authorization", &auth)])?;
    status_err(status, "chave inválida")?;
    let v: Value = serde_json::from_str(&body).map_err(|_| "resposta ilegível".to_string())?;
    let d = &v["data"];
    let month = d["usage_monthly"].as_f64().unwrap_or(0.0);

    // 1) Limite de crédito da própria chave.
    if let (Some(limit), Some(rem)) = (d["limit"].as_f64(), d["limit_remaining"].as_f64()) {
        if limit > 0.0 {
            let used = (limit - rem).max(0.0);
            let reset = match d["limit_reset"].as_str() {
                Some("daily") => " · renova diário",
                Some("weekly") => " · renova semanal",
                Some("monthly") => " · renova mensal",
                _ => "",
            };
            return Ok((
                vec![Limit {
                    tag: "OR".into(),
                    title: "OpenRouter · limite da chave".into(),
                    pct: Some((used / limit * 100.0).clamp(0.0, 100.0)),
                    resets: None,
                    detail: Some(format!("{} de {}{reset}", money(used), money(limit))),
                }],
                None,
            ));
        }
    }
    // 2) Orçamento efetivo (guardrail/budget), se houver.
    let b = &d["effective_budget"];
    if let (Some(limit), Some(spend)) = (b["limit_usd"].as_f64(), b["spend_usd"].as_f64()) {
        if limit > 0.0 {
            return Ok((
                vec![Limit {
                    tag: "OR".into(),
                    title: "OpenRouter · orçamento".into(),
                    pct: Some((spend / limit * 100.0).clamp(0.0, 100.0)),
                    resets: b["resets_at"].as_str().and_then(util::parse_rfc3339),
                    detail: Some(format!("{} de {}", money(spend), money(limit))),
                }],
                None,
            ));
        }
    }
    // 3) Sem limite: mostra só o gasto do mês.
    Ok((
        vec![Limit {
            tag: "OR".into(),
            title: "OpenRouter · sem limite na chave".into(),
            pct: None,
            resets: None,
            detail: Some(format!("{} gastos este mês", money(month))),
        }],
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn janela_codex() {
        let w: Value = serde_json::from_str(
            r#"{"used_percent":42,"limit_window_seconds":18000,"reset_after_seconds":600,"reset_at":1796018399}"#,
        )
        .unwrap();
        let l = parse_codex_window(&w, "X", 0).unwrap();
        assert_eq!(l.tag, "5H");
        assert_eq!(l.pct, Some(42.0));
        assert_eq!(l.resets, Some(1796018399));

        let w: Value =
            serde_json::from_str(r#"{"used_percent":7.5,"limit_window_seconds":604800,"reset_after_seconds":60}"#)
                .unwrap();
        let l = parse_codex_window(&w, "X", 1000).unwrap();
        assert_eq!(l.tag, "7D");
        assert_eq!(l.resets, Some(1060));
        assert!(parse_codex_window(&Value::Null, "5H", 0).is_none());
    }

    #[test]
    fn cota_antigravity() {
        let l = parse_antigravity(
            r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
            {"name":"Gemini Models","buckets":[
              {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.75,"reset_time":"2026-11-30T05:59:59Z"},
              {"id":"gemini-5h","window":"5h","reset_time":"2026-11-30T05:59:59Z"}]},
            {"name":"Claude and GPT models","buckets":[
              {"id":"3p-weekly","window":"weekly","remaining_fraction":0.5},
              {"id":"3p-5h","window":"5h","remaining_fraction":1}]}]}}}"#,
        )
        .unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].tag.as_str(), l[0].pct), ("5H", Some(100.0)));
        assert_eq!((l[1].tag.as_str(), l[1].pct), ("7D", Some(25.0)));
        assert_eq!(l[1].resets, Some(1_796_018_399));
        assert_eq!(l[0].detail.as_deref(), Some("Gemini · Claude/GPT: 0%"));
        assert_eq!(l[1].detail.as_deref(), Some("Gemini · Claude/GPT: 50%"));
        assert!(parse_antigravity("{}").is_err());
        assert!(parse_antigravity("").is_err());
    }

    /// Consulta real: `cargo test -- --ignored agy_de_verdade --nocapture`.
    #[test]
    #[ignore]
    fn agy_de_verdade() {
        let (l, _) = fetch_antigravity(None).unwrap();
        for x in &l {
            println!("{} {:?} {:?} {:?}", x.tag, x.pct, x.resets.map(util::fmt_reset), x.detail);
        }
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn dinheiro() {
        assert_eq!(money(25.5), "US$ 25,50");
    }
}

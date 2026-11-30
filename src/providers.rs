//! Serviços acompanhados. Cada um sabe buscar os próprios limites.

use crate::{http, util};
use serde_json::Value;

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

pub const PROVIDERS: [Provider; 4] = [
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
    fn dinheiro() {
        assert_eq!(money(25.5), "US$ 25,50");
    }
}

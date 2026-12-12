//! Импорт настроек с компьютера по QR-коду (только телефон). Формат и проверки - docs/settings-qr.md,
//! шифрование - общий `pair.rs`. Содержимое QR - недоверенный ввод: любой, у кого есть код, мог собрать его сам.

use crate::{config, keys, pair, transport, MachineInfo};
use serde_json::Value;

/// Код старше этого возраста не принимается; из будущего - больше чем на 5 минут (часы расходятся).
const MAX_AGE: i64 = 15 * 60;
const MAX_AHEAD: i64 = 5 * 60;
const MAX_PER_MACHINE: usize = 16;

#[derive(Debug, uniffi::Error)]
pub enum PairError {
    /// Неверный код или повреждённый QR (шифр их не различает): приложение считает попытки.
    WrongCode { text: String },
    /// Всё остальное - готовая фраза для человека.
    Failed { text: String },
}

impl std::fmt::Display for PairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (PairError::WrongCode { text } | PairError::Failed { text }) = self;
        f.write_str(text)
    }
}

impl std::error::Error for PairError {}

/// Отпечатки ключей одной машины из QR, уже проверенные, с ключом доверия её маршрута.
#[derive(uniffi::Record)]
pub struct PairHost {
    pub machine_id: String,
    pub label: String,
    pub trust_key: String,
    pub fingerprints: Vec<String>,
}

/// Что покажет экран перед импортом. Ничего не сохранено, пока владелец не подтвердил.
#[derive(uniffi::Record)]
pub struct PairPreview {
    pub settings: String,
    pub machines: Vec<MachineInfo>,
    pub problems: Vec<String>,
    pub from: String,
    pub age_s: u64,
    pub hosts: Vec<PairHost>,
    /// Сколько записей `hosts` отброшено проверками.
    pub dropped: u32,
}

/// Отпечаток вида `SHA256:` + 43 знака base64 без «=».
fn valid_fp(s: &str) -> bool {
    s.strip_prefix("SHA256:").is_some_and(|b| b.len() == 43 && b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/'))
}

fn failed(text: String) -> PairError {
    PairError::Failed { text }
}

/// Расшифровывает текст QR кодом и проверяет содержимое. `text` - строка `TRC1:...` (из камеры или файла).
#[uniffi::export]
pub fn pair_open(text: String, code: String) -> Result<PairPreview, PairError> {
    let plain = pair::open(&text, &code).map_err(|e| match e.as_str() {
        "wrong code or damaged QR" => PairError::WrongCode { text: tr!("Неверный код или повреждённый QR", "Wrong code or damaged QR") },
        "the QR code is damaged" => failed(tr!("QR-код повреждён", "The QR code is damaged")),
        "this is not a settings QR code" => failed(tr!("Это не QR-код настроек", "This is not a settings QR code")),
        "unsupported format version" => failed(tr!("Формат QR новее, чем понимает приложение: обновите приложение", "This QR format is newer than the app understands: update the app")),
        _ => failed(tr!("Не удалось прочитать QR-код", "Cannot read the QR code")),
    })?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    preview(&plain, now)
}

fn preview(plain: &[u8], now: i64) -> Result<PairPreview, PairError> {
    let v: Value = serde_json::from_slice(plain).map_err(|_| failed(tr!("QR-код повреждён", "The QR code is damaged")))?;
    if v.get("v").and_then(Value::as_i64) != Some(1) {
        return Err(failed(tr!("Версия данных в QR не поддерживается: обновите приложение", "The data version in this QR is not supported: update the app")));
    }
    let created = v.get("created").and_then(Value::as_i64).ok_or_else(|| failed(tr!("QR-код повреждён", "The QR code is damaged")))?;
    if now - created > MAX_AGE || created - now > MAX_AHEAD {
        return Err(failed(tr!("Код старше 15 минут: сделайте новый в трее", "The code is older than 15 minutes - make a new one in the tray")));
    }
    let settings = v.get("settings").and_then(Value::as_str).ok_or_else(|| failed(tr!("QR-код повреждён", "The QR code is damaged")))?.to_string();
    let cfg = config::Config::from_text(&settings);
    let mut dropped = 0u32;
    let mut hosts = Vec::new();
    for (id, list) in v.get("hosts").and_then(Value::as_object).into_iter().flatten() {
        let items = list.as_array().map_or(&[][..], |a| a.as_slice());
        let n = if list.is_array() { items.len() } else { 1 };
        let m = cfg.machines.iter().find(|m| &m.id == id && !m.local);
        // без машины, с «машиной входа» вникуда (config её тихо стирает) или с чужим id - не принимаем ничего
        let route = m.and_then(|m| {
            let target = |m: &config::Machine| transport::Target { label: m.label.clone(), host: m.host.clone(), port: m.port, user: m.user.clone() };
            if m.jump.is_empty() {
                return keys::raw_jump(&settings, id).is_none().then(|| transport::trust_key(&target(m), None));
            }
            let j = cfg.machines.iter().find(|j| j.id == m.jump && !j.local)?;
            Some(transport::trust_key(&target(m), Some(&target(j))))
        });
        let (Some(m), Some(trust_key)) = (m, route) else {
            dropped += n as u32;
            continue;
        };
        let mut fps: Vec<String> = Vec::new();
        for s in items.iter().filter_map(Value::as_str).filter(|s| valid_fp(s)) {
            if fps.len() < MAX_PER_MACHINE && !fps.iter().any(|f| f == s) {
                fps.push(s.to_string());
            } else {
                dropped += 1;
            }
        }
        dropped += (n - items.iter().filter_map(Value::as_str).filter(|s| valid_fp(s)).count()) as u32;
        if !fps.is_empty() {
            hosts.push(PairHost { machine_id: id.clone(), label: m.label.clone(), trust_key, fingerprints: fps });
        }
    }
    Ok(PairPreview {
        machines: cfg.machines.iter().map(|m| MachineInfo { id: m.id.clone(), label: m.label.clone(), local: m.local }).filter(|m| !m.local).collect(),
        problems: cfg.problems,
        settings,
        from: v.get("from").and_then(Value::as_str).unwrap_or("").chars().take(64).collect(),
        age_s: (now - created).max(0) as u64,
        hosts,
        dropped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VECTOR: &str = "TRC1:AREREREREREREREREREREREiIiIiIiIiIiIiIiL0foQDVXSx5kma3o9Oi_n1r5nmt9gMy6dSTwjtbDSCKAB93rbn9t14YcXktzKUnj4r8EFRJOnAqF4Go4x4vXQ31jgG_YPFWKHKjVXxJZTGFTo";
    const PLAIN: &str = r#"{"v":1,"settings":"{}","hosts":{},"from":"test","created":0}"#;
    const FP: &str = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const NOW: i64 = 1_000_000;

    #[test]
    fn vector_opens() {
        for code in ["K7Q2-9MXP", "k7q29mxp", " k7q2 - 9mxp ", "K7Q2-9MXP"] {
            assert_eq!(pair::open(VECTOR, code).unwrap(), PLAIN.as_bytes(), "{code}");
        }
        // O -> 0, I/L -> 1 у кода из вектора ничего не меняют, но нормализация должна принимать их
        assert_eq!(pair::normalize_code("o0il-1lO0").as_deref(), Some("00111100"));
        assert!(pair::open(VECTOR, "K7Q2-9MXQ").is_err());
        assert!(pair::open(VECTOR, "K7Q2").is_err());
        crate::lang::pin("en");
        assert!(matches!(pair_open(VECTOR.into(), "K7Q2-9MXQ".into()), Err(PairError::WrongCode { .. })));
        // вектор давно просрочен (created = 0)
        assert!(matches!(pair_open(VECTOR.into(), "K7Q2-9MXP".into()), Err(PairError::Failed { text }) if text.contains("older than 15 minutes")));
    }

    fn make(settings: &str, hosts: Value, created: i64) -> Result<PairPreview, PairError> {
        crate::lang::pin("en");
        let p = serde_json::json!({ "v": 1, "settings": settings, "hosts": hosts, "from": "t", "created": created });
        preview(p.to_string().as_bytes(), NOW)
    }

    const SETTINGS: &str = r#"{ "machines": {
        "me": { "local": true },
        "gate": { "label": "Gate", "host": "10.0.0.1", "user": "u", "port": 2222 },
        "web": { "label": "Web", "host": "10.0.0.2", "user": "u" },
        "db": { "label": "DB", "host": "10.0.0.3", "user": "u", "jump": "gate" },
        "lost": { "label": "Lost", "host": "10.0.0.4", "user": "u", "jump": "nope" }
    } }"#;

    #[test]
    fn hosts_are_validated() {
        let many: Vec<String> = (0..20).map(|i| format!("SHA256:{}{}", "B".repeat(42), char::from(b'a' + i))).collect();
        let r = make(SETTINGS, serde_json::json!({
            "web": [FP, "SHA256:short", 5, FP],
            "foreign": [FP],
            "me": [FP],
            "lost": [FP],
            "gate": many,
            "db": FP,
        }), NOW).unwrap();
        let by = |id: &str| r.hosts.iter().find(|h| h.machine_id == id);
        assert_eq!(by("web").unwrap().fingerprints, [FP]);
        assert_eq!(by("web").unwrap().trust_key, "10.0.0.2:22");
        assert_eq!(by("gate").unwrap().fingerprints.len(), 16);
        assert_eq!(by("gate").unwrap().trust_key, "10.0.0.1:2222");
        assert!(by("foreign").is_none() && by("me").is_none() && by("lost").is_none() && by("db").is_none());
        // web: короткий, число и повтор = 3; foreign, me, lost = 3; gate: 4 сверх 16; db (не список) = 1
        assert_eq!(r.dropped, 3 + 3 + 4 + 1);
        assert_eq!(r.machines.len(), 4);
    }

    #[test]
    fn jump_route_key() {
        let r = make(SETTINGS, serde_json::json!({ "db": [FP] }), NOW).unwrap();
        assert_eq!(r.hosts[0].trust_key, "10.0.0.1:2222>10.0.0.3:22");
    }

    #[test]
    fn age_and_version() {
        assert!(make(SETTINGS, serde_json::json!({}), NOW - 15 * 60).is_ok());
        assert!(make(SETTINGS, serde_json::json!({}), NOW - 15 * 60 - 1).is_err());
        assert!(make(SETTINGS, serde_json::json!({}), NOW + 5 * 60).is_ok());
        assert!(make(SETTINGS, serde_json::json!({}), NOW + 5 * 60 + 1).is_err());
        assert_eq!(make(SETTINGS, serde_json::json!({}), NOW - 90).unwrap().age_s, 90);
        assert!(preview(br#"{"v":2,"settings":"{}","hosts":{},"from":"","created":1000000}"#, NOW).is_err());
    }

    #[test]
    fn seal_round_trip() {
        crate::lang::pin("en");
        let code = pair::new_code();
        let p = serde_json::json!({ "v": 1, "settings": SETTINGS, "hosts": { "web": [FP] }, "from": "0.5.0", "created": 1 });
        let text = pair::seal(p.to_string().as_bytes(), &code).unwrap();
        let plain = pair::open(&text, &code.to_lowercase()).unwrap();
        assert_eq!(preview(&plain, 100).unwrap().hosts[0].fingerprints, [FP]);
    }
}

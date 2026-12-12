//! Действия на машине: включить / выключить службу, запустить / остановить /
//! перезапустить контейнер. Те же команды и проверки, что в трее (`run_action`, `container`, `on_done` в
//! `main.rs`); соединение и проверка ключа хоста - общие с опросом (`open`). Всё собирается только из
//! проверенных значений настроек и имён: сценарии - постоянные строки, свободного текста в оболочку нет.

use crate::config::{safe_container, Machine};
use crate::transport::{run_script, Output, Session, SshError};
use crate::{machine, open, phone_config, phone_lang, poll, ssh_text, KeySigner, PhoneKey};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// Как в трее: действие ждёт ответ не дольше двух минут.
const TIMEOUT: Duration = Duration::from_secs(120);
/// Читаем с запасом, показываем хвост: итог команды обычно в конце.
const READ_CAP: usize = 64 << 10;
const KEEP: usize = 4096;

/// Итог действия. `text` - готовая фраза для человека, `output` - хвост вывода (до ~4 КБ).
#[derive(uniffi::Record, Debug)]
pub struct ActionResult {
    pub ok: bool,
    pub code: i32,
    pub output: String,
    pub text: String,
}

#[derive(uniffi::Record)]
pub struct ServiceInfo {
    pub id: String,
    pub label: String,
    /// Интерфейс службы (пусто - нет): выключение той, что держит связь с машиной, её оборвёт.
    pub iface: String,
}

#[derive(uniffi::Record)]
pub struct CommandInfo {
    pub id: String,
    pub label: String,
    pub run: String,
}

#[derive(uniffi::Record)]
pub struct MachineActions {
    pub services: Vec<ServiceInfo>,
    pub commands: Vec<CommandInfo>,
}

#[derive(uniffi::Enum, Clone, Copy)]
pub enum ContainerOp {
    Start,
    Stop,
    Restart,
}

/// Службы и команды машины из настроек (для экрана машины). Неизвестная машина - пустые списки.
#[uniffi::export]
pub fn machine_actions(settings_text: String, machine_id: String) -> MachineActions {
    let cfg = phone_config(&settings_text);
    let Ok(m) = machine(&cfg, &machine_id) else { return MachineActions { services: vec![], commands: vec![] } };
    MachineActions {
        services: m.services.iter().map(|s| ServiceInfo { id: s.id.clone(), label: s.label.clone(), iface: s.iface.clone() }).collect(),
        commands: m.commands.iter().map(|c| CommandInfo { id: c.id.clone(), label: c.label.clone(), run: c.run.clone() }).collect(),
    }
}

fn fail(text: String) -> ActionResult {
    ActionResult { ok: false, code: -1, output: String::new(), text }
}

/// Последние `KEEP` байт по границе символа.
fn tail(s: &str) -> String {
    let s = s.trim();
    let mut i = s.len().saturating_sub(KEEP);
    while !s.is_char_boundary(i) {
        i += 1;
    }
    s[i..].to_string()
}

/// Фраза о неудаче, как `on_done` трея: sudo без пароля объясняется, прочее - как у ssh.
fn failure(o: &Output) -> String {
    let e = o.err.to_lowercase();
    if o.code != 0 && (e.contains("password is required") || e.contains("a terminal is required")) {
        return phone_lang::t("phone.sudo_needs_password").into();
    }
    let raw = if o.err.is_empty() { o.out.trim().to_string() } else { o.err.clone() };
    if raw.is_empty() {
        crate::tr!("app.the_command_exited_with_code", code = o.code)
    } else {
        ssh_text::explain(&raw)
    }
}

fn result(o: Output, ok_text: String) -> ActionResult {
    let ok = o.code == 0;
    let text = if ok { ok_text } else { failure(&o) };
    let both = [o.out.trim(), o.err.trim()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join("\n");
    ActionResult { ok, code: o.code, output: tail(&both), text }
}

/// Вход на машину; отказ в доступе к ключу хоста уходит приложению ошибкой, прочее - готовым итогом.
pub(crate) fn session(settings_text: &str, m: &Machine, cfg: &crate::config::Config, keys: &[PhoneKey], default_key: &Option<String>, signer: &Arc<dyn KeySigner>, fingerprints: &HashMap<String, String>) -> Result<Result<Arc<Session>, ActionResult>, SshError> {
    Ok(open(cfg, settings_text, m, keys, default_key.as_deref(), signer, fingerprints)?.map_err(fail))
}

/// Включает или выключает службу машины теми же сценариями, что трей (`{SUDO}` -> `sudo -n`: без пароля).
/// Выключение службы с интерфейсом может оборвать саму связь: так же, как в трее, это считается отправленной командой.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn service_set(settings_text: String, machine_id: String, service_id: String, on: bool, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>) -> Result<ActionResult, SshError> {
    let cfg = phone_config(&settings_text);
    let m = machine(&cfg, &machine_id)?;
    let Some(svc) = m.services.iter().find(|s| s.id == service_id) else { return Ok(fail(crate::ptr!("phone.no_service", id = service_id))) };
    let s = match session(&settings_text, m, &cfg, &keys, &default_key, &signer, &fingerprints)? {
        Ok(s) => s,
        Err(r) => return Ok(r),
    };
    let script = if on { &svc.on } else { &svc.off }.replace("{SUDO}", "sudo -n");
    let o = match run_script(&s, &script, TIMEOUT, READ_CAP) {
        Ok(o) => o,
        Err(text) => return Ok(fail(text)),
    };
    if !on && !svc.iface.is_empty() && o.code < 0 && o.err.starts_with(phone_lang::t("phone.closed_no_exit")) {
        return Ok(ActionResult { ok: true, code: o.code, output: String::new(), text: crate::lang::t("app.command_sent_the_connection_to").into() });
    }
    let state = crate::lang::t(if on { "app.on" } else { "app.off" });
    Ok(result(o, format!("{}: {state}", svc.label)))
}

/// Контейнер из свежего `docker ps -a` на этой же машине: чужое имя не доходит до командной строки
/// (общая проверка действий и консоли).
pub(crate) fn find_container(s: &Session, name: &str) -> Result<poll::Container, ActionResult> {
    let listing = run_script(s, "docker ps -a --format={{json\\ .}} 2>&1", Duration::from_secs(20), 4 << 20).map_err(fail)?;
    let text = format!("{}{}", listing.out, listing.err);
    if listing.code != 0 {
        return Err(fail(if listing.code < 0 { ssh_text::explain(&listing.err) } else { poll::docker_problem(&text) }));
    }
    let lines: Vec<&str> = text.lines().collect();
    poll::containers(&lines).into_iter().find(|c| c.name == name).ok_or_else(|| fail(crate::ptr!("phone.container_unknown", name = name)))
}

/// `docker start|stop|restart <имя>` как в трее (без sudo). Имя проходит ту же проверку и должно быть в
/// свежем `docker ps -a` на этой же машине: чужое имя не доходит до командной строки.
#[uniffi::export]
#[allow(clippy::too_many_arguments)] // параметры входа те же, что у `poll`
pub fn container_action(settings_text: String, machine_id: String, container_name: String, action: ContainerOp, keys: Vec<PhoneKey>, default_key: Option<String>, signer: Arc<dyn KeySigner>, fingerprints: HashMap<String, String>) -> Result<ActionResult, SshError> {
    let cfg = phone_config(&settings_text);
    let m = machine(&cfg, &machine_id)?;
    if !m.docker {
        return Ok(fail(phone_lang::t("phone.docker_off").into()));
    }
    if !safe_container(&container_name) {
        return Ok(fail(phone_lang::t("phone.bad_container").into()));
    }
    let s = match session(&settings_text, m, &cfg, &keys, &default_key, &signer, &fingerprints)? {
        Ok(s) => s,
        Err(r) => return Ok(r),
    };
    let c = match find_container(&s, &container_name) {
        Ok(c) => c,
        Err(r) => return Ok(r),
    };
    let (verb, done) = match action {
        ContainerOp::Start => (if c.state == "paused" { "unpause" } else { "start" }, "app.started"),
        ContainerOp::Stop => ("stop", "app.stopped"),
        ContainerOp::Restart => ("restart", "app.restarted"),
    };
    let ok_text = crate::tr!("app.container_name_done", done = crate::lang::t(done), name = container_name);
    match run_script(&s, &format!("docker {verb} {container_name}"), TIMEOUT, READ_CAP) {
        Ok(o) => Ok(result(o, ok_text)),
        Err(text) => Ok(fail(text)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tail_keeps_end_on_char_boundary() {
        let s = "я".repeat(5000);
        let t = super::tail(&s);
        assert!(t.len() <= super::KEEP && t.chars().all(|c| c == 'я'));
    }
}

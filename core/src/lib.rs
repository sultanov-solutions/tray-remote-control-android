// Ядро Tray Remote Control: общая логика трея и приложения для Android.
// Kotlin видит его через UniFFI (привязки генерирует uniffi-bindgen из собранной библиотеки).

#[macro_use]
pub mod lang;
pub mod config;
pub mod kube;
pub mod poll;
pub mod ssh_text;
pub mod transport;

uniffi::setup_scaffolding!();

/// Версия ядра (версия крейта).
#[uniffi::export]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Машина из файла настроек для списка на экране. Машины с `local` (этот компьютер) приложение
/// пропускает: на телефоне такой нет.
#[derive(uniffi::Record)]
pub struct MachineInfo {
    pub id: String,
    pub label: String,
    pub local: bool,
}

/// Итог разбора файла настроек: машины и замечания (на языке настроек).
#[derive(uniffi::Record)]
pub struct SettingsSummary {
    pub machines: Vec<MachineInfo>,
    pub problems: Vec<String>,
}

/// Разбирает текст `tray-remote-control.json`. Никогда не падает: ошибки уходят в `problems`.
#[uniffi::export]
pub fn parse_settings(text: String) -> SettingsSummary {
    let c = config::Config::from_text(&text);
    SettingsSummary {
        machines: c.machines.into_iter().map(|m| MachineInfo { id: m.id, label: m.label, local: m.local }).collect(),
        problems: c.problems,
    }
}

/// Язык интерфейса ядра: "ru", "en" или "auto" (язык системы).
#[uniffi::export]
pub fn set_language(code: String) {
    lang::set(&code);
}

/// Отпечаток ключа хоста (`SHA256:...`) для вопроса «доверять этой машине?»: соединяется, читает ключ,
/// отключается, не входя.
#[uniffi::export]
pub fn host_fingerprint(host: String, port: u16) -> Result<String, transport::SshError> {
    transport::host_fingerprint(&host, port)
}

/// Служба или контейнер на экране машины; `state`: у службы "on" / "starting" / "off", у контейнера - как у docker.
#[derive(uniffi::Record)]
pub struct NamedState {
    pub name: String,
    pub state: String,
}

/// Результат опроса для первого экрана. Если `online` ложно, причина в `error`, остальные поля пусты.
#[derive(uniffi::Record)]
pub struct PollResult {
    pub online: bool,
    pub error: String,
    pub host_name: String,
    pub os: String,
    pub cpus: u32,
    pub load1: f64,
    pub has_load: bool,
    pub uptime_s: Option<u64>,
    pub mem_gb: f64,
    pub mem_free_gb: f64,
    pub disk_gb: f64,
    pub disk_free_gb: f64,
    pub services: Vec<NamedState>,
    pub containers: Vec<NamedState>,
}

/// Опрашивает машину `machine_id` из настроек. `fingerprints`: отпечатки ключей хостов по ключу
/// `host:port` (у машины и у её машины входа). Вход через `jump` идёт тем же ключом, что и на самой
/// машине: имена файлов ключей из настроек (`identity`) на телефоне не разрешаются, пока ключ один на всех.
/// Неизвестный или изменившийся ключ хоста - ошибка (вход не выполняется); прочие сбои - `online = false`.
#[uniffi::export]
pub fn poll(settings_text: String, machine_id: String, key_pem: String, passphrase: Option<String>, fingerprints: std::collections::HashMap<String, String>) -> Result<PollResult, transport::SshError> {
    use transport::{Auth, Hop, Session, SshError, Target};
    let cfg = config::Config::from_text(&settings_text);
    let find = |id: &str| cfg.machines.iter().find(|m| m.id == id && !m.local);
    let m = find(&machine_id).ok_or_else(|| SshError::Failed { text: tr!("машины {machine_id} нет в настройках", "there is no machine {machine_id} in the settings") })?;
    let auth = Auth { key: key_pem.into_bytes(), passphrase };
    let target = |m: &config::Machine| Target { host: m.host.clone(), port: m.port, user: m.user.clone() };
    let fp = |m: &config::Machine| fingerprints.get(&format!("{}:{}", m.host, m.port)).cloned();
    let jump: Option<Hop> = if m.jump.is_empty() { None } else { find(&m.jump).map(|j| (target(j), auth.clone(), fp(j))) };
    let offline = |error: String| PollResult { online: false, error, host_name: String::new(), os: String::new(), cpus: 0, load1: 0.0, has_load: false, uptime_s: None, mem_gb: 0.0, mem_free_gb: 0.0, disk_gb: 0.0, disk_free_gb: 0.0, services: vec![], containers: vec![] };
    let session = match Session::connect(&target(m), &auth, fp(m).as_deref(), jump.as_ref()) {
        Ok(s) => s,
        Err(SshError::Failed { text }) => return Ok(offline(text)),
        Err(e) => return Err(e),
    };
    let st = match transport::poll_machine(&session, m) {
        Ok(st) => st,
        Err(e) => return Ok(offline(e)),
    };
    let services = m.services.iter().filter_map(|s| st.services.get(&s.id).map(|v| NamedState { name: s.label.clone(), state: format!("{:?}", v.state).to_lowercase() })).collect();
    let containers = st.containers.iter().flatten().map(|c| NamedState { name: c.name.clone(), state: c.state.clone() }).collect();
    Ok(PollResult { online: true, error: String::new(), host_name: st.name, os: st.os, cpus: st.cpus, load1: st.load1, has_load: st.has_load, uptime_s: st.uptime_s, mem_gb: st.mem_gb, mem_free_gb: st.mem_free_gb, disk_gb: st.disk_gb, disk_free_gb: st.disk_free_gb, services, containers })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod api_tests {
    #[test]
    fn settings_summary() {
        crate::lang::pin("en");
        let s = super::parse_settings(r#"{ "machines": { "dev": { "label": "Dev", "host": "10.0.0.1", "user": "u" } } }"#.into());
        assert!(s.problems.is_empty());
        assert_eq!(s.machines.iter().filter(|m| !m.local).map(|m| m.id.as_str()).collect::<Vec<_>>(), ["dev"]);
        assert!(super::parse_settings("{".into()).machines.is_empty());
    }

    #[test]
    fn version_is_crate_version() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}

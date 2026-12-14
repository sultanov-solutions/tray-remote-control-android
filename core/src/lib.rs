// Ядро Tray Remote Control: общая логика трея и приложения для Android.
// Kotlin видит его через UniFFI (привязки генерирует uniffi-bindgen из собранной библиотеки).

// Общая логика живёт в крейте trc-core; пути `crate::config` и т. п. остаются прежними
pub use shared::{config, files, kube, lang, pair, poll, ssh_text, tr};
pub mod actions;
pub mod keys;
pub mod import;
pub mod kube_api;
pub mod phone_files;
pub mod phone_lang;
pub mod phone_settings;
pub mod term;
pub mod transport;

uniffi::setup_scaffolding!();

/// Версия ядра (версия крейта).
#[uniffi::export]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Подходит ли имя пода под фильтр со звёздочками (то же сравнение, что у фильтров в трее; только телефон).
#[uniffi::export]
pub fn pod_name_matches(pattern: String, name: String) -> bool {
    kube::glob(&pattern, &name)
}

/// Машина из файла настроек для списка на экране. Машины с `local` (этот компьютер) приложение
/// пропускает: на телефоне такой нет.
#[derive(uniffi::Record)]
pub struct MachineInfo {
    pub id: String,
    pub label: String,
    /// Группа из настроек; пусто - без группы.
    pub group: String,
    pub local: bool,
    /// Боевая машина: действия на ней подтверждаются строже, в списке стоит метка PROD.
    pub prod: bool,
}

/// Кластер Kubernetes из настроек для списка на экране.
#[derive(uniffi::Record)]
pub struct ClusterInfo {
    pub id: String,
    pub label: String,
    /// Контекст, названный в настройках; пусто - выбирает пользователь телефона (или `current-context`).
    pub context: String,
    /// Название машины, через которую идёт вход (`via`); пусто - напрямую.
    pub via: String,
}

/// Итог разбора файла настроек: машины, кластеры и замечания (на языке настроек).
#[derive(uniffi::Record)]
pub struct SettingsSummary {
    pub machines: Vec<MachineInfo>,
    pub clusters: Vec<ClusterInfo>,
    pub problems: Vec<String>,
}

/// Разбирает текст `tray-remote-control.json`. Никогда не падает: ошибки уходят в `problems`.
#[uniffi::export]
pub fn parse_settings(text: String) -> SettingsSummary {
    let c = phone_config(&text);
    let via_label = |id: &str| c.machines.iter().find(|m| m.id == id).map(|m| m.label.clone()).unwrap_or_default();
    // замечания к кластерам не показываем: путь kubeconfig с компьютера на телефоне не нужен, а вход через
    // несуществующую машину `kube_api` сам отвергает в строке кластера
    let clusters = config::Config::from_text(&text).clusters.into_iter().map(|k| ClusterInfo { via: via_label(&k.via), id: k.id, label: k.label, context: k.context }).collect();
    SettingsSummary {
        machines: c.machines.into_iter().map(|m| MachineInfo { id: m.id, label: m.label, group: m.group, local: m.local, prod: m.prod }).collect(),
        clusters,
        problems: c.problems,
    }
}

/// Язык интерфейса ядра: "ru", "en" или "auto" (язык системы).
#[uniffi::export]
pub fn set_language(code: String) {
    lang::set(&code);
}

/// Служба или контейнер на экране машины; `state`: у службы "on" / "starting" / "off", у контейнера - как у docker.
#[derive(uniffi::Record)]
pub struct NamedState {
    /// У службы - её id из настроек, у контейнера - имя (для действий).
    pub id: String,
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
    /// Интерфейс, по которому телефон дошёл до машины (как у трея): выключение его службы оборвёт связь.
    pub via_iface: String,
    /// Адрес машины, на который пришло SSH-соединение (как его видит сама машина); пусто - не известен.
    pub conn_ip: String,
}

/// Ключ телефона для входа. Закрытая часть аппаратного ключа ядру недоступна: оно знает только открытую.
#[derive(uniffi::Enum)]
pub enum KeyKind {
    /// Импортированный ключ: сами секреты ядро берёт у `KeySigner::load`, только когда ключ выбран.
    Imported,
    /// ECDSA P-256 в хранилище Android: `public_blob` - открытый ключ в бинарном виде SSH.
    Hardware { public_blob: Vec<u8> },
}

#[derive(uniffi::Record)]
pub struct PhoneKey {
    pub name: String,
    pub kind: KeyKind,
}

/// Секреты импортированного ключа. Никогда не логировать; не хранить дольше одного вызова `load`.
#[derive(uniffi::Record)]
pub struct ImportedKey {
    pub pem: String,
    pub passphrase: Option<String>,
}

/// Обратные вызовы приложения: подпись аппаратным ключом и ленивая выдача импортированного.
#[uniffi::export(with_foreign)]
pub trait KeySigner: Send + Sync {
    /// Подписывает аппаратным ключом `key_name`. Возвращает подпись ECDSA в DER (так её отдаёт Android).
    fn sign(&self, key_name: String, data: Vec<u8>) -> Result<Vec<u8>, transport::SshError>;
    /// Расшифровывает импортированный ключ `key_name`; зовётся только для ключа, выбранного для входа.
    fn load(&self, key_name: String) -> Result<ImportedKey, transport::SshError>;
}

/// Открытая часть ключа для показа и `authorized_keys`: строка OpenSSH без комментария и отпечаток.
#[derive(uniffi::Record)]
pub struct PublicKeyInfo {
    pub algorithm: String,
    pub line: String,
    pub fingerprint: String,
}

/// Открытый ключ импортированного закрытого ключа; ошибка - неверный формат или фраза-пароль.
#[uniffi::export]
pub fn public_key_of(pem: String, passphrase: Option<String>) -> Result<PublicKeyInfo, transport::SshError> {
    use russh::keys::ssh_key::{HashAlg, PublicKey};
    let key = russh::keys::decode_secret_key(&pem, passphrase.as_deref().filter(|p| !p.is_empty())).map_err(|_| transport::bad_key())?;
    let public = PublicKey::from(key.public_key().key_data().clone());
    let line = public.to_openssh().map_err(|e| transport::SshError::Failed { text: e.to_string() })?;
    let algorithm = match public.algorithm().as_str() {
        "ssh-ed25519" => "Ed25519".to_string(),
        "ecdsa-sha2-nistp256" => "ECDSA P-256".to_string(),
        "ecdsa-sha2-nistp384" => "ECDSA P-384".to_string(),
        "ecdsa-sha2-nistp521" => "ECDSA P-521".to_string(),
        "ssh-rsa" => "RSA".to_string(),
        other => other.to_string(),
    };
    Ok(PublicKeyInfo { algorithm, line, fingerprint: public.fingerprint(HashAlg::Sha256).to_string() })
}

/// Машина «недоступна» с причиной.
fn offline(error: String) -> PollResult {
    PollResult { online: false, error, host_name: String::new(), os: String::new(), cpus: 0, load1: 0.0, has_load: false, uptime_s: None, mem_gb: 0.0, mem_free_gb: 0.0, disk_gb: 0.0, disk_free_gb: 0.0, services: vec![], containers: vec![], via_iface: String::new(), conn_ip: String::new() }
}

/// Опрашивает машину `machine_id` из настроек. `fingerprints`: отпечатки ключей хостов по ключу
/// доверия (`transport::trust_key`): у машины "host:port" или "прыжок:порт>host:port" за машиной входа,
/// у самой машины входа всегда "host:port". Машина входа, которой нет в настройках, - ошибка, а не прямое подключение. Ключ для машины: одноимённый ключ телефона, если в
/// `identity` указано имя ключа из раздела `keys` настроек, иначе `default_key`; так же выбирается ключ
/// машины входа (если она есть в настройках). Нет ключа - `online = false` с понятным текстом.
/// Неизвестный или изменившийся ключ хоста - ошибка (вход не выполняется); прочие сбои - `online = false`.
#[uniffi::export]
pub fn poll(settings_text: String, machine_id: String, keys: Vec<PhoneKey>, default_key: Option<String>, signer: std::sync::Arc<dyn KeySigner>, fingerprints: std::collections::HashMap<String, String>) -> Result<PollResult, transport::SshError> {
    let cfg = phone_config(&settings_text);
    let m = machine(&cfg, &machine_id)?;
    let session = match open(&cfg, &settings_text, m, &keys, default_key.as_deref(), &signer, &fingerprints)? {
        Ok(s) => s,
        Err(text) => return Ok(offline(text)),
    };
    let st = match transport::poll_machine(&session, m) {
        Ok(st) => st,
        Err(e) => return Ok(offline(e)),
    };
    let services = m.services.iter().filter_map(|s| st.services.get(&s.id).map(|v| NamedState { id: s.id.clone(), name: s.label.clone(), state: format!("{:?}", v.state).to_lowercase() })).collect();
    let containers = st.containers.iter().flatten().map(|c| NamedState { id: c.name.clone(), name: c.name.clone(), state: c.state.clone() }).collect();
    Ok(PollResult { online: true, error: String::new(), host_name: st.name, os: st.os, cpus: st.cpus, load1: st.load1, has_load: st.has_load, uptime_s: st.uptime_s, mem_gb: st.mem_gb, mem_free_gb: st.mem_free_gb, disk_gb: st.disk_gb, disk_free_gb: st.disk_free_gb, services, containers, via_iface: st.via_iface, conn_ip: st.conn_ip })
}

/// Машина из настроек по id (без `local`: на телефоне такой нет).
pub(crate) fn machine<'a>(cfg: &'a config::Config, id: &str) -> Result<&'a config::Machine, transport::SshError> {
    cfg.machines.iter().find(|m| m.id == id && !m.local).ok_or_else(|| transport::SshError::Failed { text: crate::ptr!("phone.no_machine", machine_id = id) })
}

/// Вход на машину `m`: общий путь опроса и действий, проверка ключа хоста не обходится нигде.
/// Соединение берётся из пула (одно на машину, пока приложение открыто): пул отдаёт его, только если совпали
/// машина, адрес, маршрут, выбранный ключ и ожидаемые отпечатки; иначе вход заново с проверкой ключа хоста.
/// Внешняя ошибка - ключ хоста и прочее, что разбирает приложение; внутренняя - готовая причина «недоступна».
pub(crate) fn open(cfg: &config::Config, settings_text: &str, m: &config::Machine, keys: &[PhoneKey], default_key: Option<&str>, signer: &std::sync::Arc<dyn KeySigner>, fingerprints: &std::collections::HashMap<String, String>) -> Result<Result<std::sync::Arc<transport::Session>, String>, transport::SshError> {
    use transport::{Auth, AuthFn, Leg, Route, Session, SshError, Target};
    use zeroize::Zeroizing;
    let find = |id: &str| cfg.machines.iter().find(|x| x.id == id && !x.local);
    let pick = |id: &str| {
        let wanted = keys::tray_key_name(settings_text, id);
        keys::pick(keys, |k| &k.name, wanted.as_deref(), default_key)
    };
    // ключ читается (у импортированного - расшифровывается) только при самом входе, не при взятии из пула;
    // имя импортированного ключа в ключе пула стоит без содержимого: смену содержимого приложение
    // сопровождает `sessions_close_all`
    let auth_fn = |k: &PhoneKey| -> AuthFn {
        let (signer, name) = (signer.clone(), k.name.clone());
        let public = match &k.kind {
            KeyKind::Imported => None,
            KeyKind::Hardware { public_blob } => Some(public_blob.clone()),
        };
        std::sync::Arc::new(move || match &public {
            None => {
                let ik = signer.load(name.clone())?;
                Ok(Auth::Key { key: Zeroizing::new(ik.pem.into_bytes()), passphrase: ik.passphrase.map(Zeroizing::new) })
            }
            Some(public) => {
                let (signer, name) = (signer.clone(), name.clone());
                Ok(Auth::External { public: public.clone(), sign: std::sync::Arc::new(move |data| signer.sign(name.clone(), data).map_err(|e| e.to_string())) })
            }
        })
    };
    let key_id = |k: &PhoneKey| match &k.kind {
        KeyKind::Imported => k.name.clone(),
        KeyKind::Hardware { public_blob } => format!("{}#{public_blob:02x?}", k.name),
    };
    let target = |m: &config::Machine| Target { label: m.label.clone(), host: m.host.clone(), port: m.port, user: m.user.clone() };
    let no_key = || crate::ptr!("phone.no_key");
    // машины входа нет в настройках (или это local): не подключаемся напрямую втихую
    let jm = match find(&m.jump) {
        _ if m.jump.is_empty() => match keys::raw_jump(settings_text, &m.id) {
            // `config` стёр непригодную машину входа
            Some(raw) => return Ok(Err(crate::ptr!("phone.jump_not_found", jump = raw))),
            None => None,
        },
        Some(j) => Some(j),
        None => return Ok(Err(crate::ptr!("phone.jump_not_found", jump = m.jump))),
    };
    let tm = target(m);
    let jt = jm.map(target);
    let fp = |t: &Target, via: Option<&Target>| fingerprints.get(&transport::trust_key(t, via)).cloned();
    let leg = |m: &config::Machine, t: Target, k: &PhoneKey, fp: Option<String>| Leg {
        key: format!("{}|{}@{}:{}|{}|{}", m.id, t.user, t.host, t.port, key_id(k), fp.as_deref().unwrap_or("")),
        auth: auth_fn(k),
        target: t,
        fp,
    };
    let Some(k) = pick(&m.id) else { return Ok(Err(no_key())) };
    let jump = match (jm, &jt) {
        (Some(j), Some(jt)) => match pick(&j.id) {
            Some(jk) => Some(leg(j, jt.clone(), jk, fp(jt, None))),
            None => return Ok(Err(no_key())),
        },
        _ => None,
    };
    let route = Route { leg: leg(m, tm.clone(), k, fp(&tm, jt.as_ref())), jump };
    match Session::open(route) {
        Ok(s) => Ok(Ok(s)),
        Err(SshError::Failed { text }) => Ok(Err(text)),
        Err(e) => Err(e),
    }
}

/// Закрывает все соединения с машинами: приложение ушло в фон, в фоне ничего не работает.
#[uniffi::export]
pub fn sessions_close_all() {
    transport::close_all();
}

/// Забывает соединения одной машины (и машины входа с этим id): изменились её настройки, ключ или
/// доверенный отпечаток; следующее действие подключится заново с полной проверкой.
#[uniffi::export]
pub fn session_forget(machine_id: String) {
    transport::forget(&machine_id);
}

/// Настройки глазами телефона для машин: разделы `clusters` и `quick` не разбираются и замечания к нему (например,
/// «via: такой машины нет») не показываются; кластеры разбирает `kube_api` по полному тексту.
pub(crate) fn phone_config(text: &str) -> config::Config {
    let plain = config::strip_comments(text.trim_start_matches('\u{feff}'));
    match serde_json::from_str::<serde_json::Value>(&plain) {
        Ok(serde_json::Value::Object(mut m)) => {
            m.remove("clusters");
            m.remove("quick");
            m.remove("programs"); // программы компьютера (быстрые ссылки трея): пути с компьютера, телефону не нужны
            config::Config::from_text(&serde_json::Value::Object(m).to_string())
        }
        // разобрать не вышло - пусть замечание о разметке даст сам разбор
        _ => config::Config::from_text(text),
    }
}

#[cfg(test)]
mod api_tests {
    #[test]
    fn settings_summary() {
        crate::lang::pin("en");
        let s = super::parse_settings(r#"{ "machines": { "dev": { "label": "Dev", "host": "10.0.0.1", "user": "u" } } }"#.into());
        assert!(s.problems.is_empty());
        assert_eq!(s.machines.iter().filter(|m| !m.local).map(|m| m.id.as_str()).collect::<Vec<_>>(), ["dev"]);
        assert!(super::parse_settings("{".into()).machines.is_empty());
        // замечаний к кластерам нет, даже если via указывает в никуда; сами кластеры в списке есть
        let c = super::parse_settings(r#"{
            // комментарий
            "machines": { "dev": { "host": "10.0.0.1", "user": "u" } },
            "clusters": { "staging": { "kubeconfig": "/none", "via": "nowhere" } } }"#.into());
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(c.clusters.iter().map(|k| k.id.as_str()).collect::<Vec<_>>(), ["staging"]);
        // быстрые ссылки трея на сайты через прокси телефон не показывает и замечаний к ним не даёт
        let q = super::parse_settings(r#"{
            "machines": { "dev": { "host": "10.0.0.1", "user": "u", "tunnels": { "wiki": { "type": "socks", "url": "http://example.com" } } } },
            "quick": ["dev/wiki"], "programs": [{ "label": "Editor", "path": "C:/no/such/editor.exe" }] }"#.into());
        assert!(q.problems.is_empty(), "{:?}", q.problems);
    }

    struct NoKeys;
    impl crate::KeySigner for NoKeys {
        fn sign(&self, _: String, _: Vec<u8>) -> Result<Vec<u8>, crate::transport::SshError> {
            unreachable!()
        }
        fn load(&self, _: String) -> Result<crate::ImportedKey, crate::transport::SshError> {
            unreachable!()
        }
    }

    #[test]
    fn dangling_jump_fails_closed() {
        crate::lang::pin("en");
        let t = |jump: &str| format!(r#"{{ "machines": {{ "dev": {{ "host": "10.0.0.2", "user": "u", "jump": "{jump}" }}, "me": {{ "local": true }} }} }}"#);
        for jump in ["nope", "me"] {
            let r = super::poll(t(jump), "dev".into(), vec![], None, std::sync::Arc::new(NoKeys), Default::default()).unwrap();
            assert!(!r.online && r.error.contains("is not in the settings") && r.error.contains(jump), "{}", r.error);
        }
    }

    #[test]
    fn trust_key_follows_route() {
        use crate::transport::{trust_key, Target};
        let t = |h: &str| Target { label: String::new(), host: h.into(), port: 22, user: String::new() };
        assert_eq!(trust_key(&t("10.0.0.5"), None), "10.0.0.5:22");
        assert_eq!(trust_key(&t("10.0.0.5"), Some(&t("gate"))), "gate:22>10.0.0.5:22");
    }

    #[test]
    fn version_is_crate_version() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}

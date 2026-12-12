//! Файл настроек `tray-remote-control.json`: машины, ключи, службы и туннели.
//!
//! Всё, что из настроек попадёт в командную строку `ssh`, оболочки или браузера, проверяется здесь по
//! строгим правилам. Непонятные и опасные записи не ломают загрузку: они пропускаются, а объяснение
//! попадает в `Config::problems` и показывается в начале меню.

use serde_json::{Map, Value};
use std::path::Path;

/// Проверять, что файлы из настроек (ключи, kubeconfig, редактор) есть на этом компьютере. Выключено
/// только в ядре Android-приложения: там пути - с компьютера, их нет, а ключи у телефона свои. Тогда же
/// пустой путь ключа и кластер без kubeconfig - не ошибка (так их отдаёт передача настроек на телефон).
pub const CHECK_FILES: bool = !cfg!(target_os = "android");

#[derive(PartialEq)]
pub struct Service {
    pub id: String,
    pub label: String,
    /// Служба systemd; пусто - состояние видно только по интерфейсу.
    pub unit: String,
    /// Сетевой интерфейс, который служба создаёт; пусто - состояние только по службе systemd.
    pub iface: String,
    /// Сценарии включения и выключения. «{SUDO}» заменяется на `sudo -n` или `sudo`.
    pub on: String,
    pub off: String,
    /// Демон включается своей командой: запущенная служба без интерфейса - это «выключено».
    pub idle: bool,
}

/// Своя команда: пункт меню открывает терминал на машине и сразу её выполняет.
#[derive(PartialEq)]
pub struct Cmd {
    pub id: String,
    pub label: String,
    pub run: String,
    /// Значок перед названием в меню (уже сам знак, не имя); пусто - без значка.
    pub icon: String,
}

/// Значки для команд: имя в настройках и знак в меню. Только знаки, которые есть в шрифтах меню
/// всех трёх систем.
pub const ICONS: &[(&str, &str)] = &[
    ("terminal", ">_"),
    ("edit", "✎"),
    ("gear", "⚙"),
    ("play", "▶"),
    ("stop", "■"),
    ("refresh", "↻"),
    ("star", "★"),
    ("bolt", "⚡"),
    ("check", "✔"),
    ("cross", "✖"),
    ("warn", "⚠"),
    ("list", "☰"),
    ("home", "⌂"),
    ("heart", "♥"),
    ("mail", "✉"),
    ("tools", "⚒"),
    ("keyboard", "⌨"),
    ("cloud", "☁"),
    ("flag", "⚑"),
    ("anchor", "⚓"),
    ("recycle", "♻"),
    ("skull", "☠"),
    ("radiation", "☢"),
    ("plus", "✚"),
    ("arrow", "➜"),
    ("up", "⬆"),
    ("down", "⬇"),
    ("clock", "⌚"),
    ("hourglass", "⌛"),
    ("scissors", "✂"),
    ("plane", "✈"),
    ("phone", "☎"),
    ("coffee", "☕"),
    ("sun", "☀"),
    ("snow", "❄"),
    ("music", "♫"),
    ("dot", "●"),
    ("diamond", "◆"),
    ("none", ""),
];

#[derive(PartialEq)]
pub struct Tunnel {
    pub id: String,
    pub label: String,
    pub socks: bool,
    pub port: u16,
    pub remote_host: String,
    pub remote_port: u16,
    pub url: String,
    pub profile: String,
    pub browser: String,
    pub requires: Vec<String>,
}

#[derive(PartialEq)]
pub struct Machine {
    pub id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Полный путь к файлу ключа; пусто - ssh выберет сам.
    pub identity: String,
    /// Имя машины, через которую идёт вход; пусто - напрямую.
    pub jump: String,
    pub docker: bool,
    /// Этот компьютер: команды выполняются прямо здесь, без ssh.
    pub local: bool,
    /// Контейнеры показываются, только если docker на этом компьютере есть (встроенная запись).
    pub docker_auto: bool,
    pub services: Vec<Service>,
    pub commands: Vec<Cmd>,
    pub tunnels: Vec<Tunnel>,
    /// Что можно агентам через MCP.
    pub mcp: Access,
}

impl Machine {
    /// Имя записи в файле настроек ssh.
    pub fn alias(&self) -> String {
        format!("trc-{}", self.id)
    }
}

/// Доступ агентов (MCP) к машине или кластеру: по умолчанию нет никакого.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Access {
    #[default]
    None,
    /// Смотреть: состояние, журналы, файлы, поды.
    Read,
    /// Смотреть и действовать: команды, запись файлов, перезапуски.
    Act,
}

/// Значение ключа `mcp`; `None` - недопустимое.
fn access(v: &str) -> Option<Access> {
    match v {
        "" | "off" | "none" => Some(Access::None),
        "read" => Some(Access::Read),
        "act" => Some(Access::Act),
        _ => None,
    }
}

/// Кластер Kubernetes: kubectl из поставки программы с файлом kubeconfig пользователя.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Cluster {
    pub id: String,
    pub label: String,
    /// Полный путь к файлу kubeconfig; программа его только читает.
    pub kubeconfig: String,
    /// Контекст из kubeconfig; пусто - тот, что выбран в самом файле.
    pub context: String,
    /// Машина, через которую идёт вход в кластер (прокси SOCKS по ssh); пусто - напрямую.
    pub via: String,
    /// Какие поды показывать: `None` - все; иначе пространства имён и фильтры имён подов в каждом
    /// (пустой список фильтров - все поды пространства имён).
    pub only: Option<Vec<(String, Vec<String>)>>,
    /// Что можно агентам через MCP.
    pub mcp: Access,
}

/// Название программы: в подсказке значка, шапке меню, заголовках вопросов и уведомлений.
pub const APP: &str = "Tray Remote Control";

pub struct Config {
    pub refresh: u64,
    pub browser: String,
    /// Программа, которой открывается файл настроек для правки руками; пусто - редактор системы.
    pub editor: String,
    pub machines: Vec<Machine>,
    pub clusters: Vec<Cluster>,
    /// Раз в день проверять, нет ли новой версии (запрос к GitHub).
    pub updates: bool,
    /// `"updates": "nightly"`: брать ночные сборки (выпуск `nightly`) вместо выпусков.
    pub nightly: bool,
    pub problems: Vec<String>,
    /// Файл не прочитан или не разобран: машин в нём не видно вовсе (а не «их нет»).
    pub unreadable: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { refresh: 30, browser: String::new(), editor: String::new(), machines: Vec::new(), clusters: Vec::new(), updates: true, nightly: false, problems: Vec::new(), unreadable: false }
    }
}

fn alnum(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

/// Первый знак - латинская буква или цифра, дальше - они же и знаки из `extra`; длина не больше `max`.
fn word(s: &str, extra: &str, max: usize) -> bool {
    let mut it = s.chars();
    match it.next() {
        Some(c) if alnum(c) => {}
        _ => return false,
    }
    s.len() <= max && it.all(|c| alnum(c) || extra.contains(c))
}

pub fn safe_name(s: &str) -> bool {
    word(s, "._-", 63)
}
fn safe_host(s: &str) -> bool {
    word(s, ".-", 253)
}
fn safe_user(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && (alnum(s.chars().next().unwrap()) || s.starts_with('_')) && s.chars().all(|c| alnum(c) || "._-".contains(c))
}
pub fn safe_unit(s: &str) -> bool {
    word(s, "@_.-", 64)
}
pub fn safe_iface(s: &str) -> bool {
    word(s, "_.-", 15)
}
/// Имя контейнера приходит от машины и идёт в командную строку - только по этому правилу.
pub fn safe_container(s: &str) -> bool {
    word(s, "_.-", 128)
}

/// Обычный адрес http(s) без пробелов, кавычек и прочего, что опасно в командной строке.
pub fn safe_url(s: &str) -> bool {
    let rest = match s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) {
        Some(r) => r,
        None => return false,
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = match authority.rfind(':') {
        Some(i) => (&authority[..i], &authority[i + 1..]),
        None => (authority, ""),
    };
    safe_host(host)
        && (port.is_empty() && !authority.ends_with(':') || (!port.is_empty() && port.len() <= 5 && port.chars().all(|c| c.is_ascii_digit())))
        && path.chars().all(|c| alnum(c) || "._~/?=&%+-".contains(c))
}

fn safe_path_part(s: &str) -> bool {
    s.starts_with('/') && s.chars().all(|c| alnum(c) || "._~/?=&%+-".contains(c))
}

/// Команда из настроек уходит в оболочку машины внутри кавычек - поэтому без кавычек и процентов.
fn command_ok(s: &str) -> bool {
    s.len() <= 300 && !s.chars().any(|c| "\"'%`".contains(c) || c.is_control())
}

/// Путь к файлу на этом компьютере: `~` раскрывается, кавычки и управляющие знаки не допускаются.
fn local_path(v: &str) -> Option<String> {
    let mut p = v.trim().to_string();
    if let Some(rest) = p.strip_prefix('~') {
        let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
        p = format!("{home}{rest}");
    }
    if cfg!(windows) {
        p = p.replace('/', "\\");
    }
    if p.is_empty() || p.chars().any(|c| c == '"' || c == '%' || c.is_control()) || p.ends_with('\\') {
        None
    } else {
        Some(p)
    }
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(max).collect()
}

/// Значение JSON как текст: строка или число; всё остальное - пусто.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn port_of(v: &Value) -> Option<u16> {
    text(v).parse::<u16>().ok().filter(|p| *p > 0)
}

// ---------------------------------------------------------------- готовые описания служб

/// Короткая запись службы (`"type"` или строка вместо объекта): `unit:ИМЯ` / `unit:ИМЯ:ИНТЕРФЕЙС`.
/// Готовых описаний под конкретные VPN нет: у каждого свои имена и команды, их пишут в полях.
fn preset(kind: &str) -> Option<(String, String, String, String, bool)> {
    let mut parts = kind.strip_prefix("unit:")?.splitn(2, ':');
    let unit = parts.next().unwrap_or("");
    let iface = parts.next().unwrap_or("");
    if !safe_unit(unit) || (!iface.is_empty() && !safe_iface(iface)) {
        return None;
    }
    Some((unit.into(), iface.into(), String::new(), String::new(), false))
}

// ---------------------------------------------------------------- разбор

/// Убирает строки-комментарии (начинаются с `//`), сохраняя номера остальных строк.
pub fn strip_comments(text: &str) -> String {
    text.lines().map(|l| if l.trim_start().starts_with("//") { "" } else { l }).collect::<Vec<_>>().join("\n")
}

impl Config {
    /// Настройки из текста файла (само чтение файла - дело приложения). Никогда не падает.
    pub fn from_text(raw: &str) -> Config {
        let mut c = Config::default();
        let parsed: Result<Value, _> = serde_json::from_str(&strip_comments(raw.trim_start_matches('\u{feff}')));
        // язык выбирается первым: замечания к настройкам пишутся уже на нём
        crate::lang::set(parsed.as_ref().ok().and_then(|v| v.get("language")).and_then(Value::as_str).unwrap_or("auto"));
        let root: Map<String, Value> = match parsed {
            Ok(Value::Object(m)) => m,
            Ok(_) => {
                c.problems.push(crate::lang::t("ожидались фигурные скобки с настройками", "curly braces with the settings were expected").into());
                c.unreadable = true;
                return c;
            }
            Err(e) => {
                c.problems.push(tr!(
                    "ошибка в разметке: проверьте запятые, кавычки и скобки (строка {}, позиция {})",
                    "syntax error: check the commas, quotes and brackets (line {}, column {})",
                    e.line(),
                    e.column()
                ));
                c.unreadable = true;
                return c;
            }
        };

        let mut keys: Vec<(String, String)> = Vec::new();
        let mut show_local = true;
        for (k, v) in &root {
            match k.as_str() {
                "refresh" => match text(v).parse::<u64>() {
                    Ok(n) if n > 0 => c.refresh = n.clamp(10, 600),
                    _ => c.problems.push(crate::lang::t("refresh должен быть числом", "refresh must be a number").into()),
                },
                "title" => {} // раньше так задавалось название в подсказке значка; теперь оно всегда одно
                "browser" => match local_path(&text(v)) {
                    _ if text(v).is_empty() => {}
                    Some(p) => c.browser = p,
                    None => c.problems.push(crate::lang::t("browser: нужен полный путь к программе браузера", "browser: the full path to the browser program is required").into()),
                },
                "editor" => match local_path(&text(v)) {
                    _ if text(v).is_empty() => {}
                    Some(p) => {
                        if CHECK_FILES && !Path::new(&p).exists() {
                            c.problems.push(tr!("editor: программа не найдена: {p}", "editor: program not found: {p}"));
                        }
                        c.editor = p;
                    }
                    None => c.problems.push(crate::lang::t("editor: нужен полный путь к программе редактора", "editor: the full path to the editor program is required").into()),
                },
                "keys" => match v {
                    Value::Object(m) => {
                        for (name, pv) in m {
                            match local_path(&text(pv)) {
                                _ if !safe_name(name) => c.problems.push(tr!("keys: недопустимое имя ключа «{}»", "keys: invalid key name \"{}\"", clean(name, 20))),
                                None if !CHECK_FILES && text(pv).is_empty() => keys.push((name.clone(), String::new())),
                                None => c.problems.push(tr!("keys.{name}: недопустимый путь к файлу ключа", "keys.{name}: invalid path to the key file")),
                                Some(p) => {
                                    if CHECK_FILES && !Path::new(&p).is_file() {
                                        c.problems.push(tr!("keys.{name}: файл ключа не найден: {p}", "keys.{name}: key file not found: {p}"));
                                    }
                                    keys.push((name.clone(), p));
                                }
                            }
                        }
                    }
                    _ => c.problems.push(crate::lang::t("keys: ожидались фигурные скобки с ключами", "keys: curly braces with the keys were expected").into()),
                },
                "machines" | "clusters" => {}
                "local" => show_local = v.as_bool().unwrap_or(true),
                "updates" => match v {
                    Value::Bool(b) => c.updates = *b,
                    Value::String(s) if s == "nightly" => c.nightly = true,
                    _ => c.problems.push(crate::lang::t("updates: допустимо true, false или \"nightly\"", "updates: use true, false or \"nightly\"").into()),
                },
                "language" => {
                    if !matches!(text(v).as_str(), "auto" | "ru" | "en" | "") {
                        c.problems.push(tr!("language: допустимо auto, ru или en", "language: use auto, ru or en"));
                    }
                }
                other => c.problems.push(tr!("неизвестный ключ «{}»", "unknown key \"{}\"", clean(other, 20))),
            }
        }

        match root.get("machines") {
            Some(Value::Object(ms)) => {
                for (id, v) in ms {
                    let pre = format!("[{}] ", clean(id, 20));
                    let Value::Object(d) = v else {
                        c.problems.push(tr!("{pre}ожидались фигурные скобки с настройками машины", "{pre}curly braces with the machine settings were expected"));
                        continue;
                    };
                    if !safe_name(id) {
                        c.problems.push(tr!("{pre}недопустимое имя машины", "{pre}invalid machine name"));
                        continue;
                    }
                    if c.machines.iter().any(|m| m.id.eq_ignore_ascii_case(id)) {
                        c.problems.push(tr!("{pre}машина повторяется", "{pre}duplicate machine"));
                        continue;
                    }
                    let m = parse_machine(id, d, &keys, &pre, &mut c.problems);
                    if m.host.is_empty() || m.user.is_empty() {
                        c.problems.push(tr!("{pre}не заданы host или user - машина пропущена", "{pre}host or user is not set - machine skipped"));
                        continue;
                    }
                    c.machines.push(m);
                }
            }
            Some(_) => c.problems.push(crate::lang::t("machines: ожидались фигурные скобки с машинами", "machines: curly braces with the machines were expected").into()),
            None => {}
        }

        // Этот компьютер есть в меню всегда, даже если в настройках о нём ни слова: контейнеры покажутся,
        // если на нём есть docker. Своя запись с "local": true заменяет встроенную, "local": false в корне
        // настроек её убирает.
        if show_local && !c.machines.iter().any(|m| m.local) {
            let id = if c.machines.iter().any(|m| m.id.eq_ignore_ascii_case("local")) { "this-computer" } else { "local" };
            let mut me = parse_machine(id, &Map::new(), &keys, "", &mut c.problems);
            me.label = crate::lang::t("Этот компьютер", "This computer").into();
            me.local = true;
            me.docker = true;
            me.docker_auto = true;
            me.host = "localhost".into();
            me.user = "local".into();
            c.machines.insert(0, me);
        }
        // "local": false в корне выключает этот компьютер совсем, в том числе его запись в machines
        if !show_local {
            c.machines.retain(|m| !m.local);
        }

        match root.get("clusters") {
            Some(Value::Object(cs)) => {
                for (id, v) in cs {
                    let pre = format!("[{}] ", clean(id, 20));
                    let Value::Object(d) = v else {
                        c.problems.push(tr!("{pre}ожидались фигурные скобки с настройками кластера", "{pre}curly braces with the cluster settings were expected"));
                        continue;
                    };
                    if !safe_name(id) {
                        c.problems.push(tr!("{pre}недопустимое имя кластера", "{pre}invalid cluster name"));
                        continue;
                    }
                    if c.clusters.iter().any(|k| k.id.eq_ignore_ascii_case(id)) {
                        c.problems.push(tr!("{pre}кластер повторяется", "{pre}duplicate cluster"));
                        continue;
                    }
                    if let Some(k) = parse_cluster(id, d, &c.machines, &pre, &mut c.problems) {
                        c.clusters.push(k);
                    }
                }
            }
            Some(_) => c.problems.push(crate::lang::t("clusters: ожидались фигурные скобки с кластерами", "clusters: curly braces with the clusters were expected").into()),
            None => {}
        }

        // вход «через»: такая машина должна быть, и сама она должна быть доступна напрямую
        let direct: Vec<(String, bool)> = c.machines.iter().map(|m| (m.id.clone(), m.jump.is_empty() && !m.local)).collect();
        for m in &mut c.machines {
            if m.jump.is_empty() {
                continue;
            }
            match direct.iter().find(|(id, _)| id.eq_ignore_ascii_case(&m.jump)) {
                Some((id, true)) if *id != m.id => m.jump = id.clone(),
                _ => {
                    c.problems.push(tr!(
                        "[{}] jump={}: такой машины нет, либо она сама входит через другую - вход будет напрямую",
                        "[{}] jump={}: there is no such machine, or it logs in through another one itself - the login will be direct",
                        m.id,
                        m.jump
                    ));
                    m.jump.clear();
                }
            }
        }
        c
    }
}

fn parse_cluster(id: &str, d: &Map<String, Value>, machines: &[Machine], pre: &str, problems: &mut Vec<String>) -> Option<Cluster> {
    let mut k = Cluster { id: id.into(), label: id.into(), ..Default::default() };
    for (key, v) in d {
        let t = text(v);
        match key.as_str() {
            "label" => {
                let l = clean(&t, 60);
                if !l.is_empty() {
                    k.label = l;
                }
            }
            "kubeconfig" => match local_path(&t).filter(|p| Path::new(p).is_absolute() && !p.starts_with("\\\\") && !p.starts_with("//")) {
                // только файл этого компьютера: сетевая папка выдала бы учётные данные Windows чужому
                // серверу, а чужой kubeconfig мог бы запускать свои программы при каждом опросе
                Some(p) => {
                    if CHECK_FILES && !Path::new(&p).is_file() {
                        problems.push(tr!("{pre}файл kubeconfig не найден: {p}", "{pre}kubeconfig file not found: {p}"));
                    }
                    k.kubeconfig = p;
                }
                None => problems.push(tr!("{pre}kubeconfig: нужен полный путь к файлу на этом компьютере (не сетевая папка)", "{pre}kubeconfig: the full path to a file on this computer is required (not a network share)")),
            },
            "context" => {
                if t.is_empty() {
                } else if crate::kube::context_ok(&t) {
                    k.context = t;
                } else {
                    problems.push(tr!("{pre}context: недопустимое имя контекста", "{pre}context: invalid context name"));
                }
            }
            "via" => {
                if t.is_empty() {
                } else {
                    match machines.iter().find(|m| m.id.eq_ignore_ascii_case(&t)) {
                        Some(m) if !m.local => k.via = m.id.clone(),
                        _ => problems.push(tr!("{pre}via={}: такой удалённой машины нет - вход будет напрямую", "{pre}via={}: there is no such remote machine - the connection will be direct", clean(&t, 30))),
                    }
                }
            }
            "mcp" => match access(&t) {
                Some(a) => k.mcp = a,
                None => problems.push(tr!("{pre}mcp: допустимо read или act", "{pre}mcp: use read or act")),
            },
            "namespaces" => match v {
                Value::Object(map) => {
                    let mut list = Vec::new();
                    for (ns, pv) in map {
                        if !crate::kube::label_ok(ns) {
                            problems.push(tr!("{pre}недопустимое пространство имён «{}»", "{pre}invalid namespace \"{}\"", clean(ns, 40)));
                            continue;
                        }
                        let raw: Vec<String> = match pv {
                            Value::Array(a) => a.iter().map(text).collect(),
                            Value::String(x) => x.split([',', ' ']).map(|p| p.trim().to_string()).collect(),
                            _ => Vec::new(),
                        };
                        let mut pats = Vec::new();
                        for p in raw.into_iter().filter(|p| !p.is_empty()) {
                            if crate::kube::pattern_ok(&p) {
                                if !pats.contains(&p) {
                                    pats.push(p);
                                }
                            } else {
                                problems.push(tr!("{pre}{ns}: недопустимый фильтр подов «{}» (строчные латинские буквы, цифры, точка, дефис и *)", "{pre}{ns}: invalid pod filter \"{}\" (lowercase Latin letters, digits, dot, hyphen and *)", clean(&p, 40)));
                            }
                        }
                        list.push((ns.clone(), pats));
                    }
                    k.only = Some(list);
                }
                _ => {
                    // фильтр задуман, но непонятен: лучше не показать ничего, чем показать всё
                    k.only = Some(Vec::new());
                    problems.push(tr!("{pre}namespaces: ожидались фигурные скобки с пространствами имён", "{pre}namespaces: curly braces with the namespaces were expected"));
                }
            },
            other => problems.push(tr!("{pre}неизвестный ключ «{}»", "{pre}unknown key \"{}\"", clean(other, 20))),
        }
    }
    if k.kubeconfig.is_empty() && CHECK_FILES {
        problems.push(tr!("{pre}не задан файл kubeconfig - кластер пропущен", "{pre}the kubeconfig file is not set - cluster skipped"));
        return None;
    }
    Some(k)
}

fn parse_machine(id: &str, d: &Map<String, Value>, keys: &[(String, String)], pre: &str, problems: &mut Vec<String>) -> Machine {
    let mut m = Machine {
        id: id.into(),
        label: id.into(),
        host: String::new(),
        port: 22,
        user: String::new(),
        identity: String::new(),
        jump: String::new(),
        docker: false,
        local: false,
        docker_auto: false,
        services: Vec::new(),
        commands: Vec::new(),
        tunnels: Vec::new(),
        mcp: Access::None,
    };
    for (k, v) in d {
        let s = text(v);
        match k.as_str() {
            "label" => {
                if !clean(&s, 40).is_empty() {
                    m.label = clean(&s, 40);
                }
            }
            "host" if safe_host(&s) => m.host = s,
            "host" => problems.push(tr!("{pre}недопустимый host", "{pre}invalid host")),
            "port" => match port_of(v) {
                Some(p) => m.port = p,
                None => problems.push(tr!("{pre}недопустимый port", "{pre}invalid port")),
            },
            "user" if safe_user(&s) => m.user = s,
            "user" => problems.push(tr!("{pre}недопустимый user", "{pre}invalid user")),
            "jump" if s.is_empty() || safe_name(&s) => m.jump = s,
            "jump" => problems.push(tr!("{pre}недопустимый jump", "{pre}invalid jump")),
            "docker" => m.docker = v.as_bool().unwrap_or(false),
            "local" => m.local = v.as_bool().unwrap_or(false),
            "mcp" => match access(&s) {
                Some(a) => m.mcp = a,
                None => problems.push(tr!("{pre}mcp: допустимо read или act", "{pre}mcp: use read or act")),
            },
            "vmctl" => problems.push(tr!("{pre}vmctl больше не используется - эту строку можно удалить", "{pre}vmctl is no longer used - this line can be removed")),
            "identity" if s.is_empty() => {}
            "identity" => {
                if let Some((_, p)) = keys.iter().find(|(name, _)| *name == s) {
                    m.identity = p.clone();
                } else if !s.contains(['/', '\\', ':', '~']) {
                    problems.push(tr!("{pre}identity: в разделе keys нет ключа «{}»", "{pre}identity: there is no key \"{}\" in the keys section", clean(&s, 30)));
                } else {
                    match local_path(&s) {
                        Some(p) => {
                            if CHECK_FILES && !Path::new(&p).is_file() {
                                problems.push(tr!("{pre}identity: файл ключа не найден: {p}", "{pre}identity: key file not found: {p}"));
                            }
                            m.identity = p;
                        }
                        None => problems.push(tr!("{pre}недопустимый путь identity", "{pre}invalid identity path")),
                    }
                }
            }
            "services" => match v {
                Value::Object(map) => {
                    for (sid, sv) in map {
                        if let Some(svc) = parse_service(sid, sv, pre, problems) {
                            if m.services.iter().any(|x| x.id == svc.id) {
                                problems.push(tr!("{pre}служба {sid}: такая служба у машины уже есть", "{pre}service {sid}: the machine already has such a service"));
                            } else {
                                m.services.push(svc);
                            }
                        }
                    }
                }
                _ => problems.push(tr!("{pre}services: ожидались фигурные скобки", "{pre}services: curly braces were expected")),
            },
            "commands" => match v {
                Value::Object(map) => {
                    for (cid, cv) in map {
                        let name = tr!("{pre}команда {}: ", "{pre}command {}: ", clean(cid, 20));
                        // короткая запись - просто строка с командой
                        let mut icon = ">_".to_string();
                        let (label, run) = match cv {
                            Value::String(run) => (String::new(), run.trim().to_string()),
                            Value::Object(o) => {
                                if let Some(k) = o.keys().find(|k| !["label", "run", "icon"].contains(&k.as_str())) {
                                    problems.push(tr!("{name}неизвестный ключ «{}»", "{name}unknown key \"{}\"", clean(k, 20)));
                                    continue;
                                }
                                if let Some(want) = o.get("icon").map(text).filter(|x| !x.is_empty()) {
                                    match ICONS.iter().find(|(n, _)| *n == want) {
                                        Some((_, sign)) => icon = sign.to_string(),
                                        None => {
                                            let names: Vec<&str> = ICONS.iter().map(|(n, _)| *n).collect();
                                            problems.push(tr!("{name}нет значка «{}»; есть: {}", "{name}no icon \"{}\"; available: {}", clean(&want, 20), names.join(", ")));
                                        }
                                    }
                                }
                                (o.get("label").map(text).unwrap_or_default(), o.get("run").map(text).unwrap_or_default().trim().to_string())
                            }
                            _ => (String::new(), String::new()),
                        };
                        // «{SUDO}» из описаний служб здесь означает обычный sudo: пароль спросит терминал
                        let run = run.replace("{SUDO}", "sudo");
                        if !safe_name(cid) {
                            problems.push(tr!("{name}недопустимое имя", "{name}invalid name"));
                        } else if run.is_empty() {
                            problems.push(tr!("{name}не задана команда (run)", "{name}the command (run) is not set"));
                        } else if !command_ok(&run) || run.ends_with('\\') || run.contains('{') {
                            problems.push(tr!(
                                "{name}в команде нельзя кавычки, знак %, фигурные скобки и обратную черту в конце",
                                "{name}the command must not contain quotes, the % sign, curly braces or a trailing backslash"
                            ));
                        } else {
                            let label = if label.is_empty() { run.clone() } else { clean(&label, 60) };
                            m.commands.push(Cmd { id: cid.clone(), label, run, icon });
                        }
                    }
                }
                _ => problems.push(tr!("{pre}commands: ожидались фигурные скобки", "{pre}commands: curly braces were expected")),
            },
            "tunnels" => match v {
                Value::Object(map) => {
                    for (tid, tv) in map {
                        if let Some(t) = parse_tunnel(tid, tv, pre, problems) {
                            m.tunnels.push(t);
                        }
                    }
                }
                _ => problems.push(tr!("{pre}tunnels: ожидались фигурные скобки", "{pre}tunnels: curly braces were expected")),
            },
            other => problems.push(tr!("{pre}неизвестный ключ «{}»", "{pre}unknown key \"{}\"", clean(other, 20))),
        }
    }
    for t in &m.tunnels {
        for r in &t.requires {
            if !m.services.iter().any(|s| s.id == *r) {
                problems.push(tr!("{pre}туннель {} требует службу «{r}», которой нет у машины", "{pre}tunnel {} requires the service \"{r}\", which the machine does not have", t.id));
            }
        }
    }
    if m.local {
        // этот компьютер: ssh не участвует, поэтому адрес, вход «через» и туннели не имеют смысла
        if !m.tunnels.is_empty() {
            problems.push(tr!("{pre}туннели этому компьютеру не нужны - пропущены", "{pre}this computer does not need tunnels - skipped"));
            m.tunnels.clear();
        }
        if cfg!(windows) && !m.services.is_empty() {
            problems.push(tr!("{pre}службы на этом компьютере поддерживаются только в Linux - пропущены", "{pre}services on this computer are supported only on Linux - skipped"));
            m.services.clear();
        }
        m.jump.clear();
        m.host = "localhost".into();
        // запись этого компьютера без "docker" ведёт себя как встроенная: контейнеры видны, если docker установлен
        if !d.contains_key("docker") {
            m.docker = true;
            m.docker_auto = true;
        }
        if m.user.is_empty() {
            m.user = "local".into();
        }
    }
    m
}

fn parse_service(id: &str, v: &Value, pre: &str, problems: &mut Vec<String>) -> Option<Service> {
    let name = tr!("{pre}служба {}: ", "{pre}service {}: ", clean(id, 20));
    let mut fail = |why: &str| {
        problems.push(format!("{name}{why}"));
        None
    };
    if !safe_name(id) {
        return fail(crate::lang::t("недопустимое имя", "invalid name"));
    }
    let mut s = Service { id: id.into(), label: id.into(), unit: String::new(), iface: String::new(), on: String::new(), off: String::new(), idle: false };
    let mut kind = String::new();
    let mut knobs = false;
    match v {
        Value::Object(d) => {
            for (k, val) in d {
                let t = text(val);
                match k.as_str() {
                    "label" => {
                        if !clean(&t, 40).is_empty() {
                            s.label = clean(&t, 40);
                        }
                    }
                    "type" => kind = t,
                    "systemctl" if safe_unit(&t) => {
                        knobs = true;
                        s.unit = t;
                    }
                    "systemctl" => return fail(crate::lang::t("systemctl: недопустимое имя службы", "systemctl: invalid service name")),
                    "iface" if safe_iface(&t) => {
                        knobs = true;
                        s.iface = t;
                    }
                    "iface" => return fail(crate::lang::t("iface: недопустимое имя интерфейса", "iface: invalid interface name")),
                    "toggle" => {
                        knobs = true;
                        let Value::Object(tg) = val else { return fail(crate::lang::t("toggle: ожидались фигурные скобки с on и off", "toggle: curly braces with on and off were expected")) };
                        for (tk, tv) in tg {
                            let cmd = text(tv);
                            if tk != "on" && tk != "off" {
                                return fail(crate::lang::t("toggle: допустимы только on и off", "toggle: only on and off are allowed"));
                            }
                            if !command_ok(&cmd) {
                                return fail(crate::lang::t(
                                    "toggle: в команде нельзя кавычки, % и обратный апостроф (сложное положите в файл на машине)",
                                    "toggle: the command must not contain quotes, % or a backtick (put anything complex in a file on the machine)",
                                ));
                            }
                            // sudo пишется как в терминале; программа сама решит, спрашивать ли пароль
                            let cmd = replace_sudo(&cmd);
                            if tk == "on" {
                                s.on = cmd
                            } else {
                                s.off = cmd
                            }
                        }
                    }
                    _ => return fail(crate::lang::t("неизвестный ключ", "unknown key")),
                }
            }
        }
        other => kind = text(other), // короткая запись: "docker": "unit:docker"
    }
    if !kind.is_empty() {
        if knobs {
            return fail(crate::lang::t("укажите либо type, либо systemctl / iface / toggle", "specify either type, or systemctl / iface / toggle"));
        }
        let Some((unit, iface, on, off, idle)) = preset(&kind) else {
            return fail(crate::lang::t("type может быть только unit:ИМЯ или unit:ИМЯ:ИНТЕРФЕЙС - службу VPN опишите полями systemctl, iface и toggle", "type can only be unit:NAME or unit:NAME:IFACE - describe a VPN service with the systemctl, iface and toggle keys"));
        };
        s.unit = unit;
        s.iface = iface;
        s.on = on;
        s.off = off;
        s.idle = idle;
    } else {
        if s.unit.is_empty() && s.iface.is_empty() {
            return fail(crate::lang::t("нужен systemctl или iface - иначе не узнать, включена ли служба", "systemctl or iface is required - otherwise it is impossible to tell whether the service is on"));
        }
        if s.unit.is_empty() && (s.on.is_empty() || s.off.is_empty()) {
            return fail(crate::lang::t("без systemctl нужны обе команды toggle: on и off", "without systemctl both toggle commands are required: on and off"));
        }
        s.idle = !s.on.is_empty();
    }
    if s.on.is_empty() {
        s.on = format!("{{SUDO}} systemctl start {}", s.unit);
    }
    if s.off.is_empty() {
        s.off = format!("{{SUDO}} systemctl stop {}", s.unit);
    }
    Some(s)
}

/// Слово `sudo` (и `sudo -n`) в команде заменяется меткой «{SUDO}».
fn replace_sudo(cmd: &str) -> String {
    let mut out = Vec::new();
    let mut words = cmd.split(' ').peekable();
    while let Some(w) = words.next() {
        if w == "sudo" {
            out.push("{SUDO}");
            if words.peek() == Some(&"-n") {
                words.next();
            }
        } else {
            out.push(w);
        }
    }
    out.join(" ")
}

fn parse_tunnel(id: &str, v: &Value, pre: &str, problems: &mut Vec<String>) -> Option<Tunnel> {
    let name = tr!("{pre}туннель {}: ", "{pre}tunnel {}: ", clean(id, 20));
    let mut fail = |why: &str| {
        problems.push(format!("{name}{why}"));
        None
    };
    let Value::Object(d) = v else { return fail(crate::lang::t("ожидались фигурные скобки", "curly braces were expected")) };
    if !safe_name(id) {
        return fail(crate::lang::t("недопустимое имя", "invalid name"));
    }
    let mut t = Tunnel {
        id: id.into(),
        label: id.into(),
        socks: false,
        port: 0,
        remote_host: String::new(),
        remote_port: 0,
        url: String::new(),
        profile: String::new(),
        browser: String::new(),
        requires: Vec::new(),
    };
    let (mut kind, mut to, mut path, mut https, mut port_given) = (String::new(), String::new(), String::new(), false, false);
    for (k, val) in d {
        let s = text(val);
        match k.as_str() {
            "label" => {
                if !clean(&s, 40).is_empty() {
                    t.label = clean(&s, 40);
                }
            }
            "type" => kind = s,
            "port" => {
                t.port = port_of(val).unwrap_or(0);
                port_given = true;
            }
            "to" => to = s,
            "url" => t.url = s,
            "path" => path = s,
            "https" => https = val.as_bool().unwrap_or(false),
            "profile" => t.profile = s,
            "browser" if s.is_empty() => {}
            "browser" => match local_path(&s) {
                Some(p) => t.browser = p,
                None => return fail(crate::lang::t("browser: нужен полный путь к программе браузера", "browser: the full path to the browser program is required")),
            },
            "requires" => match val {
                Value::String(list) => t.requires = list.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                Value::Array(a) => t.requires = a.iter().map(text).collect(),
                _ => {}
            },
            _ => return fail(crate::lang::t("неизвестный ключ", "unknown key")),
        }
    }
    if kind.is_empty() {
        kind = if to.is_empty() { "socks".into() } else { "forward".into() };
    }
    t.socks = match kind.as_str() {
        "socks" => true,
        "forward" => false,
        _ => return fail(crate::lang::t("type должен быть forward или socks", "type must be forward or socks")),
    };
    // у прокси порт можно не задавать (0 - свободный порт выбирается сам)
    if t.port < 1024 && !(t.socks && t.port == 0 && !port_given) {
        return fail(crate::lang::t("port (локальный) должен быть от 1024 до 65535", "port (local) must be from 1024 to 65535"));
    }
    if t.requires.iter().any(|r| !safe_name(r)) {
        return fail(crate::lang::t("недопустимое имя в requires", "invalid name in requires"));
    }
    if t.socks {
        if !path.is_empty() || https {
            return fail(crate::lang::t(
                "path и https - только для проброса порта; для socks пишите url целиком",
                "path and https are only for port forwarding; for socks write the whole url",
            ));
        }
        if !safe_url(&t.url) {
            return fail(crate::lang::t("ссылка должна быть обычным адресом http(s) без пробелов и кавычек", "the link must be a plain http(s) address without spaces or quotes"));
        }
        if !t.profile.is_empty() && !safe_name(&t.profile) {
            return fail(crate::lang::t("недопустимое имя профиля", "invalid profile name"));
        }
    } else {
        match to.rsplit_once(':') {
            Some((h, p)) if safe_host(h) && p.parse::<u16>().map(|x| x > 0).unwrap_or(false) => {
                t.remote_host = h.into();
                t.remote_port = p.parse().unwrap();
            }
            _ => return fail(crate::lang::t("to: нужен адрес:порт за машиной", "to: an address:port behind the machine is required")),
        }
        if !t.url.is_empty() && !path.is_empty() {
            return fail(crate::lang::t("укажите либо path, либо url", "specify either path or url"));
        }
        if t.url.is_empty() {
            // ссылку на свой конец туннеля программа собирает сама
            if path.is_empty() {
                path = "/".into();
            }
            if !safe_path_part(&path) {
                return fail(crate::lang::t("path: должен начинаться с / и не содержать пробелов и кавычек", "path: must start with / and contain no spaces or quotes"));
            }
            t.url = format!("{}://localhost:{}{}", if https { "https" } else { "http" }, t.port, path);
        }
        // страница обязана вести на локальный конец этого же туннеля
        let local = ["http://localhost:", "https://localhost:", "http://127.0.0.1:", "https://127.0.0.1:"]
            .iter()
            .any(|p| t.url.strip_prefix(p).map(|r| r.starts_with(&format!("{}/", t.port))).unwrap_or(false));
        if !safe_url(&t.url) || !local {
            return fail(&tr!("ссылка должна вести на http://localhost:{}/...", "the link must point to http://localhost:{}/...", t.port));
        }
    }
    Some(t)
}

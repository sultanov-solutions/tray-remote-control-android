//! Опрос машины: одна команда читает систему, сеть, состояние служб и список контейнеров.
//! На машине для этого ничего ставить не нужно - хватает обычной оболочки `sh`.
//! «Этого компьютера» на телефоне нет: машины с `local` из файла настроек приложение пропускает.

use crate::config::{safe_container, Machine};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SvcState {
    On,
    Starting,
    Off,
}

pub struct Svc {
    pub state: SvcState,
    /// Адрес на интерфейсе службы, если он есть.
    pub ip: String,
}

pub struct Container {
    pub name: String,
    pub image: String,
    /// running, exited, created, paused, restarting, dead.
    pub state: String,
    /// Как пишет docker: «Up 5 hours», «Exited (0) 5 weeks ago».
    pub status: String,
    /// Папки контейнера, которые лежат на этом компьютере и открываются файловым менеджером:
    /// (путь здесь, путь внутри контейнера). Только для контейнеров этого компьютера.
    pub dirs: Vec<(String, String)>,
}

impl Container {
    pub fn running(&self) -> bool {
        self.state == "running"
    }
}

#[derive(Default)]
pub struct Status {
    pub name: String,
    pub os: String,
    pub cpus: u32,
    pub load1: f64,
    pub cpu_pct: Option<u32>,
    pub mem_gb: f64,
    pub mem_free_gb: f64,
    pub disk_gb: f64,
    pub disk_free_gb: f64,
    pub root_used_pct: Option<u32>,
    /// Как назвать диск в меню: «/» или буква системного диска Windows.
    pub disk_label: String,
    /// Средняя нагрузка есть не везде (в Windows такого числа нет).
    pub has_load: bool,
    pub uptime_s: Option<u64>,
    /// Через какой интерфейс машины пришло это соединение: выключать его службу - самоблокировка.
    pub via_iface: String,
    /// Состояние служб по их имени из настроек.
    pub services: HashMap<String, Svc>,
    /// `None` - контейнеры не спрашивали; иначе список (возможно пустой) и текст ошибки docker.
    pub containers: Option<Vec<Container>>,
    pub docker_error: String,
    /// docker на машине вообще нет (а не «есть, но не работает»).
    pub docker_missing: bool,
    // счётчики /proc/stat: загрузка процессора - разница между двумя опросами
    cpu_total: u64,
    cpu_idle: u64,
}

/// Службы systemd машины в том порядке, в каком их состояние спрашивает сценарий.
fn units(m: &Machine) -> Vec<&str> {
    let mut v: Vec<&str> = Vec::new();
    for s in &m.services {
        if !s.unit.is_empty() && !v.contains(&s.unit.as_str()) {
            v.push(&s.unit);
        }
    }
    v
}

/// Часть сценария: адреса IPv4 и список интерфейсов (разбирают `parse` и `ifaces`).
const NET: &str = "echo @@addr; ip -o -4 addr show 2>/dev/null || /usr/sbin/ip -o -4 addr show; echo @@links; ls /sys/class/net";

/// Сценарий «какие на машине интерфейсы и службы» для окна настроек: постоянный текст, без прав root.
#[allow(dead_code)] // нужны только окну настроек
pub fn lists_script() -> String {
    format!("{NET}; echo @@uloaded; systemctl list-units --type=service --all --no-legend --no-pager 2>/dev/null; echo @@ufiles; systemctl list-unit-files --type=service --no-legend --no-pager 2>/dev/null; echo @@end")
}

/// Службы systemd из ответа `lists_script`: (имя без `.service`, состояние). Сначала загруженные, потом
/// остальные из файлов; недопустимые имена пропускаются, не больше 500.
#[allow(dead_code)]
pub fn service_units(output: &str) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = Vec::new();
    let mut sec = "";
    for l in output.lines().map(|l| l.trim_end_matches('\r')) {
        if let Some(n) = l.strip_prefix("@@") {
            sec = n;
            continue;
        }
        let mut f = l.split_whitespace().filter(|w| *w != "●" && *w != "*");
        let (Some(name), Some(a), b, c) = (f.next().and_then(|n| n.strip_suffix(".service")), f.next(), f.next(), f.next()) else { continue };
        // загруженные: «имя loaded active running ...»; файлы: «имя enabled ...»
        let state = if sec == "uloaded" { b.map(|b| c.map_or(b.to_string(), |c| format!("{b}, {c}"))).unwrap_or_default() } else if sec == "ufiles" { a.to_string() } else { continue };
        if crate::config::safe_unit(name) && list.len() < 500 && !list.iter().any(|(n, _)| n == name) {
            list.push((name.to_string(), clean(&state, 30)));
        }
    }
    list
}

/// Интерфейсы из ответа `lists_script`: (имя, IPv4 или пусто), с адресом - первыми. `lo`, концы
/// контейнеров `veth*` (на машине с Docker их десятки, за ними терялся бы VPN) и недопустимые имена
/// пропускаются.
#[allow(dead_code)]
pub fn ifaces(output: &str) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = Vec::new();
    let mut ips: HashMap<&str, &str> = HashMap::new();
    let mut sec = "";
    for l in output.lines().map(|l| l.trim_end_matches('\r')) {
        if let Some(n) = l.strip_prefix("@@") {
            sec = n;
        } else if sec == "addr" {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() >= 4 && f[2] == "inet" {
                ips.entry(f[1]).or_insert(f[3].split('/').next().unwrap_or(""));
            }
        } else if sec == "links" && l != "lo" && !l.starts_with("veth") && crate::config::safe_iface(l) && list.len() < 64 {
            list.push((l.to_string(), String::new()));
        }
    }
    for (n, ip) in list.iter_mut() {
        if let Some(a) = ips.get(n.as_str()) {
            *ip = clean(a, 40);
        }
    }
    list.sort_by_key(|(_, ip)| ip.is_empty());
    list
}

/// Сценарий опроса. Постоянный текст; из настроек в него попадают только имена служб systemd,
/// а они проверены при загрузке.
pub fn script(m: &Machine) -> String {
    let mut s = String::from(
        "echo @@host; hostname; echo @@cpu; nproc; head -1 /proc/stat; cat /proc/loadavg /proc/uptime; \
         echo @@mem; head -3 /proc/meminfo; echo @@disk; df -P -k /; echo @@os; cat /etc/os-release; echo @@conn $SSH_CONNECTION; \
         ",
    );
    s += NET;
    let u = units(m);
    if !u.is_empty() {
        s += &format!("; echo @@units; systemctl is-active {}", u.join(" "));
    }
    if m.docker {
        s += "; echo @@docker; docker ps -a --format={{json\\ .}} 2>&1; echo @@rc $?";
        if !m.local {
            // какие папки машины подключены к контейнерам и какие из них действительно папки
            s += "; echo @@mounts; docker inspect --format={{.Name}}{{range\\ .Mounts}}{{println}}{{.Type}}::{{.Source}}::{{.Destination}}{{end}} $(docker ps -aq) 2>/dev/null; \
                  echo @@dirs; for p in $(docker inspect --format={{range\\ .Mounts}}{{.Source}}{{println}}{{end}} $(docker ps -aq) 2>/dev/null); do [ -d $p ] && echo $p; done";
        }
    }
    s + "; echo @@end"
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

fn num(s: Option<&str>) -> f64 {
    s.and_then(|x| x.trim().parse::<f64>().ok()).unwrap_or(0.0)
}

fn gb(kb: f64) -> f64 {
    (kb / 1_048_576.0 * 10.0).round() / 10.0
}

/// Ответ docker означает, что самой программы нет.
pub fn docker_absent(err: &str) -> bool {
    let e = err.to_lowercase();
    !e.contains("permission denied") && !e.contains("cannot connect") && !e.contains("daemon running") && (e.contains("not found") || e.contains("no such file"))
}

pub fn docker_problem(err: &str) -> String {
    let e = err.to_lowercase();
    if e.contains("permission denied") {
        crate::lang::t("нет доступа к docker: добавьте пользователя на машине в группу docker", "no access to docker: add the user on the machine to the docker group").into()
    } else if e.contains("cannot connect") || e.contains("daemon running") {
        crate::lang::t("служба docker не запущена", "the docker service is not running").into()
    } else if e.contains("not found") || e.contains("no such file") {
        crate::lang::t("docker на машине не найден", "docker is not found on the machine").into()
    } else {
        format!("docker: {}", crate::ssh_text::first_line(err))
    }
}

/// Список контейнеров из вывода `docker ps --format '{{json .}}'`: по объекту JSON на строку.
pub fn containers(lines: &[&str]) -> Vec<Container> {
    let mut v: Vec<Container> = Vec::new();
    for line in lines {
        let Ok(serde_json::Value::Object(o)) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
        let get = |k: &str, max: usize| clean(o.get(k).and_then(|x| x.as_str()).unwrap_or(""), max);
        let mut c = Container { name: get("Names", 128), image: get("Image", 120), state: get("State", 20), status: get("Status", 60), dirs: Vec::new() };
        if c.state.is_empty() {
            // старые версии docker состояние отдельно не сообщают
            let t = c.status.to_lowercase();
            c.state = if t.contains("(paused)") {
                "paused"
            } else if t.starts_with("up") {
                "running"
            } else if t.starts_with("exited") {
                "exited"
            } else if t.starts_with("created") {
                "created"
            } else if t.starts_with("restarting") {
                "restarting"
            } else {
                ""
            }
            .into();
        }
        if safe_container(&c.name) && v.len() < 200 {
            v.push(c);
        }
    }
    v.sort_by_key(|a| (!a.running(), a.name.to_lowercase()));
    v
}

/// Строки ответа `docker inspect`: (номер контейнера в списке, вид, путь на машине, путь внутри).
fn mount_lines(list: &[Container], lines: &[&str]) -> Vec<(usize, String, String, String)> {
    let mut found = Vec::new();
    let mut current: Option<usize> = None;
    for line in lines {
        let parts: Vec<&str> = line.split("::").collect();
        if parts.len() == 1 {
            let name = line.trim().trim_start_matches('/');
            current = list.iter().position(|c| c.name == name);
        } else if let (Some(i), [kind, source, inside]) = (current, parts.as_slice()) {
            found.push((i, kind.to_string(), source.to_string(), inside.to_string()));
        }
    }
    found
}

/// Путь на удалённой машине, который можно показать в окне-проводнике.
pub fn remote_path_ok(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 4000 && !p.chars().any(|c| c.is_control())
}

/// Папки контейнеров удалённой машины. Берутся только подключённые папки самой машины: тома Docker
/// обычному пользователю не видны. Если подключён отдельный файл, берётся папка, где он лежит.
fn apply_remote_mounts(list: &mut [Container], mounts: &[&str], dirs: &[&str]) {
    for (i, kind, source, inside) in mount_lines(list, mounts) {
        if kind != "bind" {
            continue;
        }
        let mut path = source.trim_end_matches('/').to_string();
        if !dirs.iter().any(|d| d.trim_end_matches('/') == path) {
            path = path.rsplit_once('/').map(|(dir, _)| dir.to_string()).unwrap_or_default();
        }
        if path.is_empty() || !remote_path_ok(&path) {
            continue;
        }
        let known = &mut list[i].dirs;
        if known.len() < 12 && !known.iter().any(|(h, _)| *h == path) {
            known.push((path, clean(&inside, 120)));
        }
    }
}

/// Разбирает ответ машины. `None` - это не ответ на опрос (нет метки конца).
pub fn parse(output: &str, m: &Machine, prev: Option<&Status>) -> Option<Status> {
    if !output.contains("@@end") {
        return None;
    }
    let mut sec: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut cur = "";
    for raw in output.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("@@") {
            let (name, arg) = rest.split_once(' ').unwrap_or((rest, ""));
            cur = name;
            let v = sec.entry(cur).or_default();
            if !arg.is_empty() {
                v.push(arg); // «@@conn …», «@@rc 0»
            }
        } else if !cur.is_empty() {
            sec.get_mut(cur).unwrap().push(line);
        }
    }
    let empty: Vec<&str> = Vec::new();
    let get = |k: &str| sec.get(k).unwrap_or(&empty);
    let mut st = Status { name: clean(get("host").first().copied().unwrap_or(""), 64), disk_label: "/".into(), has_load: true, ..Default::default() };

    let cpu = get("cpu"); // ядра, строка /proc/stat, loadavg, uptime
    st.cpus = num(cpu.first().copied()).min(4096.0) as u32;
    for l in cpu {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() >= 9 && f[0] == "cpu" {
            st.cpu_total = f[1..9].iter().map(|x| x.parse::<u64>().unwrap_or(0)).sum();
            st.cpu_idle = f[4].parse::<u64>().unwrap_or(0) + f[5].parse::<u64>().unwrap_or(0);
        }
    }
    st.load1 = num(cpu.get(2).and_then(|l| l.split_whitespace().next()));
    let up = num(cpu.get(3).and_then(|l| l.split_whitespace().next()));
    if up > 0.0 && up < 1e12 {
        st.uptime_s = Some(up as u64);
    }
    if let Some(p) = prev {
        if p.cpu_total > 0 && st.cpu_total > p.cpu_total {
            let busy = 1.0 - (st.cpu_idle.saturating_sub(p.cpu_idle)) as f64 / (st.cpu_total - p.cpu_total) as f64;
            st.cpu_pct = Some((busy.clamp(0.0, 1.0) * 100.0).round() as u32);
        }
    }

    for l in get("mem") {
        let mut f = l.split_whitespace();
        match (f.next(), f.next()) {
            (Some("MemTotal:"), v) => st.mem_gb = gb(num(v)),
            (Some("MemAvailable:"), v) => st.mem_free_gb = gb(num(v)),
            _ => {}
        }
    }
    if let Some(l) = get("disk").iter().rev().find(|l| l.trim_end().ends_with('/')) {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() >= 6 {
            st.disk_gb = gb(num(Some(f[1])));
            st.disk_free_gb = gb(num(Some(f[3])));
            st.root_used_pct = Some(num(Some(f[4].trim_end_matches('%'))).clamp(0.0, 100.0) as u32);
        }
    }
    for l in get("os") {
        if let Some(v) = l.strip_prefix("PRETTY_NAME=") {
            st.os = clean(v.trim().trim_matches('"'), 80);
        }
    }

    let mut addrs: HashMap<&str, String> = HashMap::new();
    for l in get("addr") {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() >= 4 && f[2] == "inet" {
            addrs.entry(f[1]).or_insert_with(|| clean(f[3].split('/').next().unwrap_or(""), 40));
        }
    }
    let links: Vec<&str> = get("links").iter().map(|l| l.trim()).collect();
    let conn: Vec<&str> = get("conn").first().copied().unwrap_or("").split_whitespace().collect();
    if conn.len() >= 3 {
        if let Some((iface, _)) = addrs.iter().find(|(_, ip)| ip.as_str() == conn[2]) {
            st.via_iface = iface.to_string();
        }
    }

    let unit_names = units(m);
    let unit_states = get("units");
    for s in &m.services {
        let us = if s.unit.is_empty() {
            "active"
        } else {
            unit_names.iter().position(|u| *u == s.unit).and_then(|i| unit_states.get(i)).map(|x| x.trim()).unwrap_or("unknown")
        };
        // systemd говорит «не запущена» - выключена; интерфейса нет - выключена (или ещё поднимается);
        // интерфейс без адреса - подключается; с адресом - работает
        let state = if us == "activating" {
            SvcState::Starting
        } else if us != "active" && us != "reloading" {
            SvcState::Off
        } else if s.iface.is_empty() {
            SvcState::On
        } else if !links.contains(&s.iface.as_str()) {
            if s.idle {
                SvcState::Off
            } else {
                SvcState::Starting
            }
        } else if addrs.contains_key(s.iface.as_str()) {
            SvcState::On
        } else {
            SvcState::Starting
        };
        let ip = addrs.get(s.iface.as_str()).cloned().unwrap_or_default();
        st.services.insert(s.id.clone(), Svc { state, ip });
    }

    if m.docker {
        if get("rc").first().map(|x| x.trim()) == Some("0") {
            let mut list = containers(get("docker"));
            apply_remote_mounts(&mut list, get("mounts"), get("dirs"));
            st.containers = Some(list);
        } else {
            st.containers = Some(Vec::new());
            st.docker_missing = docker_absent(&get("docker").join(" "));
            st.docker_error = docker_problem(&get("docker").join(" "));
        }
    }
    Some(st)
}

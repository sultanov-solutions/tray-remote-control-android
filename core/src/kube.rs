//! Проверки имён Kubernetes из настроек, разбор подов и их состояние (kubectl ядро не запускает: запросы к
//! серверу API делает `kube_api`). Функции ниже строки с именами скопированы из трея, правятся только там.

use crate::config::Cluster;
use crate::ssh_text as ssh;
use serde_json::Value;

/// Имя по DNS-1123 (label): строчные латинские буквы, цифры и дефис, до 63 знаков. Так называются
/// пространства имён и контейнеры.
pub fn label_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !s.starts_with('-') && !s.ends_with('-')
}

/// Имя по DNS-1123 (subdomain): ещё и точки, до 253 знаков. Так называются поды.
pub fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.split('.').all(label_ok)
}

/// Фильтр имён подов: те же знаки и звёздочка - «что угодно».
pub fn pattern_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.*".contains(&b))
}

/// Имя контекста из kubeconfig: оно идёт в командную строку, поэтому без кавычек, пробелов и процентов.
pub fn context_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-:@/+=".contains(c))
}

/// Подходит ли имя под фильтр со звёздочками (весь текст целиком).
pub fn glob(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.as_bytes(), name.as_bytes());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && p[pi] != b'*' && p[pi] == n[ni] {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&b| b == b'*')
}

/// Самое большее подов в ответе: больше в меню всё равно не поместится.
const MAX_PODS: usize = 3000;
/// Самый большой ответ kubectl, который разбирается.
const MAX_ANSWER: usize = 16 << 20;

/// Текст от кластера для меню и окна: без управляющих знаков и знаков, меняющих направление
/// письма (ими можно выдать один текст за другой).
pub fn clean_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')).take(max).collect()
}

/// Понятная причина отказа kubectl.
pub fn explain(err: &str) -> String {
    let e = err.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["kubectl was not found", "kubectl не найден"]) {
        ssh::first_line(err)
    } else if has(&["socks connect", "proxyconnect", "socks5"]) {
        crate::lang::t("kube.could_not_reach_the_cluster").into()
    } else if has(&["unauthorized", "must be logged in", "provide credentials"]) {
        crate::lang::t("kube.the_cluster_did_not_accept").into()
    } else if has(&["forbidden"]) {
        tr!("kube.access_denied_v1", v1 = short(err))
    } else if has(&["context was not found", "does not exist", "no context exists"]) {
        crate::lang::t("kube.there_is_no_such_context").into()
    } else if has(&["error loading config file", "unable to read", "cannot find the file", "no such file"]) {
        crate::lang::t("kube.the_kubeconfig_file_cannot_be").into()
    } else if has(&["x509", "certificate"]) {
        crate::lang::t("kube.the_api_server_certificate_did").into()
    } else if has(&["no such host", "server misbehaving"]) {
        crate::lang::t("kube.the_api_server_address_was").into()
    } else if has(&["connection refused"]) {
        crate::lang::t("kube.the_api_server_refuses_connections").into()
    } else if has(&["i/o timeout", "deadline exceeded", "client.timeout", "tls handshake timeout", "no response within", "нет ответа", "network is unreachable", "no route to host"]) {
        crate::lang::t("kube.the_api_server_is_not").into()
    } else {
        short(err)
    }
}

/// Первая строка ошибки без служебного «error:» и подробностей в скобках сервера.
fn short(err: &str) -> String {
    let line = ssh::first_line(err);
    let line = line.strip_prefix("error: ").or_else(|| line.strip_prefix("Error from server ")).unwrap_or(&line).to_string();
    clean_text(&line, 200)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pod {
    pub ns: String,
    pub name: String,
    /// Состояние, как его пишет kubectl: Running, CrashLoopBackOff, Completed, Init:0/1…
    pub status: String,
    pub ready: (u32, u32),
    pub restarts: u32,
    /// Время создания, секунд от 1970 года; 0 - неизвестно.
    pub created: i64,
    pub node: String,
    pub containers: Vec<String>,
    /// Готовый фильтр для этого пода: имя его рабочей нагрузки со звёздочкой.
    pub family: String,
}

/// Насколько всё хорошо с подом.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Health {
    Good,
    Done,
    Wait,
    Bad,
}

impl Pod {
    pub fn health(&self) -> Health {
        let s = self.status.as_str();
        if s == "Running" && self.ready.0 == self.ready.1 && self.ready.1 > 0 {
            Health::Good
        } else if s == "Completed" || s == "Succeeded" {
            Health::Done
        } else if ["Err", "BackOff", "Failed", "Error", "OOM", "Evicted", "Unknown", "Invalid", "Signal:", "ExitCode:", "DeadlineExceeded", "NodeLost"].iter().any(|w| s.contains(w)) {
            Health::Bad
        } else {
            Health::Wait
        }
    }
}

fn str_at<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    let mut cur = v;
    for p in path {
        cur = &cur[*p];
    }
    cur.as_str().unwrap_or("")
}

/// Время вида 2026-12-10T12:00:00Z в секундах от 1970 года.
pub fn parse_time(s: &str) -> i64 {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return 0;
    }
    let n = |a: usize, z: usize| s.get(a..z).and_then(|x| x.parse::<i64>().ok());
    let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se)) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19)) else { return 0 };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return 0;
    }
    // дни от 1970-01-01 по известной формуле для григорианского календаря
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + h * 3600 + mi * 60 + se
}

/// Состояние пода так, как его показывает `kubectl get pods`.
fn pod_status(p: &Value) -> String {
    let st = &p["status"];
    let mut reason = str_at(st, &["reason"]).to_string();
    if reason.is_empty() {
        reason = str_at(st, &["phase"]).to_string();
    }
    let empty = Vec::new();
    let inits = st["initContainerStatuses"].as_array().unwrap_or(&empty);
    let specs = p["spec"]["initContainers"].as_array().unwrap_or(&empty);
    let mut initializing = false;
    for (i, c) in inits.iter().enumerate() {
        let term = &c["state"]["terminated"];
        if term.is_object() && term["exitCode"].as_i64() == Some(0) {
            continue;
        }
        // «родной» sidecar (init-контейнер с restartPolicy: Always) работает всё время жизни пода
        let name = str_at(c, &["name"]);
        let sidecar = specs.iter().any(|s| str_at(s, &["name"]) == name && str_at(s, &["restartPolicy"]) == "Always");
        if sidecar && c["started"].as_bool() == Some(true) {
            continue;
        }
        initializing = true;
        let waiting = str_at(c, &["state", "waiting", "reason"]);
                reason = if term.is_object() {
            let r = str_at(term, &["reason"]);
            if let Some(sig) = term["signal"].as_i64().filter(|s| *s != 0 && r.is_empty()) {
                format!("Init:Signal:{sig}")
            } else if r.is_empty() {
                format!("Init:ExitCode:{}", term["exitCode"].as_i64().unwrap_or(0))
            } else {
                format!("Init:{r}")
            }
        } else if !waiting.is_empty() && waiting != "PodInitializing" {
            format!("Init:{waiting}")
        } else {
            format!("Init:{}/{}", i, inits.len())
        };
        break;
    }
    if !initializing {
        let mut running = false;
        let list = st["containerStatuses"].as_array().unwrap_or(&empty);
        for c in list.iter().rev() {
            let waiting = str_at(c, &["state", "waiting", "reason"]);
            let term = &c["state"]["terminated"];
            if !waiting.is_empty() {
                reason = waiting.to_string();
            } else if term.is_object() {
                let r = str_at(term, &["reason"]);
                reason = if !r.is_empty() {
                    r.to_string()
                } else if let Some(sig) = term["signal"].as_i64().filter(|s| *s != 0) {
                    format!("Signal:{sig}")
                } else {
                    format!("ExitCode:{}", term["exitCode"].as_i64().unwrap_or(0))
                };
            } else if c["ready"].as_bool() == Some(true) && c["state"]["running"].is_object() {
                running = true;
            }
        }
        if reason == "Completed" && running {
            let ready = st["conditions"].as_array().map(|l| l.iter().any(|c| str_at(c, &["type"]) == "Ready" && str_at(c, &["status"]) == "True")).unwrap_or(true);
            reason = if ready { "Running".into() } else { "NotReady".into() };
        }
    }
    let phase = str_at(st, &["phase"]);
    if p["metadata"]["deletionTimestamp"].is_string() {
        if str_at(st, &["reason"]) == "NodeLost" {
            reason = "Unknown".into();
        } else if phase != "Succeeded" && phase != "Failed" {
            reason = "Terminating".into();
        }
    }
    if reason.is_empty() {
        "Unknown".into()
    } else {
        clean_text(&reason, 60)
    }
}

/// Готовый фильтр «вся рабочая нагрузка»: Deployment → его имя, StatefulSet, DaemonSet, Job → имя
/// владельца; у пода без владельца - его собственное имя.
fn family(p: &Value, name: &str) -> String {
    let owner = &p["metadata"]["ownerReferences"][0];
    let (kind, owner_name) = (str_at(owner, &["kind"]), str_at(owner, &["name"]));
    if owner_name.is_empty() || !name_ok(owner_name) {
        return name.to_string();
    }
    let base = if kind == "ReplicaSet" {
        // ReplicaSet от Deployment называется <deployment>-<pod-template-hash>
        let hash = str_at(p, &["metadata", "labels", "pod-template-hash"]);
        if !hash.is_empty() {
            owner_name.strip_suffix(&format!("-{hash}")).unwrap_or(owner_name)
        } else {
            owner_name
        }
    } else if kind == "Job" {
        // Job от CronJob называется <cronjob>-<номер запуска>
        match owner_name.rsplit_once('-') {
            Some((head, tail)) if tail.len() >= 6 && tail.bytes().all(|b| b.is_ascii_digit()) => head,
            _ => owner_name,
        }
    } else if kind == "Node" {
        // статический под узла называется <имя>-<узел>
        match name.strip_suffix(&format!("-{owner_name}")) {
            Some(head) if !head.is_empty() => head,
            _ => return name.to_string(),
        }
    } else {
        owner_name
    };
    format!("{base}-*")
}

/// Разбирает ответ `kubectl get pods -o json`. Поды с непригодными именами пропускаются.
pub fn parse_pods(text: &str) -> Result<Vec<Pod>, String> {
    if text.len() > MAX_ANSWER {
        return Err(crate::lang::t("kube.the_cluster_answer_is_too").into());
    }
    let v: Value = serde_json::from_str(text).map_err(|_| crate::lang::t("kube.unexpected_answer_from_the_cluster").to_string())?;
    let items = v["items"].as_array().ok_or_else(|| crate::lang::t("kube.unexpected_answer_from_the_cluster").to_string())?;
    let mut pods: Vec<Pod> = items.iter().take(MAX_PODS).filter_map(pod_from).collect();
    pods.sort_by(|a, b| a.ns.cmp(&b.ns).then_with(|| a.name.cmp(&b.name)));
    Ok(pods)
}

/// Под из его описания в JSON; `None` - имя пространства имён или пода непригодно.
fn pod_from(p: &Value) -> Option<Pod> {
    {
        let (ns, name) = (str_at(p, &["metadata", "namespace"]), str_at(p, &["metadata", "name"]));
        if !label_ok(ns) || !name_ok(name) {
            return None;
        }
        let empty = Vec::new();
        let statuses = p["status"]["containerStatuses"].as_array().unwrap_or(&empty);
        let containers: Vec<String> = p["spec"]["containers"].as_array().unwrap_or(&empty).iter().map(|c| str_at(c, &["name"]).to_string()).filter(|n| label_ok(n)).take(16).collect();
        let ready = statuses.iter().filter(|c| c["ready"].as_bool() == Some(true)).count() as u32;
        let restarts = statuses.iter().map(|c| c["restartCount"].as_u64().unwrap_or(0)).sum::<u64>().min(u32::MAX as u64) as u32;
        let node = str_at(p, &["spec", "nodeName"]);
        Some(Pod {
            ns: ns.into(),
            name: name.into(),
            status: pod_status(p),
            ready: (ready, containers.len() as u32),
            restarts,
            created: parse_time(str_at(p, &["metadata", "creationTimestamp"])),
            node: if name_ok(node) { node.into() } else { String::new() },
            containers,
            family: family(p, name),
        })
    }
}

/// Подходит ли под под фильтры кластера; пустой список фильтров - все поды пространства имён.
pub fn wanted(c: &Cluster, pod: &Pod) -> bool {
    match &c.only {
        None => true,
        Some(list) => list.iter().any(|(ns, pats)| *ns == pod.ns && (pats.is_empty() || pats.iter().any(|p| glob(p, &pod.name)))),
    }
}

/// Итог опроса кластера.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub pods: Vec<Pod>,
    /// Пространства имён, которые не удалось прочитать, с причиной.
    pub warnings: Vec<String>,
}

/// Готовые фильтры по подам пространства имён: имена рабочих нагрузок со звёздочкой, без повторов.
pub fn suggestions(pods: &[Pod]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in pods {
        if !out.contains(&p.family) {
            out.push(p.family.clone());
        }
    }
    out.sort();
    out
}

/// Возраст коротко: 45s, 12m, 3h, 5d.
pub fn age(created: i64, now: i64) -> String {
    if created <= 0 || now < created {
        return "?".into();
    }
    let s = now - created;
    if s < 120 {
        format!("{s}s")
    } else if s < 7200 {
        format!("{}m", s / 60)
    } else if s < 172800 {
        format!("{}h", s / 3600)
    } else {
        format!("{}d", s / 86400)
    }
}

/// Сейчас, секунд от 1970 года.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Настройки bash в консоли пода: сначала ~/.bashrc образа, затем цвет - только там, где образ его
/// не задал сам (приглашение без цвета, ls и grep без --color).
const BASH_RC: &str = r#"[ -r ~/.bashrc ] && . ~/.bashrc
rm -f -- "$__trc_rc"; unset __trc_rc
case "$PS1" in *'\e['*|*'\033['*|*$'\e'*) ;; *) PS1='\[\e[1;32m\]\u@\h\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ ' ;; esac
alias ls >/dev/null 2>&1 || { ls --color=auto -d / >/dev/null 2>&1 && alias ls='ls --color=auto'; }
alias grep >/dev/null 2>&1 || { echo x | grep --color=auto x >/dev/null 2>&1 && alias grep='grep --color=auto'; }
"#;

/// То же для sh без bash (busybox ash понимает цветное приглашение, dash - нет).
const SH_RC: &str = r#"rm -f -- "$ENV"
alias ls >/dev/null 2>&1 || { ls --color=auto -d / >/dev/null 2>&1 && alias ls='ls --color=auto'; }
case "$(readlink -f /bin/sh 2>/dev/null)" in *busybox*) PS1='\[\e[1;32m\]\u@\h\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ ' ;; esac
"#;

fn b64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(A[(n >> 18) as usize & 63] as char);
        s.push(A[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    s
}

/// TERM для контейнера, где его нет (`kubectl exec` его не передаёт): xterm-256color, если в образе
/// есть его описание; если есть только xterm - xterm; без каталогов terminfo вовсе - xterm-256color
/// (описание тогда никто и не читает). Иначе `clear`, `top`, `less` ругались бы на неизвестный
/// терминал. Одна строка без кавычек и знака процента.
pub const PICK_TERM: &str = "case ${TERM:-dumb} in dumb) t=; for d in /usr/share/terminfo /lib/terminfo /etc/terminfo /usr/lib/terminfo; do { [ -e $d/x/xterm-256color ] || [ -e $d/78/xterm-256color ]; } && t=xterm-256color && break; [ -z $t ] && { [ -e $d/x/xterm ] || [ -e $d/78/xterm ]; } && t=xterm; done; export TERM=${t:-xterm-256color};; esac;";

/// Запуск оболочки в консоли пода. Сценарий - одна строка без кавычек и знака процента: на Windows
/// он проходит через командную строку cmd.exe. Настройки цвета едут в base64 и разворачиваются во
/// временный файл; нет base64 или mktemp - оболочка запускается как есть.
pub fn console_script() -> String {
    format!(
        "{PICK_TERM} if command -v bash >/dev/null 2>&1; then f=$(mktemp 2>/dev/null) && {{ echo {} | base64 -d > $f 2>/dev/null && export __trc_rc=$f && exec bash --rcfile $f -i; rm -f $f; }}; exec bash; else f=$(mktemp 2>/dev/null) && {{ echo {} | base64 -d > $f 2>/dev/null && export ENV=$f && exec sh -i; rm -f $f; }}; exec sh; fi",
        b64(BASH_RC.as_bytes()),
        b64(SH_RC.as_bytes())
    )
}

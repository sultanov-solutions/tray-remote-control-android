// Язык интерфейса. Тексты лежат не в коде, а в lang/<код>.json (ключ → текст, подстановки {имя});
// ru.json и en.json вшиты в программу, а папка lang рядом с ней (load_dir) может заменить
// отдельные тексты или добавить новый язык. Нет ключа в языке - берётся английский, нет и там -
// виден сам ключ.
//
// Файл общий с ядром Android-приложения: только std, serde_json и sys_locale, без модулей программы.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

const RU_JSON: &str = include_str!("../lang/ru.json");
const EN_JSON: &str = include_str!("../lang/en.json");

type Texts = HashMap<String, &'static str>;

/// Все языки: код (строчными) → тексты, и текущий код.
struct State {
    langs: HashMap<String, Texts>,
    code: &'static str,
}

impl State {
    fn embedded() -> State {
        let mut st = State { langs: HashMap::new(), code: "en" };
        merge(&mut st, "ru", RU_JSON);
        merge(&mut st, "en", EN_JSON);
        st
    }
}

static STATE: OnceLock<RwLock<State>> = OnceLock::new();
/// Язык закреплён (тестами): настройки его уже не меняют.
static PINNED: AtomicBool = AtomicBool::new(false);
/// Каждый текст хранится один раз: повторная загрузка тех же файлов не растит память.
static POOL: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();

fn state() -> &'static RwLock<State> {
    STATE.get_or_init(|| RwLock::new(State::embedded()))
}

fn intern(s: &str) -> &'static str {
    let mut pool = POOL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = pool.get(s) {
        return v;
    }
    let v: &'static str = Box::leak(s.to_string().into_boxed_str());
    pool.insert(v);
    v
}

/// Код вида ru, pt-BR: 2-3 буквы и необязательная часть из 2-4 букв.
fn valid_code(c: &str) -> bool {
    let (a, b) = match c.split_once('-') {
        Some((a, b)) => (a, Some(b)),
        None => (c, None),
    };
    (2..=3).contains(&a.len())
        && a.bytes().all(|x| x.is_ascii_lowercase())
        && b.map(|b| (2..=4).contains(&b.len()) && b.bytes().all(|x| x.is_ascii_alphabetic())).unwrap_or(true)
}

/// Вливает JSON-объект "ключ": "текст" в язык; плохой JSON и не-строки пропускаются.
fn merge(st: &mut State, code: &str, json: &str) {
    let code = code.to_ascii_lowercase();
    if !valid_code(&code) {
        return;
    }
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json) else { return };
    let texts = st.langs.entry(code).or_default();
    for (k, v) in map {
        if let Value::String(s) = v {
            if k.len() <= 200 && s.len() <= 10_000 {
                texts.insert(k, intern(&s));
            }
        }
    }
}

/// Добавляет или заменяет тексты языка из JSON-объекта (позднее слово главнее).
#[allow(dead_code)]
pub fn extend(code: &str, json: &str) {
    merge(&mut state().write().unwrap_or_else(|e| e.into_inner()), code, json);
}

/// Читает <dir>/*.json (имя файла - код языка, до 1 МБ): ru и en заменяют отдельные тексты
/// вшитых, остальные коды добавляют языки. Прежние замены сбрасываются, плохие файлы пропускаются.
pub fn load_dir(dir: &Path) {
    let mut st = State::embedded();
    load_into(&mut st, dir);
    let mut cur = state().write().unwrap_or_else(|e| e.into_inner());
    st.code = if st.langs.contains_key(cur.code) { cur.code } else { "en" };
    *cur = st;
}

fn load_into(st: &mut State, dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    files.sort();
    for p in files {
        let (Some(stem), Some("json")) = (p.file_stem().and_then(|s| s.to_str()), p.extension().and_then(|s| s.to_str())) else { continue };
        if !valid_code(stem) {
            continue;
        }
        if std::fs::metadata(&p).map(|m| !m.is_file() || m.len() > 1 << 20).unwrap_or(true) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&p) {
            merge(st, stem, &text);
        }
    }
}

/// Коды доступных языков по алфавиту.
pub fn available() -> Vec<String> {
    let mut v: Vec<String> = state().read().unwrap_or_else(|e| e.into_inner()).langs.keys().cloned().collect();
    v.sort();
    v
}

/// Языки для списка в настройках: [код, название языка на нём самом (ключ lang.name) или код].
#[allow(dead_code)]
pub fn names() -> Value {
    let st = state().read().unwrap_or_else(|e| e.into_inner());
    let mut v: Vec<_> = st.langs.iter().map(|(c, m)| (c.clone(), m.get("lang.name").copied().unwrap_or(c))).collect();
    v.sort();
    Value::Array(v.into_iter().map(|(c, n)| Value::Array(vec![c.into(), n.into()])).collect())
}

/// Интерфейс на русском?
pub fn ru() -> bool {
    code() == "ru"
}

/// Код текущего языка.
pub fn code() -> &'static str {
    state().read().unwrap_or_else(|e| e.into_inner()).code
}

/// Язык системы среди доступных (самый длинный подходящий код), иначе английский.
fn system_code(st: &State) -> &'static str {
    let loc = sys_locale::get_locale().unwrap_or_default().to_ascii_lowercase().replace('_', "-");
    let best = st.langs.keys().filter(|c| loc == **c || loc.starts_with(&format!("{c}-"))).max_by_key(|c| c.len());
    best.map(|c| intern(c)).unwrap_or("en")
}

/// Выбирает язык по значению из настроек: доступный код; "auto", пустое или незнакомое - язык системы.
pub fn set(wanted: &str) {
    if PINNED.load(Ordering::Relaxed) {
        return;
    }
    let w = wanted.trim().to_ascii_lowercase();
    let mut st = state().write().unwrap_or_else(|e| e.into_inner());
    st.code = if st.langs.contains_key(&w) { intern(&w) } else { system_code(&st) };
}

/// Закрепляет язык независимо от настроек (для тестов).
#[allow(dead_code)]
pub fn pin(wanted: &str) {
    state().write().unwrap_or_else(|e| e.into_inner()).code = intern(wanted);
    PINNED.store(true, Ordering::Relaxed);
}

fn lookup(st: &State, code: &str, key: &str) -> Option<&'static str> {
    st.langs.get(code).and_then(|m| m.get(key)).or_else(|| st.langs.get("en").and_then(|m| m.get(key))).copied()
}

/// Текст по ключу на текущем языке; нет ключа - сам ключ.
pub fn t(key: &str) -> &'static str {
    let st = state().read().unwrap_or_else(|e| e.into_inner());
    lookup(&st, st.code, key).unwrap_or_else(|| intern(key))
}

/// Все тексты с ключами, начинающимися на любой из префиксов, на текущем языке (для страниц).
#[allow(dead_code)]
pub fn texts(prefixes: &[&str]) -> Value {
    let st = state().read().unwrap_or_else(|e| e.into_inner());
    let mut keys: HashSet<&String> = HashSet::new();
    for code in [st.code, "en"] {
        if let Some(m) = st.langs.get(code) {
            keys.extend(m.keys().filter(|k| prefixes.iter().any(|p| k.starts_with(p))));
        }
    }
    Value::Object(keys.into_iter().filter_map(|k| lookup(&st, st.code, k).map(|v| (k.clone(), Value::String(v.into())))).collect())
}

/// Подставляет значения вместо {имя}; {{ и }} - скобки как есть; неизвестное {имя} остаётся видимым.
pub fn fill(tpl: &str, args: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut rest = tpl;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
        } else if let Some(end) = tail.find('}').filter(|_| tail.starts_with('{')) {
            match args.iter().find(|(n, _)| *n == &tail[1..end]) {
                Some((_, v)) => out.push_str(v),
                None => out.push_str(&tail[..=end]),
            }
            rest = &tail[end + 1..];
        } else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Текст с подстановками: tr!("menu.machine_down", name = name). Значение - всё, что умеет to_string.
#[macro_export]
macro_rules! tr {
    ($key:literal $(, $n:ident = $v:expr)* $(,)?) => {
        $crate::lang::fill($crate::lang::t($key), &[$((stringify!($n), ($v).to_string())),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_and_keeps_unknown() {
        let a = [("n", "5".to_string())];
        assert_eq!(fill("{n} машин {{x}} {n}", &a), "5 машин {x} 5");
        assert_eq!(fill("нет {other} тут", &a), "нет {other} тут");
        assert_eq!(fill("хвост { и }", &a), "хвост { и }");
    }

    #[test]
    fn override_extra_language_and_fallback() {
        let mut st = State::embedded();
        merge(&mut st, "ru", r#"{ "zz.only": "русский", "x.bad": 5 }"#);
        merge(&mut st, "zz", r#"{ "zz.only": "зз" }"#);
        merge(&mut st, "zz", "не json");
        merge(&mut st, "Bad Code!", r#"{ "a": "b" }"#);
        assert_eq!(lookup(&st, "ru", "zz.only"), Some("русский"));
        assert_eq!(lookup(&st, "zz", "zz.only"), Some("зз"));
        assert_eq!(lookup(&st, "zz", "x.bad"), None);
        let en_key = EN_JSON.split('"').nth(1).unwrap();
        assert_eq!(lookup(&st, "zz", en_key), lookup(&st, "en", en_key), "нет в языке - английский");
        assert!(!st.langs.contains_key("bad code!"));
    }

    #[test]
    fn load_dir_reads_valid_files_only() {
        let dir = std::env::temp_dir().join(format!("trc-lang-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ru.json"), r#"{ "k.a": "A" }"#).unwrap();
        std::fs::write(dir.join("zy.json"), r#"{ "k.a": "Z" }"#).unwrap();
        std::fs::write(dir.join("pt-BR.json"), r#"{ "k.a": "P" }"#).unwrap();
        std::fs::write(dir.join("broken.json"), "{").unwrap();
        std::fs::write(dir.join("not a code.json"), r#"{ "k.a": "N" }"#).unwrap();
        std::fs::write(dir.join("zx.txt"), r#"{ "k.a": "T" }"#).unwrap();
        let mut st = State::embedded();
        load_into(&mut st, &dir);
        let _ = std::fs::remove_dir_all(&dir);
        let mut codes: Vec<_> = st.langs.keys().cloned().collect();
        codes.sort();
        assert_eq!(codes, ["en", "pt-br", "ru", "zy"]);
        assert_eq!(lookup(&st, "ru", "k.a"), Some("A"));
        assert_eq!(lookup(&st, "pt-br", "k.a"), Some("P"));
        assert!(valid_code("pt-br") && valid_code("ru") && !valid_code("r") && !valid_code("rus-x") && !valid_code("ru-"));
    }

    #[test]
    fn extend_adds_overrides_and_global_fill() {
        extend("zw", r#"{ "zw.hello": "Hi {who}" }"#);
        extend("zw", r#"{ "zw.hello": "Hello {who}" }"#);
        assert!(available().contains(&"zw".to_string()));
        let st = state().read().unwrap();
        assert_eq!(lookup(&st, "zw", "zw.hello"), Some("Hello {who}"));
        let en_key = EN_JSON.split('"').nth(1).unwrap();
        assert_eq!(lookup(&st, "zw", en_key), lookup(&st, "en", en_key));
        drop(st);
        assert_eq!(t("zw.no_such_key_anywhere"), "zw.no_such_key_anywhere");
        assert_eq!(crate::tr!("zw.no_such_key_anywhere"), "zw.no_such_key_anywhere");
    }
}

//! Список машин телефона (только телефон). У телефона свой текст настроек в том же формате, что у трея;
//! компьютер - лишь источник импорта и назад ничего не получает. Работаем с сырым JSON (порядок и
//! незнакомые поля сохраняются), после каждой правки проверяем `Config::from_text`.

use crate::config::{safe_name, strip_comments, Config};
use serde_json::{json, Map, Value};

fn load(text: &str) -> Map<String, Value> {
    match serde_json::from_str(&strip_comments(text.trim_start_matches('\u{feff}'))) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn dump(root: Map<String, Value>) -> String {
    serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
}

/// Раздел-объект корня (`machines`, `keys`); чужой тип заменяется пустым объектом.
fn section<'a>(root: &'a mut Map<String, Value>, name: &str) -> &'a mut Map<String, Value> {
    if !root.get(name).is_some_and(Value::is_object) {
        root.insert(name.into(), json!({}));
    }
    root.get_mut(name).and_then(Value::as_object_mut).expect("раздел только что создан")
}

fn str_of<'a>(m: &'a Value, k: &str) -> &'a str {
    m.get(k).and_then(Value::as_str).unwrap_or("").trim()
}

/// Итог слияния: новый текст настроек телефона и группы машин по их id.
#[derive(uniffi::Record)]
pub struct MergeResult {
    pub text: String,
    /// Добавлены (новые и возвращённые через `also_add`).
    pub added: Vec<String>,
    /// Уже есть на телефоне: остаётся версия телефона.
    pub kept: Vec<String>,
    /// Раньше удалены на телефоне и не возвращены: не добавлены.
    pub deleted_before: Vec<String>,
}

/// Вливает импорт в настройки телефона. Машина с id, уже имеющимся на телефоне, не меняется; `local`
/// из импорта не добавляется; id из `deleted` добавляются только если они же есть в `also_add`.
/// Ключи (`keys`) и прочие корневые поля, которых нет на телефоне, добавляются (ключи с пустым путём).
#[uniffi::export]
pub fn merge_settings(phone: String, imported: String, deleted: Vec<String>, also_add: Vec<String>) -> MergeResult {
    let mut root = load(&phone);
    let imp = load(&imported);
    let (mut added, mut kept, mut deleted_before) = (vec![], vec![], vec![]);
    for (id, mv) in imp.get("machines").and_then(Value::as_object).into_iter().flatten() {
        if mv.get("local").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let ms = section(&mut root, "machines");
        if ms.contains_key(id) {
            kept.push(id.clone());
        } else if deleted.contains(id) && !also_add.contains(id) {
            deleted_before.push(id.clone());
        } else {
            ms.insert(id.clone(), mv.clone());
            added.push(id.clone());
        }
    }
    for (k, v) in &imp {
        match (k.as_str(), v) {
            ("machines", _) => {}
            ("keys", Value::Object(names)) => {
                let ks = section(&mut root, "keys");
                for n in names.keys() {
                    ks.entry(n.clone()).or_insert_with(|| json!(""));
                }
            }
            _ => {
                root.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    MergeResult { text: dump(root), added, kept, deleted_before }
}

/// Поля машины для экрана правки; `key` - имя ключа телефона из `identity` (пусто - автоматически).
#[derive(uniffi::Record)]
pub struct MachineEdit {
    pub id: String,
    pub label: String,
    /// Группа в списке машин; пусто - без группы.
    pub group: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub jump: String,
    pub key: String,
    /// Боевая машина (`"prod": true`); false - ключ удаляется.
    pub prod: bool,
}

#[derive(Debug, uniffi::Error)]
pub enum EditError {
    /// Готовая фраза (или несколько строк) для человека.
    Failed { text: String },
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let EditError::Failed { text } = self;
        f.write_str(text)
    }
}

impl std::error::Error for EditError {}

fn fail<T>(text: String) -> Result<T, EditError> {
    Err(EditError::Failed { text })
}

#[uniffi::export]
pub fn machine_get(text: String, id: String) -> MachineEdit {
    let root = load(&text);
    let null = Value::Null;
    let m = root.get("machines").and_then(|ms| ms.get(&id)).unwrap_or(&null);
    let port = m.get("port").and_then(|p| p.as_u64().or_else(|| p.as_str().and_then(|s| s.trim().parse().ok()))).and_then(|p| u16::try_from(p).ok()).unwrap_or(22);
    let s = |k| str_of(m, k).to_string();
    MachineEdit { id, label: s("label"), group: s("group"), host: s("host"), port, user: s("user"), jump: s("jump"), key: s("identity"), prod: m.get("prod").and_then(Value::as_bool).unwrap_or(false) }
}

/// Создаёт (`old_id` пуст) или правит машину; допускается переименование (ссылки `jump` других машин
/// обновляются). Службы, команды и прочие поля машины не трогаются. Замечания к самой машине - ошибка,
/// текст не сохраняется.
#[uniffi::export]
pub fn machine_put(text: String, old_id: Option<String>, edit: MachineEdit) -> Result<String, EditError> {
    let mut root = load(&text);
    let id = edit.id.trim().to_string();
    if !safe_name(&id) {
        return fail(crate::ptr!("phone.bad_machine_name"));
    }
    let key = edit.key.trim().to_string();
    if !key.is_empty() && !safe_name(&key) {
        return fail(crate::ptr!("phone.bad_key_name"));
    }
    let ms = section(&mut root, "machines");
    let mut obj = match &old_id {
        None => Map::new(),
        Some(o) => match ms.get(o) {
            Some(Value::Object(m)) => m.clone(),
            _ => return fail(crate::ptr!("phone.no_machine_on_phone", o = o)),
        },
    };
    if old_id.as_deref() != Some(id.as_str()) && ms.contains_key(&id) {
        return fail(crate::ptr!("phone.machine_exists", id = id));
    }
    let mut set = |k: &str, v: Option<Value>| match v {
        Some(v) => drop(obj.insert(k.into(), v)),
        None => drop(obj.shift_remove(k)),
    };
    let nonempty = |s: &str| (!s.trim().is_empty()).then(|| json!(s.trim()));
    set("label", nonempty(&edit.label));
    set("group", nonempty(&edit.group));
    set("host", nonempty(&edit.host));
    set("user", nonempty(&edit.user));
    set("port", (edit.port != 22).then(|| json!(edit.port)));
    set("jump", nonempty(&edit.jump));
    set("identity", nonempty(&key));
    set("prod", edit.prod.then(|| json!(true)));
    // порядок машин сохраняется; при переименовании пересобираем раздел
    let renamed = old_id.as_deref().filter(|o| *o != id);
    let mut out = Map::new();
    let mut placed = false;
    for (k, v) in std::mem::take(ms) {
        if Some(k.as_str()) == old_id.as_deref() {
            out.insert(id.clone(), Value::Object(obj.clone()));
            placed = true;
        } else {
            out.insert(k, v);
        }
    }
    if !placed {
        out.insert(id.clone(), Value::Object(obj));
    }
    if let Some(o) = renamed {
        for m in out.values_mut().filter_map(Value::as_object_mut) {
            if m.get("jump").and_then(Value::as_str) == Some(o) {
                m.insert("jump".into(), json!(id));
            }
        }
    }
    *ms = out;
    if !key.is_empty() {
        section(&mut root, "keys").entry(key).or_insert_with(|| json!(""));
    }
    let new = dump(root);
    let cfg = Config::from_text(&new);
    let pre = |i: &str| format!("[{}] ", i.chars().take(20).collect::<String>());
    // замечания, что были у машины и до правки (например, неизвестное поле из импорта), правке не мешают;
    // сравниваем числом, чтобы не зависеть от языка текстов
    let (pre_new, pre_old) = (pre(&id), pre(old_id.as_deref().unwrap_or(&id)));
    let before = Config::from_text(&text).problems.iter().filter(|p| p.starts_with(&pre_old)).count();
    let mut problems: Vec<String> = cfg.problems.iter().filter(|p| p.starts_with(&pre_new)).cloned().collect();
    if problems.len() <= before {
        problems.clear();
    }
    if problems.is_empty() && !cfg.machines.iter().any(|m| m.id == id) {
        problems.push(crate::ptr!("phone.host_or_user_missing"));
    }
    if problems.is_empty() {
        Ok(new)
    } else {
        fail(problems.join("\n"))
    }
}

/// Поля кластера для экрана правки: `via` - id машины входа (пусто - напрямую).
#[derive(uniffi::Record)]
pub struct ClusterEdit {
    pub id: String,
    pub label: String,
    pub context: String,
    pub via: String,
}

#[uniffi::export]
pub fn cluster_get(text: String, id: String) -> ClusterEdit {
    let root = load(&text);
    let null = Value::Null;
    let c = root.get("clusters").and_then(|cs| cs.get(&id)).unwrap_or(&null);
    let s = |k| str_of(c, k).to_string();
    ClusterEdit { id, label: s("label"), context: s("context"), via: s("via") }
}

/// Правит название, контекст и машину входа кластера; без переименования и создания (кластеры приходят из
/// импорта). Остальные поля (namespaces, mcp, kubeconfig, незнакомые) не трогаются. Пустой `via` - напрямую.
#[uniffi::export]
pub fn cluster_put(text: String, id: String, edit: ClusterEdit) -> Result<String, EditError> {
    let mut root = load(&text);
    let (label, context, via) = (edit.label.trim(), edit.context.trim(), edit.via.trim());
    if !context.is_empty() && !crate::kube::context_ok(context) {
        return fail(crate::ptr!("phone.bad_context"));
    }
    let via_ok = |v: &str| root.get("machines").and_then(|ms| ms.get(v)).is_some_and(|m| m.get("local").and_then(Value::as_bool) != Some(true));
    if !via.is_empty() && !via_ok(via) {
        return fail(crate::ptr!("phone.no_via_machine", v = via));
    }
    let Some(Value::Object(obj)) = root.get_mut("clusters").and_then(|cs| cs.get_mut(&id)) else {
        return fail(crate::ptr!("phone.no_cluster_on_phone", id = id));
    };
    for (k, v) in [("label", label), ("context", context), ("via", via)] {
        if v.is_empty() {
            obj.shift_remove(k);
        } else {
            obj.insert(k.into(), json!(v));
        }
    }
    let new = dump(root);
    // замечания к кластеру в списке на экране скрыты, поэтому считаем их здесь; прежние (путь kubeconfig с
    // компьютера и т. п.) правке не мешают - сравниваем числом, чтобы не зависеть от языка текстов
    let pre = format!("[{}] ", id.chars().take(20).collect::<String>());
    let count = |t: &str| Config::from_text(t).problems.iter().filter(|p| p.starts_with(&pre)).count();
    if count(&new) > count(&text) {
        return fail(Config::from_text(&new).problems.into_iter().filter(|p| p.starts_with(&pre)).collect::<Vec<_>>().join("\n"));
    }
    Ok(new)
}

/// Удаляет машину. Ссылки `jump` на неё остаются: «машина входа не найдена» - верная и видимая ошибка.
#[uniffi::export]
pub fn machine_delete(text: String, id: String) -> String {
    let mut root = load(&text);
    section(&mut root, "machines").shift_remove(&id);
    dump(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: &str = r#"{ "machines": {
        "web": { "label": "Web phone", "host": "10.0.0.2", "user": "u", "services": { "nginx": { "label": "Nginx", "unit": "nginx" } }, "extra": 7 },
        "db": { "host": "10.0.0.3", "user": "u", "jump": "web" }
    }, "keys": { "mine": "" }, "weird": 1 }"#;
    const IMPORT: &str = r#"{ "machines": {
        "me": { "local": true, "label": "PC" },
        "web": { "label": "Web desktop", "host": "10.9.9.9", "user": "x" },
        "gate": { "label": "Gate", "host": "10.0.0.1", "user": "u" },
        "old": { "label": "Old", "host": "10.0.0.5", "user": "u" }
    }, "keys": { "mine": "/home/x/k", "desk": "/home/x/d" }, "weird": 2, "refresh": 30 }"#;

    fn v(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn merge_groups() {
        crate::lang::pin("en");
        let r = merge_settings(PHONE.into(), IMPORT.into(), vec!["old".into()], vec![]);
        assert_eq!((r.added.as_slice(), r.kept.as_slice(), r.deleted_before.as_slice()), (&["gate".to_string()][..], &["web".to_string()][..], &["old".to_string()][..]));
        let t = v(&r.text);
        assert_eq!(t["machines"]["web"]["label"], "Web phone");
        assert!(t["machines"].get("me").is_none() && t["machines"].get("old").is_none() && t["machines"].get("gate").is_some());
        assert_eq!(t["keys"]["mine"], "");
        assert_eq!(t["keys"]["desk"], "");
        assert_eq!((t["weird"].as_i64(), t["refresh"].as_i64()), (Some(1), Some(30)));
        // возвращаем удалённую
        let r = merge_settings(PHONE.into(), IMPORT.into(), vec!["old".into()], vec!["old".into()]);
        assert_eq!(r.added, ["gate", "old"]);
        assert!(r.deleted_before.is_empty() && v(&r.text)["machines"].get("old").is_some());
        // пустой телефон: всё новое
        let r = merge_settings(String::new(), IMPORT.into(), vec![], vec![]);
        assert_eq!(r.added, ["web", "gate", "old"]);
    }

    #[test]
    fn put_round_trip_and_rename() {
        crate::lang::pin("en");
        // на хосте файл ключа проверяется (на Android нет), поэтому ключ - настоящий файл
        let kf = std::env::temp_dir().join("trc-test-key");
        std::fs::write(&kf, "x").unwrap();
        let phone = PHONE.replace(r#""mine": """#, &format!(r#""mine": "", "k1": {:?}"#, kf.to_str().unwrap()));
        let e = machine_get(phone.clone(), "web".into());
        assert_eq!((e.label.as_str(), e.port, e.key.as_str()), ("Web phone", 22, ""));
        let t = machine_put(phone, Some("web".into()), MachineEdit { id: "web2".into(), port: 2200, key: "k1".into(), ..e }).unwrap();
        let j = v(&t);
        assert_eq!(j["machines"]["web2"]["extra"], 7);
        assert!(j["machines"]["web2"]["services"]["nginx"].is_object() && j["machines"].get("web").is_none());
        assert_eq!((j["machines"]["web2"]["port"].as_u64(), j["machines"]["web2"]["identity"].as_str(), j["keys"]["k1"].is_string()), (Some(2200), Some("k1"), true));
        assert_eq!(j["machines"]["db"]["jump"], "web2");
        assert_eq!(j["weird"], 1);
        // порядок сохранён
        assert_eq!(j["machines"].as_object().unwrap().keys().collect::<Vec<_>>(), ["web2", "db"]);
        // ключ и порт по умолчанию убираются
        let e = machine_get(t.clone(), "web2".into());
        let t = machine_put(t.clone(), Some("web2".into()), MachineEdit { port: 22, key: String::new(), ..e }).unwrap();
        assert!(v(&t)["machines"]["web2"].get("port").is_none() && v(&t)["machines"]["web2"].get("identity").is_none());
        // группа пишется и при пустом значении удаляется
        let e = machine_get(t.clone(), "web2".into());
        let t = machine_put(t, Some("web2".into()), MachineEdit { group: " Prod ".into(), ..e }).unwrap();
        assert_eq!(v(&t)["machines"]["web2"]["group"], "Prod");
        let e = machine_get(t.clone(), "web2".into());
        assert_eq!(e.group, "Prod");
        let t = machine_put(t, Some("web2".into()), MachineEdit { group: String::new(), ..e }).unwrap();
        assert!(v(&t)["machines"]["web2"].get("group").is_none());
        // боевая машина: пишется true, false убирает ключ
        assert!(!machine_get(t.clone(), "web2".into()).prod);
        let e = machine_get(t.clone(), "web2".into());
        let t = machine_put(t, Some("web2".into()), MachineEdit { prod: true, ..e }).unwrap();
        assert_eq!(v(&t)["machines"]["web2"]["prod"], true);
        let e = machine_get(t.clone(), "web2".into());
        assert!(e.prod);
        let t = machine_put(t, Some("web2".into()), MachineEdit { prod: false, ..e }).unwrap();
        assert!(v(&t)["machines"]["web2"].get("prod").is_none());
    }

    #[test]
    fn put_create_and_errors() {
        crate::lang::pin("en");
        let new = |id: &str, host: &str| MachineEdit { id: id.into(), label: "N".into(), group: String::new(), host: host.into(), port: 22, user: "u".into(), jump: String::new(), key: String::new(), prod: false };
        let t = machine_put(PHONE.into(), None, new("n1", "10.0.0.9")).unwrap();
        assert_eq!(v(&t)["machines"]["n1"]["host"], "10.0.0.9");
        for (old, e) in [(None, new("web", "10.0.0.9")), (None, new("bad name", "10.0.0.9")), (None, new("n2", "bad host!")), (Some("nope".to_string()), new("n2", "10.0.0.9")), (Some("db".to_string()), new("web", "10.0.0.9"))] {
            assert!(machine_put(PHONE.into(), old, e).is_err());
        }
        let EditError::Failed { text } = machine_put(PHONE.into(), None, new("n2", "bad host!")).unwrap_err();
        assert!(!text.is_empty());
    }

    const CL: &str = r#"{ "machines": { "gate": { "host": "10.0.0.1", "user": "u" }, "me": { "local": true } },
        "clusters": { "shop": { "label": "Shop", "kubeconfig": "/nonexistent/k", "via": "ghost", "namespaces": { "prod": ["web-*"] }, "mcp": "read", "extra": 1 } } }"#;

    #[test]
    fn cluster_via_edit() {
        crate::lang::pin("en");
        let e = cluster_get(CL.into(), "shop".into());
        assert_eq!((e.label.as_str(), e.via.as_str()), ("Shop", "ghost"));
        let t = cluster_put(CL.into(), "shop".into(), ClusterEdit { via: "gate".into(), context: "ctx1".into(), ..e }).unwrap();
        let j = v(&t);
        let c = &j["clusters"]["shop"];
        assert_eq!((c["via"].as_str(), c["context"].as_str(), c["label"].as_str()), (Some("gate"), Some("ctx1"), Some("Shop")));
        assert!(c["namespaces"]["prod"].is_array() && c["mcp"] == "read" && c["extra"] == 1 && c["kubeconfig"] == "/nonexistent/k");
        // напрямую: ключ убирается
        let e = cluster_get(t.clone(), "shop".into());
        let t = cluster_put(t, "shop".into(), ClusterEdit { via: String::new(), ..e }).unwrap();
        assert!(v(&t)["clusters"]["shop"].get("via").is_none());
    }

    #[test]
    fn cluster_put_refuses() {
        crate::lang::pin("en");
        let ed = |via: &str, ctx: &str| ClusterEdit { id: "shop".into(), label: "S".into(), context: ctx.into(), via: via.into() };
        for (id, e) in [("shop", ed("nope", "")), ("shop", ed("me", "")), ("shop", ed("gate", "bad ctx!")), ("none", ed("gate", ""))] {
            assert!(cluster_put(CL.into(), id.into(), e).is_err());
        }
    }

    #[test]
    fn delete_keeps_dangling_jump() {
        let t = machine_delete(PHONE.into(), "web".into());
        let j = v(&t);
        assert!(j["machines"].get("web").is_none());
        assert_eq!(j["machines"]["db"]["jump"], "web");
    }
}

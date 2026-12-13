//! Тексты, которых нет в трее: lang-phone/{ru,en}.json (ключи `phone.*`). Регистрируются в `lang` один раз
//! перед первым обращением, поэтому получать их нужно только через `phone_lang::t` / `ptr!`.

use std::sync::Once;

static INIT: Once = Once::new();

/// Вливает телефонные тексты в `lang` (повторные вызовы ничего не делают).
pub fn init() {
    INIT.call_once(|| {
        crate::lang::extend("ru", include_str!("../lang-phone/ru.json"));
        crate::lang::extend("en", include_str!("../lang-phone/en.json"));
    });
}

/// Текст по ключу `phone.*` на текущем языке.
pub fn t(key: &str) -> &'static str {
    init();
    crate::lang::t(key)
}

/// Как `tr!`, но для ключей `phone.*`: ptr!("phone.no_response", secs = 5).
#[macro_export]
macro_rules! ptr {
    ($key:literal $(, $n:ident = $v:expr)* $(,)?) => {
        $crate::lang::fill($crate::phone_lang::t($key), &[$((stringify!($n), ($v).to_string())),*])
    };
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    fn keys(json: &str) -> BTreeSet<String> {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(json).unwrap().keys().cloned().collect()
    }

    #[test]
    fn phone_and_tray_files_have_same_keys() {
        assert_eq!(keys(include_str!("../lang-phone/ru.json")), keys(include_str!("../lang-phone/en.json")));
    }

    #[test]
    fn every_phone_key_used_in_code_exists() {
        let have = keys(include_str!("../lang-phone/en.json"));
        let mut used = BTreeSet::new();
        for dir in [concat!(env!("CARGO_MANIFEST_DIR"), "/src"), concat!(env!("CARGO_MANIFEST_DIR"), "/src/kube_api")] {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().extension().and_then(|s| s.to_str()) != Some("rs") || e.file_name() == "phone_lang.rs" {
                    continue;
                }
                let text = std::fs::read_to_string(e.path()).unwrap();
                for part in text.split("\"phone.").skip(1) {
                    let name: String = part.chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect();
                    used.insert(format!("phone.{name}"));
                }
            }
        }
        assert!(!used.is_empty());
        let missing: Vec<_> = used.difference(&have).collect();
        assert!(missing.is_empty(), "нет в lang-phone: {missing:?}");
        let unused: Vec<_> = have.difference(&used).collect();
        assert!(unused.is_empty(), "не используются: {unused:?}");
    }

    #[test]
    fn phone_texts_resolve_after_init() {
        crate::lang::pin("en");
        assert_eq!(crate::ptr!("phone.no_response", secs = 5), "no response within 5 s");
        // язык общий на процесс: возвращаем en, чтобы не ломать параллельные тесты с английскими текстами
        crate::lang::pin("en");
    }
}

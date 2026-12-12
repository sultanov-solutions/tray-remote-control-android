// Ядро Tray Remote Control: общая логика трея и приложения для Android.
// Kotlin видит его через UniFFI (привязки генерирует uniffi-bindgen из собранной библиотеки).

#[macro_use]
pub mod lang;
pub mod config;
pub mod kube;
pub mod poll;
pub mod ssh_text;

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

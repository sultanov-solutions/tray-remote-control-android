// Ядро Tray Remote Control: общая логика трея и приложения для Android.
// Kotlin видит его через UniFFI (привязки генерирует uniffi-bindgen из собранной библиотеки).

pub mod lang;

uniffi::setup_scaffolding!();

/// Версия ядра (версия крейта).
#[uniffi::export]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_crate_version() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}

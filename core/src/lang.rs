// Язык интерфейса: русский или английский.
//
// По умолчанию - язык системы (русский, если система на русском, иначе английский); ключ
// "language" в настройках ("auto", "ru", "en") задаёт его явно. Тексты пишутся прямо в коде
// парой: tr!("по-русски {x}", "in English {x}") или t("по-русски", "in English").

use std::sync::atomic::{AtomicBool, Ordering};

static RU: AtomicBool = AtomicBool::new(false);
/// Язык закреплён (тестами): настройки его уже не меняют.
static PINNED: AtomicBool = AtomicBool::new(false);

/// Интерфейс на русском?
pub fn ru() -> bool {
    RU.load(Ordering::Relaxed)
}

/// Код текущего языка: "ru" или "en".
#[allow(dead_code)]
pub fn code() -> &'static str {
    if ru() {
        "ru"
    } else {
        "en"
    }
}

/// Русский ли язык системы.
pub fn system_ru() -> bool {
    sys_locale::get_locale().map(|l| l.to_ascii_lowercase().starts_with("ru")).unwrap_or(false)
}

/// Выбирает язык по значению из настроек: "ru", "en", а "auto", пустое или незнакомое - язык системы.
pub fn set(wanted: &str) {
    if PINNED.load(Ordering::Relaxed) {
        return;
    }
    let ru = match wanted.trim().to_ascii_lowercase().as_str() {
        "ru" => true,
        "en" => false,
        _ => system_ru(),
    };
    RU.store(ru, Ordering::Relaxed);
}

/// Закрепляет язык независимо от настроек (для тестов).
#[allow(dead_code)]
pub fn pin(wanted: &str) {
    RU.store(wanted == "ru", Ordering::Relaxed);
    PINNED.store(true, Ordering::Relaxed);
}

/// Готовая строка на текущем языке.
pub fn t(ru: &'static str, en: &'static str) -> &'static str {
    if self::ru() {
        ru
    } else {
        en
    }
}

/// Строка с подстановками на текущем языке: tr!("Машина {name} не отвечает", "Machine {name} is not answering").
/// Обе строки - как у format!, со своими подстановками.
#[macro_export]
macro_rules! tr {
    ($ru:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::lang::ru() { format!($ru $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}

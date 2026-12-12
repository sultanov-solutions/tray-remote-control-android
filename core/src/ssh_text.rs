//! Тексты ошибок ssh: первая строка и перевод в понятную фразу (чистые строки, без запуска процессов).

pub fn first_line(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(crate::lang::t("неизвестная ошибка", "unknown error"));
    line.chars().take(160).collect()
}

/// Связь оборвалась уже после входа (а не «соединения и не было»).
pub fn connection_dropped(err: &str) -> bool {
    let e = err.to_lowercase();
    if e.contains("kex_exchange") || e.contains("banner exchange") || e.contains("connect to host") {
        return false;
    }
    e.contains("closed by remote host") || e.contains("connection reset") || e.contains("broken pipe") || e.contains("not responding")
}

/// Перевод ошибки ssh в понятную фразу.
pub fn explain(err: &str) -> String {
    let e = err.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["address already in use", "cannot listen to port", "could not request local forwarding"]) {
        crate::lang::t("локальный порт занят - возможно, туннель уже открыт другой программой", "the local port is busy - the tunnel may already be open in another program").into()
    } else if has(&["could not resolve hostname"]) {
        crate::lang::t("имя не найдено - сеть (VPN) на этом компьютере включена?", "name not found - is the network (VPN) on this computer turned on?").into()
    } else if has(&["timed out", "нет ответа", "no response within", "no route to host", "network is unreachable"]) {
        crate::lang::t("машина не отвечает - выключена или недоступна по сети", "the machine is not answering - it is off or unreachable over the network").into()
    } else if has(&["bad permissions", "are too open"]) {
        crate::lang::t(
            "ssh не берёт файл ключа: он доступен другим пользователям (закройте к нему доступ)",
            "ssh refuses the key file: other users can access it (restrict access to it)",
        )
        .into()
    } else if has(&["permission denied"]) {
        crate::lang::t("ключ SSH не принят (нужен вход по ключу без запроса пароля)", "the SSH key was not accepted (key login without a password prompt is required)").into()
    } else if has(&["host key verification failed", "remote host identification has changed"]) {
        crate::lang::t("изменился ключ хоста - проверьте файл known_hosts в папке .ssh", "the host key has changed - check the known_hosts file in the .ssh folder").into()
    } else if has(&["connection refused"]) {
        crate::lang::t("порт SSH закрыт", "the SSH port is closed").into()
    } else if has(&["no such identity", "identity file"]) {
        crate::lang::t("не найден файл ключа из настроек", "the key file from the settings was not found").into()
    } else if has(&["no such file", "not found"]) {
        tr!("на машине не найдена нужная команда: {}", "a required command was not found on the machine: {}", first_line(err))
    } else {
        first_line(err)
    }
}

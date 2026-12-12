//! Тексты ошибок ssh: первая строка и перевод в понятную фразу (чистые строки, без запуска процессов).

pub fn first_line(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(crate::lang::t("ssh.unknown_error"));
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
        crate::lang::t("ssh.the_local_port_is_busy").into()
    } else if has(&["could not resolve hostname"]) {
        crate::lang::t("ssh.name_not_found_is_the").into()
    } else if has(&["timed out", "нет ответа", "no response within", "no route to host", "network is unreachable"]) {
        crate::lang::t("ssh.the_machine_is_not_answering").into()
    } else if has(&["bad permissions", "are too open"]) {
        crate::lang::t("ssh.ssh_refuses_the_key_file")
        .into()
    } else if has(&["permission denied"]) {
        crate::lang::t("ssh.the_ssh_key_was_not").into()
    } else if has(&["host key verification failed", "remote host identification has changed"]) {
        crate::lang::t("ssh.the_host_key_has_changed").into()
    } else if has(&["connection refused"]) {
        crate::lang::t("ssh.the_ssh_port_is_closed").into()
    } else if has(&["no such identity", "identity file"]) {
        crate::lang::t("ssh.the_key_file_from_the").into()
    } else if has(&["no such file", "not found"]) {
        tr!("ssh.a_required_command_was_not", v1 = first_line(err))
    } else {
        first_line(err)
    }
}

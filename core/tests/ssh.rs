//! Интеграционный тест транспорта: временный sshd на 127.0.0.1 внутри контейнера сборки, настоящих
//! машин нет. Запускается явно (`docker/build.sh test` добавляет `--include-ignored`), нужны `sshd` и `ssh-keygen`.

mod kube_server;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use std::sync::Arc;
use trc_core::transport::{poll_machine, Auth, Session, SshError, Target};
use trc_core::{ImportedKey, KeyKind, KeySigner, PhoneKey};
use zeroize::Zeroizing;

/// Гасит запущенные sshd при выходе из теста, в том числе при панике.
struct Sshd(Vec<Child>);

impl Drop for Sshd {
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn keygen(file: &Path) {
    let st = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "trc-test", "-f"]).arg(file).status().unwrap();
    assert!(st.success());
}

fn fingerprint_of(pubfile: &Path) -> String {
    let out = Command::new("ssh-keygen").arg("-lf").arg(pubfile).output().unwrap();
    String::from_utf8(out.stdout).unwrap().split_whitespace().nth(1).unwrap().to_string()
}

fn start_sshd(dir: &Path, name: &str, authorized: &Path) -> (Child, u16, PathBuf) {
    let (port, host) = (free_port(), dir.join(format!("host_{name}")));
    keygen(&host);
    let (cfg, log) = (dir.join(format!("sshd_{name}.conf")), dir.join(format!("sshd_{name}.log")));
    std::fs::write(
        &cfg,
        format!(
            "ListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPidFile {}\nUsePAM no\nStrictModes no\nPermitRootLogin yes\n\
             PasswordAuthentication no\nKbdInteractiveAuthentication no\nAllowTcpForwarding yes\nLogLevel VERBOSE\n",
            host.display(),
            authorized.display(),
            dir.join(format!("{name}.pid")).display()
        ),
    )
    .unwrap();
    let mut child = Command::new("/usr/sbin/sshd").args(["-D", "-p", &port.to_string(), "-E"]).arg(&log).arg("-f").arg(&cfg).stdout(Stdio::null()).spawn().unwrap();
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return (child, port, host);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("sshd did not start: {}", std::fs::read_to_string(&log).unwrap_or_default());
}

fn user() -> String {
    String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap().trim().to_string()
}

#[test]
#[ignore = "needs sshd and ssh-keygen (build container); run: docker/build.sh test"]
fn ssh_transport_end_to_end() {
    trc_core::lang::pin("en");
    let dir = std::env::temp_dir().join(format!("trc-ssh-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = scopeguard(dir.clone());

    let (client, other) = (dir.join("client"), dir.join("other"));
    keygen(&client);
    keygen(&other);
    let authorized = dir.join("authorized_keys");
    std::fs::copy(dir.join("client.pub"), &authorized).unwrap();
    let (s1, port1, host1) = start_sshd(&dir, "a", &authorized);
    let (s2, port2, host2) = start_sshd(&dir, "b", &authorized);
    let _guard = Sshd(vec![s1, s2]);
    let (fp1, fp2) = (fingerprint_of(&host1.with_extension("pub")), fingerprint_of(&host2.with_extension("pub")));
    let log1 = dir.join("sshd_a.log");

    let me = user();
    let t1 = Target { label: "m".into(), host: "127.0.0.1".into(), port: port1, user: me.clone() };
    let t2 = Target { label: "m".into(), host: "127.0.0.1".into(), port: port2, user: me.clone() };
    let auth = Auth::Key { key: Zeroizing::new(std::fs::read(&client).unwrap()), passphrase: None };

    // 1. нет ожидаемого отпечатка: HostKeyUnknown с тем же отпечатком, что печатает ssh-keygen
    match Session::connect(&t1, &auth, None, None) {
        Err(SshError::HostKeyUnknown { fingerprint, trust_key, jump, label, .. }) => {
            assert_eq!(fingerprint, fp1);
            assert_eq!((trust_key, jump, label.as_str()), (format!("127.0.0.1:{port1}"), false, "m"));
        }
        other => panic!("expected HostKeyUnknown, got {:?}", other.err()),
    }
    // 2. чужой отпечаток: HostKeyChanged и ни одной попытки входа
    match Session::connect(&t1, &auth, Some("SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"), None) {
        Err(SshError::HostKeyChanged { expected, got, .. }) => {
            assert!(expected.starts_with("SHA256:AAAA"));
            assert_eq!(got, fp1);
        }
        other => panic!("expected HostKeyChanged, got {:?}", other.err()),
    }
    std::thread::sleep(Duration::from_millis(300));
    let log = std::fs::read_to_string(&log1).unwrap();
    assert!(!log.contains("Accepted") && !log.contains("Failed publickey") && !log.contains("Postponed publickey"), "authentication reached sshd:\n{log}");

    // 3. верный отпечаток: команда, коды, потоки
    let s = Session::connect(&t1, &auth, Some(&fp1), None).unwrap();
    let o = s.exec("echo hi; echo err >&2; exit 3", None, Duration::from_secs(10), 1000);
    assert_eq!((o.code, o.out.as_str(), o.err.as_str()), (3, "hi\n", "err"));
    let o = s.exec("cat", Some(b"abc"), Duration::from_secs(10), 1000);
    assert_eq!((o.code, o.out.as_str()), (0, "abc"));
    // ограничение вывода
    let o = s.exec("head -c 100000 /dev/zero | tr '\\0' a", None, Duration::from_secs(10), 1000);
    assert_eq!((o.code, o.out.len()), (0, 1000));
    // таймаут; сессия после него остаётся рабочей
    let t = std::time::Instant::now();
    let o = s.exec("sleep 30", None, Duration::from_secs(1), 1000);
    assert!(o.code == -1 && o.err.contains("no response"), "{}", o.err);
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_eq!(s.exec("echo again", None, Duration::from_secs(10), 1000).out, "again\n");

    // 4. опрос машины как в трее
    let cfg = trc_core::config::Config::from_text(&format!(r#"{{ "machines": {{ "dev": {{ "host": "127.0.0.1", "port": {port1}, "user": "{me}" }} }} }}"#));
    let st = poll_machine(&s, cfg.machines.iter().find(|m| m.id == "dev").unwrap()).unwrap();
    assert!(!st.name.is_empty() && st.cpus > 0 && st.uptime_s.is_some(), "{}", st.name);
    s.close();

    // 5. ключ не принят: понятная фраза
    let bad = Auth::Key { key: Zeroizing::new(std::fs::read(&other).unwrap()), passphrase: None };
    match Session::connect(&t1, &bad, Some(&fp1), None) {
        Err(SshError::Failed { text }) => assert!(text.contains("not accepted"), "{text}"),
        other => panic!("expected Failed, got {:?}", other.err()),
    }
    // порт закрыт
    let closed = Target { label: "m".into(), host: "127.0.0.1".into(), port: free_port(), user: me.clone() };
    match Session::connect(&closed, &auth, Some(&fp1), None) {
        Err(SshError::Failed { text }) => assert!(text.contains("closed"), "{text}"),
        other => panic!("expected Failed, got {:?}", other.err()),
    }

    // 6. через машину-прыжок (direct-tcpip); у прыжка свои правила ключа хоста
    let jump = (t1.clone(), auth.clone(), Some(fp1.clone()));
    let s = Session::connect(&t2, &auth, Some(&fp2), Some(&jump)).unwrap();
    assert_eq!(s.exec("echo via-jump", None, Duration::from_secs(10), 1000).out, "via-jump\n");
    let wrong_jump = (t1.clone(), auth.clone(), None);
    match Session::connect(&t2, &auth, Some(&fp2), Some(&wrong_jump)) {
        Err(SshError::HostKeyUnknown { trust_key, jump, .. }) => assert_eq!((trust_key, jump), (format!("127.0.0.1:{port1}"), true)),
        other => panic!("expected HostKeyUnknown, got {:?}", other.err()),
    }
    // ключ целевого хоста за прыжком тоже проверяется, под ключом с маршрутом
    match Session::connect(&t2, &auth, Some(&fp1), Some(&jump)) {
        Err(SshError::HostKeyChanged { trust_key, jump, .. }) => assert_eq!((trust_key, jump), (format!("127.0.0.1:{port1}>127.0.0.1:{port2}"), false)),
        other => panic!("expected HostKeyChanged, got {:?}", other.err()),
    }
    drop(s);

    // 7. функция для приложения: настройки -> результат первого экрана
    let settings = format!(
        r#"{{ "machines": {{ "gate": {{ "host": "127.0.0.1", "port": {port1}, "user": "{me}" }}, "dev": {{ "host": "127.0.0.1", "port": {port2}, "user": "{me}", "jump": "gate" }} }} }}"#
    );
    let key = std::fs::read_to_string(&client).unwrap();
    // цель за прыжком доверяется под ключом с маршрутом; прыжок - под прямым
    let fps = std::collections::HashMap::from([(format!("127.0.0.1:{port1}"), fp1.clone()), (format!("127.0.0.1:{port1}>127.0.0.1:{port2}"), fp2.clone())]);
    let keys = || vec![PhoneKey { name: "imported".into(), kind: KeyKind::Imported }];
    let signer = || Arc::new(NoSigner(key.clone()));
    let r = trc_core::poll(settings.clone(), "dev".into(), keys(), Some("imported".into()), signer(), fps).unwrap();
    assert!(r.online && !r.host_name.is_empty(), "{}", r.error);
    // отпечаток под прямым ключом host:port цели за прыжком не годится
    let direct = std::collections::HashMap::from([(format!("127.0.0.1:{port1}"), fp1.clone()), (format!("127.0.0.1:{port2}"), fp2.clone())]);
    match trc_core::poll(settings.clone(), "dev".into(), keys(), Some("imported".into()), signer(), direct) {
        Err(SshError::HostKeyUnknown { trust_key, jump, label, .. }) => assert_eq!((trust_key, jump, label.as_str()), (format!("127.0.0.1:{port1}>127.0.0.1:{port2}"), false, "dev")),
        other => panic!("expected HostKeyUnknown, got {:?}", other.err()),
    }
    let r = trc_core::poll(settings.clone(), "dev".into(), keys(), Some("imported".into()), signer(), std::collections::HashMap::new());
    assert!(matches!(r, Err(SshError::HostKeyUnknown { jump: true, .. })));
    // ключей нет вовсе: понятная фраза, до сети дело не доходит
    let r = trc_core::poll(settings, "dev".into(), vec![], None, signer(), std::collections::HashMap::new()).unwrap();
    assert!(!r.online && r.error.contains("no key"), "{}", r.error);
}

/// Действия на машине: службы со своими командами, отказы. Настоящих служб и контейнеров нет:
/// включение - это `touch` / `rm` файла во временной папке.
#[test]
#[ignore = "needs sshd and ssh-keygen (build container); run: docker/build.sh test"]
fn actions_on_machine() {
    use trc_core::actions::{container_action, machine_actions, service_set, ContainerOp};
    trc_core::lang::pin("en");
    let dir = std::env::temp_dir().join(format!("trc-ssh-actions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = scopeguard(dir.clone());
    let client = dir.join("client");
    keygen(&client);
    let authorized = dir.join("authorized_keys");
    std::fs::copy(dir.join("client.pub"), &authorized).unwrap();
    let (s1, port, host) = start_sshd(&dir, "a", &authorized);
    let _guard = Sshd(vec![s1]);
    let fp = fingerprint_of(&host.with_extension("pub"));
    let me = user();
    let flag = dir.join("flag");
    let (flag_s, work) = (flag.display(), dir.display());
    let settings = format!(
        r#"{{ "machines": {{ "dev": {{ "host": "127.0.0.1", "port": {port}, "user": "{me}", "docker": true,
            "services": {{ "demo": {{ "label": "Demo", "iface": "lo", "toggle": {{ "on": "touch {flag_s}", "off": "rm {flag_s}" }} }},
                           "broken": {{ "label": "Broken", "iface": "lo", "toggle": {{ "on": "exit 7", "off": "exit 7" }} }} }},
            "commands": {{ "hello": {{ "label": "Hello", "run": "echo out; echo err >&2; exit 3" }},
                           "mk": "touch {work}/made", "edit": "sudo vi /etc/hosts" }} }} }} }}"#
    );
    let key = std::fs::read_to_string(&client).unwrap();
    let keys = || vec![PhoneKey { name: "imported".into(), kind: KeyKind::Imported }];
    let fps = || std::collections::HashMap::from([(format!("127.0.0.1:{port}"), fp.clone())]);
    let signer = || Arc::new(NoSigner(key.clone()));
    let exists = |p: &Path| p.exists();

    // список для экрана
    let a = machine_actions(settings.clone(), "dev".into());
    assert_eq!(a.services.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["demo", "broken"]);
    assert_eq!(a.commands.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["hello", "mk", "edit"]);

    // служба: включить, выключить, сбой с кодом
    let set = |id: &str, on: bool| service_set(settings.clone(), "dev".into(), id.into(), on, keys(), Some("imported".into()), signer(), fps()).unwrap();
    let r = set("demo", true);
    assert!(r.ok && r.text == "Demo: on" && exists(&flag), "{}", r.text);
    let r = set("demo", false);
    assert!(r.ok && r.text == "Demo: off" && !exists(&flag), "{}", r.text);
    let r = set("demo", false); // rm несуществующего файла
    assert!(!r.ok && r.code == 1, "{}", r.text);
    let r = set("broken", true);
    assert!(!r.ok && r.code == 7 && r.text.contains("code 7"), "{}", r.text);
    let r = set("nope", true);
    assert!(!r.ok && r.text.contains("no service nope"), "{}", r.text);

    // контейнер: плохое имя и чужое имя отказ до команды; без docker в контейнере сборки - отказ по списку
    let act = |name: &str, op| container_action(settings.clone(), "dev".into(), name.into(), op, keys(), Some("imported".into()), signer(), fps()).unwrap();
    for bad in ["a b", "x;rm -rf /", "$(id)", "-rf", ""] {
        let r = act(bad, ContainerOp::Stop);
        assert!(!r.ok && r.text.contains("invalid container name"), "{bad}: {}", r.text);
    }
    if Command::new("docker").arg("version").output().map(|o| o.status.success()).unwrap_or(false) {
        // docker есть: положительный случай на чужой машине не проверяем, только что неизвестное имя отвергается
        let r = act("trc-no-such-container", ContainerOp::Restart);
        assert!(!r.ok && r.text.contains("not in the machine"), "{}", r.text);
    } else {
        let r = act("web", ContainerOp::Restart);
        assert!(!r.ok && r.code == -1, "{}", r.text);
    }
    // ключ хоста не обходится и для действий
    let r = service_set(settings.clone(), "dev".into(), "demo".into(), true, keys(), Some("imported".into()), signer(), Default::default());
    assert!(matches!(r, Err(SshError::HostKeyUnknown { .. })));
    assert!(!exists(&flag));
}

/// Приёмник вывода терминала для тестов: копит байты и причину закрытия.
#[derive(Default)]
struct Collect {
    data: std::sync::Mutex<Vec<u8>>,
    closed: std::sync::Mutex<Option<String>>,
}
impl trc_core::term::TerminalSink for Collect {
    fn on_data(&self, data: Vec<u8>) {
        self.data.lock().unwrap().extend(data);
    }
    fn on_closed(&self, reason: String) {
        *self.closed.lock().unwrap() = Some(reason);
    }
}
impl Collect {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.data.lock().unwrap()).into_owned()
    }
    fn wait(&self, what: &str, until: impl Fn(&Collect) -> bool) {
        for _ in 0..200 {
            if until(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timeout waiting for {what}; output so far: {:?}, closed: {:?}", self.text(), self.closed.lock().unwrap());
    }
}

fn have(prog: &str) -> bool {
    Command::new("sh").args(["-c", &format!("command -v {prog}")]).output().map(|o| o.status.success()).unwrap_or(false)
}

/// Терминал: оболочка с pty, настроенная команда, размер, отказы; запуск tmux / screen / оболочки - по скрипту.
#[test]
#[ignore = "needs sshd and ssh-keygen (build container); run: docker/build.sh test"]
fn terminal_sessions() {
    use trc_core::term::{terminal_open, TermKind};
    trc_core::lang::pin("en");
    let dir = std::env::temp_dir().join(format!("trc-ssh-term-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = scopeguard(dir.clone());
    let client = dir.join("client");
    keygen(&client);
    let authorized = dir.join("authorized_keys");
    std::fs::copy(dir.join("client.pub"), &authorized).unwrap();
    let (s1, port, host) = start_sshd(&dir, "a", &authorized);
    let _guard = Sshd(vec![s1]);
    let fp = fingerprint_of(&host.with_extension("pub"));
    let me = user();
    let settings = format!(
        r#"{{ "machines": {{ "dev": {{ "host": "127.0.0.1", "port": {port}, "user": "{me}", "docker": true,
            "commands": {{ "hello": {{ "label": "Hello", "run": "echo trc-cmd; tty" }} }} }},
            "nodocker": {{ "host": "127.0.0.1", "port": {port}, "user": "{me}" }} }} }}"#
    );
    let key = std::fs::read_to_string(&client).unwrap();
    let keys = || vec![PhoneKey { name: "imported".into(), kind: KeyKind::Imported }];
    let fps = || std::collections::HashMap::from([(format!("127.0.0.1:{port}"), fp.clone())]);
    #[allow(clippy::result_large_err)]
    let open = |id: &str, kind: TermKind, sink: &Arc<Collect>| terminal_open(settings.clone(), id.into(), kind, 80, 24, keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(), sink.clone());
    let err = |r: Result<Arc<trc_core::term::Terminal>, SshError>| match r {
        Err(SshError::Failed { text }) => text,
        other => panic!("expected Failed, got {:?}", other.err()),
    };

    // 1. терминал машины: ввод доходит, вывод приходит, размер меняется, `exit` закрывает сеанс сам (пустая причина)
    let plain = !have("tmux") && !have("screen");
    let sink = Arc::new(Collect::default());
    let t = open("dev", TermKind::Shell, &sink).unwrap();
    t.write(b"echo trc-$((6*7))\n".to_vec());
    sink.wait("shell output", |c| c.text().contains("trc-42"));
    t.resize(100, 30);
    if plain {
        // в сборочном контейнере нет tmux и screen: запасная оболочка, `stty` видит новый размер
        t.write(b"stty size\n".to_vec());
        sink.wait("window size", |c| c.text().contains("30 100"));
        t.write(b"exit\n".to_vec());
        sink.wait("close", |c| c.closed.lock().unwrap().is_some());
        assert_eq!(sink.closed.lock().unwrap().as_deref(), Some(""));
    } else {
        t.disconnect();
    }

    // 2. настроенная команда идёт в pty и закрывает сеанс своим выводом
    let sink = Arc::new(Collect::default());
    let _t = open("dev", TermKind::Command { id: "hello".into() }, &sink).unwrap();
    sink.wait("command end", |c| c.closed.lock().unwrap().is_some());
    let text = sink.text();
    assert!(text.contains("trc-cmd") && text.contains("/dev/pts/") || text.contains("/dev/tty"), "{text:?}");
    assert_eq!(sink.closed.lock().unwrap().as_deref(), Some(""));

    // 3. `disconnect` не зовёт `on_closed`
    let sink = Arc::new(Collect::default());
    let t = open("dev", TermKind::Shell, &sink).unwrap();
    t.write(b"echo trc-$((7*6))\n".to_vec());
    sink.wait("shell output", |c| c.text().contains("trc-42"));
    t.disconnect();
    std::thread::sleep(Duration::from_millis(500));
    assert!(sink.closed.lock().unwrap().is_none());

    // 4. отказы до сети и по пути: неизвестная команда, плохое имя контейнера, docker не включён, ключ хоста
    let sink = Arc::new(Collect::default());
    assert!(err(open("dev", TermKind::Command { id: "nope".into() }, &sink)).contains("no command nope"));
    for bad in ["a b", "x;rm -rf /", "$(id)", "-rf", ""] {
        assert!(err(open("dev", TermKind::Console { container: bad.into() }, &sink)).contains("invalid container name"), "{bad}");
    }
    assert!(err(open("nodocker", TermKind::Console { container: "web".into() }, &sink)).contains("Docker is not enabled"));
    assert!(!err(open("dev", TermKind::Console { container: "trc-no-such-container".into() }, &sink)).is_empty());
    assert!(err(terminal_open(settings.clone(), "dev".into(), TermKind::Shell, 0, 24, keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(), sink.clone())).contains("out of range"));
    let r = terminal_open(settings.clone(), "dev".into(), TermKind::Shell, 80, 24, keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), Default::default(), sink.clone());
    assert!(matches!(r, Err(SshError::HostKeyUnknown { .. })));
    assert!(sink.text().is_empty());

    // 5. запуск: tmux, иначе screen, иначе оболочка пользователя (поддельные программы в PATH)
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = |name: &str| {
        let f = bin.join(name);
        std::fs::write(&f, format!("#!/bin/sh\necho {name} \"$@\"\n")).unwrap();
        Command::new("chmod").arg("755").arg(&f).status().unwrap();
    };
    let launch = |path: &str| {
        let o = Command::new("sh").args(["-c", trc_core::term::LAUNCHER]).env("PATH", path).env("SHELL", bin.join("myshell")).output().unwrap();
        String::from_utf8(o.stdout).unwrap()
    };
    fake("myshell");
    let base = format!("{}:/usr/bin:/bin", bin.display());
    if plain {
        assert_eq!(launch(&base), "myshell -l\n");
        fake("screen");
        assert_eq!(launch(&base), "screen -xRR -S trc\n");
        fake("tmux");
        assert_eq!(launch(&base), "tmux new -A -s trc\n");
    }
}

/// Поставщик без аппаратных ключей: подписывать не должен, импортированный ключ отдаёт из PEM.
struct NoSigner(String);
impl KeySigner for NoSigner {
    fn sign(&self, _: String, _: Vec<u8>) -> Result<Vec<u8>, SshError> {
        panic!("no hardware key expected")
    }
    fn load(&self, _: String) -> Result<ImportedKey, SshError> {
        Ok(ImportedKey { pem: self.0.clone(), passphrase: None })
    }
}

/// Программный «Keystore»: подписывает ключом P-256 и отдаёт DER, как Android; импортированный ключ - из PEM.
struct SoftSigner(Vec<(String, p256::ecdsa::SigningKey)>, String);
impl KeySigner for SoftSigner {
    fn load(&self, _: String) -> Result<ImportedKey, SshError> {
        Ok(ImportedKey { pem: self.1.clone(), passphrase: None })
    }
    fn sign(&self, name: String, data: Vec<u8>) -> Result<Vec<u8>, SshError> {
        use p256::ecdsa::signature::Signer;
        let (_, k) = self.0.iter().find(|(n, _)| *n == name).ok_or(SshError::Failed { text: "no such key".into() })?;
        let sig: p256::ecdsa::Signature = k.sign(&data);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

/// Блок открытого ключа так, как его строит приложение: string alg, string curve, string точка (0x04||X||Y).
fn blob_from_point(q: &[u8]) -> Vec<u8> {
    let mut o = Vec::new();
    for part in [&b"ecdsa-sha2-nistp256"[..], b"nistp256", q] {
        o.extend((part.len() as u32).to_be_bytes());
        o.extend(part);
    }
    o
}

/// Ключ ECDSA P-256 от ssh-keygen: (программный ключ, открытая строка `ssh-keygen -y`, блок из точки).
fn ecdsa_key(file: &Path) -> (p256::ecdsa::SigningKey, String, Vec<u8>) {
    let st = Command::new("ssh-keygen").args(["-q", "-t", "ecdsa", "-b", "256", "-N", "", "-C", "trc-test", "-f"]).arg(file).status().unwrap();
    assert!(st.success());
    let pk = russh::keys::decode_secret_key(&std::fs::read_to_string(file).unwrap(), None).unwrap();
    let russh::keys::ssh_key::private::KeypairData::Ecdsa(russh::keys::ssh_key::private::EcdsaKeypair::NistP256 { private, public }) = pk.key_data().clone() else { panic!("not P-256") };
    let sk = p256::ecdsa::SigningKey::from_slice(private.as_slice()).unwrap();
    let y = Command::new("ssh-keygen").arg("-y").arg("-f").arg(file).output().unwrap();
    let line = String::from_utf8(y.stdout).unwrap().split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    (sk, line, blob_from_point(public.as_bytes()))
}

#[test]
#[ignore = "needs sshd and ssh-keygen (build container); run: docker/build.sh test"]
fn ecdsa_external_signer() {
    trc_core::lang::pin("en");
    let dir = std::env::temp_dir().join(format!("trc-ssh-ecdsa-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = scopeguard(dir.clone());

    let (hw, hw_line, hw_blob) = ecdsa_key(&dir.join("hw"));
    let (other, _, other_blob) = ecdsa_key(&dir.join("other"));
    // наш блок открытого ключа даёт ту же строку, что `ssh-keygen -y`
    let ours = russh::keys::ssh_key::PublicKey::from_bytes(&hw_blob).unwrap().to_openssh().unwrap();
    assert_eq!(ours, hw_line);

    let (ed, ed_pub) = (dir.join("ed"), dir.join("ed.pub"));
    keygen(&ed);
    let soft = Arc::new(SoftSigner(vec![("Work".into(), hw), ("stranger".into(), other)], std::fs::read_to_string(&ed).unwrap()));
    // на машине a доверен только ECDSA-ключ, на b только ed25519
    let (auth_a, auth_b) = (dir.join("auth_a"), dir.join("auth_b"));
    std::fs::copy(dir.join("hw.pub"), &auth_a).unwrap();
    std::fs::copy(&ed_pub, &auth_b).unwrap();
    let (s1, port_a, host_a) = start_sshd(&dir, "a", &auth_a);
    let (s2, port_b, host_b) = start_sshd(&dir, "b", &auth_b);
    let _guard = Sshd(vec![s1, s2]);
    let (fpa, fpb) = (fingerprint_of(&host_a.with_extension("pub")), fingerprint_of(&host_b.with_extension("pub")));
    let me = user();

    // 1. транспорт напрямую: подпись снаружи, вход проходит; чужая подпись - «ключ не принят»
    let ta = Target { label: "m".into(), host: "127.0.0.1".into(), port: port_a, user: me.clone() };
    let ext = |name: &str, blob: &[u8]| {
        let (s, n) = (soft.clone(), name.to_string());
        Auth::External { public: blob.to_vec(), sign: Arc::new(move |d| s.sign(n.clone(), d).map_err(|e| e.to_string())) }
    };
    let s = Session::connect(&ta, &ext("Work", &hw_blob), Some(&fpa), None).unwrap();
    assert_eq!(s.exec("echo ecdsa", None, Duration::from_secs(10), 1000).out, "ecdsa\n");
    s.close();
    // открытый ключ чужой, подпись нашего: sshd подпись отвергает
    match Session::connect(&ta, &ext("Work", &other_blob), Some(&fpa), None) {
        Err(SshError::Failed { text }) => assert!(text.contains("not accepted"), "{text}"),
        other => panic!("expected Failed, got {:?}", other.err()),
    }

    // 2. poll(): ключ выбирается по имени из `identity`, иначе по умолчанию
    let keys = || {
        vec![
            PhoneKey { name: "Imported".into(), kind: KeyKind::Imported },
            PhoneKey { name: "Work".into(), kind: KeyKind::Hardware { public_blob: hw_blob.clone() } },
        ]
    };
    let settings = format!(
        r#"{{ "keys": {{ "work": "{}" }}, "machines": {{
            "a": {{ "host": "127.0.0.1", "port": {port_a}, "user": "{me}", "identity": "work" }},
            "b": {{ "host": "127.0.0.1", "port": {port_b}, "user": "{me}" }},
            "wrong": {{ "host": "127.0.0.1", "port": {port_b}, "user": "{me}", "identity": "work" }} }} }}"#,
        dir.join("hw").display()
    );
    let fps = std::collections::HashMap::from([(format!("127.0.0.1:{port_a}"), fpa), (format!("127.0.0.1:{port_b}"), fpb)]);
    let run = |id: &str| trc_core::poll(settings.clone(), id.into(), keys(), Some("imported".into()), soft.clone(), fps.clone()).unwrap();
    let r = run("a");
    assert!(r.online, "a: {}", r.error);
    let r = run("b");
    assert!(r.online, "b: {}", r.error);
    // машина b доверяет только ed25519, а для identity "work" берётся ECDSA: отказ
    let r = run("wrong");
    assert!(!r.online && r.error.contains("not accepted"), "{}", r.error);
}

struct Sink(std::sync::Mutex<Vec<u8>>);
impl trc_core::files::phone::ByteSink for Sink {
    fn write(&self, data: Vec<u8>) -> Result<(), SshError> {
        self.0.lock().unwrap().extend(data);
        Ok(())
    }
}
/// Источник байт для загрузки: `data`, не больше `max` за раз; после `stop_after` байт просит отмену.
struct Src(std::sync::Mutex<std::io::Cursor<Vec<u8>>>);
impl trc_core::files::phone::ByteSource for Src {
    fn read(&self, max: u32) -> Result<Vec<u8>, SshError> {
        use std::io::Read;
        let mut b = vec![0u8; max as usize];
        let n = self.0.lock().unwrap().read(&mut b).unwrap();
        b.truncate(n);
        Ok(b)
    }
}
/// Наблюдатель: ход в `.0`; `.1` - после скольки опросов `cancelled` просить отмену (0 - никогда), `.2` - число опросов.
struct Obs(std::sync::atomic::AtomicU64, u64, std::sync::atomic::AtomicU64);
impl trc_core::files::phone::TransferObserver for Obs {
    fn progress(&self, done: u64, _: u64) {
        self.0.store(done, std::sync::atomic::Ordering::SeqCst);
    }
    fn cancelled(&self) -> bool {
        self.2.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1 > self.1 && self.1 != 0
    }
}

#[test]
#[ignore = "needs sshd and ssh-keygen (build container); run: docker/build.sh test"]
#[allow(clippy::result_large_err)]
fn files_on_machine() {
    use trc_core::files::phone::*;
    trc_core::lang::pin("en");
    let dir = std::env::temp_dir().join(format!("trc-ssh-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = scopeguard(dir.clone());
    let client = dir.join("client");
    keygen(&client);
    let authorized = dir.join("authorized_keys");
    std::fs::copy(dir.join("client.pub"), &authorized).unwrap();
    let (s1, port, host) = start_sshd(&dir, "a", &authorized);
    let _guard = Sshd(vec![s1]);
    let fp = fingerprint_of(&host.with_extension("pub"));
    let me = user();
    let settings = format!(r#"{{ "machines": {{ "dev": {{ "host": "127.0.0.1", "port": {port}, "user": "{me}", "docker": true }} }} }}"#);
    let key = std::fs::read_to_string(&client).unwrap();
    let keys = || vec![PhoneKey { name: "imported".into(), kind: KeyKind::Imported }];
    let fps = || std::collections::HashMap::from([(format!("127.0.0.1:{port}"), fp.clone())]);
    let signer = || Arc::new(NoSigner(key.clone()));
    let work = dir.join("work 'q' $x");
    std::fs::create_dir_all(&work).unwrap();
    let w = work.display().to_string();
    macro_rules! call {
        ($f:ident $(, $a:expr)*) => { trc_core::files::phone::$f(settings.clone(), "dev".into(), FilesTarget::Machine, keys(), Some("imported".into()), signer(), fps() $(, $a)*) };
    }
    let err = |r: Result<(), SshError>| r.unwrap_err().to_string();

    // домашняя папка и содержимое
    let home = call!(files_list, "~".into()).unwrap();
    assert!(home.path.starts_with('/'));
    std::fs::write(work.join("b.txt"), "hello").unwrap();
    std::fs::create_dir(work.join("sub")).unwrap();
    let l = call!(files_list, w.clone()).unwrap();
    assert_eq!(l.path, w);
    assert_eq!(l.entries.iter().map(|e| (e.name.as_str(), e.kind == FileKind::Dir)).collect::<Vec<_>>(), [("sub", true), ("b.txt", false)]);
    assert_eq!(l.entries[1].size, 5);

    // mkdir, rename, delete (с пробелами и кавычками в именах)
    call!(files_mkdir, w.clone(), "new 'dir' $y".into()).unwrap();
    assert!(work.join("new 'dir' $y").is_dir());
    call!(files_rename, w.clone(), "new 'dir' $y".into(), "moved".into()).unwrap();
    assert!(work.join("moved").is_dir() && !work.join("new 'dir' $y").exists());
    assert!(err(call!(files_rename, w.clone(), "moved".into(), "sub".into())).contains("already taken"), "занятое имя не затирается");
    call!(files_delete, w.clone(), "moved".into(), false).unwrap();
    std::fs::write(work.join("sub").join("f"), "x").unwrap();
    assert!(call!(files_delete, w.clone(), "sub".into(), false).is_err(), "непустая папка без all не удаляется");
    call!(files_delete, w.clone(), "sub".into(), true).unwrap();
    assert!(!work.join("sub").exists());

    // запись и чтение
    let f = format!("{w}/e.txt");
    call!(files_write, f.clone(), "строка 1\nline 2\n".as_bytes().to_vec()).unwrap();
    let t = call!(files_read, f.clone(), 1 << 20).unwrap();
    assert_eq!((t.text.as_str(), t.truncated), ("строка 1\nline 2\n", false));
    assert!(call!(files_read, f.clone(), 4).unwrap().truncated);
    std::fs::write(work.join("bin"), [0u8, 1, 2]).unwrap();
    assert!(call!(files_read, format!("{w}/bin"), 100).unwrap_err().to_string().contains("not a text file"));
    assert!(call!(files_read, w.clone(), 100).is_err(), "папка - не файл");

    // недопустимые имена и пути: отказ до сети
    for bad in ["../x", "/abs", "a\nb", "a\0b", "..", ""] {
        assert!(call!(files_mkdir, w.clone(), bad.into()).is_err(), "{bad:?}");
        assert!(call!(files_rename, w.clone(), "e.txt".into(), bad.into()).is_err(), "{bad:?}");
        assert!(call!(files_delete, w.clone(), bad.into(), true).is_err(), "{bad:?}");
    }
    assert!(call!(files_list, "rel/path".into()).is_err() && call!(files_list, "/a\nb".into()).is_err());
    assert!(call!(files_delete, "/".into(), "etc".into(), true).is_err(), "корень целиком не удаляется");

    // загрузка и скачивание нескольких МиБ, ход идёт
    let big: Vec<u8> = (0..5_000_000u32).map(|i| (i % 251) as u8).collect();
    let obs = || Arc::new(Obs(Default::default(), 0, Default::default()));
    let up = |name: &str, data: &[u8], o: Arc<Obs>| call!(files_upload, w.clone(), name.into(), data.len() as u64, Arc::new(Src(std::sync::Mutex::new(std::io::Cursor::new(data.to_vec())))), o);
    let o = obs();
    up("big.bin", &big, o.clone()).unwrap();
    assert_eq!(std::fs::read(work.join("big.bin")).unwrap(), big);
    assert_eq!(o.0.load(std::sync::atomic::Ordering::SeqCst), big.len() as u64);
    let sink = Arc::new(Sink(Default::default()));
    let n = call!(files_download, format!("{w}/big.bin"), sink.clone(), obs()).unwrap();
    assert_eq!((n, sink.0.lock().unwrap().as_slice()), (big.len() as u64, big.as_slice()));
    // существующий файл заменяется целиком
    up("big.bin", b"short", obs()).unwrap();
    assert_eq!(std::fs::read(work.join("big.bin")).unwrap(), b"short");
    // папку на месте файла не заменить
    std::fs::create_dir(work.join("isdir")).unwrap();
    assert!(up("isdir", b"x", obs()).is_err() && work.join("isdir").is_dir());
    let parts = |d: &Path| std::fs::read_dir(d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).count();
    assert_eq!(parts(&work), 0, "временный файл убран после сбоя");

    // отмена посреди загрузки: цели нет, временного файла нет
    let r = up("cancelled.bin", &big, Arc::new(Obs(Default::default(), 20, Default::default())));
    assert!(r.is_err() && !work.join("cancelled.bin").exists() && parts(&work) == 0, "{r:?}");
    // отмена посреди скачивания
    let sink = Arc::new(Sink(Default::default()));
    std::fs::write(work.join("big2.bin"), &big).unwrap();
    assert!(call!(files_download, format!("{w}/big2.bin"), sink.clone(), Arc::new(Obs(Default::default(), 20, Default::default()))).is_err());
    assert!(sink.0.lock().unwrap().len() < big.len());
    // не обычный файл не скачивается
    assert!(call!(files_download, "/dev/zero".into(), sink.clone(), obs()).is_err());

    // папка целиком (нужен tar на машине)
    if have("tar") {
        let tree = work.join("tree");
        std::fs::create_dir_all(tree.join("in/deep")).unwrap();
        std::fs::write(tree.join("a.txt"), "a").unwrap();
        std::fs::write(tree.join("in/deep/b.bin"), &big).unwrap();
        std::os::unix::fs::symlink("/etc", tree.join("link")).unwrap();
        let into = dir.join("got");
        let r = call!(files_download_folder, w.clone(), "tree".into(), into.display().to_string(), obs()).unwrap();
        assert_eq!((r.files, r.skipped), (2, 1), "{}", r.warning);
        assert_eq!(std::fs::read(PathBuf::from(&r.path).join("in/deep/b.bin")).unwrap(), big);
        assert!(!PathBuf::from(&r.path).join("link").exists());
        assert!(call!(files_download_folder, w.clone(), "..".into(), into.display().to_string(), obs()).is_err());
        assert!(call!(files_download_folder, w.clone(), "nope".into(), into.display().to_string(), obs()).is_err());
        assert_eq!(std::fs::read_dir(&into).unwrap().count(), 1, "от неудачной попытки папок не осталось");
    }

    // ключ хоста не обходится
    let r = trc_core::files::phone::files_list(settings.clone(), "dev".into(), FilesTarget::Machine, keys(), Some("imported".into()), signer(), Default::default(), "~".into());
    assert!(matches!(r, Err(SshError::HostKeyUnknown { .. })));
    // контейнер: плохое имя и чужое имя - отказ
    let c = |n: &str| trc_core::files::phone::files_list(settings.clone(), "dev".into(), FilesTarget::Container { name: n.into() }, keys(), Some("imported".into()), signer(), fps(), "~".into());
    for bad in ["a b", "$(id)", "-rf", ""] {
        assert!(c(bad).unwrap_err().to_string().contains("invalid container name"), "{bad}");
    }
    assert!(c("trc-no-such-container").is_err());
}

/// Пул соединений: одно соединение на машину, переподключение, смена отпечатка, close_all, простой.
#[test]
#[ignore = "needs sshd and ssh-keygen (build container); run: docker/build.sh test"]
fn session_pool() {
    trc_core::lang::pin("en");
    let dir = std::env::temp_dir().join(format!("trc-ssh-pool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = scopeguard(dir.clone());
    let client = dir.join("client");
    keygen(&client);
    let authorized = dir.join("authorized_keys");
    std::fs::copy(dir.join("client.pub"), &authorized).unwrap();
    let (s1, port, host) = start_sshd(&dir, "a", &authorized);
    let sshd_pid = s1.id();
    let _guard = Sshd(vec![s1]);
    let fp = fingerprint_of(&host.with_extension("pub"));
    let log = dir.join("sshd_a.log");
    let settings = format!(r#"{{ "machines": {{ "pool": {{ "host": "127.0.0.1", "port": {port}, "user": "{}" }} }} }}"#, user());
    let key = std::fs::read_to_string(&client).unwrap();
    let keys = || vec![PhoneKey { name: "imported".into(), kind: KeyKind::Imported }];
    let fps = |f: &str| std::collections::HashMap::from([(format!("127.0.0.1:{port}"), f.to_string())]);
    #[allow(clippy::result_large_err)]
    let poll = |f: &str| trc_core::poll(settings.clone(), "pool".into(), keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(f));
    // сколько раз sshd принял вход и сколько раз соединение закрылось (клиент попрощался)
    let count = |what: &str| {
        std::thread::sleep(Duration::from_millis(400));
        std::fs::read_to_string(&log).unwrap().matches(what).count()
    };

    // 1. два опроса подряд - одно соединение
    assert!(poll(&fp).unwrap().online);
    assert!(poll(&fp).unwrap().online);
    assert_eq!(count("Accepted publickey"), 1);

    // 2. соединение оборвали на стороне сервера: следующий опрос переподключается сам
    // монитор соединения - прямой потомок демона: без него обрывается и сам сеанс
    assert!(Command::new("pkill").args(["-9", "-P", &sshd_pid.to_string()]).status().unwrap().success());
    let r = poll(&fp).unwrap();
    assert!(r.online, "{}", r.error);
    assert_eq!(count("Accepted publickey"), 2);

    // 3. другой ожидаемый отпечаток обходит пул: HostKeyChanged, вход не выполнялся
    match poll("SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA") {
        Err(SshError::HostKeyChanged { got, .. }) => assert_eq!(got, fp),
        other => panic!("expected HostKeyChanged, got {:?}", other.err()),
    }
    assert!(matches!(trc_core::poll(settings.clone(), "pool".into(), keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), Default::default()), Err(SshError::HostKeyUnknown { .. })));
    assert_eq!(count("Accepted publickey"), 2);
    assert!(poll(&fp).unwrap().online); // верный отпечаток по-прежнему идёт по старому соединению
    assert_eq!(count("Accepted publickey"), 2);

    // 4. close_all закрывает соединение; следующий опрос - новое
    let closed = count("Received disconnect");
    trc_core::sessions_close_all();
    assert_eq!(count("Received disconnect"), closed + 1);
    assert!(poll(&fp).unwrap().online);
    assert_eq!(count("Accepted publickey"), 3);
    // session_forget той же машины - то же самое
    trc_core::session_forget("pool".into());
    assert!(poll(&fp).unwrap().online);
    assert_eq!(count("Accepted publickey"), 4);

    // 5. простой: соединение закрывается само
    let closed = count("Received disconnect");
    trc_core::transport::set_idle_timeout(Duration::from_millis(500));
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(count("Received disconnect"), closed + 1);
    trc_core::transport::set_idle_timeout(Duration::from_secs(300));
    assert!(poll(&fp).unwrap().online);
    assert_eq!(count("Accepted publickey"), 5);
    trc_core::sessions_close_all();
}

#[test]
#[ignore = "needs sshd and ssh-keygen (build container); run: docker/build.sh test"]
fn kubernetes_through_machine() {
    trc_core::lang::pin("en");
    let dir = std::env::temp_dir().join(format!("trc-ssh-kube-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = scopeguard(dir.clone());
    let client = dir.join("client");
    keygen(&client);
    let authorized = dir.join("authorized_keys");
    std::fs::copy(dir.join("client.pub"), &authorized).unwrap();
    let (s1, port, host) = start_sshd(&dir, "a", &authorized);
    let _guard = Sshd(vec![s1]);
    let fp = fingerprint_of(&host.with_extension("pub"));
    let log = dir.join("sshd_a.log");
    let api = kube_server::start();
    let kubeconfig = kube_server::kubeconfig(api.port, &api.ca_pem, kube_server::TOKEN, "");
    let me = user();
    let settings = |via: &str| format!(r#"{{ "machines": {{ "gw": {{ "host": "127.0.0.1", "port": {port}, "user": "{me}" }} }},
        "clusters": {{ "shop": {{ "kubeconfig": "/none", "via": "{via}", "namespaces": {{ "shop-api": [] }} }} }} }}"#);
    let key = std::fs::read_to_string(&client).unwrap();
    let keys = || vec![PhoneKey { name: "imported".into(), kind: KeyKind::Imported }];
    let fps = |f: &str| std::collections::HashMap::from([(format!("127.0.0.1:{port}"), f.to_string())]);
    #[allow(clippy::result_large_err)]
    let pods = |via: &str, f: &str| trc_core::kube_api::cluster_pods(settings(via), "shop".into(), kubeconfig.clone(), None, keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(f));

    // через машину: вход один, запрос к серверу API прошёл по каналу direct-tcpip; второй опрос - то же соединение
    let a = pods("gw", &fp).unwrap();
    assert!(a.error.is_empty(), "{}", a.error);
    assert_eq!(a.pods.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["job-x", "web-1"]);
    assert_eq!(pods("gw", &fp).unwrap().pods.len(), 2);
    assert_eq!(api.log.lock().unwrap().iter().filter(|l| l.as_str() == "GET /api/v1/namespaces/shop-api/pods").count(), 2);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(std::fs::read_to_string(&log).unwrap().matches("Accepted publickey").count(), 1);
    // журнал и удаление идут тем же путём
    let (settings_text, ctx) = (settings("gw"), None::<String>);
    let line = trc_core::kube_api::cluster_pod_log(settings_text.clone(), "shop".into(), kubeconfig.clone(), ctx.clone(), "shop-api".into(), "web-1".into(), "app".into(), 200, keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(&fp)).unwrap();
    assert!(line.starts_with("line one"));
    trc_core::kube_api::cluster_pod_delete(settings_text, "shop".into(), kubeconfig.clone(), ctx, "shop-api".into(), "web-1".into(), kube_server::WEB_UID.into(), keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(&fp)).unwrap();
    assert!(api.log.lock().unwrap().iter().any(|l| l.starts_with("DELETE ")));
    // консоль и файлы пода: exec по WebSocket идёт тем же каналом через машину
    {
        use trc_core::files::phone::{files_list, FilesTarget};
        let pod_dir = dir.join("pod-files");
        std::fs::create_dir_all(&pod_dir).unwrap();
        std::fs::write(pod_dir.join("via.txt"), "x").unwrap();
        let target = || FilesTarget::Pod { cluster: "shop".into(), kubeconfig: kubeconfig.clone(), context: None, namespace: "shop-api".into(), pod: "web-1".into(), container: "app".into() };
        let l = files_list(settings("gw"), String::new(), target(), keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(&fp), pod_dir.display().to_string()).unwrap();
        assert_eq!(l.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["via.txt"]);
        assert!(api.log.lock().unwrap().iter().any(|l| l.contains("/pods/web-1/exec?")));
        #[derive(Default)]
        struct Out(std::sync::Mutex<Vec<u8>>);
        impl trc_core::term::TerminalSink for Out {
            fn on_data(&self, d: Vec<u8>) {
                self.0.lock().unwrap().extend(d);
            }
            fn on_closed(&self, _: String) {}
        }
        let out = Arc::new(Out::default());
        let kind = trc_core::term::TermKind::PodConsole { cluster: "shop".into(), kubeconfig: kubeconfig.clone(), context: None, namespace: "shop-api".into(), pod: "web-1".into(), container: "app".into() };
        let t = trc_core::term::terminal_open(settings("gw"), String::new(), kind, 80, 24, keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(&fp), out.clone()).unwrap();
        t.write(b"echo via-$((6*7))\n".to_vec());
        for _ in 0..100 {
            if String::from_utf8_lossy(&out.0.lock().unwrap()).contains("via-42") {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(String::from_utf8_lossy(&out.0.lock().unwrap()).contains("via-42"));
        t.disconnect();
    }

    // неизвестный ключ хоста машины - ошибка для вопроса о доверии, а не прямой вход
    assert!(matches!(trc_core::kube_api::cluster_pods(settings("gw"), "shop".into(), kubeconfig.clone(), None, keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), Default::default()), Err(SshError::HostKeyUnknown { .. })));
    // машины нет в настройках: ошибка в строке кластера, прямого соединения не будет (сервер API рядом и ответил бы)
    let before = api.log.lock().unwrap().len();
    let a = pods("nowhere", &fp).unwrap();
    assert!(a.pods.is_empty() && a.error.contains("is not in the settings") && a.error.contains("nowhere"), "{}", a.error);
    // кластера нет, kubeconfig не импортирован
    assert!(trc_core::kube_api::cluster_pods(settings("gw"), "other".into(), kubeconfig.clone(), None, keys(), None, Arc::new(NoSigner(key.clone())), fps(&fp)).unwrap().error.contains("not in the settings"));
    let a = trc_core::kube_api::cluster_pods(settings("gw"), "shop".into(), String::new(), None, keys(), Some("imported".into()), Arc::new(NoSigner(key.clone())), fps(&fp)).unwrap();
    assert!(a.error.contains("Import the kubeconfig"), "{}", a.error);
    assert_eq!(api.log.lock().unwrap().len(), before);
    // пул общий для всех тестов процесса: закрываем только свою машину
    trc_core::session_forget("gw".into());
}

/// Стирает временную папку при выходе из теста.
fn scopeguard(dir: PathBuf) -> impl Drop {
    struct G(PathBuf);
    impl Drop for G {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    G(dir)
}

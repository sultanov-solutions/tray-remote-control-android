//! Интеграционный тест транспорта: временный sshd на 127.0.0.1 внутри контейнера сборки, настоящих
//! машин нет. Запускается явно (`docker/build.sh test` добавляет `--include-ignored`), нужны `sshd` и `ssh-keygen`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use trc_core::transport::{poll_machine, Auth, Session, SshError, Target};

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
    let t1 = Target { host: "127.0.0.1".into(), port: port1, user: me.clone() };
    let t2 = Target { host: "127.0.0.1".into(), port: port2, user: me.clone() };
    let auth = Auth { key: std::fs::read(&client).unwrap(), passphrase: None };

    // отпечаток для диалога «доверять?»
    assert_eq!(trc_core::transport::host_fingerprint("127.0.0.1", port1).unwrap(), fp1);

    // 1. нет ожидаемого отпечатка: HostKeyUnknown с тем же отпечатком, что печатает ssh-keygen
    match Session::connect(&t1, &auth, None, None) {
        Err(SshError::HostKeyUnknown { fingerprint, .. }) => assert_eq!(fingerprint, fp1),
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
    let bad = Auth { key: std::fs::read(&other).unwrap(), passphrase: None };
    match Session::connect(&t1, &bad, Some(&fp1), None) {
        Err(SshError::Failed { text }) => assert!(text.contains("not accepted"), "{text}"),
        other => panic!("expected Failed, got {:?}", other.err()),
    }
    // порт закрыт
    let closed = Target { host: "127.0.0.1".into(), port: free_port(), user: me.clone() };
    match Session::connect(&closed, &auth, Some(&fp1), None) {
        Err(SshError::Failed { text }) => assert!(text.contains("closed"), "{text}"),
        other => panic!("expected Failed, got {:?}", other.err()),
    }

    // 6. через машину-прыжок (direct-tcpip); у прыжка свои правила ключа хоста
    let jump = (t1.clone(), auth.clone(), Some(fp1.clone()));
    let s = Session::connect(&t2, &auth, Some(&fp2), Some(&jump)).unwrap();
    assert_eq!(s.exec("echo via-jump", None, Duration::from_secs(10), 1000).out, "via-jump\n");
    let wrong_jump = (t1.clone(), auth.clone(), None);
    assert!(matches!(Session::connect(&t2, &auth, Some(&fp2), Some(&wrong_jump)), Err(SshError::HostKeyUnknown { .. })));
    // ключ целевого хоста за прыжком тоже проверяется
    assert!(matches!(Session::connect(&t2, &auth, Some(&fp1), Some(&jump)), Err(SshError::HostKeyChanged { .. })));
    drop(s);

    // 7. функция для приложения: настройки -> результат первого экрана
    let settings = format!(
        r#"{{ "machines": {{ "gate": {{ "host": "127.0.0.1", "port": {port1}, "user": "{me}" }}, "dev": {{ "host": "127.0.0.1", "port": {port2}, "user": "{me}", "jump": "gate" }} }} }}"#
    );
    let key = std::fs::read_to_string(&client).unwrap();
    let fps = std::collections::HashMap::from([(format!("127.0.0.1:{port1}"), fp1.clone()), (format!("127.0.0.1:{port2}"), fp2.clone())]);
    let r = trc_core::poll(settings.clone(), "dev".into(), key.clone(), None, fps).unwrap();
    assert!(r.online && !r.host_name.is_empty(), "{}", r.error);
    let r = trc_core::poll(settings, "dev".into(), key, None, std::collections::HashMap::new());
    assert!(matches!(r, Err(SshError::HostKeyUnknown { .. })));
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

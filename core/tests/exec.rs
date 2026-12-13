//! Консоль и файлы пода через exec по WebSocket против поддельного сервера API (HTTPS на 127.0.0.1):
//! сервер запускает полученную команду через `sh -c` здесь же и говорит кадрами v5 (или только v4).
//! Через машину по SSH - см. `kubernetes_through_machine` в `ssh.rs`.

#![allow(clippy::result_large_err)] // SshError большой, как и везде в ядре

mod kube_server;

use kube_server::{kubeconfig, start, TOKEN};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use trc_core::files::phone::*;
use trc_core::term::{terminal_open, TermKind, TerminalSink};
use trc_core::transport::SshError;
use trc_core::{ImportedKey, KeySigner};

struct NoSigner;
impl KeySigner for NoSigner {
    fn sign(&self, _: String, _: Vec<u8>) -> Result<Vec<u8>, SshError> {
        panic!("no key expected")
    }
    fn load(&self, _: String) -> Result<ImportedKey, SshError> {
        panic!("no key expected")
    }
}

#[derive(Default)]
struct Collect {
    data: Mutex<Vec<u8>>,
    closed: Mutex<Option<String>>,
}
impl TerminalSink for Collect {
    fn on_data(&self, data: Vec<u8>) {
        self.data.lock().unwrap().extend(data);
    }
    fn on_closed(&self, reason: String) {
        *self.closed.lock().unwrap() = Some(reason);
    }
}
impl Collect {
    fn wait(&self, what: &str, until: impl Fn(&Collect) -> bool) {
        for _ in 0..200 {
            if until(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timeout waiting for {what}; output: {:?}", String::from_utf8_lossy(&self.data.lock().unwrap()));
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.data.lock().unwrap()).into_owned()
    }
}

struct Sink(Mutex<Vec<u8>>);
impl ByteSink for Sink {
    fn write(&self, data: Vec<u8>) -> Result<(), SshError> {
        self.0.lock().unwrap().extend(data);
        Ok(())
    }
}
struct Src(Mutex<std::io::Cursor<Vec<u8>>>);
impl ByteSource for Src {
    fn read(&self, max: u32) -> Result<Vec<u8>, SshError> {
        use std::io::Read;
        let mut b = vec![0u8; max as usize];
        let n = self.0.lock().unwrap().read(&mut b).unwrap();
        b.truncate(n);
        Ok(b)
    }
}
struct Obs;
impl TransferObserver for Obs {
    fn progress(&self, _: u64, _: u64) {}
    fn cancelled(&self) -> bool {
        false
    }
}

const SETTINGS: &str = r#"{ "clusters": { "shop": { "kubeconfig": "/none", "namespaces": { "shop-api": [] } } } }"#;

fn pod(srv: &kube_server::Server, ns: &str, name: &str) -> FilesTarget {
    FilesTarget::Pod { cluster: "shop".into(), kubeconfig: kubeconfig(srv.port, &srv.ca_pem, TOKEN, ""), context: None, namespace: ns.into(), pod: name.into(), container: "app".into() }
}

fn err<T>(r: Result<T, SshError>) -> String {
    match r {
        Err(SshError::Failed { text }) => text,
        Err(e) => panic!("unexpected {e:?}"),
        Ok(_) => panic!("expected an error"),
    }
}

#[test]
fn pod_console_echo_resize_exit() {
    trc_core::lang::pin("en");
    let srv = start();
    let open = |sink: &Arc<Collect>| {
        let kind = TermKind::PodConsole { cluster: "shop".into(), kubeconfig: kubeconfig(srv.port, &srv.ca_pem, TOKEN, ""), context: None, namespace: "shop-api".into(), pod: "web-1".into(), container: "app".into() };
        terminal_open(SETTINGS.into(), String::new(), kind, 80, 24, vec![], None, Arc::new(NoSigner), Default::default(), sink.clone())
    };
    // v5: ввод доходит, вывод приходит, размер окна передан (сразу и после resize), код выхода - конец сеанса
    let sink = Arc::new(Collect::default());
    let t = open(&sink).unwrap();
    t.write(b"echo trc-$((6*7))\n".to_vec());
    sink.wait("echo", |c| c.text().contains("trc-42"));
    t.resize(100, 30);
    for _ in 0..100 {
        if srv.resizes.lock().unwrap().len() >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*srv.resizes.lock().unwrap(), [r#"{"Width":80,"Height":24}"#, r#"{"Width":100,"Height":30}"#]);
    t.write(b"exit 3\n".to_vec());
    sink.wait("close", |c| c.closed.lock().unwrap().is_some());
    assert_eq!(sink.closed.lock().unwrap().as_deref(), Some(""));
    assert!(srv.log.lock().unwrap().iter().any(|l| l.starts_with("GET /api/v1/namespaces/shop-api/pods/web-1/exec?container=app&command=sh&command=-c&command=") && l.contains("&stdin=true&stdout=true&stderr=false&tty=true")));

    // v4 для консоли годится: конец ввода ей не нужен; `disconnect` не зовёт on_closed
    srv.v4_only.store(true, Ordering::SeqCst);
    let sink = Arc::new(Collect::default());
    let t = open(&sink).unwrap();
    t.write(b"echo trc-$((7*6))\n".to_vec());
    sink.wait("echo on v4", |c| c.text().contains("trc-42"));
    t.disconnect();
    std::thread::sleep(Duration::from_millis(300));
    assert!(sink.closed.lock().unwrap().is_none());

    // плохие и неизвестные имена не доходят до exec (под вне фильтров настроек известен: телефон его показывает)
    let before = srv.log.lock().unwrap().len();
    for (ns, name) in [("Shop", "web-1"), ("shop-api", "../x"), ("shop-api", "web-9"), ("shop-other", "db-0")] {
        let kind = TermKind::PodConsole { cluster: "shop".into(), kubeconfig: kubeconfig(srv.port, &srv.ca_pem, TOKEN, ""), context: None, namespace: ns.into(), pod: name.into(), container: "app".into() };
        let e = err(terminal_open(SETTINGS.into(), String::new(), kind, 80, 24, vec![], None, Arc::new(NoSigner), Default::default(), Arc::new(Collect::default())));
        assert!(!e.is_empty());
    }
    assert!(!srv.log.lock().unwrap()[before..].iter().any(|l| l.contains("/exec")));
}

#[test]
fn pod_files_over_exec() {
    trc_core::lang::pin("en");
    let srv = start();
    let dir = std::env::temp_dir().join(format!("trc-exec-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());
    std::fs::write(dir.join("sub/in.txt"), "inside").unwrap();
    let d = dir.display().to_string();
    macro_rules! call {
        ($f:ident, $t:expr $(, $a:expr)*) => { $f(SETTINGS.into(), String::new(), $t, vec![], None, Arc::new(NoSigner), Default::default() $(, $a)*) };
    }
    let web = || pod(&srv, "shop-api", "web-1");

    // список, запись и чтение, папка, переименование, удаление
    let l = call!(files_list, web(), d.clone()).unwrap();
    assert_eq!(l.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["sub"]);
    call!(files_write, web(), format!("{d}/a.txt"), b"hello pod".to_vec()).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "hello pod");
    assert_eq!(call!(files_read, web(), format!("{d}/a.txt"), 1000).unwrap().text, "hello pod");
    call!(files_mkdir, web(), d.clone(), "new".into()).unwrap();
    call!(files_rename, web(), d.clone(), "a.txt".into(), "b.txt".into()).unwrap();
    assert!(dir.join("b.txt").exists() && !dir.join("a.txt").exists() && dir.join("new").is_dir());
    assert!(err(call!(files_rename, web(), d.clone(), "b.txt".into(), "sub".into())).contains("already taken"));
    call!(files_delete, web(), d.clone(), "new".into(), false).unwrap();
    assert!(!dir.join("new").exists());

    // загрузка (нужен конец ввода) и скачивание файла и папки
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    call!(files_upload, web(), d.clone(), "up.bin".into(), big.len() as u64, Arc::new(Src(Mutex::new(std::io::Cursor::new(big.clone())))), Arc::new(Obs)).unwrap();
    assert_eq!(std::fs::read(dir.join("up.bin")).unwrap(), big);
    assert!(std::fs::read_dir(&dir).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")));
    let sink = Arc::new(Sink(Mutex::new(Vec::new())));
    assert_eq!(call!(files_download, web(), format!("{d}/up.bin"), sink.clone(), Arc::new(Obs)).unwrap(), big.len() as u64);
    assert_eq!(*sink.0.lock().unwrap(), big);
    let into = dir.join("got");
    let r = call!(files_download_folder, web(), d.clone(), "sub".into(), into.display().to_string(), Arc::new(Obs)).unwrap();
    assert_eq!(std::fs::read_to_string(std::path::Path::new(&r.path).join("in.txt")).unwrap(), "inside");

    // имена до сети; чужой под - по свежему списку, до exec
    let before = srv.log.lock().unwrap().len();
    assert!(err(call!(files_mkdir, web(), d.clone(), "a/b".into())).contains("invalid name"));
    assert!(err(call!(files_list, web(), "rel".into())).contains("invalid path"));
    assert!(err(call!(files_list, pod(&srv, "Shop", "web-1"), d.clone())).contains("not valid"));
    assert!(err(call!(files_list, pod(&srv, "shop-api", "web-9"), d.clone())).contains("not in the cluster"));
    assert!(!srv.log.lock().unwrap()[before..].iter().any(|l| l.contains("/exec")));

    // старый кластер (только v4): чтение и список работают, запись отказана до первого байта
    srv.v4_only.store(true, Ordering::SeqCst);
    assert_eq!(call!(files_list, web(), d.clone()).unwrap().entries.len(), 4);
    assert_eq!(call!(files_read, web(), format!("{d}/b.txt"), 1000).unwrap().text, "hello pod");
    assert!(err(call!(files_write, web(), format!("{d}/c.txt"), b"x".to_vec())).contains("too old"));
    assert!(err(call!(files_upload, web(), d.clone(), "c.bin".into(), 3, Arc::new(Src(Mutex::new(std::io::Cursor::new(vec![1, 2, 3])))), Arc::new(Obs))).contains("too old"));
    assert!(!dir.join("c.txt").exists() && !dir.join("c.bin").exists());
    assert!(std::fs::read_dir(&dir).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")));
}

//! Поддельный сервер API Kubernetes для тестов: HTTPS на 127.0.0.1 с собственным центром сертификации,
//! готовые ответы по подам, журналу и удалению. Настоящих кластеров тесты не трогают.

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::pki_types::PrivateKeyDer;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const TOKEN: &str = "test-token";

pub struct Server {
    pub port: u16,
    pub ca_pem: String,
    /// Строки запросов («GET /api/v1/pods»), по порядку.
    pub log: Arc<Mutex<Vec<String>>>,
    /// Заголовки `Host` запросов, по порядку.
    #[allow(dead_code)] // читает только tests/kube.rs
    pub hosts: Arc<Mutex<Vec<String>>>,
    /// Сервер знает только `v4.channel.k8s.io` (старый кластер): ввод команды закрыть нельзя.
    #[allow(dead_code)] // читает только tests/exec.rs
    pub v4_only: Arc<AtomicBool>,
    /// 1 - список подов по всему кластеру запрещён (403); 2 - и список пространств имён тоже.
    #[allow(dead_code)] // читает только tests/kube.rs
    pub deny: Arc<AtomicU8>,
    /// Сообщения о размере окна (канал 4), как их прислал клиент.
    #[allow(dead_code)]
    pub resizes: Arc<Mutex<Vec<String>>>,
}

/// UID пода `web-1`: удаление с другим UID получает 409, как у настоящего сервера после замены пода.
pub const WEB_UID: &str = "11111111-2222-4333-8444-555555555555";

fn pod(ns: &str, name: &str, uid: &str, state: serde_json::Value, ready: bool, restarts: u32) -> serde_json::Value {
    serde_json::json!({
        "metadata": { "namespace": ns, "name": name, "uid": uid, "creationTimestamp": "2026-12-10T12:00:00Z" },
        "spec": { "nodeName": "node-1", "containers": [{ "name": "app" }] },
        "status": { "phase": "Running", "containerStatuses": [{ "name": "app", "ready": ready, "restartCount": restarts, "state": state }] },
    })
}

fn pods(ns: Option<&str>) -> String {
    let all = [
        pod("shop-api", "web-1", WEB_UID, serde_json::json!({ "running": {} }), true, 2),
        pod("shop-api", "job-x", "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", serde_json::json!({ "waiting": { "reason": "CrashLoopBackOff" } }), false, 7),
        pod("shop-db", "db-0", "99999999-8888-4777-8666-555555555555", serde_json::json!({ "running": {} }), true, 0),
    ];
    let items: Vec<_> = all.into_iter().filter(|p| ns.is_none_or(|n| p["metadata"]["namespace"] == n)).collect();
    serde_json::json!({ "items": items }).to_string()
}

/// Ответ на запрос: (код, тип, тело, по частям ли).
fn route(method: &str, path: &str, auth_ok: bool, body: &str, deny: u8) -> (u16, &'static str, String, bool) {
    let status = |code: u16, msg: &str| (code, "application/json", serde_json::json!({ "kind": "Status", "message": msg }).to_string(), false);
    if !auth_ok {
        return status(401, "Unauthorized");
    }
    let (p, query) = path.split_once('?').unwrap_or((path, ""));
    match (method, p) {
        ("GET", "/api/v1/pods") if deny > 0 => status(403, "pods is forbidden: User \"u\" cannot list resource \"pods\" at the cluster scope"),
        ("GET", "/api/v1/namespaces") if deny > 1 => status(403, "namespaces is forbidden"),
        ("GET", "/api/v1/namespaces") => (200, "application/json", serde_json::json!({ "items": [{ "metadata": { "name": "shop-api" } }, { "metadata": { "name": "shop-db" } }, { "metadata": { "name": "shop-empty" } }] }).to_string(), false),
        ("GET", "/api/v1/namespaces/shop-empty/pods") => (200, "application/json", pods(Some("shop-empty")), true),
        ("GET", "/api/v1/pods") => (200, "application/json", pods(None), true),
        ("GET", "/api/v1/namespaces/shop-api/pods") => (200, "application/json", pods(Some("shop-api")), true),
        ("GET", "/api/v1/namespaces/shop-db/pods") => status(403, "pods is forbidden: User \"u\" cannot list resource \"pods\""),
        ("GET", "/api/v1/namespaces/shop-api/pods/web-1/log") if query == "tailLines=200&container=app" => (200, "text/plain", "line one\nline \u{1b}[31mtwo\n".into(), false),
        ("DELETE", "/api/v1/namespaces/shop-api/pods/web-1") if serde_json::from_str::<serde_json::Value>(body).is_ok_and(|v| v["kind"] == "DeleteOptions" && v["preconditions"]["uid"] != WEB_UID) => status(409, "Precondition failed: UID in precondition does not match UID in record"),
        ("DELETE", "/api/v1/namespaces/shop-api/pods/web-1") => (200, "application/json", "{}".into(), false),
        _ => status(404, "not found"),
    }
}

#[allow(deprecated)] // ring-провайдер rustls без постквантовых обменов: для теста достаточно
pub fn start() -> Server {
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca_key = KeyPair::generate().unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);
    let server_key = KeyPair::generate().unwrap();
    // адрес сервера - IP, проверяется по IP SAN
    let server_cert = CertificateParams::new(vec!["127.0.0.1".to_string(), "kube.example.com".to_string()]).unwrap().signed_by(&server_key, &issuer).unwrap();
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![server_cert.der().clone()], PrivateKeyDer::try_from(server_key.serialize_der()).unwrap())
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    let hosts = Arc::new(Mutex::new(Vec::new()));
    let seen_hosts = hosts.clone();
    let v4_only = Arc::new(AtomicBool::new(false));
    let resizes = Arc::new(Mutex::new(Vec::new()));
    let deny = Arc::new(AtomicU8::new(0));
    let (v4, sizes, deny_in) = (v4_only.clone(), resizes.clone(), deny.clone());
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            loop {
                let Ok((tcp, _)) = listener.accept().await else { continue };
                let (acceptor, seen, seen_hosts, v4, sizes, deny) = (acceptor.clone(), seen.clone(), seen_hosts.clone(), v4.clone(), sizes.clone(), deny_in.clone());
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(tcp).await else { return };
                    let mut head = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match tls.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                    }
                    // тело запроса (по Content-Length) дочитывается после заголовков
                    let split = head.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let want = String::from_utf8_lossy(&head[..split]).lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                    while head.len() < split + want {
                        match tls.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                    }
                    let body = String::from_utf8_lossy(&head[split..split + want]).into_owned();
                    let text = String::from_utf8_lossy(&head[..split]).into_owned();
                    seen_hosts.lock().unwrap().push(text.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap_or("").to_string());
                    let mut first = text.lines().next().unwrap_or("").split(' ');
                    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
                    seen.lock().unwrap().push(format!("{method} {path}"));
                    let auth_ok = text.lines().any(|l| l.eq_ignore_ascii_case(&format!("authorization: Bearer {TOKEN}")));
                    // exec пода по WebSocket: команда запускается здесь же через `sh -c` (это тест)
                    if auth_ok && path.starts_with("/api/v1/namespaces/shop-api/pods/web-1/exec?") && text.to_ascii_lowercase().contains("upgrade: websocket") {
                        exec_session(tls, path, head[split..].to_vec(), v4.load(Ordering::SeqCst), sizes).await;
                        return;
                    }
                    let (code, kind, body, chunked) = route(method, path, auth_ok, &body, deny.load(Ordering::SeqCst));
                    let mut out = format!("HTTP/1.1 {code} X\r\nContent-Type: {kind}\r\nConnection: close\r\n").into_bytes();
                    if chunked {
                        out.extend(b"Transfer-Encoding: chunked\r\n\r\n");
                        // тело режется на куски по 100 байт, как у настоящего сервера
                        for c in body.as_bytes().chunks(100) {
                            out.extend(format!("{:x}\r\n", c.len()).into_bytes());
                            out.extend(c);
                            out.extend(b"\r\n");
                        }
                        out.extend(b"0\r\n\r\n");
                    } else {
                        out.extend(format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes());
                    }
                    let _ = tls.write_all(&out).await;
                    let _ = tls.shutdown().await;
                });
            }
        });
    });
    Server { port, ca_pem: ca_cert.pem(), log, hosts, v4_only, deny, resizes }
}

/// kubeconfig с токеном; `extra` дописывается в раздел cluster (например, `tls-server-name`).
pub fn kubeconfig(port: u16, ca_pem: &str, token: &str, extra: &str) -> String {
    use base64::Engine;
    let ca = base64::engine::general_purpose::STANDARD.encode(ca_pem);
    format!(
        "apiVersion: v1\nkind: Config\ncurrent-context: c1\ncontexts:\n- name: c1\n  context: {{cluster: k1, user: u1}}\nclusters:\n- name: k1\n  cluster:\n    server: https://127.0.0.1:{port}\n    certificate-authority-data: {ca}\n{extra}users:\n- name: u1\n  user:\n    token: {token}\n"
    )
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// Кадр сервера (без маски).
fn frame(op: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![0x80 | op];
    if payload.len() < 126 {
        f.push(payload.len() as u8);
    } else {
        f.push(126);
        f.extend((payload.len() as u16).to_be_bytes());
    }
    f.extend(payload);
    f
}

/// Один сеанс exec: рукопожатие, запуск команды, кадры в обе стороны, состояние на канале 3.
async fn exec_session<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(mut tls: S, path: &str, mut buf: Vec<u8>, v4_only: bool, resizes: Arc<Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let query = path.split_once('?').unwrap().1;
    let pairs: Vec<(&str, String)> = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k, pct_decode(v))).collect();
    let argv: Vec<&String> = pairs.iter().filter(|p| p.0 == "command").map(|p| &p.1).collect();
    let tty = pairs.iter().any(|p| p.0 == "tty" && p.1 == "true");
    let proto = if v4_only { "v4.channel.k8s.io" } else { "v5.channel.k8s.io" };
    let head = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: dGVzdA==\r\nSec-WebSocket-Protocol: {proto}\r\n\r\n");
    // как настоящий сервер: сначала по пустому сообщению на каждом канале
    let mut out = head.into_bytes();
    for ch in 0..3u8 {
        out.extend(frame(2, &[ch]));
    }
    if tls.write_all(&out).await.is_err() {
        return;
    }
    let mut child = Command::new(argv[0]).args(&argv[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (in_tx, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        while let Ok(d) = in_rx.recv() {
            if stdin.as_mut().unwrap().write_all(&d).is_err() {
                break;
            }
        }
    });
    let mut in_tx = Some(in_tx);
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<(u8, Vec<u8>)>();
    let pump = |mut r: Box<dyn Read + Send>, ch: u8, tx: tokio::sync::mpsc::UnboundedSender<(u8, Vec<u8>)>| {
        std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            while let Ok(n) = r.read(&mut b) {
                if n == 0 || tx.send((ch, b[..n].to_vec())).is_err() {
                    break;
                }
            }
        })
    };
    let (h1, h2) = (pump(Box::new(stdout), 1, ev_tx.clone()), pump(Box::new(stderr), if tty { 1 } else { 2 }, ev_tx.clone()));
    std::thread::spawn(move || {
        let _ = (h1.join(), h2.join());
        let code = child.wait().map(|s| s.code().unwrap_or(-1)).unwrap_or(-1);
        let _ = ev_tx.send((3, code.to_string().into_bytes()));
    });
    let mut chunk = Vec::new();
    loop {
        // кадры клиента (с маской), сколько их есть в буфере
        loop {
            if buf.len() < 2 {
                break;
            }
            let (mut len, mut off) = ((buf[1] & 0x7f) as usize, 2);
            if len == 126 {
                if buf.len() < 4 {
                    break;
                }
                (len, off) = (u16::from_be_bytes([buf[2], buf[3]]) as usize, 4);
            }
            if buf.len() < off + 4 + len {
                break;
            }
            let mask = [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]];
            let data: Vec<u8> = buf[off + 4..off + 4 + len].iter().enumerate().map(|(i, b)| b ^ mask[i % 4]).collect();
            let op = buf[0] & 0x0f;
            buf.drain(..off + 4 + len);
            if op == 8 {
                return;
            }
            if op != 2 || data.is_empty() {
                continue;
            }
            match data[0] {
                0 => {
                    if let Some(tx) = &in_tx {
                        let _ = tx.send(data[1..].to_vec());
                    }
                }
                4 => resizes.lock().unwrap().push(String::from_utf8_lossy(&data[1..]).into_owned()),
                255 if !v4_only => in_tx = None,
                _ => {}
            }
        }
        tokio::select! {
            ev = ev_rx.recv() => {
                let Some((ch, d)) = ev else { return };
                if ch == 3 {
                    let code: i32 = String::from_utf8_lossy(&d).parse().unwrap();
                    let status = if code == 0 {
                        serde_json::json!({ "metadata": {}, "status": "Success" })
                    } else {
                        serde_json::json!({ "status": "Failure", "reason": "NonZeroExitCode", "message": "command terminated with non-zero exit code", "details": { "causes": [{ "reason": "ExitCode", "message": code.to_string() }] } })
                    };
                    let mut m = vec![3u8];
                    m.extend(status.to_string().into_bytes());
                    let mut o = frame(2, &m);
                    o.extend(frame(8, &1000u16.to_be_bytes()));
                    let _ = tls.write_all(&o).await;
                    let _ = tls.flush().await;
                    return;
                }
                let mut m = vec![ch];
                m.extend(d);
                if tls.write_all(&frame(2, &m)).await.is_err() {
                    return;
                }
            }
            n = tls.read_buf(&mut chunk) => {
                if n.unwrap_or(0) == 0 {
                    return;
                }
                buf.append(&mut chunk);
            }
        }
    }
}

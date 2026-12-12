//! Поддельный сервер API Kubernetes для тестов: HTTPS на 127.0.0.1 с собственным центром сертификации,
//! готовые ответы по подам, журналу и удалению. Настоящих кластеров тесты не трогают.

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::pki_types::PrivateKeyDer;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const TOKEN: &str = "test-token";

pub struct Server {
    pub port: u16,
    pub ca_pem: String,
    /// Строки запросов («GET /api/v1/pods»), по порядку.
    pub log: Arc<Mutex<Vec<String>>>,
}

fn pod(ns: &str, name: &str, state: serde_json::Value, ready: bool, restarts: u32) -> serde_json::Value {
    serde_json::json!({
        "metadata": { "namespace": ns, "name": name, "creationTimestamp": "2026-12-10T12:00:00Z" },
        "spec": { "nodeName": "node-1", "containers": [{ "name": "app" }] },
        "status": { "phase": "Running", "containerStatuses": [{ "name": "app", "ready": ready, "restartCount": restarts, "state": state }] },
    })
}

fn pods(ns: Option<&str>) -> String {
    let all = [
        pod("shop-api", "web-1", serde_json::json!({ "running": {} }), true, 2),
        pod("shop-api", "job-x", serde_json::json!({ "waiting": { "reason": "CrashLoopBackOff" } }), false, 7),
        pod("shop-db", "db-0", serde_json::json!({ "running": {} }), true, 0),
    ];
    let items: Vec<_> = all.into_iter().filter(|p| ns.is_none_or(|n| p["metadata"]["namespace"] == n)).collect();
    serde_json::json!({ "items": items }).to_string()
}

/// Ответ на запрос: (код, тип, тело, по частям ли).
fn route(method: &str, path: &str, auth_ok: bool) -> (u16, &'static str, String, bool) {
    let status = |code: u16, msg: &str| (code, "application/json", serde_json::json!({ "kind": "Status", "message": msg }).to_string(), false);
    if !auth_ok {
        return status(401, "Unauthorized");
    }
    let (p, query) = path.split_once('?').unwrap_or((path, ""));
    match (method, p) {
        ("GET", "/api/v1/pods") => (200, "application/json", pods(None), true),
        ("GET", "/api/v1/namespaces/shop-api/pods") => (200, "application/json", pods(Some("shop-api")), true),
        ("GET", "/api/v1/namespaces/shop-db/pods") => status(403, "pods is forbidden: User \"u\" cannot list resource \"pods\""),
        ("GET", "/api/v1/namespaces/shop-api/pods/web-1/log") if query == "tailLines=200&container=app" => (200, "text/plain", "line one\nline \u{1b}[31mtwo\n".into(), false),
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
    let server_cert = CertificateParams::new(vec!["127.0.0.1".to_string()]).unwrap().signed_by(&server_key, &issuer).unwrap();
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
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            loop {
                let Ok((tcp, _)) = listener.accept().await else { continue };
                let (acceptor, seen) = (acceptor.clone(), seen.clone());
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
                    let text = String::from_utf8_lossy(&head).into_owned();
                    let mut first = text.lines().next().unwrap_or("").split(' ');
                    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
                    seen.lock().unwrap().push(format!("{method} {path}"));
                    let auth_ok = text.lines().any(|l| l.eq_ignore_ascii_case(&format!("authorization: Bearer {TOKEN}")));
                    let (code, kind, body, chunked) = route(method, path, auth_ok);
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
    Server { port, ca_pem: ca_cert.pem(), log }
}

/// kubeconfig с токеном; `extra` дописывается в раздел cluster (например, `tls-server-name`).
pub fn kubeconfig(port: u16, ca_pem: &str, token: &str, extra: &str) -> String {
    use base64::Engine;
    let ca = base64::engine::general_purpose::STANDARD.encode(ca_pem);
    format!(
        "apiVersion: v1\nkind: Config\ncurrent-context: c1\ncontexts:\n- name: c1\n  context: {{cluster: k1, user: u1}}\nclusters:\n- name: k1\n  cluster:\n    server: https://127.0.0.1:{port}\n    certificate-authority-data: {ca}\n{extra}users:\n- name: u1\n  user:\n    token: {token}\n"
    )
}

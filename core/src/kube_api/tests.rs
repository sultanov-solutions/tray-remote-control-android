use super::*;

fn cfg(user: &str, cluster_extra: &str) -> String {
    format!("current-context: c1\ncontexts:\n- name: c1\n  context: {{cluster: k1, user: u1}}\n- name: c2\n  context: {{cluster: k1, user: u1}}\nclusters:\n- name: k1\n  cluster:\n    server: https://10.0.0.5:6443\n{cluster_extra}users:\n- name: u1\n  user:\n{user}")
}

fn err(r: Result<Creds, String>) -> String {
    r.err().expect("expected an error")
}

#[test]
fn kubeconfig_token_and_contexts() {
    crate::lang::pin("en");
    let text = cfg("    token: abc\n", "");
    let k = credentials(&text, "").unwrap();
    assert_eq!((k.host.as_str(), k.port, k.prefix.as_str(), k.tls_name.as_str(), k.token.as_deref(), k.insecure), ("10.0.0.5", 6443, "", "10.0.0.5", Some("abc"), false));
    assert!(k.ca.is_none());
    assert_eq!(contexts(&text).unwrap(), (vec!["c1".to_string(), "c2".to_string()], "c1".to_string()));
    assert!(err(credentials(&text, "nope")).contains("no such context"));
    // контекст не выбран и их два: просим выбрать; один - берём его
    let two = text.replace("current-context: c1\n", "");
    assert!(err(credentials(&two, "")).contains("Choose a context"));
    assert!(credentials(&two, "c2").is_ok());
    let one = "contexts:\n- name: only\n  context: {cluster: k1, user: u1}\nclusters:\n- name: k1\n  cluster: {server: 'https://example.com/k8s/clusters/c-1/'}\nusers:\n- name: u1\n  user: {token: t}\n";
    let k = credentials(one, "").unwrap();
    assert_eq!((k.host.as_str(), k.port, k.prefix.as_str()), ("example.com", 443, "/k8s/clusters/c-1"));
}

#[test]
fn kubeconfig_other_credentials() {
    crate::lang::pin("en");
    // пароль из цифр (YAML читает его как число) и IPv6 в адресе
    let k = credentials(&cfg("    username: admin\n    password: 12345\n", "").replace("10.0.0.5:6443", "[fd00::1]:8443"), "").unwrap();
    assert_eq!((k.basic.clone(), k.host.as_str(), k.port), (Some(("admin".into(), "12345".into())), "fd00::1", 8443));
    // клиентский сертификат: в конфигурацию TLS собирается (ключ и сертификат из PEM)
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["client".to_string()]).unwrap().self_signed(&key).unwrap();
    let b64 = |s: String| base64::engine::general_purpose::STANDARD.encode(s);
    let user = format!("    client-certificate-data: {}\n    client-key-data: {}\n", b64(cert.pem()), b64(key.serialize_pem()));
    let k = credentials(&cfg(&user, &format!("    certificate-authority-data: {}\n", b64(cert.pem()))), "").unwrap();
    assert!(k.client.is_some() && tls_config(&k).is_ok());
    // сертификат без ключа - неполный файл
    assert!(err(credentials(&cfg(&format!("{}\n", user.lines().next().unwrap()), ""), "")).contains("incomplete"));
    // явное разрешение не проверять сертификат
    assert!(credentials(&cfg("    token: t\n", "    insecure-skip-tls-verify: true\n"), "").unwrap().insecure);
}

#[test]
fn kubeconfig_refusals() {
    crate::lang::pin("en");
    // помощники и облачные плагины
    let e = err(credentials(&cfg("    exec:\n      apiVersion: client.authentication.k8s.io/v1\n      command: aws\n      args: [eks, get-token]\n", ""), ""));
    assert!(e.contains("helper program (aws)") && e.contains("token or a client certificate"), "{e}");
    assert!(err(credentials(&cfg("    auth-provider:\n      name: gcp\n", ""), "")).contains("(gcp)"));
    // ссылки на файлы компьютера
    assert!(err(credentials(&cfg("    token: t\n", "    certificate-authority: /home/u/ca.crt\n"), "")).contains("--flatten"));
    assert!(err(credentials(&cfg("    tokenFile: /var/run/token\n", ""), "")).contains("--flatten"));
    // нет данных входа, http вместо https, мусор в адресе и в токене
    assert!(err(credentials(&cfg("    name: x\n", ""), "")).contains("no token"));
    assert!(err(credentials(&cfg("    token: t\n", "").replace("https://", "http://"), "")).contains("https://host:port"));
    assert!(err(credentials(&cfg("    token: t\n", "").replace("10.0.0.5:6443", "10.0.0.5:99999"), "")).contains("https://host:port"));
    assert!(err(credentials(&cfg("    token: t\n", "").replace("10.0.0.5:6443", "a.example.com:1 HTTP/1.1"), "")).contains("https://host:port"));
    assert!(err(credentials(&cfg("    token: \"a\\r\\nX: y\"\n", ""), "")).contains("cannot be read"));
    // не YAML и не отображение
    assert!(err(credentials("a: [", "")).contains("cannot be read"));
    assert!(err(credentials("- 1\n- 2\n", "")).contains("cannot be read"));
    // сертификат сервера, который не PEM
    let k = credentials(&cfg("    token: t\n", "    certificate-authority-data: aGVsbG8=\n"), "").unwrap();
    assert!(tls_config(&k).err().unwrap().contains("certificate authority"));
}

#[test]
fn http_responses() {
    crate::lang::pin("en");
    let ok = |raw: &str| parse_response(raw.as_bytes()).map(|(c, b)| (c, String::from_utf8(b).unwrap()));
    assert_eq!(ok("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello").unwrap(), (200, "hello".into()));
    assert_eq!(ok("HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhello").unwrap(), (200, "he".into()));
    assert_eq!(ok("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n").unwrap(), (200, "abcde".into()));
    assert_eq!(ok("HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\nbody to close").unwrap(), (404, "body to close".into()));
    // оборвано посреди ответа
    assert!(ok("HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nshort").is_err());
    assert!(ok("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabc").is_err());
    assert!(ok("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").is_err());
    assert!(ok("garbage").is_err());
    assert!(ok("HTTP/1.1 abc\r\n\r\n").is_err());
    // коды отказа
    assert!(ok_body(401, vec![]).unwrap_err().contains("did not accept"));
    assert_eq!(ok_body(500, br#"{"message":"boom"}"#.to_vec()).unwrap_err(), "500 boom");
}

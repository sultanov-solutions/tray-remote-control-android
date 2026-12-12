//! Клиент Kubernetes против поддельного сервера API (HTTPS на 127.0.0.1, свой центр сертификации).
//! Через машину по SSH - см. `kubernetes_through_machine` в `ssh.rs`.

mod kube_server;

use kube_server::{kubeconfig, start, TOKEN};
use trc_core::config::Config;
use trc_core::kube_api::{credentials, list_pods, pod_delete, pod_log};

fn cluster(only: &str) -> trc_core::config::Cluster {
    trc_core::lang::pin("en");
    Config::from_text(&format!(r#"{{ "clusters": {{ "shop": {{ "kubeconfig": "/x", {only} }} }} }}"#)).clusters.remove(0)
}

#[test]
fn pods_logs_delete_over_tls() {
    let srv = start();
    let k = credentials(&kubeconfig(srv.port, &srv.ca_pem, TOKEN, ""), "").unwrap();
    assert!(!k.insecure);

    // выбранное пространство имён и фильтр по имени пода (как у трея): chunked-ответ собирается целиком
    let a = list_pods(&cluster(r#""namespaces": { "shop-api": ["web-*"] }"#), &k, None).unwrap();
    assert_eq!(a.pods.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["web-1"]);
    let p = &a.pods[0];
    assert_eq!((p.status.as_str(), p.ready, p.restarts, p.node.as_str()), ("Running", (1, 1), 2, "node-1"));
    assert_eq!(p.containers, ["app"]);
    assert_eq!(p.health(), trc_core::kube::Health::Good);

    // без фильтров - один запрос ко всем пространствам имён; упавший под виден как плохой
    let a = list_pods(&cluster(r#""context": "c1""#), &k, None).unwrap();
    assert_eq!(a.pods.len(), 3);
    let bad: Vec<_> = a.pods.iter().filter(|p| p.health() == trc_core::kube::Health::Bad).map(|p| (p.name.as_str(), p.status.as_str())).collect();
    assert_eq!(bad, [("job-x", "CrashLoopBackOff")]);

    // запрет на одно пространство имён - предупреждение, остальное показывается; на все - ошибка
    let a = list_pods(&cluster(r#""namespaces": { "shop-api": [], "shop-db": [] }"#), &k, None).unwrap();
    assert_eq!((a.pods.len(), a.warnings.len()), (2, 1));
    assert!(a.warnings[0].starts_with("shop-db: access denied"), "{:?}", a.warnings);
    let e = list_pods(&cluster(r#""namespaces": { "shop-db": [] }"#), &k, None).err().unwrap();
    assert!(e.contains("access denied"), "{e}");

    // журнал: управляющие знаки вычищены; под не найден; чужое имя не уходит в запрос
    assert_eq!(pod_log(&k, None, "shop-api", "web-1", "app", 200).unwrap(), "line one\nline [31mtwo");
    assert!(pod_log(&k, None, "shop-api", "gone", "app", 200).unwrap_err().contains("Not found"));
    let before = srv.log.lock().unwrap().len();
    assert!(pod_log(&k, None, "shop-api", "../x", "app", 200).unwrap_err().contains("not valid"));
    assert!(pod_delete(&k, None, "Shop", "web-1").unwrap_err().contains("not valid"));
    assert_eq!(srv.log.lock().unwrap().len(), before);

    pod_delete(&k, None, "shop-api", "web-1").unwrap();
    assert!(srv.log.lock().unwrap().iter().any(|l| l == "DELETE /api/v1/namespaces/shop-api/pods/web-1"));

    // не тот токен
    let bad = credentials(&kubeconfig(srv.port, &srv.ca_pem, "nope", ""), "").unwrap();
    assert!(list_pods(&cluster(r#""context": "c1""#), &bad, None).unwrap_err().contains("did not accept the credentials"));
}

#[test]
fn server_certificate_is_verified() {
    let (srv, other) = (start(), start());
    let one = cluster(r#""context": "c1""#);
    // корень от другого центра сертификации
    let k = credentials(&kubeconfig(srv.port, &other.ca_pem, TOKEN, ""), "").unwrap();
    assert!(list_pods(&one, &k, None).unwrap_err().contains("certificate"));
    // имя в сертификате (IP 127.0.0.1) не совпадает с ожидаемым
    let k = credentials(&kubeconfig(srv.port, &srv.ca_pem, TOKEN, "    tls-server-name: wrong.example.com\n"), "").unwrap();
    assert!(list_pods(&one, &k, None).unwrap_err().contains("certificate"));
    // без корня в kubeconfig - корни webpki: самоподписанный сервер не проходит
    let text = kubeconfig(srv.port, &srv.ca_pem, TOKEN, "").lines().filter(|l| !l.contains("certificate-authority-data")).collect::<Vec<_>>().join("\n");
    assert!(list_pods(&one, &credentials(&text, "").unwrap(), None).unwrap_err().contains("certificate"));
    // явное insecure-skip-tls-verify в kubeconfig: проходит, и флаг виден приложению
    let k = credentials(&kubeconfig(srv.port, &other.ca_pem, TOKEN, "    insecure-skip-tls-verify: true\n"), "").unwrap();
    assert!(k.insecure);
    assert_eq!(list_pods(&one, &k, None).unwrap().pods.len(), 3);
}

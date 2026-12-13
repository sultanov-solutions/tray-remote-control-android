//! Клиент Kubernetes против поддельного сервера API (HTTPS на 127.0.0.1, свой центр сертификации).
//! Через машину по SSH - см. `kubernetes_through_machine` в `ssh.rs`.

mod kube_server;

use kube_server::{kubeconfig, start, TOKEN, WEB_UID};
use trc_core::config::Config;
use std::sync::atomic::Ordering;
use trc_core::kube_api::{credentials, list_pods, list_pods_uids, pod_delete, pod_log};

fn cluster(only: &str) -> trc_core::config::Cluster {
    trc_core::lang::pin("en");
    Config::from_text(&format!(r#"{{ "clusters": {{ "shop": {{ "kubeconfig": "/x", {only} }} }} }}"#)).clusters.remove(0)
}

#[test]
fn pods_logs_delete_over_tls() {
    let srv = start();
    let k = credentials(&kubeconfig(srv.port, &srv.ca_pem, TOKEN, ""), "").unwrap();
    assert!(!k.insecure);

    // фильтры настроек телефону не мешают (выбирает он сам): chunked-ответ собирается целиком
    let a = list_pods(&cluster(r#""namespaces": { "shop-api": ["web-*"] }"#), &k, None).unwrap();
    assert_eq!(a.pods.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["job-x", "web-1", "db-0"]);
    let p = a.pods.iter().find(|p| p.name == "web-1").unwrap();
    assert_eq!((p.status.as_str(), p.ready, p.restarts, p.node.as_str()), ("Running", (1, 1), 2, "node-1"));
    assert_eq!(p.containers, ["app"]);
    assert_eq!(p.health(), trc_core::kube::Health::Good);

    // без фильтров - один запрос ко всем пространствам имён; упавший под виден как плохой
    let a = list_pods(&cluster(r#""context": "c1""#), &k, None).unwrap();
    assert_eq!(a.pods.len(), 3);
    let bad: Vec<_> = a.pods.iter().filter(|p| p.health() == trc_core::kube::Health::Bad).map(|p| (p.name.as_str(), p.status.as_str())).collect();
    assert_eq!(bad, [("job-x", "CrashLoopBackOff")]);

    // запрет на весь кластер: обход пространств имён из настроек и из их списка; запрет на одно - предупреждение
    srv.deny.store(1, Ordering::SeqCst);
    srv.log.lock().unwrap().clear();
    let (a, _, ns) = list_pods_uids(&cluster(r#""namespaces": { "shop-api": ["web-*"] }"#), &k, None).unwrap();
    assert_eq!(a.pods.len(), 2, "фильтр имён не применяется");
    assert_eq!((a.warnings.len(), ns.as_slice()), (1, ["shop-api", "shop-db", "shop-empty"].map(String::from).as_slice()));
    assert!(a.warnings[0].starts_with("shop-db: access denied"), "{:?}", a.warnings);
    assert_eq!(srv.log.lock().unwrap().iter().filter(|l| l.ends_with("/pods")).count(), 4, "{:?}", srv.log.lock().unwrap());
    // список пространств имён тоже запрещён: только названные в настройках; на все - ошибка; названных нет - совет выбрать
    srv.deny.store(2, Ordering::SeqCst);
    let (a, _, ns) = list_pods_uids(&cluster(r#""namespaces": { "shop-api": [], "shop-db": [] }"#), &k, None).unwrap();
    assert_eq!((a.pods.len(), a.warnings.len(), ns.as_slice()), (2, 1, ["shop-api", "shop-db"].map(String::from).as_slice()));
    let e = list_pods(&cluster(r#""namespaces": { "shop-db": [] }"#), &k, None).err().unwrap();
    assert!(e.contains("access denied"), "{e}");
    assert!(list_pods(&cluster(r#""context": "c1""#), &k, None).is_err());
    srv.deny.store(0, Ordering::SeqCst);

    // список пространств имён: и пустые, когда читать его можно
    srv.log.lock().unwrap().clear();
    let (a, _, ns) = list_pods_uids(&cluster(r#""context": "c1""#), &k, None).unwrap();
    assert_eq!((a.pods.len(), ns.as_slice()), (3, ["shop-api", "shop-db", "shop-empty"].map(String::from).as_slice()));
    assert_eq!(srv.log.lock().unwrap().iter().filter(|l| l.as_str() == "GET /api/v1/pods").count(), 1);

    // журнал: управляющие знаки вычищены; под не найден; чужое имя не уходит в запрос
    assert_eq!(pod_log(&k, None, "shop-api", "web-1", "app", 200).unwrap(), "line one\nline [31mtwo");
    assert!(pod_log(&k, None, "shop-api", "gone", "app", 200).unwrap_err().contains("Not found"));
    let before = srv.log.lock().unwrap().len();
    assert!(pod_log(&k, None, "shop-api", "../x", "app", 200).unwrap_err().contains("not valid"));
    assert!(pod_delete(&k, None, "Shop", "web-1", WEB_UID).unwrap_err().contains("not valid"));
    // UID не по формату не уходит в запрос
    assert!(pod_delete(&k, None, "shop-api", "web-1", "x\"}").unwrap_err().contains("not valid"));
    assert_eq!(srv.log.lock().unwrap().len(), before);

    // UID берётся из списка подов; верный UID - под удалён, устаревший (под заменён) - 409 и понятный текст
    let (_, uids, _) = list_pods_uids(&cluster(r#""context": "c1""#), &k, None).unwrap();
    assert_eq!(uids[&("shop-api".to_string(), "web-1".to_string())], WEB_UID);
    let stale = "00000000-0000-4000-8000-000000000000";
    assert!(pod_delete(&k, None, "shop-api", "web-1", stale).unwrap_err().contains("already replaced"));
    pod_delete(&k, None, "shop-api", "web-1", &uids[&("shop-api".to_string(), "web-1".to_string())]).unwrap();
    assert_eq!(srv.log.lock().unwrap().iter().filter(|l| l.as_str() == "DELETE /api/v1/namespaces/shop-api/pods/web-1").count(), 2);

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
    let full = kubeconfig(srv.port, &other.ca_pem, TOKEN, "    insecure-skip-tls-verify: true\n");
    assert!(credentials(&full, "").err().unwrap().contains("contradictory"));
    let no_ca = full.lines().filter(|l| !l.contains("certificate-authority-data")).collect::<Vec<_>>().join("\n");
    let k = credentials(&no_ca, "").unwrap();
    assert!(k.insecure);
    assert_eq!(list_pods(&one, &k, None).unwrap().pods.len(), 3);
}

#[test]
fn host_header_is_the_server_address() {
    let srv = start();
    let one = cluster(r#""context": "c1""#);
    // SNI и проверка сертификата - по tls-server-name, а `Host` - адрес сервера, как у kubectl
    let k = credentials(&kubeconfig(srv.port, &srv.ca_pem, TOKEN, "    tls-server-name: kube.example.com\n"), "").unwrap();
    assert_eq!(list_pods(&one, &k, None).unwrap().pods.len(), 3);
    assert_eq!(srv.hosts.lock().unwrap().last().unwrap(), &format!("127.0.0.1:{}", srv.port));
}

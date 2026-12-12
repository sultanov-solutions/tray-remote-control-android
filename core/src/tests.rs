//! Проверки разбора настроек и ответа машины: те же, что в трее (`src/tests.rs` @ 4ac1f2e), без меню,
//! файлов и процессов.

use crate::config::Config;
use crate::poll::{self, SvcState};

fn load(json: &str) -> Config {
    crate::lang::pin("ru"); // тесты сверяют русские тексты
    Config::from_text(json)
}

const GOOD: &str = r#"{
  // комментарий
  "refresh": 5,
  "machines": {
    "dev": {
      "label": "Dev server", "host": "10.0.0.15", "user": "admin", "docker": true,
      "services": {
        "vpn":  { "label": "VPN", "systemctl": "wg-quick@wg0", "iface": "wg0" },
        "mesh": { "label": "Mesh", "systemctl": "netbird", "iface": "wt0", "toggle": { "on": "netbird up", "off": "sudo netbird down" } },
        "dock": "unit:docker"
      },
      "commands": { "hosts": { "label": "Edit hosts", "run": "sudo vi /etc/hosts", "icon": "edit" }, "top": "htop" },
      "tunnels": {
        "admin": { "label": "Admin", "port": 8080, "to": "10.0.5.1:80", "path": "/admin", "requires": ["vpn"] },
        "wiki":  { "label": "Wiki", "type": "socks", "port": 1080, "url": "https://wiki.example.com" }
      }
    },
    "web1": { "host": "10.0.0.21", "user": "deploy", "jump": "dev" },
    "here": { "label": "This computer", "local": true, "docker": true }
  }
}"#;

#[test]
fn good_config_loads() {
    let c = load(GOOD);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    assert_eq!(c.refresh, 10, "период опроса не короче 10 секунд");
    assert!(c.editor.is_empty());
    let dev = c.machines.iter().find(|m| m.id == "dev").unwrap();
    assert_eq!(dev.commands.len(), 2);
    assert_eq!((dev.commands[0].label.as_str(), dev.commands[0].run.as_str()), ("Edit hosts", "sudo vi /etc/hosts"));
    assert_eq!(dev.commands[1].label, "htop", "короткая запись: название - сама команда");
    assert_eq!((dev.commands[0].icon.as_str(), dev.commands[1].icon.as_str()), ("✎", ">_"), "значок по имени; без имени - терминал");
    let odd_icon = load(r#"{ "local": false, "machines": { "m": { "host": "h", "user": "u", "commands": { "a": { "run": "ls", "icon": "rocket" }, "b": { "run": "ls", "icon": "none" } } } } }"#);
    assert_eq!(odd_icon.problems.len(), 1, "незнакомый значок - замечание: {:?}", odd_icon.problems);
    assert_eq!((odd_icon.machines[0].commands[0].icon.as_str(), odd_icon.machines[0].commands[1].icon.as_str()), (">_", ""));
    for bad in [r#""a": "echo 'x'""#, r#""a": "echo %PATH%""#, r#""a": { "run": "" }"#, r#""a": { "run": "ls", "sudo": true }"#, r#""bad name": "ls""#, r#""a": "ls \\""#] {
        let c = load(&format!(r#"{{ "local": false, "machines": {{ "m": {{ "host": "h", "user": "u", "commands": {{ {bad} }} }} }} }}"#));
        assert!(!c.problems.is_empty() && c.machines[0].commands.is_empty(), "команда должна быть отвергнута: {bad}");
    }
    let odd = load(r#"{ "editor": "C:/no/such/editor.exe", "browser": "bad%path" }"#);
    assert_eq!(odd.problems.len(), 2, "несуществующий редактор и недопустимый путь - замечания: {:?}", odd.problems);
    assert_eq!(c.machines.len(), 3);
    assert!(c.machines[2].local && c.machines[2].docker, "этому компьютеру не нужны host и user");
    let dev = &c.machines[0];
    assert_eq!(dev.services.len(), 3);
    assert_eq!(dev.services[0].on, "{SUDO} systemctl start wg-quick@wg0");
    assert_eq!(dev.services[1].off, "{SUDO} netbird down", "sudo из настроек заменяется меткой");
    assert_eq!(dev.tunnels[0].url, "http://localhost:8080/admin");
    assert_eq!(c.machines[1].jump, "dev");
}

#[test]
fn this_computer_is_there_by_default() {
    let c = load(r#"{ "machines": { "dev": { "host": "h", "user": "u" } } }"#);
    assert_eq!(c.machines.len(), 2);
    assert!(c.machines[0].local && c.machines[0].docker_auto, "этот компьютер идёт первым и сам решает про контейнеры");
    assert_eq!(c.machines[0].label, "Этот компьютер");
    let off = load(r#"{ "local": false, "machines": { "dev": { "host": "h", "user": "u" } } }"#);
    assert_eq!(off.machines.len(), 1, "строка \"local\": false убирает его из меню");
    assert!(off.problems.is_empty(), "{:?}", off.problems);
    let named = load(r#"{ "machines": { "local": { "host": "h", "user": "u" } } }"#);
    assert_eq!(named.machines[0].id, "this-computer", "имя не должно совпасть с машиной из настроек");
    let jump = load(r#"{ "machines": { "a": { "host": "h", "user": "u", "jump": "local" } } }"#);
    assert!(jump.machines[1].jump.is_empty() && !jump.problems.is_empty(), "через этот компьютер входить нельзя");
}

#[test]
fn remote_container_folders() {
    // ответ машины: папки контейнеров
    let c = load(r#"{ "local": false, "machines": { "dev": { "host": "h", "user": "u", "docker": true } } }"#);
    let answer = "@@host\ndev\n@@cpu\n2\ncpu 1 1 1 1\n0.1 0.1 0.1 1/1 1\n10 10\n@@mem\nMemTotal: 1000 kB\nMemFree: 1 kB\nMemAvailable: 500 kB\n@@disk\nFilesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 1000 500 500 50% /\n@@os\nPRETTY_NAME=\"X\"\n@@conn 1 2 3 4\n@@addr\n@@links\n@@docker\n{\"Names\":\"web\",\"Image\":\"nginx\",\"State\":\"running\",\"Status\":\"Up\"}\n@@rc 0\n@@mounts\n/web\nbind::/srv/sites::/var/www\nbind::/srv/conf/nginx.conf::/etc/nginx/nginx.conf\nvolume::/var/lib/docker/volumes/v/_data::/data\n@@dirs\n/srv/sites\n@@end\n";
    let st = crate::poll::parse(answer, &c.machines[0], None).expect("ответ разобран");
    let web = &st.containers.as_ref().unwrap()[0];
    assert_eq!(web.dirs, [("/srv/sites".to_string(), "/var/www".to_string()), ("/srv/conf".to_string(), "/etc/nginx/nginx.conf".to_string())], "папка как есть, для файла - его папка, том пропущен");
    assert!(crate::poll::script(&c.machines[0]).contains("@@mounts"));
}

#[test]
fn dangerous_values_are_rejected() {
    let bad = [
        r#""host": "1.2.3.4 -oProxyCommand=calc", "user": "a""#,
        r#""host": "h", "user": "a b""#,
        r#""host": "h", "user": "u", "services": { "x": { "systemctl": "--version" } }"#,
        r#""host": "h", "user": "u", "services": { "x": { "systemctl": "a", "toggle": { "on": "sh -c 'rm -rf /'", "off": "true" } } }"#,
        r#""host": "h", "user": "u", "services": { "x": { "systemctl": "a", "toggle": { "on": "echo \" & calc", "off": "true" } } }"#,
        r#""host": "h", "user": "u", "services": { "x": { "toggle": { "on": "a", "off": "b" } } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "type": "socks", "port": 80, "url": "https://example.com" } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "port": 5000, "to": "10.0.0.1:80", "url": "http://evil.example.com/" } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "type": "socks", "port": 5001, "url": "https://example.com/\" --flag \"" } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "port": 5002, "to": "10.0.0.1;id:80" } }"#,
        r#""host": "h", "user": "u", "tunnels": { "t": { "port": 5003, "to": "10.0.0.1:80", "path": "/a\" & calc" } }"#,
    ];
    for body in bad {
        let c = load(&format!("{{ \"local\": false, \"machines\": {{ \"m\": {{ {body} }} }} }}"));
        assert!(!c.problems.is_empty(), "должно быть замечание: {body}");
        let m = c.machines.first();
        assert!(m.map(|m| m.services.is_empty() && m.tunnels.is_empty()).unwrap_or(true), "опасная запись не должна пройти: {body}");
    }
    assert!(load("{ \"local\": false, \"machines\": { \"bad name!\": { \"host\": \"h\", \"user\": \"u\" } } }").machines.is_empty());
    assert!(!load("{ \"machines\": { \"a\": { \"host\": \"h\" \"user\": \"u\" } } }").problems.is_empty(), "сломанная разметка - замечание, а не падение");
}

const ANSWER: &str = "@@host
devbox
@@cpu
2
cpu  180598 44 102236 3009975 23956 0 44253 0 0 0
1.96 1.55 1.22 1/778 139325
17603.72 30099.75
@@mem
MemTotal:        8132532 kB
MemFree:          874664 kB
MemAvailable:    4212584 kB
@@disk
Filesystem     1024-blocks     Used Available Capacity Mounted on
/dev/sda2        103017920 42112088  56380884      43% /
@@os
PRETTY_NAME=\"Ubuntu 24.04.5 LTS\"
@@conn 10.0.0.2 64441 10.0.0.15 22
@@addr
1: lo    inet 127.0.0.1/8 scope host lo
2: eth0    inet 10.0.0.15/24 brd 10.0.0.255 scope global eth0
20: wt0    inet 100.96.1.2/16 brd 100.96.255.255 scope global wt0
@@links
eth0
lo
wg0
wt0
@@units
active
active
inactive
@@docker
{\"Names\":\"web\",\"Image\":\"nginx\",\"State\":\"running\",\"Status\":\"Up 5 hours\"}
{\"Names\":\"bad;rm -rf\",\"Image\":\"x\",\"State\":\"running\",\"Status\":\"Up\"}
{\"Names\":\"old\",\"Image\":\"redis\",\"State\":\"exited\",\"Status\":\"Exited (0) 5 weeks ago\"}
@@rc 0
@@end
";

#[test]
fn answer_is_parsed() {
    let c = load(GOOD);
    let dev = &c.machines[0];
    let st = poll::parse(ANSWER, dev, None).expect("ответ должен разобраться");
    assert_eq!(st.name, "devbox");
    assert_eq!(st.cpus, 2);
    assert_eq!(st.os, "Ubuntu 24.04.5 LTS");
    assert_eq!(st.via_iface, "eth0");
    assert_eq!(st.root_used_pct, Some(43));
    assert_eq!(st.services["vpn"].state, SvcState::Starting, "интерфейс есть, адреса нет");
    assert_eq!(st.services["mesh"].state, SvcState::On);
    assert_eq!(st.services["mesh"].ip, "100.96.1.2");
    assert_eq!(st.services["dock"].state, SvcState::Off);
    let names: Vec<&str> = st.containers.as_ref().unwrap().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["web", "old"], "имя с лишними знаками отброшено, работающие идут первыми");
    assert!(poll::parse("Welcome to Ubuntu", dev, None).is_none());
}

#[test]
fn kube_names_and_filters() {
    use crate::kube::{context_ok, glob, label_ok, name_ok, pattern_ok};
    assert!(label_ok("market") && label_ok("kube-system") && !label_ok("-x") && !label_ok("Market") && !label_ok("a_b") && !label_ok(&"a".repeat(64)));
    assert!(name_ok("shop-app-7d9f8-x2k4q") && name_ok("a.b-c") && !name_ok("a..b") && !name_ok("a;rm") && !name_ok("a b") && !name_ok(""));
    assert!(pattern_ok("shop-*") && !pattern_ok("shop market") && !pattern_ok("a'b") && !pattern_ok("A*"));
    assert!(context_ok("admin@staging") && context_ok("arn:aws:eks:eu/x") && !context_ok("a b") && !context_ok("a\"b") && !context_ok("50%"));
    assert!(glob("shop-*", "shop-app-abc"));
    assert!(glob("shop-toolbox-*", "shop-toolbox-1-x"));
    assert!(!glob("shop-toolbox-*", "shop-app-x"));
    assert!(glob("*-queue-*", "imarket-queue-5d-x") && glob("*", "anything") && glob("exact", "exact"));
    assert!(!glob("exact", "exactly") && !glob("a*b", "ac") && glob("a*b*c", "aXbYc"));
}

#[test]
fn kube_settings_are_checked() {
    let key = std::env::temp_dir().join(format!("trc-kube-{}.yaml", std::process::id()));
    std::fs::write(&key, "apiVersion: v1").unwrap();
    let k = key.display().to_string().replace('\\', "/");
    let c = load(&format!(
        r#"{{ "machines": {{ "jump": {{ "host": "10.0.0.1", "user": "u" }}, "me": {{ "local": true }} }},
        "clusters": {{
          "staging": {{ "label": "Staging", "kubeconfig": "{k}", "via": "jump", "context": "admin@staging",
                        "namespaces": {{ "market": ["shop-*", "shop-*", "BAD", "a;b"], "payments": [], "Bad NS": [], "web": "app-*, worker-*" }} }},
          "all": {{ "kubeconfig": "{k}", "via": "me", "context": "a b" }},
          "nofile": {{ "label": "x" }},
          "bad name!": {{ "kubeconfig": "{k}" }}
        }} }}"#
    ));
    let _ = std::fs::remove_file(&key);
    assert_eq!(c.clusters.len(), 2, "{:?}", c.problems);
    let s = &c.clusters[0];
    assert_eq!((s.label.as_str(), s.via.as_str(), s.context.as_str()), ("Staging", "jump", "admin@staging"));
    let only = s.only.as_ref().unwrap();
    assert_eq!(only[0], ("market".to_string(), vec!["shop-*".to_string()]));
    assert_eq!(only[1], ("payments".to_string(), vec![]));
    assert_eq!(only[2], ("web".to_string(), vec!["app-*".to_string(), "worker-*".to_string()]));
    assert_eq!(only.len(), 3);
    // вход через этот компьютер невозможен, контекст с пробелом не принимается
    let a = &c.clusters[1];
    assert!(a.via.is_empty() && a.context.is_empty() && a.only.is_none());
    let p = c.problems.join("\n");
    for want in ["BAD", "a;b", "Bad NS", "via=me", "context", "nofile", "bad name!"] {
        assert!(p.contains(want), "нет замечания про {want}:\n{p}");
    }
}

/// Запись «этого компьютера» из окна настроек: одна, первая, с доступом MCP; "local": false убирает и её.
#[test]
fn local_entry_from_settings_window() {
    let c = Config::from_text(r#"{ "machines": { "local": { "local": true, "mcp": "act", "label": "X" }, "web": { "host": "10.0.0.1", "user": "me" } } }"#);
    assert_eq!(c.machines.iter().filter(|m| m.local).count(), 1);
    let m = &c.machines[0];
    assert!(m.local && m.label == "X" && m.mcp == crate::config::Access::Act && m.docker && m.docker_auto);
    let c = Config::from_text(r#"{ "machines": { "local": { "local": true, "docker": false } } }"#);
    assert!(!c.machines[0].docker && !c.machines[0].docker_auto);
    assert!(!Config::from_text(r#"{ "local": false, "machines": { "local": { "local": true } } }"#).machines.iter().any(|m| m.local));
    assert!(!Config::from_text(r#"{ "local": false }"#).machines.iter().any(|m| m.local));
    assert!(Config::from_text("{}").machines[0].local);
}

#[test]
fn interfaces_for_the_settings_pick_list() {
    let out = "@@addr\n1: lo    inet 127.0.0.1/8 scope host lo\n2: eth0    inet 10.0.0.5/24 brd 10.0.0.255 scope global eth0\n3: wg0    inet 10.8.0.2/32 scope global wg0\n@@links\nlo\neth0\nwg0\ndocker0\nveth1a2b3c\n-bad\nx y\n\n@@end\n";
    let v = poll::ifaces(out);
    let pairs: Vec<(&str, &str)> = v.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(pairs, [("eth0", "10.0.0.5"), ("wg0", "10.8.0.2"), ("docker0", "")]);
    assert!(poll::ifaces("junk").is_empty());
    let many: String = (0..100).map(|i| format!("e{i}\n")).collect();
    assert_eq!(poll::ifaces(&format!("@@links\n{many}")).len(), 64);
}

#[test]
fn units_for_the_settings_pick_list() {
    let out = "@@uloaded\n  ssh.service loaded active running OpenBSD Secure Shell server\n● bad.service loaded failed failed Bad\n  wg-quick@wg0.service loaded inactive dead WireGuard\n  we ird.service loaded active running x\n@@ufiles\nssh.service enabled enabled\nnetbird.service disabled enabled\nwg-quick@.service disabled enabled\nfoo.socket enabled enabled\n@@end\n";
    let v = poll::service_units(out);
    let pairs: Vec<(&str, &str)> = v.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(pairs, [("ssh", "active, running"), ("bad", "failed, failed"), ("wg-quick@wg0", "inactive, dead"), ("netbird", "disabled"), ("wg-quick@", "disabled")]);
    assert!(poll::service_units("junk").is_empty());
}

#[test]
fn remote_listing() {
    use crate::files::{name_ok, parse_list, path_ok};
    // ответ машины: содержимое папки
    let (path, list) = parse_list("/srv/sites\nf\t120\t1765300000.5\tb file.txt\nd\t4096\t1765300001.0\tZeta\nd\t4096\t1\talpha\nN\t0\t0\tbroken\n", "/srv/sites/");
    assert_eq!(path, "/srv/sites");
    assert_eq!(list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["alpha", "Zeta", "b file.txt", "broken"], "папки первыми, дальше по алфавиту");
    assert_eq!((list[2].kind, list[2].size, list[2].mtime), ('f', 120, 1765300000));
    let (_, plain) = parse_list("/x\nsub/\nfile\n", "/x");
    assert_eq!((plain[0].kind, plain[0].name.as_str(), plain[1].kind), ('d', "sub", 'f'), "запасной ответ ls");
    assert!(path_ok("/a b/c") && !path_ok("a/b") && !path_ok("/a\nb"));
    assert!(name_ok("a 'b' $c.txt") && !name_ok("a/b") && !name_ok("..") && !name_ok(""));
}

#[test]
fn names_from_machines_stay_in_their_folder() {
    use crate::files::{inside, local_name_ok};
    use std::path::Path;
    for good in ["a.txt", "папка $x", "-n.txt", ".env", "a 'b'"] {
        assert!(local_name_ok(good), "{good}");
    }
    for bad in ["COM¹", "conin$", "CONOUT$.txt", "D:", "C:x", "a:b", "..\\..\\x", "a\\b", "x?", "con", "CON.txt", "lpt1", "name.", "name ", "..", ".", "", "a/b"] {
        assert!(!local_name_ok(bad), "{bad}");
    }
    assert_eq!(inside(Path::new("./sub/f.txt")).unwrap(), Path::new("sub").join("f.txt"));
    assert_eq!(inside(Path::new("./")).unwrap(), Path::new(""));
    for bad in ["./../x", "/x", "./sub/../../x", "./C:/Users/x", "./a\\..\\..\\x", "./con"] {
        assert!(inside(Path::new(bad)).is_none(), "{bad}");
    }
}

/// Поток tar с машины, которой нельзя доверять: распаковка не выходит за пределы папки.
#[test]
fn hostile_folder_stream_stays_inside() {
    fn entry(out: &mut Vec<u8>, path: &str, kind: tar::EntryType, link: &str, body: &[u8]) {
        let mut h = tar::Header::new_gnu();
        h.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        h.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        h.set_entry_type(kind);
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(body);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    use tar::EntryType::{Directory, Link, Regular, Symlink};
    let mut t = Vec::new();
    entry(&mut t, "./", Directory, "", b"");
    entry(&mut t, "./ok.txt", Regular, "", b"hello");
    entry(&mut t, "./../evil.txt", Regular, "", b"x");
    entry(&mut t, "./sub/again.txt", Link, "./ok.txt", b"");
    entry(&mut t, "./outside.txt", Link, "./../../etc/passwd", b"");
    entry(&mut t, "./s", Symlink, "/etc", b"");
    entry(&mut t, "./con", Regular, "", b"x");
    entry(&mut t, "./a:b", Regular, "", b"x");
    entry(&mut t, "./sub/../../x.txt", Regular, "", b"x");
    entry(&mut t, "/abs.txt", Regular, "", b"x");
    t.extend_from_slice(&[0u8; 1024]);

    let base = std::env::temp_dir().join(format!("trc-unpack-{}", std::process::id()));
    let dest = base.join("top");
    std::fs::create_dir_all(&dest).unwrap();
    let mut tree = crate::files::Tree::default();
    let broken = crate::files::unpack(&t[..], &dest, &mut tree);
    let read = |p: &std::path::Path| std::fs::read_to_string(p).ok();
    assert_eq!(broken, "");
    assert_eq!(read(&dest.join("ok.txt")).as_deref(), Some("hello"));
    assert_eq!(read(&dest.join("sub").join("again.txt")).as_deref(), Some("hello"), "второе имя файла - копией");
    assert_eq!((tree.files, tree.skipped), (2, 7), "{tree:?}");
    assert!(!base.join("evil.txt").exists() && !dest.join("s").exists() && !dest.join("outside.txt").exists());
    let mut names: Vec<String> = std::fs::read_dir(&dest).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["ok.txt", "sub"]);
    let _ = std::fs::remove_dir_all(&base);

    // служебная запись в гигабайт: поток обрывается на заголовке, память не тратится
    let mut huge = Vec::new();
    entry(&mut huge, "././@LongLink", tar::EntryType::GNULongName, "", b"");
    let size = format!("{:011o}", 3u64 << 30);
    huge[124..135].copy_from_slice(size.as_bytes());
    let mut h = tar::Header::from_byte_slice(&huge[..512]).clone();
    h.set_cksum();
    huge[..512].copy_from_slice(h.as_bytes());
    std::fs::create_dir_all(&dest).unwrap();
    let mut tree = crate::files::Tree::default();
    let broken = crate::files::unpack(&huge[..], &dest, &mut tree);
    assert!(!broken.is_empty() && tree.files == 0, "огромная служебная запись должна остановить поток: {broken:?}");

    // размер больше 64 бит в двоичном виде - подлог, поток останавливается
    let mut forged = Vec::new();
    entry(&mut forged, "./x.txt", Regular, "", b"");
    forged[124] = 0x80;
    forged[125] = 1;
    forged[132..136].copy_from_slice(&[0, 0, 2, 0]);
    let mut h = tar::Header::from_byte_slice(&forged[..512]).clone();
    h.set_cksum();
    forged[..512].copy_from_slice(h.as_bytes());
    let mut tree = crate::files::Tree::default();
    assert!(!crate::files::unpack(&forged[..], &dest, &mut tree).is_empty(), "подлог размера должен остановить поток");
    assert_eq!(crate::files::header_size(&[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0]), Some(512));
    assert_eq!(crate::files::header_size(b"00000001000 "), Some(512));

    // обычное длинное имя (своя служебная запись) проходит
    let mut normal = Vec::new();
    {
        let mut b = tar::Builder::new(&mut normal);
        let long = format!("./{}file.txt", "папка-с-длинным-именем/".repeat(6)); // путь длиннее 100 байт
        let mut hd = tar::Header::new_gnu();
        hd.set_size(2);
        hd.set_mode(0o644);
        b.append_data(&mut hd, &long, &b"ok"[..]).unwrap();
        b.finish().unwrap();
    }
    let mut tree = crate::files::Tree::default();
    assert_eq!(crate::files::unpack(&normal[..], &dest, &mut tree), "");
    assert_eq!(tree.files, 1, "{tree:?}");
    let _ = std::fs::remove_dir_all(&base);
}

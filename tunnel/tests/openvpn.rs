//! Runs the tunnel against the real OpenVPN server (see tests/ovpnserver.mjs). Needs openvpn and
//! admin rights: `OVPNSERVER=/path/to/tests/ovpnserver.mjs cargo test -p lean-browser-tunnel`.
//! Without OVPNSERVER, these tests are skipped.

mod common;

use common::{carry_traffic, dial, request};
use lean_browser_core::openvpn::UnrelatedServers;
use lean_browser_core::{Login, VpnManager, VpnProfile};
use lean_browser_tunnel::Tunnel;
use std::net::SocketAddr;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

struct Server {
    child: Child,
    config: String,
}

impl Server {
    /// Lets the server end by itself, so that it can clean up its network device.
    async fn stop(mut self) {
        self.child.stdin.take();
        self.child.wait().await.unwrap();
    }
}

async fn start_server(mode: &str, port: u16) -> Option<Server> {
    start_server_with(&["-mode", mode], port).await
}

async fn start_server_with(args: &[&str], port: u16) -> Option<Server> {
    let Ok(script) = std::env::var("OVPNSERVER") else {
        println!("skipped: OVPNSERVER is not set");
        return None;
    };
    let conf = std::env::temp_dir().join(format!("lean-ovpn-{port}.ovpn"));
    let mut child = Command::new(script)
        .args(args)
        .args(["-port", &port.to_string(), "-conf"])
        .arg(&conf)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("READY"));
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    let config = std::fs::read_to_string(conf).unwrap();
    Some(Server { child, config })
}

async fn connect(config: &str, password: Option<&str>) -> Result<Tunnel, String> {
    let mut vpn = VpnManager::new();
    let profile = VpnProfile::parse("test", config)?;
    lean_browser_tunnel::check(&profile)?;
    vpn.add(profile);
    if let Some(password) = password {
        let login = Login {
            username: "tester".into(),
            password: password.into(),
        };
        vpn.set_login("test", login);
    }
    Tunnel::start(&vpn.profile("test").unwrap(), 0).await
}

fn address(port: u16) -> String {
    format!("10.77.{}.2", port % 256)
}

#[tokio::test(flavor = "multi_thread")]
async fn carries_traffic() {
    let Some(server) = start_server("crypt", 21001).await else {
        return;
    };
    let tunnel = connect(&server.config, None).await.unwrap();
    assert!(tunnel.is_up());
    let ip = request(&tunnel, "GET /ip", b"").await;
    assert_eq!(ip, address(21001).as_bytes());
    carry_traffic(&tunnel, 50_000_000).await;

    // The server pushes routes for its own network only.
    assert_eq!(dial(&tunnel, "127.0.0.1").await.unwrap_err(), 2);
    assert_eq!(dial(&tunnel, "1.1.1.1").await.unwrap_err(), 2);
    assert_eq!(dial(&tunnel, "elsewhere.example").await.unwrap_err(), 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn signs_in_with_a_password_over_tcp() {
    let Some(server) = start_server("login", 21002).await else {
        return;
    };
    let error = |result: Result<Tunnel, String>| result.err().unwrap();
    let missing = error(connect(&server.config, None).await);
    assert!(missing.contains("Enter the username"), "{missing}");
    let wrong = error(connect(&server.config, Some("wrong")).await);
    assert!(wrong.contains("did not accept"), "{wrong}");

    let tunnel = connect(&server.config, Some("secret word")).await.unwrap();
    carry_traffic(&tunnel, 20_000_000).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn connects_to_an_old_server() {
    let Some(server) = start_server("old", 21003).await else {
        return;
    };
    let tunnel = connect(&server.config, None).await.unwrap();
    carry_traffic(&tunnel, 20_000_000).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn connects_with_its_own_tls_crypt_key() {
    let Some(server) = start_server("crypt2", 21004).await else {
        return;
    };
    let tunnel = connect(&server.config, None).await.unwrap();
    carry_traffic(&tunnel, 20_000_000).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keeps_connections_open_while_keys_change() {
    let Some(server) = start_server("renew", 21005).await else {
        return;
    };
    // The client asks for new keys as well.
    for config in [
        server.config.clone(),
        format!("{}reneg-sec 3\n", server.config),
    ] {
        let tunnel = connect(&config, Some("secret word")).await.unwrap();
        for _ in 0..24 {
            let data = timeout(
                Duration::from_secs(2),
                request(&tunnel, "GET /bytes?n=300000", b""),
            );
            assert_eq!(data.await.expect("too slow").len(), 300_000);
            assert!(tunnel.is_up());
            sleep(Duration::from_millis(500)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn loads_nothing_while_the_server_is_gone_and_recovers() {
    let Some(server) = start_server("crypt", 21006).await else {
        return;
    };
    let tunnel = connect(&server.config, None).await.unwrap();
    server.stop().await;
    let blocked = timeout(Duration::from_secs(6), dial(&tunnel, "lean.vpn")).await;
    assert!(!matches!(blocked, Ok(Ok(_))));
    assert!(!tunnel.is_up());
    assert!(tunnel.error().is_none());

    let _server = start_server("crypt", 21006).await;
    timeout(Duration::from_secs(30), async {
        while !tunnel.is_up() {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("did not connect again");
    let ip = request(&tunnel, "GET /ip", b"").await;
    assert_eq!(ip, address(21006).as_bytes());
}

#[tokio::test(flavor = "multi_thread")]
async fn moves_to_a_new_socket() {
    let Some(server) = start_server("crypt", 21007).await else {
        return;
    };
    let tunnel = connect(&server.config, None).await.unwrap();
    for _ in 0..3 {
        tunnel.wake().await;
        let ip = timeout(Duration::from_secs(5), request(&tunnel, "GET /ip", b"")).await;
        assert_eq!(ip.unwrap(), address(21007).as_bytes());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn copes_with_lost_packets() {
    let Some(server) = start_server("crypt", 21011).await else {
        return;
    };
    // Between the client and the server, every 12th packet disappears.
    let relay = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let config = server.config.replace(
        "127.0.0.1 21011",
        &format!("127.0.0.1 {}", relay.local_addr().unwrap().port()),
    );
    tokio::spawn(async move {
        let server = "127.0.0.1:21011".parse().unwrap();
        let mut client = server;
        let mut buffer = [0; 2000];
        for count in 1.. {
            let Ok((length, from)) = relay.recv_from(&mut buffer).await else {
                continue;
            };
            let to = if from == server { client } else { server };
            if from != server {
                client = from;
            }
            if count % 12 != 0 {
                let _ = relay.send_to(&buffer[..length], to).await;
            }
        }
    });
    let tunnel = connect(&config, None).await.unwrap();
    for _ in 0..10 {
        let data = request(&tunnel, "GET /bytes?n=200000", b"");
        let data = timeout(Duration::from_secs(10), data).await.unwrap();
        assert_eq!(data.len(), 200_000);
    }
}

/// Passes packets on after `delay`, as if the server were far away. Returns its port.
async fn far_away(server: u16, delay: Duration) -> u16 {
    let relay = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let port = relay.local_addr().unwrap().port();
    let (queue, mut waiting) = tokio::sync::mpsc::unbounded_channel::<(Instant, Vec<u8>, _)>();
    let sender = relay.clone();
    tokio::spawn(async move {
        while let Some((due, packet, to)) = waiting.recv().await {
            tokio::time::sleep_until(due.into()).await;
            let _ = sender.send_to(&packet, to).await;
        }
    });
    tokio::spawn(async move {
        let server = SocketAddr::from(([127, 0, 0, 1], server));
        let mut client = server;
        let mut buffer = [0; 2000];
        loop {
            let Ok((length, from)) = relay.recv_from(&mut buffer).await else {
                continue;
            };
            let to = if from == server { client } else { server };
            if from != server {
                client = from;
            }
            let _ = queue.send((Instant::now() + delay, buffer[..length].to_vec(), to));
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
async fn loses_little_time_on_a_far_server() {
    let Some(server) = start_server("crypt", 21016).await else {
        return;
    };
    let round_trip = Duration::from_millis(200);
    let port = far_away(21016, round_trip / 2).await;
    let config = server
        .config
        .replace("127.0.0.1 21016", &format!("127.0.0.1 {port}"));
    let tunnel = connect(&config, None).await.unwrap();

    let started = Instant::now();
    dial(&tunnel, "lean.vpn").await.unwrap();
    println!("first connection: {:?}", started.elapsed());
    let started = Instant::now();
    dial(&tunnel, "lean.vpn").await.unwrap();
    let next = started.elapsed();
    println!("next connection: {next:?}");

    let started = Instant::now();
    let data = request(&tunnel, "GET /bytes?n=20000000", b"").await;
    println!("20 MB: {:?}", started.elapsed());
    assert_eq!(data.len(), 20_000_000);
    // The address of the site was known by then, so this only waited for the site.
    assert!(next < round_trip * 7 / 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_another_dns_server_when_one_is_silent() {
    let Some(server) = start_server("crypt", 21017).await else {
        return;
    };
    // Nobody has this address, and the one that the server names comes after it.
    let config = format!("{}dhcp-option DNS 10.77.25.99\n", server.config);
    let tunnel = connect(&config, None).await.unwrap();
    let started = Instant::now();
    dial(&tunnel, "lean.vpn").await.unwrap();
    println!("with a silent DNS server: {:?}", started.elapsed());
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_the_wrong_server() {
    let Some(server) = start_server("crypt", 21008).await else {
        return;
    };
    let other_name = server.config.replace("server name", "other name");
    let error = connect(&other_name, None).await.err().unwrap();
    assert!(error.contains("different server"), "{error}");

    // The certificate of the client, which is not one that signs others.
    let start = server.config.find("<cert>").unwrap() + "<cert>".len();
    let end = server.config.find("</cert>").unwrap();
    let ca_start = server.config.find("<ca>").unwrap() + "<ca>".len();
    let ca_end = server.config.find("</ca>").unwrap();
    let mut other_ca = server.config.clone();
    other_ca.replace_range(ca_start..ca_end, &server.config[start..end]);
    let error = connect(&other_ca, None).await.err().unwrap();
    assert!(error.contains("right server"), "{error}");
}

#[tokio::test]
async fn reports_a_server_that_does_not_answer() {
    let config = "remote 127.0.0.1 21009\n<ca>\nx\n</ca>\n";
    let error = connect(config, None).await.err().unwrap();
    assert!(error.contains("<ca> certificate"), "{error}");
    let Some(server) = start_server("login", 21010).await else {
        return;
    };
    let gone = server.config.replace("127.0.0.1 21010", "127.0.0.1 21009");
    let error = connect(&gone, Some("x")).await.err().unwrap();
    assert!(error.contains("Could not reach"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn finds_a_server_that_works_among_unrelated_ones() {
    let Some(server) = start_server("crypt", 21012).await else {
        return;
    };
    // The first accepts connections but stays silent, the second is closed.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    let dead = format!("remote 127.0.0.1 {port} tcp\nremote 127.0.0.1 1 tcp\n");
    let profile = unrelated(&(dead + &server.config));
    let tunnel = timeout(Duration::from_secs(8), Tunnel::start(&profile, 0));
    let tunnel = tunnel.await.unwrap().unwrap();
    assert_eq!(tunnel.server(), "127.0.0.1:21012");
    carry_traffic(&tunnel, 1_000_000).await;
}

fn unrelated(config: &str) -> VpnProfile {
    let mut profile = VpnProfile::parse("test", config).unwrap();
    let VpnProfile::OpenVpn(openvpn) = &mut profile else {
        unreachable!()
    };
    openvpn.unrelated_servers = Some(UnrelatedServers {
        site: "lean.vpn:80".into(),
        prefer_first: false,
        speeds: Vec::new(),
        avoid: None,
        none_works: "None works".into(),
    });
    profile
}

#[tokio::test(flavor = "multi_thread")]
async fn moves_on_from_servers_that_lead_nowhere_or_go_away() {
    let shared = ["-mode", "crypt", "-keys", "shared"];
    let nowhere = [&shared[..], &["-nowhere"]].concat();
    // One after the other, since the first makes the keys.
    let Some(first) = start_server_with(&nowhere, 21013).await else {
        return;
    };
    let second = start_server_with(&shared, 21014).await.unwrap();
    let error = Tunnel::start(&unrelated(&first.config), 0).await.err();
    assert_eq!(error.unwrap(), "None works");

    let third = start_server_with(&shared, 21015).await.unwrap();
    let others = "remote 127.0.0.1 21014\nremote 127.0.0.1 21015\n";
    let profile = unrelated(
        &first
            .config
            .replace("nobind\n", &format!("nobind\n{others}")),
    );
    let tunnel = Tunnel::start(&profile, 0).await.unwrap();
    let port = |tunnel: &Tunnel| tunnel.server().rsplit(':').next().unwrap().to_string();
    let used = port(&tunnel);
    assert!(["21014", "21015"].contains(&used.as_str()), "{used}");
    let ip = |port: &str| address(port.parse().unwrap()).into_bytes();
    assert_eq!(request(&tunnel, "GET /ip", b"").await, ip(&used));

    let (gone, stays) = if used == "21014" {
        (second, third)
    } else {
        (third, second)
    };
    gone.stop().await;
    timeout(Duration::from_secs(20), async {
        while port(&tunnel) == used || !tunnel.is_up() {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("did not move to the other server");
    assert_eq!(request(&tunnel, "GET /ip", b"").await, ip(&port(&tunnel)));
    stays.stop().await;
}

/// The files of VPN Gate share a client certificate in an old form.
#[test]
fn accepts_the_servers_that_come_with_the_app() {
    let profile = VpnManager::new().profile(lean_browser_core::BEST).unwrap();
    lean_browser_tunnel::check(&profile).unwrap();
}

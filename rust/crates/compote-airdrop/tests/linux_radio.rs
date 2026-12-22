//! The helper on a real kernel, with simulated Wi-Fi cards (`mac80211_hwsim`): two computers and
//! an access point, each in a network namespace of its own.
//!
//! Ignored by default. Root is needed for one thing, to load the module without any card:
//!
//! ```text
//! sudo modprobe mac80211_hwsim radios=0
//! cargo test -p compote-airdrop --test linux_radio -- --ignored --nocapture
//! sudo modprobe -r mac80211_hwsim
//! ```
//!
//! Everything else happens in a user namespace, where the test is root over nothing but itself:
//! the cards are made in it and go with it, and the computer's own network, NetworkManager and
//! files are out of its reach. It uses `unshare`, `ip`, `iw`, `setcap` and `wpa_supplicant`
//! (whose station is connected again by itself), and `NetworkManager` with `dbus-daemon` for one
//! of the two computers.

#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "the test asks for simulated cards only")]
#[path = "../src/radio/netlink.rs"]
mod netlink;

use std::{
    collections::BTreeSet,
    env, fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, sleep},
    time::{Duration, Instant},
};

use compote_airdrop::{
    awdl::{Config, Event, Link, MacAddr},
    radio::{self, Back, CHANNEL, Card},
};

/// What a copy of this program plays, when it is not the test itself.
const ROLE: &str = "COMPOTE_TEST_ROLE";
const HELPER: &str = env!("CARGO_BIN_EXE_compote-awdl");

fn sh(script: &str) -> String {
    let output = Command::new("sh").args(["-ec", script]).output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{script}\n{error}");
    String::from_utf8(output.stdout).unwrap()
}

fn until(what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        assert!(Instant::now() < end, "waited {seconds} s for {what}");
        sleep(Duration::from_millis(50));
    }
}

/// This test again, in namespaces of its own, as `role`.
fn play(test: &str, unshare: &[&str], role: &str) -> Command {
    let mut command = Command::new("unshare");
    command
        .args(unshare)
        .arg(env::current_exe().unwrap())
        .args([test, "--exact", "--ignored", "--nocapture"])
        .env(ROLE, role);
    command
}

/// Root in a user namespace, whose processes all end with it.
const WORLD: &[&str] = &["-Urnm", "--pid", "--fork", "--mount-proc", "--kill-child"];

/// Hides what the namespace could still reach of the computer: its services, by their sockets,
/// and the places that compote is set up in.
fn hide() {
    sh("mount -t sysfs -o ro none /sys
        for d in /run /var/lib /usr/local; do mount -t tmpfs none $d; done");
}

/// As `compote setup --airdrop` does.
fn install() {
    let mut child = Command::new("sh")
        .args(["-c", &radio::install_script(0, 0)])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let helper = fs::read(HELPER).unwrap();
    child.stdin.take().unwrap().write_all(&helper).unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
#[ignore = "needs user namespaces: cargo test --test linux_radio -- --ignored"]
fn the_helper_is_installed_with_its_two_rights() {
    const TEST: &str = "the_helper_is_installed_with_its_two_rights";
    if env::var(ROLE).is_err() {
        assert!(play(TEST, WORLD, "world").status().unwrap().success());
        return;
    }
    hide();
    assert!(Card::take().err().unwrap().contains("not set up"));
    install();
    // Again, over itself.
    install();
    let rights = sh(&format!("getcap {}", radio::HELPER));
    assert!(rights.contains("cap_net_admin,cap_net_raw=ep"), "{rights}");
    assert_eq!(
        sh(&format!(
            "stat -c '%a %u' {} /var/lib/compote-awdl",
            radio::HELPER
        )),
        "750 0\n700 0\n"
    );
    assert_eq!(fs::read(radio::HELPER).unwrap(), fs::read(HELPER).unwrap());
    // It does nothing for one who runs it by hand.
    let run = |arguments: &[&str]| {
        let mut helper = Command::new(radio::HELPER);
        let output = helper.args(arguments).stdin(Stdio::null()).output();
        let output = output.unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    for arguments in [&[][..], &["run"], &["run", "--simulated"], &["wlan0"]] {
        let (done, said) = run(arguments);
        assert!(
            !done && said.contains("compote runs this program itself"),
            "{said}"
        );
    }
    // Without its rights, it says how to get them.
    let bare = Command::new("setpriv")
        .args(["--bounding-set=-all", HELPER, "restore"])
        .output()
        .unwrap();
    let said = String::from_utf8(bare.stderr).unwrap();
    assert!(said.contains("does not have its rights"), "{said}");
}

#[test]
#[ignore = "needs the module mac80211_hwsim: see the top of the file"]
fn two_computers_exchange_ipv6_and_get_their_wifi_back() {
    const TEST: &str = "two_computers_exchange_ipv6_and_get_their_wifi_back";
    match env::var(ROLE).as_deref() {
        Err(_) => {
            assert!(
                Path::new("/sys/module/mac80211_hwsim").exists(),
                "run first: sudo modprobe mac80211_hwsim radios=0"
            );
            assert!(play(TEST, WORLD, "world").status().unwrap().success());
        }
        Ok("world") => world(TEST),
        Ok(role) => computer(role),
    }
}

const NETWORK: &str = "compote-test";

/// Makes three cards, keeps one for the access point and gives each computer one.
fn world(test: &str) {
    const NEW_RADIO: u8 = 4;
    hide();
    install();
    // The kernel ends an access point or a connection when a socket of the same number closes in
    // any network namespace. The number comes from the process's: another run has others.
    let run = fs::metadata("/proc/self/ns/net").unwrap().ino() % 200;
    fs::write("/proc/sys/kernel/ns_last_pid", (run * 20_000).to_string()).unwrap();
    let mut simulator = netlink::Generic::open("MAC80211_HWSIM").unwrap();
    for _ in 0..3 {
        let asked = netlink::Attrs::default();
        simulator.request(NEW_RADIO, 0, asked).unwrap();
    }
    let cards = names("/sys/class/ieee80211");
    assert_eq!(cards.len(), 3, "{cards:?}");
    let mut computers: Vec<(&str, Child)> = Vec::new();
    for (role, card) in ["managed", "plain"].into_iter().zip(&cards) {
        let mut child = play(test, &["-nm"], role)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        assert!(lines.any(|line| line.unwrap().contains("ready for its card")));
        thread::spawn(move || {
            lines
                .map_while(Result::ok)
                .for_each(|l| eprintln!("{role}: {l}"));
        });
        sh(&format!("iw phy {card} set netns {}", child.id()));
        child.stdin.take().unwrap().write_all(b"go\n").unwrap();
        computers.push((role, child));
    }
    // On channel 1, so that the cell is on another.
    let point = interface();
    let settings = format!(
        "ap_scan=2\nnetwork={{\nssid=\"{NETWORK}\"\nmode=2\nfrequency=2412\nkey_mgmt=NONE\n}}\n"
    );
    let mut access = supplicant(&point, &settings);
    let ended: Vec<_> = computers
        .iter_mut()
        .map(|(role, child)| (*role, child.wait().unwrap().success()))
        .collect();
    access.kill().unwrap();
    access.wait().unwrap();
    assert_eq!(ended, [("managed", true), ("plain", true)]);
}

fn names(directory: &str) -> BTreeSet<String> {
    let found = fs::read_dir(directory).unwrap();
    let name = |entry: std::io::Result<fs::DirEntry>| entry.unwrap().file_name();
    found.map(|e| name(e).into_string().unwrap()).collect()
}

/// The only Wi-Fi interface here.
fn interface() -> String {
    let all = names("/sys/class/net");
    let is_wifi = |n: &&String| {
        Path::new("/sys/class/net")
            .join(n)
            .join("phy80211")
            .exists()
    };
    all.iter().find(is_wifi).unwrap().clone()
}

fn supplicant(interface: &str, settings: &str) -> Child {
    let file = format!("/run/{interface}.conf");
    fs::write(&file, settings).unwrap();
    Command::new("wpa_supplicant")
        .args(["-i", interface, "-D", "nl80211", "-c", &file])
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

/// NetworkManager and what it needs, all of this namespace.
fn network_manager(interface: &str) -> Vec<Child> {
    const BUS: &str = r#"<busconfig><type>system</type>
        <listen>unix:path=/run/dbus/system_bus_socket</listen><auth>EXTERNAL</auth>
        <policy context="default"><allow user="*"/><allow own="*"/>
        <allow send_type="method_call"/><allow send_type="signal"/>
        <allow send_type="method_return"/><allow send_type="error"/>
        <allow receive_type="method_call"/><allow receive_type="signal"/>
        <allow receive_type="method_return"/><allow receive_type="error"/>
        </policy></busconfig>"#;
    const SETTINGS: &str = "[main]\nplugins=keyfile\ndns=none\nrc-manager=unmanaged\n";
    // It loads only plugins that are root's, and the computer's root is nobody here.
    sh("mount -t tmpfs none /etc/NetworkManager
        cp -r /usr/lib/NetworkManager /run/plugins
        mount --bind /run/plugins /usr/lib/NetworkManager
        mkdir -p /run/dbus /var/lib/NetworkManager /etc/NetworkManager/system-connections");
    fs::write("/run/bus.conf", BUS).unwrap();
    fs::write("/etc/NetworkManager/NetworkManager.conf", SETTINGS).unwrap();
    let profile = "/etc/NetworkManager/system-connections/test.nmconnection";
    let uuid = "0b6e3b5c-0000-4000-8000-000000000001";
    fs::write(
        profile,
        format!(
            "[connection]\nid=test\nuuid={uuid}\ntype=wifi\ninterface-name={interface}\n\
             [wifi]\nssid={NETWORK}\n[ipv4]\nmethod=manual\naddress1=192.0.2.1/24\n\
             [ipv6]\nmethod=disabled\n"
        ),
    )
    .unwrap();
    sh(&format!("chmod 600 {profile}"));
    let start = |program: &str, arguments: &[&str]| {
        let mut command = Command::new(program);
        let log = fs::File::create(format!("/run/{program}.log")).unwrap();
        let command = command.args(arguments).stdout(log.try_clone().unwrap());
        command.stderr(log).spawn().unwrap()
    };
    let bus = start("dbus-daemon", &["--config-file=/run/bus.conf", "--nofork"]);
    until("the bus", 5, || {
        Path::new("/run/dbus/system_bus_socket").exists()
    });
    let supplicant = start("wpa_supplicant", &["-u"]);
    let manager = start("NetworkManager", &["--debug"]);
    vec![bus, supplicant, manager]
}

/// Each interface that has a channel, as `iw` tells: its name, its type and its channel.
fn on_channels() -> Vec<(String, String, String)> {
    let output = Command::new("iw").arg("dev").output().unwrap();
    let output = String::from_utf8(output.stdout).unwrap();
    let mut found = Vec::new();
    let (mut name, mut kind) = ("", "");
    for line in output.lines().map(str::trim) {
        match line.split_once(' ') {
            Some(("Interface", n)) => (name, kind) = (n, ""),
            Some(("type", k)) => kind = k,
            Some(("channel", c)) => found.push((name.into(), kind.into(), c.into())),
            _ => {}
        }
    }
    found
}

fn is_connected(interface: &str) -> bool {
    let carrier = fs::read_to_string(format!("/sys/class/net/{interface}/carrier"));
    carrier.is_ok_and(|c| c.trim() == "1")
        && on_channels()
            .iter()
            .any(|(n, k, _)| n == interface && k == "managed")
}

fn has_ours() -> bool {
    names("/sys/class/net")
        .iter()
        .any(|n| n.starts_with("compote"))
}

fn kill(signal: &str, card: &Card) {
    sh(&format!("kill -{signal} {}", card.helper()));
}

/// A computer whose Wi-Fi is connected: AWDL with the other, then every way of ending.
fn computer(role: &str) {
    hide_again();
    println!("ready for its card");
    std::io::stdin().read_line(&mut String::new()).unwrap();
    sh("ip link set lo up");
    let wifi = interface();
    let settings = format!("network={{\nssid=\"{NETWORK}\"\nkey_mgmt=NONE\nscan_freq=2412\n}}\n");
    let _programs = match role {
        "managed" => network_manager(&wifi),
        _ => vec![supplicant(&wifi, &settings)],
    };
    // What they say is lost with the namespace.
    let said = std::panic::catch_unwind(|| {
        until("the Wi-Fi to connect", 40, || is_connected(&wifi));
    });
    if said.is_err() {
        panic!(
            "{}",
            sh("nmcli device; nmcli device show; tail -n 60 /run/*.log; true")
        );
    }

    // At every moment: never a channel for the station and for the cell.
    let is_over = Arc::new(AtomicBool::new(false));
    let watch = thread::spawn({
        let is_over = is_over.clone();
        move || {
            let (mut looks, mut cells) = (0, 0);
            while !is_over.load(Ordering::Relaxed) {
                let on = on_channels();
                let station = on.iter().any(|(_, kind, _)| kind == "managed");
                let cell = on.iter().find(|(_, kind, _)| kind == "IBSS");
                assert!(!(station && cell.is_some()), "{on:?}");
                if let Some((.., channel)) = cell {
                    assert!(channel.starts_with("6 (2437 MHz)"), "{on:?}");
                    cells += 1;
                }
                looks += 1;
                sleep(Duration::from_millis(10));
            }
            (looks, cells)
        }
    });
    let back = |how: &str, wifi: &str| {
        assert!(!has_ours(), "{how}");
        assert!(is_connected(wifi), "{how}");
        println!("{how}: no interface left, Wi-Fi connected");
    };

    // The simulated card is not taken for a real one.
    let refused = Card::take().err().unwrap();
    assert!(
        refused.contains("mac80211_hwsim") && refused.contains("simulated"),
        "{refused}"
    );
    assert!(radio::check().unwrap_err().contains("mac80211_hwsim"));
    back("refused", &wifi);

    let mut card = Card::take_simulated().unwrap();
    let status = fs::read_to_string(format!("/proc/{}/status", card.helper())).unwrap();
    for line in [
        "CapInh:\t0000000000000000",
        "CapPrm:\t0000000000001000",
        "NoNewPrivs:\t1",
    ] {
        assert!(status.contains(line), "{status}");
    }
    let second = Card::take_simulated().err().unwrap();
    assert!(second.contains("another compote"), "{second}");
    assert!(!is_connected(&wifi));
    exchange(&mut card, role);
    assert_eq!(card.give_back(), Ok(Back::Connected));
    back("a normal end", &wifi);

    let card = Card::take_simulated().unwrap();
    kill("TERM", &card);
    assert_eq!(card.give_back(), Ok(Back::Connected));
    back("SIGTERM", &wifi);

    let card = Card::take_simulated().unwrap();
    kill("KILL", &card);
    assert_eq!(card.give_back(), Ok(Back::Connected));
    back("kill -9 of the helper", &wifi);

    // The caller dies: nobody tells the helper to end but its socket.
    drop(Card::take_simulated().unwrap());
    until("the helper alone", 60, || {
        !has_ours() && is_connected(&wifi)
    });
    back("the caller gone", &wifi);
    until("the record", 10, || {
        // The two computers share the directory: each has the file of its network.
        let network = fs::metadata("/proc/self/ns/net").unwrap().ino();
        !Path::new(&format!("/var/lib/compote-awdl/{network}")).exists()
    });

    // Both die, and compote is started again.
    let card = Card::take_simulated().unwrap();
    kill("KILL", &card);
    std::mem::forget(card);
    until("the kernel", 5, || !has_ours());
    assert!(!is_connected(&wifi), "nothing gave it back yet");
    let card = Card::take_simulated().unwrap();
    assert_eq!(card.give_back(), Ok(Back::Connected));
    back("both killed, then a new start", &wifi);

    let card = Card::take_simulated().unwrap();
    kill("KILL", &card);
    std::mem::forget(card);
    until("the kernel", 5, || !has_ours());
    assert_eq!(radio::restore(), Ok(Some(Back::Connected)));
    assert_eq!(radio::restore(), Ok(None));
    back("both killed, then a restore", &wifi);

    is_over.store(true, Ordering::Relaxed);
    let (looks, cells) = watch.join().unwrap();
    assert!(cells > 0);
    println!("{looks} looks at the channels, {cells} with the cell");
}

/// The namespace of the computer sees the network of its own.
fn hide_again() {
    sh("mount -t sysfs -o ro none /sys
        mount -t tmpfs none /run");
}

/// An IPv6 packet with no upper layer (next header 59).
fn packet(from: MacAddr, to: MacAddr, number: u16) -> Vec<u8> {
    let mut out = vec![0x60, 0, 0, 0, 0, 200, 59, 64];
    out.extend(from.link_local().octets());
    out.extend(to.link_local().octets());
    out.extend(number.to_be_bytes().repeat(100));
    out
}

/// Sends the other computer numbered IPv6 packets over AWDL, until each has 100 of the other's.
fn exchange(card: &mut Card, name: &str) {
    const WANTED: usize = 100;
    let own = card.address();
    let mut link = Link::new(card, Config::new(own, name, CHANNEL), radio::clock()).unwrap();
    let (mut peer, mut sent, mut got) = (None, 0u16, BTreeSet::new());
    let start = Instant::now();
    let mut full = None;
    // The other may start later, and needs ours after we have its own.
    while full.is_none_or(|at: Instant| at.elapsed() < Duration::from_secs(5)) {
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "{sent} sent, {} got",
            got.len()
        );
        let now = radio::clock();
        for event in link.poll(now).unwrap() {
            match event {
                Event::PeerJoined(who) => peer = Some(who),
                Event::Packet {
                    from,
                    packet: bytes,
                } if Some(from) == peer => {
                    let number = u16::from_be_bytes([bytes[40], bytes[41]]);
                    assert_eq!(bytes, packet(from, own, number));
                    got.insert(number);
                }
                _ => {}
            }
        }
        if let Some(to) = peer
            && start.elapsed().as_millis() / 20 > sent.into()
        {
            // Refused when too many wait: it is counted only once it is taken.
            sent += u16::from(link.send(now, &packet(own, to, sent)).is_ok());
        }
        if got.len() >= WANTED && full.is_none() {
            full = Some(Instant::now());
        }
        sleep(Duration::from_micros(500));
    }
    let master = if link.master() == own {
        "we were"
    } else {
        "the other was"
    };
    println!(
        "IPv6 over AWDL: {sent} packets sent, {} received, {master} the master",
        got.len()
    );
}

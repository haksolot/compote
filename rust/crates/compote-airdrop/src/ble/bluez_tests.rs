//! Against a BlueZ made for the test, on a private bus: a real one needs an adapter.

use std::{
    io::{BufRead as _, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};

use tokio::{sync::mpsc, time::timeout};
use zbus::{OwnedVariant, fdo, message::Header};

use super::*;

const SOON: Duration = Duration::from_secs(10);

/// A `dbus-daemon` of the test's own.
struct Bus {
    daemon: Child,
    address: String,
}

impl Bus {
    /// Nothing when the machine has no `dbus-daemon`.
    fn start() -> Option<Self> {
        let daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address"])
            .stdout(Stdio::piped())
            .spawn();
        let mut daemon = match daemon {
            Ok(daemon) => daemon,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("NOT TESTED: this machine has no dbus-daemon");
                return None;
            }
            Err(error) => panic!("dbus-daemon: {error}"),
        };
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Some(Self {
            daemon,
            address: address.trim().into(),
        })
    }

    fn builder(&self) -> connection::Builder<'_> {
        connection::Builder::address(self.address.as_str())
    }

    async fn advertise(&self) -> Result<Advertiser, BleError> {
        let advertisement = Advertisement::with_tag([1, 2, 3]);
        timeout(SOON, Advertiser::start_on(self.builder(), &advertisement))
            .await
            .unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

struct Adapter {
    powered: bool,
}

#[zbus::interface(name = "org.bluez.Adapter1")]
impl Adapter {
    #[zbus(property)]
    fn powered(&self) -> bool {
        self.powered
    }
}

type Properties = HashMap<String, OwnedVariant>;

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum Refusal {
    NotPermitted(String),
}

/// Reads the advertisement as BlueZ does, and tells the test who registered what.
struct Manager {
    full: bool,
    registered: mpsc::UnboundedSender<(String, Properties)>,
}

#[zbus::interface(name = "org.bluez.LEAdvertisingManager1")]
impl Manager {
    async fn register_advertisement(
        &self,
        advertisement: OwnedObjectPath,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), Refusal> {
        if self.full {
            return Err(Refusal::NotPermitted(
                "Maximum advertisements reached".into(),
            ));
        }
        let client = header.sender().unwrap().to_string();
        let answer = connection
            .call_method(
                Some(client.as_str()),
                &advertisement,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &"org.bluez.LEAdvertisement1",
            )
            .await
            .unwrap();
        self.registered
            .send((client, answer.body().deserialize().unwrap()))
            .unwrap();
        Ok(())
    }
}

struct Bluez {
    connection: Connection,
    registered: mpsc::UnboundedReceiver<(String, Properties)>,
}

impl Bluez {
    /// With an adapter for each of `adapters`: whether it is on.
    async fn start(bus: &Bus, adapters: &[bool], can_advertise: bool, full: bool) -> Self {
        let (sender, registered) = mpsc::unbounded_channel();
        let mut builder = bus.builder().serve_at("/", fdo::ObjectManager);
        for (index, &powered) in adapters.iter().enumerate() {
            let path = format!("/org/bluez/hci{index}");
            builder = builder.serve_at(path.clone(), Adapter { powered });
            if can_advertise {
                let manager = Manager {
                    full,
                    registered: sender.clone(),
                };
                builder = builder.serve_at(path, manager);
            }
        }
        Self {
            connection: builder.name(BLUEZ).build().await.unwrap(),
            registered,
        }
    }

    async fn is_connected(&self, client: &str) -> bool {
        self.connection
            .call_method(
                Some(BUS),
                "/org/freedesktop/DBus",
                Some(BUS),
                "NameHasOwner",
                &client,
            )
            .await
            .unwrap()
            .body()
            .deserialize()
            .unwrap()
    }
}

#[tokio::test]
async fn bluez_reads_the_advertisement_and_loses_its_client_when_it_is_dropped() {
    let Some(bus) = Bus::start() else { return };
    // The first adapter is off: the second one is taken.
    let mut bluez = Bluez::start(&bus, &[false, true], true, false).await;
    let advertiser = bus.advertise().await.unwrap();

    let (client, mut properties) = bluez.registered.recv().await.unwrap();
    let mut take = |name: &str| properties.remove(name).unwrap();
    assert_eq!(*take("Type"), Variant::from("peripheral"));
    assert_eq!(*take("MinInterval"), Variant::from(100_u32));
    assert_eq!(*take("MaxInterval"), Variant::from(100_u32));
    let data: HashMap<u16, OwnedVariant> = take("ManufacturerData").try_into().unwrap();
    let bytes = Advertisement::with_tag([1, 2, 3])
        .manufacturer_data()
        .to_vec();
    assert_eq!(data.len(), 1);
    assert_eq!(*data[&0x004c], Variant::from(bytes));
    assert!(properties.is_empty(), "{properties:?}");

    // BlueZ removes an advertisement when its client leaves the bus.
    assert!(bluez.is_connected(&client).await);
    drop(advertiser);
    timeout(SOON, async {
        while bluez.is_connected(&client).await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the advertisement's connection stayed open");
}

#[tokio::test]
async fn an_advertisement_that_bluez_ends_is_told() {
    let Some(bus) = Bus::start() else { return };
    let mut bluez = Bluez::start(&bus, &[true], true, false).await;

    let mut advertiser = bus.advertise().await.unwrap();
    let (client, _) = bluez.registered.recv().await.unwrap();
    assert!(
        timeout(Duration::from_millis(100), advertiser.stopped())
            .await
            .is_err()
    );
    bluez
        .connection
        .call_method(
            Some(client.as_str()),
            OBJECT,
            Some("org.bluez.LEAdvertisement1"),
            "Release",
            &(),
        )
        .await
        .unwrap();
    let why = timeout(SOON, advertiser.stopped()).await.unwrap();
    assert!(matches!(why, BleError::Stopped), "{why}");

    let mut advertiser = bus.advertise().await.unwrap();
    bluez.connection.close().await.unwrap();
    let why = timeout(SOON, advertiser.stopped()).await.unwrap();
    assert!(matches!(why, BleError::NoService), "{why}");
}

#[tokio::test]
async fn each_reason_not_to_advertise_has_its_error() {
    let Some(bus) = Bus::start() else { return };
    let error = bus.advertise().await.err().unwrap();
    assert!(matches!(error, BleError::NoService), "{error}");

    for (adapters, can_advertise, full, expected) in [
        (&[][..], true, false, "Absent"),
        (&[false], true, false, "Off"),
        (&[true], false, false, "Unsupported"),
        (&[true], true, true, "Busy"),
    ] {
        let bluez = Bluez::start(&bus, adapters, can_advertise, full).await;
        let error = bus.advertise().await.err().unwrap();
        assert_eq!(format!("{error:?}"), expected);
        bluez.connection.close().await.unwrap();
        // The next one takes the name once the bus has seen this one leave.
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn no_bus_is_no_bluetooth_service() {
    let nowhere = connection::Builder::address("unix:path=/nonexistent/compote-bus");
    let error = Advertiser::start_on(nowhere, &Advertisement::random())
        .await
        .err()
        .unwrap();
    assert!(matches!(error, BleError::NoService), "{error}");
}

//! Tries AirDrop's Bluetooth advertisement between two computers:
//!
//! ```text
//! ble advertise [seconds]    sends it
//! ble listen [seconds]       counts the ones that `ble advertise` sends
//! ```
//!
//! 60 seconds at most. `listen` keeps and prints nothing about any other advertisement, nor
//! the address of the device that sends ours.

#[cfg(any(target_os = "linux", windows))]
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let seconds = args.next().map_or(Ok(60), |seconds| seconds.parse::<u64>());
    let result = match (command.as_str(), seconds, args.next()) {
        ("advertise", Ok(seconds @ 1..=60), None) => tool::advertise(seconds).await,
        ("listen", Ok(seconds @ 1..=60), None) => tool::listen(seconds).await,
        _ => Err("usage: ble advertise|listen [seconds, 1 to 60]".into()),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn main() {
    eprintln!("compote advertises on Linux and Windows only");
}

#[cfg(any(target_os = "linux", windows))]
mod tool {
    use std::time::Duration;

    use compote_airdrop::ble::{Advertisement, Advertiser};
    use tokio::{sync::mpsc, time::Instant};

    pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

    /// Always the same tag, so that `listen` knows ours from any other sender's.
    fn ours() -> Advertisement {
        Advertisement::with_tag(*b"cmp")
    }

    fn hex() -> String {
        ours()
            .manufacturer_data()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    pub async fn advertise(seconds: u64) -> Result<()> {
        let mut advertiser = Advertiser::start(&ours()).await?;
        println!(
            "the system says it advertises 4c00 {} for {seconds} s",
            hex()
        );
        tokio::select! {
            why = advertiser.stopped() => return Err(why.into()),
            () = tokio::time::sleep(Duration::from_secs(seconds)) => {}
        }
        drop(advertiser);
        // Leaves the system the time to stop it before the program ends.
        tokio::time::sleep(Duration::from_millis(500)).await;
        println!("stopped");
        Ok(())
    }

    pub async fn listen(seconds: u64) -> Result<()> {
        let (heard, mut strengths) = mpsc::unbounded_channel();
        let listener = super::system::Listener::start(ours().manufacturer_data(), heard).await?;
        println!("listening for 4c00 {} for {seconds} s", hex());
        let start = Instant::now();
        let (mut total, mut first, mut last) = (0, None, None);
        for second in 1..=seconds {
            let (mut count, mut sum) = (0_i64, 0_i64);
            let end = start + Duration::from_secs(second);
            while let Ok(strength) = tokio::time::timeout_at(end, strengths.recv()).await {
                let Some(strength) = strength else { break };
                (count, sum) = (count + 1, sum + i64::from(strength));
                last = Some(start.elapsed());
                first = first.or(last);
            }
            // Otherwise a second of silence would only mean that nobody listened.
            if !listener.listens() {
                return Err("the system stopped listening: is Bluetooth on?".into());
            }
            match count {
                0 => println!("{second:>2} s: 0"),
                _ => println!("{second:>2} s: {count}, {} dBm", sum / count),
            }
            total += count;
        }
        match (first, last) {
            (Some(first), Some(last)) => println!(
                "heard {total} times, first at {:.1} s, last at {:.1} s",
                first.as_secs_f32(),
                last.as_secs_f32()
            ),
            _ => println!("heard 0 times"),
        }
        Ok(())
    }
}

#[cfg(windows)]
mod system {
    use compote_airdrop::ble::COMPANY;
    use tokio::sync::mpsc::UnboundedSender;
    use windows::{
        Devices::Bluetooth::Advertisement::{
            BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
            BluetoothLEAdvertisementWatcherStatus,
        },
        Foundation::TypedEventHandler,
        Storage::Streams::DataReader,
    };

    use crate::tool::Result;

    pub struct Listener(BluetoothLEAdvertisementWatcher);

    impl Listener {
        pub async fn start(ours: [u8; 20], heard: UnboundedSender<i16>) -> Result<Self> {
            let watcher = BluetoothLEAdvertisementWatcher::new()?;
            watcher.Received(&TypedEventHandler::<
                _,
                BluetoothLEAdvertisementReceivedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref()
                    && is(args, &ours)?
                {
                    let _ = heard.send(args.RawSignalStrengthInDBm()?);
                }
                Ok(())
            }))?;
            watcher.Start()?;
            Ok(Self(watcher))
        }

        pub fn listens(&self) -> bool {
            self.0.Status() == Ok(BluetoothLEAdvertisementWatcherStatus::Started)
        }
    }

    fn is(
        args: &BluetoothLEAdvertisementReceivedEventArgs,
        ours: &[u8; 20],
    ) -> windows::core::Result<bool> {
        for data in args.Advertisement()?.ManufacturerData()? {
            if data.CompanyId()? == COMPANY && data.Data()?.Length()? == 20 {
                let mut bytes = [0; 20];
                DataReader::FromBuffer(&data.Data()?)?.ReadBytes(&mut bytes)?;
                return Ok(bytes == *ours);
            }
        }
        Ok(false)
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = self.0.Stop();
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::{collections::HashMap, future::poll_fn};

    use compote_airdrop::ble::COMPANY;
    use tokio::sync::mpsc::UnboundedSender;
    use zbus::{
        Connection, MatchRule, Message, MessageStream, OwnedObjectPath, OwnedVariant, Variant,
        export::futures_core::Stream as _, fdo::ManagedObjects, message::Type,
    };

    use crate::tool::Result;

    const BLUEZ: &str = "org.bluez";
    const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
    const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
    const ADAPTER: &str = "org.bluez.Adapter1";
    const DEVICE: &str = "org.bluez.Device1";

    type Properties = HashMap<String, OwnedVariant>;

    /// BlueZ stops looking for devices when the connection closes.
    pub struct Listener {
        _connection: Connection,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    impl Listener {
        pub async fn start(ours: [u8; 20], heard: UnboundedSender<i16>) -> Result<Self> {
            let connection = Connection::system().await?;
            let mut added = signals(&connection, OBJECTS, "InterfacesAdded").await?;
            let mut changed = signals(&connection, PROPERTIES, "PropertiesChanged").await?;

            let answer = connection
                .call_method(Some(BLUEZ), "/", Some(OBJECTS), "GetManagedObjects", &())
                .await?;
            let objects: ManagedObjects = answer.body().deserialize()?;
            let on = |properties: &Properties| {
                properties
                    .get("Powered")
                    .is_some_and(|on| **on == Variant::from(true))
            };
            let adapter = objects
                .into_iter()
                .filter(|(_, interfaces)| interfaces.get(ADAPTER).is_some_and(on))
                .map(|(path, _)| path)
                .min_by(|a, b| a.as_str().cmp(b.as_str()))
                .ok_or("no Bluetooth adapter is on")?;
            let filter = HashMap::from([
                ("Transport", Variant::from("le")),
                ("DuplicateData", Variant::from(true)),
            ]);
            for (method, filter) in [
                ("SetDiscoveryFilter", Some(filter)),
                ("StartDiscovery", None),
            ] {
                let (to, on) = (Some(BLUEZ), Some(ADAPTER));
                match filter {
                    Some(filter) => {
                        connection
                            .call_method(to, &adapter, on, method, &filter)
                            .await?
                    }
                    None => {
                        connection
                            .call_method(to, &adapter, on, method, &())
                            .await?
                    }
                };
            }

            let task = tokio::spawn(async move {
                // The last strength of the devices that sent ours: BlueZ gives it when it changes.
                let mut strengths = HashMap::<OwnedObjectPath, i16>::new();
                loop {
                    let message = tokio::select! {
                        message = poll_fn(|cx| std::pin::Pin::new(&mut added).poll_next(cx)) => message,
                        message = poll_fn(|cx| std::pin::Pin::new(&mut changed).poll_next(cx)) => message,
                    };
                    let Some(Ok(message)) = message else { break };
                    let Some((path, properties)) = device(&message) else {
                        continue;
                    };
                    let strength = properties.get("RSSI").and_then(|v| i16::try_from(v).ok());
                    if is(&properties, &ours) {
                        let known = strengths.get(&path).copied();
                        let strength = strength.or(known).unwrap_or(0);
                        strengths.insert(path, strength);
                        let _ = heard.send(strength);
                    } else if let (Some(strength), Some(known)) =
                        (strength, strengths.get_mut(&path))
                    {
                        *known = strength;
                    }
                }
            });
            Ok(Self {
                _connection: connection,
                task,
            })
        }

        /// BlueZ does not say when Bluetooth is switched off meanwhile.
        pub fn listens(&self) -> bool {
            !self.task.is_finished()
        }
    }

    async fn signals(
        connection: &Connection,
        interface: &'static str,
        member: &'static str,
    ) -> Result<MessageStream> {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(BLUEZ)
            .interface(interface)
            .member(member)
            .build()?;
        Ok(MessageStream::for_match_rule(rule, connection, None).await?)
    }

    /// The device that a signal is about, and what it says of it.
    fn device(message: &Message) -> Option<(OwnedObjectPath, Properties)> {
        let body = message.body();
        if message.header().member()?.as_str() == "InterfacesAdded" {
            let (path, mut interfaces): (OwnedObjectPath, HashMap<String, Properties>) =
                body.deserialize().ok()?;
            return Some((path, interfaces.remove(DEVICE)?));
        }
        let (interface, properties, _): (String, Properties, Vec<String>) =
            body.deserialize().ok()?;
        let path = message.header().path()?.to_owned().into();
        (interface == DEVICE).then_some((path, properties))
    }

    fn is(properties: &Properties, ours: &[u8; 20]) -> bool {
        let Some(data) = properties.get("ManufacturerData") else {
            return false;
        };
        let expected = HashMap::from([(COMPANY, Variant::from(ours.to_vec()))]);
        **data == Variant::from(expected)
    }
}

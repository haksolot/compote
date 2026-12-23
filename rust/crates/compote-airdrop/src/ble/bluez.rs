//! The advertisement through BlueZ's `org.bluez.LEAdvertisingManager1`, on the system bus.
//!
//! BlueZ reads the advertisement from an object that this program serves, and removes it when
//! the program's connection to the bus closes. So each advertisement has its own connection:
//! closing it is what stops the advertisement, on purpose or because the program was killed.

use std::{collections::HashMap, future::poll_fn};

use tokio::{runtime::Handle, sync::watch};
use zbus::{
    Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, Variant, connection,
    export::futures_core::Stream as _, fdo::ManagedObjects, message,
};

use super::{Advertisement, BleError, COMPANY};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const MANAGER: &str = "org.bluez.LEAdvertisingManager1";
const BUS: &str = "org.freedesktop.DBus";
const OBJECT: &str = "/compote/airdrop";

/// The interval, in milliseconds, that current iPhones answer to, says owly. Versions of BlueZ
/// that do not know the property leave it to the kernel.
const INTERVAL: u32 = 100;

pub(super) struct Advertiser {
    connection: Option<Connection>,
    runtime: Handle,
    released: watch::Receiver<bool>,
    owners: MessageStream,
}

impl Advertiser {
    pub(super) async fn start(advertisement: &Advertisement) -> Result<Self, BleError> {
        Self::start_on(connection::Builder::system(), advertisement).await
    }

    async fn start_on(
        bus: connection::Builder<'_>,
        advertisement: &Advertisement,
    ) -> Result<Self, BleError> {
        let (sender, released) = watch::channel(false);
        let served = Served {
            data: advertisement.manufacturer_data(),
            released: sender,
        };
        let connection =
            bus.serve_at(OBJECT, served)
                .build()
                .await
                .map_err(|error| match error {
                    // No system bus at all, as in a container.
                    zbus::Error::Connection(..) => BleError::NoService,
                    error => error.into(),
                })?;
        let rule = MatchRule::builder()
            .msg_type(message::Type::Signal)
            .sender(BUS)
            .interface(BUS)
            .member("NameOwnerChanged")
            .arg(0, BLUEZ)
            .build()?;
        let owners = MessageStream::for_match_rule(rule, &connection, None).await?;
        // From here on, dropping it closes the connection.
        let advertiser = Self {
            connection: Some(connection.clone()),
            runtime: Handle::current(),
            released,
            owners,
        };

        // Asked first, so that the bus does not start the service for this.
        let running: bool = connection
            .call_method(
                Some(BUS),
                "/org/freedesktop/DBus",
                Some(BUS),
                "NameHasOwner",
                &BLUEZ,
            )
            .await?
            .body()
            .deserialize()?;
        if !running {
            return Err(BleError::NoService);
        }
        let adapter = adapter(&connection).await?;
        let options = HashMap::<&str, Variant<'_>>::new();
        connection
            .call_method(
                Some(BLUEZ),
                &adapter,
                Some(MANAGER),
                "RegisterAdvertisement",
                &(ObjectPath::try_from(OBJECT)?, options),
            )
            .await?;
        Ok(advertiser)
    }

    pub(super) async fn stopped(&mut self) -> BleError {
        let Some(connection) = &self.connection else {
            return BleError::Stopped;
        };
        tokio::select! {
            _ = self.released.wait_for(|released| *released) => BleError::Stopped,
            // BlueZ left the bus: it was stopped, or it crashed.
            _ = poll_fn(|context| std::pin::Pin::new(&mut self.owners).poll_next(context)) => {
                BleError::NoService
            }
            () = connection.closed() => BleError::NoService,
        }
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            // If the runtime is ending, it drops the connection, which closes it as well.
            self.runtime.spawn(connection.close());
        }
    }
}

/// The first adapter that is on and can advertise.
async fn adapter(connection: &Connection) -> Result<OwnedObjectPath, BleError> {
    // The answer also names the devices that BlueZ knows: only the adapters are looked at.
    let answer = connection
        .call_method(
            Some(BLUEZ),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?;
    let objects: ManagedObjects = answer.body().deserialize()?;
    let mut problem = BleError::Absent;
    let mut found: Option<OwnedObjectPath> = None;
    for (path, interfaces) in objects {
        let Some(adapter) = interfaces.get(ADAPTER) else {
            continue;
        };
        let on = adapter
            .get("Powered")
            .is_some_and(|on| **on == Variant::from(true));
        if !on {
            if matches!(problem, BleError::Absent) {
                problem = BleError::Off;
            }
        } else if !interfaces.contains_key(MANAGER) {
            problem = BleError::Unsupported;
        } else if found
            .as_ref()
            .is_none_or(|found| path.as_str() < found.as_str())
        {
            found = Some(path);
        }
    }
    found.ok_or(problem)
}

/// The object that BlueZ reads the advertisement from.
struct Served {
    data: [u8; 20],
    released: watch::Sender<bool>,
}

#[zbus::interface(name = "org.bluez.LEAdvertisement1")]
impl Served {
    /// BlueZ removed the advertisement by itself.
    fn release(&self) {
        self.released.send_replace(true);
    }

    /// Connectable, as Apple's own are. Nothing is offered to who connects.
    #[zbus(property(emits_changed_signal = "const"), name = "Type")]
    fn kind(&self) -> &str {
        "peripheral"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn manufacturer_data(&self) -> HashMap<u16, Variant<'_>> {
        HashMap::from([(COMPANY, Variant::from(self.data.to_vec()))])
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn min_interval(&self) -> u32 {
        INTERVAL
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn max_interval(&self) -> u32 {
        INTERVAL
    }
}

impl From<zbus::Error> for BleError {
    fn from(error: zbus::Error) -> Self {
        if let zbus::Error::MethodError(name, ..) = &error {
            match name.as_str() {
                // "Maximum advertisements reached", the only case BlueZ documents.
                "org.bluez.Error.NotPermitted" => return Self::Busy,
                "org.bluez.Error.NotReady" => return Self::Off,
                "org.bluez.Error.NotSupported" => return Self::Unsupported,
                _ => {}
            }
        }
        Self::System(error.to_string())
    }
}

#[cfg(test)]
#[path = "bluez_tests.rs"]
mod tests;

//! The advertisement through WinRT's `BluetoothLEAdvertisementPublisher`, which a program
//! without a package may use. It takes manufacturer data of any company, and adds the flags
//! itself.

use std::time::Duration;

use tokio::sync::watch;
use windows::{
    Devices::{
        Bluetooth::{
            Advertisement::{
                BluetoothLEAdvertisementPublisher, BluetoothLEAdvertisementPublisherStatus,
                BluetoothLEAdvertisementPublisherStatusChangedEventArgs,
                BluetoothLEManufacturerData,
            },
            BluetoothAdapter, BluetoothError,
        },
        Radios::{Radio, RadioKind, RadioState},
    },
    Foundation::TypedEventHandler,
    Storage::Streams::DataWriter,
    core::{Error, HRESULT},
};

use super::{Advertisement, BleError, COMPANY};

/// How long Windows may leave the advertisement waiting for its turn.
const PATIENCE: Duration = Duration::from_secs(5);

/// `HRESULT_FROM_WIN32(ERROR_DEVICE_NOT_AVAILABLE)`: the radio is off.
const DEVICE_NOT_AVAILABLE: HRESULT = HRESULT(0x8007_10DF_u32 as i32);

#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Started,
    Ended(BluetoothError),
}

pub(super) struct Advertiser {
    publisher: BluetoothLEAdvertisementPublisher,
    handler: i64,
    state: watch::Receiver<State>,
}

impl Advertiser {
    pub(super) async fn start(advertisement: &Advertisement) -> Result<Self, BleError> {
        check_radio().await?;

        let publisher = BluetoothLEAdvertisementPublisher::new()?;
        let writer = DataWriter::new()?;
        writer.WriteBytes(&advertisement.manufacturer_data())?;
        let data = BluetoothLEManufacturerData::Create(COMPANY, &writer.DetachBuffer()?)?;
        publisher
            .Advertisement()?
            .ManufacturerData()?
            .Append(&data)?;

        let (sender, state) = watch::channel(State::Waiting);
        let handler = publisher.StatusChanged(&TypedEventHandler::<
            _,
            BluetoothLEAdvertisementPublisherStatusChangedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                sender.send_replace(match args.Status()? {
                    BluetoothLEAdvertisementPublisherStatus::Started => State::Started,
                    BluetoothLEAdvertisementPublisherStatus::Stopping
                    | BluetoothLEAdvertisementPublisherStatus::Stopped
                    | BluetoothLEAdvertisementPublisherStatus::Aborted => {
                        State::Ended(args.Error()?)
                    }
                    _ => State::Waiting,
                });
            }
            Ok(())
        }))?;

        // From here on, dropping it stops the publisher.
        let mut advertiser = Self {
            publisher,
            handler,
            state,
        };
        advertiser.publisher.Start()?;
        let waited = advertiser.state.wait_for(|state| *state != State::Waiting);
        match tokio::time::timeout(PATIENCE, waited).await {
            Ok(Ok(state)) => match *state {
                State::Ended(error) => return Err(error.into()),
                State::Waiting | State::Started => {}
            },
            Ok(Err(_)) => return Err(BleError::Stopped),
            Err(_) => return Err(BleError::Busy),
        }
        Ok(advertiser)
    }

    pub(super) async fn stopped(&mut self) -> BleError {
        let ended = self
            .state
            .wait_for(|state| matches!(state, State::Ended(_)));
        match ended.await.map(|state| *state) {
            Ok(State::Ended(error)) => error.into(),
            _ => BleError::Stopped,
        }
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        // Nothing is left to do if Windows refuses: the advertisement is over already.
        let _ = self.publisher.RemoveStatusChanged(self.handler);
        let _ = self.publisher.Stop();
    }
}

/// Reads whether Bluetooth is there and on, which the publisher tells apart badly.
async fn check_radio() -> Result<(), BleError> {
    let adapter = match BluetoothAdapter::GetDefaultAsync()?.await {
        Ok(adapter) => adapter,
        // Windows answers with no adapter.
        Err(error) if error.code() == Error::empty().code() => {
            // An adapter that is off may be hidden, but its radio is still listed.
            for radio in Radio::GetRadiosAsync()?.await? {
                if radio.Kind()? == RadioKind::Bluetooth && radio.State()? == RadioState::Off {
                    return Err(BleError::Off);
                }
            }
            return Err(BleError::Absent);
        }
        Err(error) => return Err(error.into()),
    };
    if !adapter.IsLowEnergySupported()? {
        return Err(BleError::Unsupported);
    }
    match adapter.GetRadioAsync()?.await?.State()? {
        RadioState::Off | RadioState::Disabled => Err(BleError::Off),
        _ => Ok(()),
    }
}

impl From<Error> for BleError {
    fn from(error: Error) -> Self {
        match error.code() {
            DEVICE_NOT_AVAILABLE => Self::Off,
            _ => Self::System(error.to_string()),
        }
    }
}

impl From<BluetoothError> for BleError {
    fn from(error: BluetoothError) -> Self {
        match error {
            BluetoothError::Success => Self::Stopped,
            BluetoothError::RadioNotAvailable => Self::Off,
            BluetoothError::ResourceInUse => Self::Busy,
            BluetoothError::NotSupported | BluetoothError::TransportNotSupported => {
                Self::Unsupported
            }
            BluetoothError::DisabledByPolicy => {
                Self::System("a policy of this computer forbids it".into())
            }
            BluetoothError::DisabledByUser | BluetoothError::ConsentRequired => {
                Self::System("the privacy settings of Windows forbid it".into())
            }
            error => Self::System(format!("Windows gives error {}", error.0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_errors_say_what_to_do() {
        let off = BleError::from(BluetoothError::RadioNotAvailable);
        assert!(matches!(off, BleError::Off));
        let off = BleError::from(Error::from_hresult(DEVICE_NOT_AVAILABLE));
        assert!(matches!(off, BleError::Off));
        let busy = BleError::from(BluetoothError::ResourceInUse);
        assert!(matches!(busy, BleError::Busy));
        let unsupported = BleError::from(BluetoothError::NotSupported);
        assert!(matches!(unsupported, BleError::Unsupported));
    }
}

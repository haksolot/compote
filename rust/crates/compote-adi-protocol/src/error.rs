use std::fmt;

/// A failure, and the status Apple's code gave when it comes from there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    message: String,
    adi_status: Option<i32>,
}

impl Error {
    /// ADI's "not provisioned" status: provision the identity, then retry.
    pub const NOT_PROVISIONED: i32 = -45061;

    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            adi_status: None,
        }
    }

    pub fn adi(message: impl Into<String>, status: i32) -> Self {
        Self {
            message: message.into(),
            adi_status: Some(status),
        }
    }

    /// The status Apple's ADI returned, when the failure came from ADI itself.
    pub fn adi_status(&self) -> Option<i32> {
        self.adi_status
    }

    /// Whether ADI reported that the identity is not provisioned.
    pub fn is_not_provisioned(&self) -> bool {
        self.adi_status == Some(Self::NOT_PROVISIONED)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub fn require(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::new(message))
    }
}

pub fn guest_add(base: u64, offset: u64) -> Result<u64> {
    base.checked_add(offset)
        .ok_or_else(|| Error::new("Guest address overflow"))
}

pub fn guest_align(value: u64, alignment: u64) -> Result<u64> {
    require(
        alignment > 0 && alignment.is_power_of_two(),
        "Invalid guest alignment",
    )?;
    Ok(guest_add(value, alignment - 1)? & !(alignment - 1))
}

pub fn add_signed(value: u64, offset: i64) -> Result<u64> {
    if offset >= 0 {
        guest_add(value, offset as u64)
    } else {
        value
            .checked_sub(offset.unsigned_abs())
            .ok_or_else(|| Error::new("Signed address underflow"))
    }
}

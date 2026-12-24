pub(crate) use compote_adi_protocol::{Error, Result, add_signed, guest_add, guest_align, require};

macro_rules! bail {
    ($($arg:tt)*) => { return Err($crate::error::Error::new(format!($($arg)*))) };
}
pub(crate) use bail;

//! Bluetooth management.

mod error;
mod manager;
#[cfg(not(feature = "kobo"))]
mod stub;

#[cfg(feature = "kobo")]
mod kobo;

pub use error::BluetoothError;
pub use manager::BluetoothManager;

#[cfg(feature = "kobo")]
pub(crate) use kobo::create_bluetooth_manager;

#[cfg(not(feature = "kobo"))]
pub(crate) use stub::create_bluetooth_manager;

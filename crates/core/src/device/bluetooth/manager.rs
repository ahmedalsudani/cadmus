//! Bluetooth Manager trait definition.

use crate::device::bluetooth::error::BluetoothError;

/// Trait for Bluetooth radio management.
///
/// Mirrors [`crate::device::wifi::WifiManager`]: implementations toggle the
/// platform's Bluetooth radio on or off.
pub trait BluetoothManager: Send + Sync {
    /// Enables the Bluetooth radio.
    fn enable(&self) -> Result<(), BluetoothError>;

    /// Disables the Bluetooth radio.
    fn disable(&self) -> Result<(), BluetoothError>;
}

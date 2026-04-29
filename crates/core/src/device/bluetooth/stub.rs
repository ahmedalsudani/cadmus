//! Stub Bluetooth implementation for non-Kobo builds.

use crate::device::bluetooth::error::BluetoothError;
use crate::device::bluetooth::manager::BluetoothManager;

pub struct StubBluetoothManager;

impl BluetoothManager for StubBluetoothManager {
    fn enable(&self) -> Result<(), BluetoothError> {
        Ok(())
    }

    fn disable(&self) -> Result<(), BluetoothError> {
        Ok(())
    }
}

pub fn create_bluetooth_manager() -> Result<Box<dyn BluetoothManager>, BluetoothError> {
    Ok(Box::new(StubBluetoothManager))
}

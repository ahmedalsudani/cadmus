//! Kobo Bluetooth implementation backed by `/dev/rfkill`.
//!
//! The kernel rfkill interface accepts 8-byte `rfkill_event` writes; emitting
//! a `RFKILL_OP_CHANGE_ALL` event with `type = RFKILL_TYPE_BLUETOOTH` toggles
//! the soft-block state for every registered Bluetooth radio in one shot,
//! which is what the user expects from a "Bluetooth on/off" switch.

use crate::device::bluetooth::error::BluetoothError;
use crate::device::bluetooth::manager::BluetoothManager;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Mutex;

const RFKILL_PATH: &str = "/dev/rfkill";
const RFKILL_TYPE_BLUETOOTH: u8 = 2;
const RFKILL_OP_CHANGE_ALL: u8 = 3;

#[repr(C, packed)]
struct RfkillEvent {
    idx: u32,
    ty: u8,
    op: u8,
    soft: u8,
    hard: u8,
}

pub struct KoboBluetoothManager {
    lock: Mutex<()>,
}

impl KoboBluetoothManager {
    fn write_event(&self, soft: u8) -> Result<(), BluetoothError> {
        let _guard = self
            .lock
            .lock()
            .map_err(|e| BluetoothError::Lock(e.to_string()))?;
        let mut file = OpenOptions::new().write(true).open(RFKILL_PATH)?;
        let event = RfkillEvent {
            idx: 0,
            ty: RFKILL_TYPE_BLUETOOTH,
            op: RFKILL_OP_CHANGE_ALL,
            soft,
            hard: 0,
        };
        let bytes = unsafe {
            std::slice::from_raw_parts(
                &event as *const RfkillEvent as *const u8,
                std::mem::size_of::<RfkillEvent>(),
            )
        };
        file.write_all(bytes)
            .map_err(|e| BluetoothError::Rfkill(format!("write {RFKILL_PATH}: {e}")))?;
        Ok(())
    }
}

impl BluetoothManager for KoboBluetoothManager {
    fn enable(&self) -> Result<(), BluetoothError> {
        self.write_event(0)
    }

    fn disable(&self) -> Result<(), BluetoothError> {
        self.write_event(1)
    }
}

pub fn create_bluetooth_manager() -> Result<Box<dyn BluetoothManager>, BluetoothError> {
    Ok(Box::new(KoboBluetoothManager {
        lock: Mutex::new(()),
    }))
}

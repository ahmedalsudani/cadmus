//! Bluetooth error types.

use thiserror::Error;

/// Errors that can occur during Bluetooth operations.
#[derive(Error, Debug)]
pub enum BluetoothError {
    /// rfkill operation failed.
    #[error("rfkill operation failed: {0}")]
    Rfkill(String),

    /// I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Failed to acquire lock for Bluetooth operation.
    #[error("Failed to acquire Bluetooth lock: {0}")]
    Lock(String),
}

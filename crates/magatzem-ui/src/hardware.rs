use std::fmt;

use magatzem_core::CaptureMethod;

/// Capabilities exposed by the active desktop or mobile hardware adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HardwareCapabilities {
    pub hid_scanner: bool,
    pub camera_scanner: bool,
    pub nfc: bool,
    pub rfid_uhf: bool,
    pub photo_capture: bool,
    pub label_printer: bool,
}

/// Decoded barcode, QR, or RFID tag read emitted by a `HardwareBridge`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanEvent {
    pub code: String,
    pub capture_method: CaptureMethod,
}

/// Platform-agnostic photo capture request for item/incident attachments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoCaptureRequest {
    pub purpose: String,
    pub max_dimension_px: Option<u32>,
}

/// Result of a locally captured and compressed image ready for `media_cache_queue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoCaptureResult {
    pub local_path: String,
    pub mime_type: String,
    pub byte_size: u64,
    pub sha256: String,
}

/// Platform-agnostic label print payload (QR/barcode + SKU metadata).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintLabelRequest {
    pub title: String,
    pub code: String,
    pub sku: Option<String>,
    pub copies: u16,
}

/// Errors reported by hardware bridges across desktop and mobile platforms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HardwareError {
    UnsupportedCapability(&'static str),
    InvalidPayload(String),
    DeviceUnavailable(String),
}

impl fmt::Display for HardwareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedCapability(cap) => write!(f, "hardware capability unsupported: {cap}"),
            Self::InvalidPayload(msg) => write!(f, "invalid hardware payload: {msg}"),
            Self::DeviceUnavailable(msg) => write!(f, "hardware device unavailable: {msg}"),
        }
    }
}

impl std::error::Error for HardwareError {}

/// Platform-agnostic hardware abstraction consumed by `magatzem-ui`.
///
/// Desktop (`magatzem-desktop`) implements USB/Bluetooth HID keyboard burst decoding;
/// future mobile (`magatzem-mobile`) implements native camera/ML Kit/AVFoundation/CoreNFC bridges.
pub trait HardwareBridge: Send + Sync {
    /// Reports which native hardware capabilities are active on this device.
    fn capabilities(&self) -> HardwareCapabilities;

    /// Drains queued scan events decoded since the previous poll.
    fn drain_scan_events(&mut self) -> Vec<ScanEvent>;

    /// Captures or picks a compressed photo for offline attachment.
    fn capture_photo(&self, request: &PhotoCaptureRequest)
    -> Result<PhotoCaptureResult, HardwareError>;

    /// Prints a QR/barcode item or location label.
    fn print_label(&self, request: &PrintLabelRequest) -> Result<(), HardwareError>;
}

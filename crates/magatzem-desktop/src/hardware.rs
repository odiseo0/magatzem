use std::collections::VecDeque;
use std::time::{Duration, Instant};

use magatzem_core::CaptureMethod;
use magatzem_ui::{
    HardwareBridge, HardwareCapabilities, HardwareError, PhotoCaptureRequest, PhotoCaptureResult,
    PrintLabelRequest, ScanEvent,
};

/// Timing and length bounds distinguishing USB/Bluetooth HID barcode bursts from human typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidDecoderConfig {
    pub max_inter_key_interval: Duration,
    pub min_code_len: usize,
    pub max_code_len: usize,
}

impl Default for HidDecoderConfig {
    fn default() -> Self {
        Self {
            max_inter_key_interval: Duration::from_millis(50),
            min_code_len: 4,
            max_code_len: 128,
        }
    }
}

/// Stateful keyboard burst accumulator for USB/Bluetooth HID scanners terminating with `Enter`.
#[derive(Debug)]
pub struct HidBurstDecoder {
    config: HidDecoderConfig,
    buffer: String,
    last_key_at: Option<Instant>,
    char_count: usize,
    overflowed: bool,
}

impl HidBurstDecoder {
    /// Creates a new HID burst decoder with the given timing and length configuration.
    #[must_use]
    pub fn new(mut config: HidDecoderConfig) -> Self {
        config.min_code_len = config.min_code_len.max(1);
        Self {
            config,
            buffer: String::new(),
            last_key_at: None,
            char_count: 0,
            overflowed: false,
        }
    }

    /// Resets any partial keystroke burst buffer.
    pub fn reset(&mut self) {
        self.buffer.clear();
        self.last_key_at = None;
        self.char_count = 0;
        self.overflowed = false;
    }

    /// Feeds a single keystroke observed at `now`, returning a `ScanEvent` on rapid `Enter`.
    pub fn feed_key_at(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        now: Instant,
    ) -> Option<ScanEvent> {
        let timed_out = self
            .last_key_at
            .is_some_and(|prev| now.saturating_duration_since(prev) > self.config.max_inter_key_interval);
        if timed_out {
            self.reset();
        }

        if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
            let valid_burst =
                !self.overflowed && !timed_out && self.char_count >= self.config.min_code_len;
            let event = if valid_burst {
                let code = self.buffer.trim().to_string();
                if !code.is_empty() && code.chars().count() >= self.config.min_code_len {
                    let capture_method = classify_scan_method(&code);
                    Some(ScanEvent {
                        code,
                        capture_method,
                    })
                } else {
                    None
                }
            } else {
                None
            };
            self.reset();
            return event;
        }

        if key.eq_ignore_ascii_case("escape")
            || key.eq_ignore_ascii_case("backspace")
            || key.eq_ignore_ascii_case("tab")
        {
            self.reset();
            return None;
        }

        let Some(text) = key_char else {
            if !is_pure_modifier_key(key) {
                self.reset();
            }
            return None;
        };
        let mut chars = text.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else {
            return None;
        };
        if ch.is_control() {
            self.reset();
            return None;
        }

        if self.overflowed {
            self.last_key_at = Some(now);
            return None;
        }

        if self.char_count >= self.config.max_code_len {
            self.overflowed = true;
            self.buffer.clear();
            self.last_key_at = Some(now);
            return None;
        }

        self.buffer.push(ch);
        self.char_count += 1;
        self.last_key_at = Some(now);
        None
    }
}

impl Default for HidBurstDecoder {
    fn default() -> Self {
        Self::new(HidDecoderConfig::default())
    }
}

fn is_pure_modifier_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "shift" | "control" | "alt" | "platform" | "super" | "meta" | "capslock"
    )
}

fn classify_scan_method(code: &str) -> CaptureMethod {
    let upper = code.to_ascii_uppercase();
    if upper.starts_with("QR:")
        || upper.starts_with("QR-")
        || upper.starts_with("MAG:")
        || upper.starts_with("MAG-")
    {
        CaptureMethod::Qr
    } else {
        CaptureMethod::Barcode
    }
}

/// Desktop implementation of `HardwareBridge` providing USB/Bluetooth HID scanner decoding.
#[derive(Debug, Default)]
pub struct DesktopHardwareBridge {
    decoder: HidBurstDecoder,
    pending_scans: VecDeque<ScanEvent>,
}

impl DesktopHardwareBridge {
    /// Creates a desktop hardware bridge with the provided HID timing configuration.
    #[must_use]
    pub fn with_config(config: HidDecoderConfig) -> Self {
        Self {
            decoder: HidBurstDecoder::new(config),
            pending_scans: VecDeque::new(),
        }
    }

    /// Processes a desktop keystroke at `now`, enqueueing and returning any completed HID scan.
    pub fn handle_key_at(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        now: Instant,
    ) -> Option<ScanEvent> {
        let event = self.decoder.feed_key_at(key, key_char, now)?;
        self.pending_scans.push_back(event.clone());
        Some(event)
    }

    /// Resets the internal HID burst buffer (for example when a text search clears).
    pub fn reset_decoder(&mut self) {
        self.decoder.reset();
    }
}

impl HardwareBridge for DesktopHardwareBridge {
    fn capabilities(&self) -> HardwareCapabilities {
        HardwareCapabilities {
            hid_scanner: true,
            camera_scanner: false,
            nfc: false,
            rfid_uhf: false,
            photo_capture: false,
            label_printer: false,
        }
    }

    fn drain_scan_events(&mut self) -> Vec<ScanEvent> {
        self.pending_scans.drain(..).collect()
    }

    fn capture_photo(
        &self,
        _request: &PhotoCaptureRequest,
    ) -> Result<PhotoCaptureResult, HardwareError> {
        Err(HardwareError::UnsupportedCapability("photo_capture"))
    }

    fn print_label(&self, request: &PrintLabelRequest) -> Result<(), HardwareError> {
        if request.code.trim().is_empty() || request.copies == 0 {
            return Err(HardwareError::InvalidPayload(
                "label code must be non-empty and copies > 0".to_string(),
            ));
        }
        Err(HardwareError::UnsupportedCapability("label_printer"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_hid_decoder_detects_fast_burst_and_ignores_slow_human_typing() {
        let mut bridge = DesktopHardwareBridge::default();
        assert_eq!(
            bridge.capabilities(),
            HardwareCapabilities {
                hid_scanner: true,
                camera_scanner: false,
                nfc: false,
                rfid_uhf: false,
                photo_capture: false,
                label_printer: false,
            }
        );

        let t0 = Instant::now();
        // Slow manual typing (120ms apart) + Enter must NOT emit a scan event.
        let mut cursor = t0;
        for ch in ["7", "5", "0", "1", "2"] {
            assert_eq!(bridge.handle_key_at(ch, Some(ch), cursor), None);
            cursor += Duration::from_millis(120);
        }
        assert_eq!(bridge.handle_key_at("enter", None, cursor), None);
        assert!(bridge.drain_scan_events().is_empty());

        // Fast HID scanner burst (8ms apart) followed by Enter emits Barcode.
        cursor += Duration::from_millis(200);
        for ch in ["7", "5", "0", "1", "2", "3", "4"] {
            assert_eq!(bridge.handle_key_at(ch, Some(ch), cursor), None);
            cursor += Duration::from_millis(8);
        }
        let emitted = bridge.handle_key_at("enter", None, cursor).unwrap();
        assert_eq!(
            emitted,
            ScanEvent {
                code: "7501234".to_string(),
                capture_method: CaptureMethod::Barcode,
            }
        );
        assert_eq!(bridge.drain_scan_events(), vec![emitted]);
        assert!(bridge.drain_scan_events().is_empty());
    }

    #[test]
    fn hardware_hid_decoder_handles_qr_prefix_cancellation_and_limits() {
        let mut bridge = DesktopHardwareBridge::default();
        let mut now = Instant::now();

        // Slow first character followed by rapid burst discards the stale prefix.
        assert_eq!(bridge.handle_key_at("x", Some("x"), now), None);
        now += Duration::from_millis(100);
        for ch in ["Q", "R", ":", "A", "1", "2"] {
            assert_eq!(bridge.handle_key_at(ch, Some(ch), now), None);
            now += Duration::from_millis(5);
        }
        let qr = bridge.handle_key_at("enter", None, now).unwrap();
        assert_eq!(qr.code, "QR:A12");
        assert_eq!(qr.capture_method, CaptureMethod::Qr);

        // Escape clears pending burst before Enter.
        now += Duration::from_millis(100);
        for ch in ["1", "2", "3", "4"] {
            bridge.handle_key_at(ch, Some(ch), now);
            now += Duration::from_millis(5);
        }
        assert_eq!(bridge.handle_key_at("escape", None, now), None);
        now += Duration::from_millis(5);
        assert_eq!(bridge.handle_key_at("enter", None, now), None);

        // Overlong burst exceeding max_code_len must discard the entire scan (never emit its tail).
        let mut strict_bridge = DesktopHardwareBridge::with_config(HidDecoderConfig {
            max_inter_key_interval: Duration::from_millis(50),
            min_code_len: 4,
            max_code_len: 6,
        });
        for ch in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"] {
            assert_eq!(strict_bridge.handle_key_at(ch, Some(ch), now), None);
            now += Duration::from_millis(5);
        }
        assert_eq!(strict_bridge.handle_key_at("enter", None, now), None);
        // Subsequent valid burst recovers cleanly after overlong scan termination.
        now += Duration::from_millis(5);
        for ch in ["A", "B", "C", "D"] {
            assert_eq!(strict_bridge.handle_key_at(ch, Some(ch), now), None);
            now += Duration::from_millis(5);
        }
        assert_eq!(
            strict_bridge.handle_key_at("enter", None, now),
            Some(ScanEvent {
                code: "ABCD".to_string(),
                capture_method: CaptureMethod::Barcode,
            })
        );

        // Clamped min_code_len=0 must never emit empty scans on bare Enter.
        let mut zero_min = HidBurstDecoder::new(HidDecoderConfig {
            min_code_len: 0,
            ..HidDecoderConfig::default()
        });
        assert_eq!(zero_min.feed_key_at("enter", None, now), None);

        // Non-printable navigation key must reset any partial burst rather than splicing.
        for ch in ["1", "2", "3"] {
            assert_eq!(strict_bridge.handle_key_at(ch, Some(ch), now), None);
            now += Duration::from_millis(5);
        }
        assert_eq!(strict_bridge.handle_key_at("arrowleft", None, now), None);
        now += Duration::from_millis(5);
        for ch in ["4", "5", "6"] {
            assert_eq!(strict_bridge.handle_key_at(ch, Some(ch), now), None);
            now += Duration::from_millis(5);
        }
        assert_eq!(strict_bridge.handle_key_at("enter", None, now), None);

        // Seeded QR- prefixed tokens classify as CaptureMethod::Qr.
        now += Duration::from_millis(100);
        for ch in ["Q", "R", "-", "1", "2", "3"] {
            let _ = strict_bridge.handle_key_at(ch, Some(ch), now);
            now += Duration::from_millis(5);
        }
        assert_eq!(
            strict_bridge.handle_key_at("enter", None, now),
            Some(ScanEvent {
                code: "QR-123".to_string(),
                capture_method: CaptureMethod::Qr,
            })
        );

        // Unsupported capabilities return explicit HardwareError.
        let photo_err = bridge
            .capture_photo(&PhotoCaptureRequest {
                purpose: "item_photo".to_string(),
                max_dimension_px: Some(1280),
            })
            .unwrap_err();
        assert_eq!(
            photo_err,
            HardwareError::UnsupportedCapability("photo_capture")
        );
    }
}

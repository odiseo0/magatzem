use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use magatzem_core::CaptureMethod;
use magatzem_storage::MediaPurpose;
use magatzem_ui::{
    HardwareBridge, HardwareCapabilities, HardwareError, PhotoCaptureRequest, PhotoCaptureResult,
    PrintLabelRequest, ScanEvent,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Default maximum photo byte size accepted for local ingestion (10 MiB, Garage policy).
pub const MAX_LOCAL_PHOTO_BYTES: usize = 10 * 1024 * 1024;

/// Verified local photograph copied atomically into `media_cache/` off the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestedLocalPhoto {
    pub media_id: Uuid,
    pub purpose: MediaPurpose,
    pub local_path: PathBuf,
    pub mime_type: &'static str,
    pub byte_size: i64,
    pub sha256: String,
}

/// Validates a user-picked image strictly via magic bytes (`image/jpeg`, `image/png`, `image/webp`),
/// checks byte bounds (`1..=max_bytes`), computes real SHA-256, and writes atomically into
/// `<media_cache_dir>/<media_id>.<ext>`. Must run on a background worker thread, never UI render.
pub fn ingest_local_photo(
    source_path: &Path,
    media_cache_dir: &Path,
    purpose: MediaPurpose,
    max_bytes: usize,
) -> Result<IngestedLocalPhoto, HardwareError> {
    let limit = max_bytes.max(1);
    let meta = fs::metadata(source_path).map_err(|err| {
        HardwareError::InvalidPayload(format!("No se pudo leer la fotografía seleccionada: {err}"))
    })?;
    if !meta.is_file() {
        return Err(HardwareError::InvalidPayload(
            "La ruta seleccionada no corresponde a un archivo.".to_string(),
        ));
    }
    if meta.len() == 0 {
        return Err(HardwareError::InvalidPayload(
            "El archivo de imagen está vacío.".to_string(),
        ));
    }
    if meta.len() > limit as u64 {
        return Err(HardwareError::InvalidPayload(format!(
            "La imagen supera el límite máximo permitido ({limit} bytes)."
        )));
    }

    let bytes = fs::read(source_path).map_err(|err| {
        HardwareError::InvalidPayload(format!("Error leyendo la imagen local: {err}"))
    })?;
    if bytes.is_empty() || bytes.len() > limit {
        return Err(HardwareError::InvalidPayload(
            "Tamaño de imagen inválido.".to_string(),
        ));
    }

    let (mime_type, ext) = detect_allowed_image_magic(&bytes).ok_or_else(|| {
        HardwareError::InvalidPayload(
            "Formato no permitido: solo se aceptan imágenes JPEG, PNG o WebP válidas."
                .to_string(),
        )
    })?;

    let sha256 = hex::encode(Sha256::digest(&bytes));
    let media_id = Uuid::now_v7();
    fs::create_dir_all(media_cache_dir).map_err(|err| {
        HardwareError::InvalidPayload(format!("No se pudo preparar media_cache/: {err}"))
    })?;

    let final_path = media_cache_dir.join(format!("{media_id}.{ext}"));
    let temp_path = media_cache_dir.join(format!(".tmp-{media_id}.part"));
    {
        let mut out = File::create(&temp_path).map_err(|err| {
            HardwareError::InvalidPayload(format!("No se pudo crear archivo temporal: {err}"))
        })?;
        out.write_all(&bytes).map_err(|err| {
            let _ = fs::remove_file(&temp_path);
            HardwareError::InvalidPayload(format!("Error escribiendo imagen en caché: {err}"))
        })?;
        out.sync_all().map_err(|err| {
            let _ = fs::remove_file(&temp_path);
            HardwareError::InvalidPayload(format!("Error sincronizando caché de imagen: {err}"))
        })?;
    }
    if let Err(err) = fs::rename(&temp_path, &final_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(HardwareError::InvalidPayload(format!(
            "No se pudo guardar la imagen en media_cache/: {err}"
        )));
    }

    let byte_size = i64::try_from(bytes.len()).map_err(|_| {
        HardwareError::InvalidPayload("Tamaño de imagen fuera de rango int64.".to_string())
    })?;

    Ok(IngestedLocalPhoto {
        media_id,
        purpose,
        local_path: final_path,
        mime_type,
        byte_size,
        sha256,
    })
}

fn detect_allowed_image_magic(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.len() >= 8 && bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(("image/png", "png"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    None
}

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
            photo_capture: true,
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
        Err(HardwareError::InvalidPayload(
            "usa el selector de archivo local con ingest_local_photo".to_string(),
        ))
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
                photo_capture: true,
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

        // Desktop stub capture_photo directs callers to async file picker + ingest_local_photo.
        let photo_err = bridge
            .capture_photo(&PhotoCaptureRequest {
                purpose: "item_photo".to_string(),
                max_dimension_px: Some(1280),
            })
            .unwrap_err();
        assert!(matches!(photo_err, HardwareError::InvalidPayload(_)));
    }

    #[test]
    fn ingest_local_photo_validates_magic_bytes_size_and_computes_sha256() {
        let base_dir = std::env::temp_dir().join(format!("magatzem-hw-photo-{}", Uuid::now_v7()));
        let src_dir = base_dir.join("src");
        let cache_dir = base_dir.join("media_cache");
        fs::create_dir_all(&src_dir).unwrap();

        // 1. Valid PNG header -> accepted, copied to media_cache/<uuid>.png, SHA-256 matches.
        let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDRfake-png-body".to_vec();
        let expected_sha = hex::encode(Sha256::digest(&png_bytes));
        let png_path = src_dir.join("sample.png");
        fs::write(&png_path, &png_bytes).unwrap();
        let ingested = ingest_local_photo(
            &png_path,
            &cache_dir,
            MediaPurpose::ItemPhoto,
            MAX_LOCAL_PHOTO_BYTES,
        )
        .unwrap();
        assert_eq!(ingested.mime_type, "image/png");
        assert_eq!(ingested.sha256, expected_sha);
        assert_eq!(ingested.byte_size, png_bytes.len() as i64);
        assert!(ingested.local_path.is_file());
        assert_eq!(ingested.local_path.extension().and_then(|e| e.to_str()), Some("png"));
        assert_eq!(fs::read(&ingested.local_path).unwrap(), png_bytes);

        // 2. Spoofed `.jpg` extension with non-image content -> rejected by magic bytes.
        let fake_jpg = src_dir.join("spoofed.jpg");
        fs::write(&fake_jpg, b"NOT-A-JPEG-EXE-PAYLOAD").unwrap();
        let bad_magic =
            ingest_local_photo(&fake_jpg, &cache_dir, MediaPurpose::IncidentPhoto, 4096)
                .unwrap_err();
        assert!(matches!(bad_magic, HardwareError::InvalidPayload(_)));

        // 3. Valid JPEG and WebP magic bytes work; oversize & empty fail.
        let jpeg_path = src_dir.join("photo.jpeg");
        fs::write(&jpeg_path, b"\xFF\xD8\xFF\xE0jpegdata").unwrap();
        let jpeg =
            ingest_local_photo(&jpeg_path, &cache_dir, MediaPurpose::IncidentPhoto, 1024).unwrap();
        assert_eq!(jpeg.mime_type, "image/jpeg");

        let webp_path = src_dir.join("pic.webp");
        fs::write(&webp_path, b"RIFF\x24\x00\x00\x00WEBPdata").unwrap();
        let webp = ingest_local_photo(&webp_path, &cache_dir, MediaPurpose::ItemPhoto, 1024).unwrap();
        assert_eq!(webp.mime_type, "image/webp");

        let too_big =
            ingest_local_photo(&webp_path, &cache_dir, MediaPurpose::ItemPhoto, 4).unwrap_err();
        assert!(matches!(too_big, HardwareError::InvalidPayload(_)));

        let empty_path = src_dir.join("empty.png");
        fs::write(&empty_path, b"").unwrap();
        let empty_err =
            ingest_local_photo(&empty_path, &cache_dir, MediaPurpose::ItemPhoto, 1024).unwrap_err();
        assert!(matches!(empty_err, HardwareError::InvalidPayload(_)));

        let _ = fs::remove_dir_all(&base_dir);
    }
}

//! 안드로이드 `screenrecord` H.264(Annex-B)를 macOS VideoToolbox로 풀어요 (D-11).
//!
//! - Annex-B를 NAL로 나누고(core [`qakit_core::android::h264_nals`]), SPS · PPS로 형식을 만들어 세션을 열어요.
//! - 그림 NAL(1 · 5)은 4바이트 길이 머리(AVCC)로 바꿔 한 장씩 풀어요. `screenrecord`는 화면이 바뀔 때만 프레임을
//!   내보내서, 다음 프레임을 기다리지 않고 `push`가 받은 만큼 바로 풀어요.
//! - 출력은 BGRA(`kCVPixelFormatType_32BGRA`)라 gpui `RenderImage`에 그대로 넣어요.

use std::ffi::c_void;
use std::ptr;
use std::sync::Mutex;

use core_foundation::base::TCFType;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_foundation_sys::base::{kCFAllocatorDefault, kCFAllocatorNull, CFRelease, CFTypeRef};
use core_foundation_sys::string::CFStringRef;

/// 푼 프레임 한 장 (BGRA, 줄 사이 여백 없음).
#[derive(Debug)]
pub struct DecodedFrame {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
}

// ─────────────────────────────── FFI ───────────────────────────────

type OSStatus = i32;
type CMFormatDescriptionRef = *const c_void;
type VTDecompressionSessionRef = *mut c_void;
type CMBlockBufferRef = *mut c_void;
type CMSampleBufferRef = *mut c_void;
type CVImageBufferRef = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

type OutputCallback = extern "C" fn(
    refcon: *mut c_void,
    frame_refcon: *mut c_void,
    status: OSStatus,
    info_flags: u32,
    image: CVImageBufferRef,
    pts: CMTime,
    duration: CMTime,
);

#[repr(C)]
struct VTDecompressionOutputCallbackRecord {
    callback: OutputCallback,
    refcon: *mut c_void,
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMVideoFormatDescriptionCreateFromH264ParameterSets(
        allocator: *const c_void,
        count: usize,
        pointers: *const *const u8,
        sizes: *const usize,
        nal_header_length: i32,
        out: *mut CMFormatDescriptionRef,
    ) -> OSStatus;
    fn CMBlockBufferCreateWithMemoryBlock(
        allocator: *const c_void,
        memory: *mut c_void,
        length: usize,
        block_allocator: *const c_void,
        custom_source: *const c_void,
        offset: usize,
        data_length: usize,
        flags: u32,
        out: *mut CMBlockBufferRef,
    ) -> OSStatus;
    fn CMSampleBufferCreateReady(
        allocator: *const c_void,
        data: CMBlockBufferRef,
        format: CMFormatDescriptionRef,
        num_samples: isize,
        num_timing: isize,
        timing: *const c_void,
        num_sizes: isize,
        sizes: *const usize,
        out: *mut CMSampleBufferRef,
    ) -> OSStatus;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    fn VTDecompressionSessionCreate(
        allocator: *const c_void,
        format: CMFormatDescriptionRef,
        decoder_spec: *const c_void,
        image_attrs: *const c_void,
        callback: *const VTDecompressionOutputCallbackRecord,
        out: *mut VTDecompressionSessionRef,
    ) -> OSStatus;
    fn VTDecompressionSessionDecodeFrame(
        session: VTDecompressionSessionRef,
        sample: CMSampleBufferRef,
        flags: u32,
        frame_refcon: *mut c_void,
        info_out: *mut u32,
    ) -> OSStatus;
    fn VTDecompressionSessionWaitForAsynchronousFrames(
        session: VTDecompressionSessionRef,
    ) -> OSStatus;
    fn VTDecompressionSessionInvalidate(session: VTDecompressionSessionRef);
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: CFStringRef;
    fn CVPixelBufferLockBaseAddress(buf: CVImageBufferRef, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(buf: CVImageBufferRef, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(buf: CVImageBufferRef) -> *mut c_void;
    fn CVPixelBufferGetBytesPerRow(buf: CVImageBufferRef) -> usize;
    fn CVPixelBufferGetWidth(buf: CVImageBufferRef) -> usize;
    fn CVPixelBufferGetHeight(buf: CVImageBufferRef) -> usize;
}

/// `kCVPixelFormatType_32BGRA` ('BGRA')
const PIXEL_BGRA: i32 = 0x4247_5241;
const LOCK_READ_ONLY: u64 = 1;

/// 세션이 푼 프레임을 받는 곳 (콜백은 다른 스레드에서 올 수 있어요).
struct Sink {
    frames: Mutex<Vec<DecodedFrame>>,
    error: Mutex<Option<OSStatus>>,
}

extern "C" fn on_frame(
    refcon: *mut c_void,
    _frame_refcon: *mut c_void,
    status: OSStatus,
    _info: u32,
    image: CVImageBufferRef,
    _pts: CMTime,
    _duration: CMTime,
) {
    // SAFETY: refcon은 디코더가 살아 있는 동안 둔 `Box<Sink>`예요.
    let sink = unsafe { &*(refcon as *const Sink) };
    if status != 0 || image.is_null() {
        *sink.error.lock().unwrap() = Some(status);
        return;
    }
    // SAFETY: VideoToolbox가 준 픽셀 버퍼를 콜백 안에서만 읽기 잠금으로 읽어요.
    unsafe {
        if CVPixelBufferLockBaseAddress(image, LOCK_READ_ONLY) != 0 {
            return;
        }
        let (w, h) = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image));
        let row = CVPixelBufferGetBytesPerRow(image);
        let base = CVPixelBufferGetBaseAddress(image) as *const u8;
        if !base.is_null() && row >= w * 4 {
            let mut bgra = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                bgra.extend_from_slice(std::slice::from_raw_parts(base.add(y * row), w * 4));
            }
            sink.frames.lock().unwrap().push(DecodedFrame {
                width: w,
                height: h,
                bgra,
            });
        }
        CVPixelBufferUnlockBaseAddress(image, LOCK_READ_ONLY);
    }
}

// ─────────────────────────────── 디코더 ───────────────────────────────

/// Annex-B 바이트를 받는 대로 푸는 디코더.
pub struct H264Decoder {
    /// 아직 끝나지 않은 NAL (다음 시작 코드를 기다려요)
    rest: Vec<u8>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    format: CMFormatDescriptionRef,
    session: VTDecompressionSessionRef,
    /// 한 장을 이루는 그림 NAL (AVCC로 바꾼 것)
    pending: Vec<u8>,
    sink: Box<Sink>,
}

// SAFETY: 세션 · 형식은 이 구조체만 쓰고, 콜백이 쓰는 곳은 Mutex로 막아요.
unsafe impl Send for H264Decoder {}

impl Default for H264Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl H264Decoder {
    pub fn new() -> H264Decoder {
        H264Decoder {
            rest: Vec::new(),
            sps: None,
            pps: None,
            format: ptr::null(),
            session: ptr::null_mut(),
            pending: Vec::new(),
            sink: Box::new(Sink {
                frames: Mutex::new(Vec::new()),
                error: Mutex::new(None),
            }),
        }
    }

    /// 받은 바이트를 넣고, 다 모인 프레임을 돌려줘요.
    pub fn push(&mut self, annexb: &[u8]) -> Result<Vec<DecodedFrame>, String> {
        self.rest.extend_from_slice(annexb);
        let (nals, rest) = qakit_core::android::h264_nals(&self.rest);
        self.rest = rest;
        for nal in nals {
            self.nal(nal)?;
        }
        self.decode_pending()?;
        Ok(self.take())
    }

    /// 남은 바이트까지 풀어요 (줄기가 끝났을 때).
    pub fn finish(&mut self) -> Result<Vec<DecodedFrame>, String> {
        let mut last = std::mem::take(&mut self.rest);
        // 시작 코드를 떼요 (00 00 01 · 00 00 00 01)
        let skip = last.iter().position(|&b| b == 1).map_or(0, |i| i + 1);
        if last[..skip].iter().all(|&b| b == 0 || b == 1) {
            last.drain(..skip);
        }
        if !last.is_empty() {
            self.nal(last)?;
        }
        self.decode_pending()?;
        Ok(self.take())
    }

    fn take(&mut self) -> Vec<DecodedFrame> {
        std::mem::take(&mut *self.sink.frames.lock().unwrap())
    }

    fn nal(&mut self, nal: Vec<u8>) -> Result<(), String> {
        let Some(&head) = nal.first() else {
            return Ok(());
        };
        match head & 0x1f {
            7 => {
                if self.sps.as_ref() != Some(&nal) {
                    self.decode_pending()?;
                    self.sps = Some(nal);
                    self.reset_session();
                }
            }
            8 => {
                if self.pps.as_ref() != Some(&nal) {
                    self.decode_pending()?;
                    self.pps = Some(nal);
                    self.reset_session();
                }
            }
            1 | 5 => {
                // first_mb_in_slice가 0이면(머리 다음 첫 비트가 1) 새 장이에요.
                let first_slice = nal.get(1).is_some_and(|b| b & 0x80 != 0);
                if first_slice {
                    self.decode_pending()?;
                }
                self.pending
                    .extend_from_slice(&(nal.len() as u32).to_be_bytes());
                self.pending.extend_from_slice(&nal);
            }
            9 => self.decode_pending()?, // 장 구분(AUD)
            _ => {}                      // SEI 등은 건너뛰어요
        }
        Ok(())
    }

    fn reset_session(&mut self) {
        // SAFETY: 우리가 만든 세션 · 형식을 한 번만 풀어요.
        unsafe {
            if !self.session.is_null() {
                VTDecompressionSessionWaitForAsynchronousFrames(self.session);
                VTDecompressionSessionInvalidate(self.session);
                CFRelease(self.session as CFTypeRef);
                self.session = ptr::null_mut();
            }
            if !self.format.is_null() {
                CFRelease(self.format as CFTypeRef);
                self.format = ptr::null();
            }
        }
    }

    fn ensure_session(&mut self) -> Result<bool, String> {
        if !self.session.is_null() {
            return Ok(true);
        }
        let (Some(sps), Some(pps)) = (&self.sps, &self.pps) else {
            return Ok(false); // SPS · PPS 전의 그림은 버려요
        };
        let ptrs = [sps.as_ptr(), pps.as_ptr()];
        let sizes = [sps.len(), pps.len()];
        let mut format: CMFormatDescriptionRef = ptr::null();
        // SAFETY: 두 매개변수 집합은 이 호출 동안 살아 있어요.
        let st = unsafe {
            CMVideoFormatDescriptionCreateFromH264ParameterSets(
                kCFAllocatorDefault,
                2,
                ptrs.as_ptr(),
                sizes.as_ptr(),
                4,
                &mut format,
            )
        };
        if st != 0 {
            return Err(format!("H.264 형식을 만들지 못함 ({st})"));
        }
        self.format = format;
        // SAFETY: CoreVideo 상수 키예요.
        let key = unsafe { CFString::wrap_under_get_rule(kCVPixelBufferPixelFormatTypeKey) };
        let attrs = CFDictionary::from_CFType_pairs(&[(key, CFNumber::from(PIXEL_BGRA))]);
        let record = VTDecompressionOutputCallbackRecord {
            callback: on_frame,
            refcon: &*self.sink as *const Sink as *mut c_void,
        };
        let mut session: VTDecompressionSessionRef = ptr::null_mut();
        // SAFETY: 형식 · 속성 · 콜백 기록은 호출 동안 살아 있고, refcon(Sink)은 디코더와 함께 살아요.
        let st = unsafe {
            VTDecompressionSessionCreate(
                kCFAllocatorDefault,
                self.format,
                ptr::null(),
                attrs.as_concrete_TypeRef() as *const c_void,
                &record,
                &mut session,
            )
        };
        if st != 0 {
            return Err(format!("VideoToolbox 세션을 열지 못함 ({st})"));
        }
        self.session = session;
        Ok(true)
    }

    fn decode_pending(&mut self) -> Result<(), String> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let mut data = std::mem::take(&mut self.pending);
        if !self.ensure_session()? {
            return Ok(());
        }
        let mut block: CMBlockBufferRef = ptr::null_mut();
        let mut sample: CMSampleBufferRef = ptr::null_mut();
        let size = data.len();
        // SAFETY: 블록은 `data`를 빌려 쓰고(kCFAllocatorNull: 풀지 않음), 동기로 풀고 기다린 뒤 놓아요.
        unsafe {
            let st = CMBlockBufferCreateWithMemoryBlock(
                kCFAllocatorDefault,
                data.as_mut_ptr() as *mut c_void,
                size,
                kCFAllocatorNull,
                ptr::null(),
                0,
                size,
                0,
                &mut block,
            );
            if st != 0 {
                return Err(format!("H.264 블록을 만들지 못함 ({st})"));
            }
            let st = CMSampleBufferCreateReady(
                kCFAllocatorDefault,
                block,
                self.format,
                1,
                0,
                ptr::null(),
                1,
                &size,
                &mut sample,
            );
            if st != 0 {
                CFRelease(block as CFTypeRef);
                return Err(format!("H.264 샘플을 만들지 못함 ({st})"));
            }
            let mut info = 0u32;
            let st = VTDecompressionSessionDecodeFrame(
                self.session,
                sample,
                0,
                ptr::null_mut(),
                &mut info,
            );
            VTDecompressionSessionWaitForAsynchronousFrames(self.session);
            CFRelease(sample as CFTypeRef);
            CFRelease(block as CFTypeRef);
            drop(data);
            if st != 0 {
                return Err(format!("H.264 프레임을 풀지 못함 ({st})"));
            }
        }
        if let Some(st) = self.sink.error.lock().unwrap().take() {
            return Err(format!("H.264 프레임을 풀지 못함 ({st})"));
        }
        Ok(())
    }
}

impl Drop for H264Decoder {
    fn drop(&mut self) {
        self.reset_session();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 녹화한 H.264 파일을 VideoToolbox로 풀어 첫 프레임 크기를 맞혀요 (9단계 검사 먼저).
    #[test]
    fn live_h264_first_frame_size() {
        let data = include_bytes!("../../tests/fixtures/screen-360x780.h264");
        let mut d = H264Decoder::new();
        // 실제 줄기처럼 잘게 나눠 넣어요.
        let mut frames = Vec::new();
        for chunk in data.chunks(997) {
            frames.extend(d.push(chunk).expect("풀기"));
        }
        frames.extend(d.finish().expect("마무리"));
        let first = frames.first().expect("프레임이 하나도 없음");
        assert_eq!((first.width, first.height), (360, 780));
        assert_eq!(first.bgra.len(), 360 * 780 * 4);
        assert_eq!(frames.len(), 6, "프레임 6장");
        // testsrc 첫 장은 검은 화면이 아니에요.
        assert!(first
            .bgra
            .chunks(4)
            .any(|p| p[0] > 40 || p[1] > 40 || p[2] > 40));
    }

    /// 그림 NAL 앞에 SPS · PPS가 없으면 버리고 오류 없이 지나가요 (중간부터 받은 줄기).
    #[test]
    fn live_h264_skips_frames_before_parameter_sets() {
        let data = include_bytes!("../../tests/fixtures/screen-360x780.h264");
        let (nals, _) = qakit_core::android::h264_nals(data);
        let mut d = H264Decoder::new();
        for nal in nals.iter().filter(|n| matches!(n[0] & 0x1f, 1 | 5)) {
            let mut b = vec![0, 0, 0, 1];
            b.extend_from_slice(nal);
            assert!(d.push(&b).unwrap().is_empty());
        }
    }
}

//! Audio: decoding a file to PCM and building CoreMedia sample buffers from PCM for the encoder.
//!
//! Common format inside the engine: 48 kHz, stereo, 32-bit float, interleaved (L R L R ...).

use std::path::Path;
use std::ptr::NonNull;

use anyhow::{Context, Result, anyhow, bail, ensure};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVMediaTypeAudio, AVURLAsset,
};
use objc2_avf_audio::{
    AVFormatIDKey, AVLinearPCMBitDepthKey, AVLinearPCMIsBigEndianKey, AVLinearPCMIsFloatKey,
    AVLinearPCMIsNonInterleaved, AVNumberOfChannelsKey, AVSampleRateKey,
};
use objc2_core_audio_types::AudioStreamBasicDescription;
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMAudioFormatDescriptionCreate, CMAudioSampleBufferCreateWithPacketDescriptions, CMBlockBuffer,
    CMBlockBufferFlags, CMFormatDescription, CMSampleBuffer, CMTime,
    kCMBlockBufferAssureMemoryNowFlag,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
/// `kAudioFormatLinearPCM` ('lpcm')
const LPCM: u32 = 0x6C70_636D;
/// `kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked`
const FLOAT_PACKED: u32 = 1 | 8;

/// Audio in memory: interleaved stereo, 48 kHz.
#[derive(Clone, Debug, Default)]
pub struct Pcm {
    pub samples: Vec<f32>,
}

impl Pcm {
    pub fn frames(&self) -> usize {
        self.samples.len() / CHANNELS as usize
    }

    pub fn duration(&self) -> f64 {
        self.frames() as f64 / SAMPLE_RATE as f64
    }
}

fn key(k: &'static Option<&'static NSString>, name: &str) -> Result<&'static NSString> {
    k.ok_or_else(|| anyhow!("missing audio settings constant: {name}"))
}

pub(crate) fn pcm_settings() -> Result<Retained<NSDictionary<NSString, AnyObject>>> {
    let format = NSNumber::new_u32(LPCM);
    let rate = NSNumber::new_f64(SAMPLE_RATE as f64);
    let channels = NSNumber::new_u32(CHANNELS);
    let bits = NSNumber::new_u32(32);
    let yes = NSNumber::new_bool(true);
    let no = NSNumber::new_bool(false);
    let entries: [(&NSString, &AnyObject); 7] = [
        (key(unsafe { &AVFormatIDKey }, "FormatID")?, &format),
        (key(unsafe { &AVSampleRateKey }, "SampleRate")?, &rate),
        (
            key(unsafe { &AVNumberOfChannelsKey }, "Channels")?,
            &channels,
        ),
        (key(unsafe { &AVLinearPCMBitDepthKey }, "BitDepth")?, &bits),
        (key(unsafe { &AVLinearPCMIsFloatKey }, "IsFloat")?, &yes),
        (
            key(unsafe { &AVLinearPCMIsNonInterleaved }, "NonInterleaved")?,
            &no,
        ),
        (
            key(unsafe { &AVLinearPCMIsBigEndianKey }, "BigEndian")?,
            &no,
        ),
    ];
    let keys: Vec<&NSString> = entries.iter().map(|(k, _)| *k).collect();
    let values: Vec<&AnyObject> = entries.iter().map(|(_, v)| *v).collect();
    Ok(NSDictionary::from_slices(&keys, &values))
}

/// Reads the first audio track of the file as 48 kHz stereo float PCM (converting if needed).
#[allow(deprecated)]
pub fn decode_audio(path: &Path) -> Result<Pcm> {
    unsafe {
        let abs = std::path::absolute(path)?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(&abs.to_string_lossy()));
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let tracks = asset.tracksWithMediaType(AVMediaTypeAudio.context("AVMediaTypeAudio")?);
        let track = tracks
            .firstObject()
            .ok_or_else(|| anyhow!("no audio in {}", path.display()))?;
        let reader = AVAssetReader::assetReaderWithAsset_error(&asset)
            .map_err(|e| anyhow!("could not read audio: {}", e.localizedDescription()))?;
        let settings = pcm_settings()?;
        let output = AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
            &track,
            Some(&settings),
        );
        output.setAlwaysCopiesSampleData(false);
        ensure!(reader.canAddOutput(&output), "cannot add audio output");
        reader.addOutput(&output);
        ensure!(reader.startReading(), "could not start reading audio");

        let mut samples: Vec<f32> = Vec::new();
        while let Some(buffer) = output.copyNextSampleBuffer() {
            let Some(block) = buffer.data_buffer() else {
                continue;
            };
            let len = block.data_length();
            if len == 0 {
                continue;
            }
            let start = samples.len();
            samples.resize(start + len / 4, 0.0);
            let dest = NonNull::new(samples[start..].as_mut_ptr().cast()).expect("not null");
            let status = block.copy_data_bytes(0, len, dest);
            ensure!(status == 0, "could not copy audio data ({status})");
        }
        if reader.status() == AVAssetReaderStatus::Failed {
            let reason = reader
                .error()
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_default();
            bail!("could not read audio: {reason}");
        }
        Ok(Pcm { samples })
    }
}

fn asbd() -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: SAMPLE_RATE as f64,
        mFormatID: LPCM,
        mFormatFlags: FLOAT_PACKED,
        mBytesPerPacket: 4 * CHANNELS,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4 * CHANNELS,
        mChannelsPerFrame: CHANNELS,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

/// Wraps PCM (interleaved stereo float) in a CoreMedia sample buffer starting at `first_frame`.
pub(crate) fn sample_buffer(pcm: &[f32], first_frame: i64) -> Result<Retained<CMSampleBuffer>> {
    let frames = pcm.len() / CHANNELS as usize;
    ensure!(frames > 0, "empty audio buffer");
    let bytes = pcm.len() * 4;
    unsafe {
        let desc = asbd();
        let mut format: *const CMFormatDescription = std::ptr::null();
        let status = CMAudioFormatDescriptionCreate(
            None,
            NonNull::from(&desc),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            None,
            NonNull::from(&mut format),
        );
        ensure!(
            status == 0 && !format.is_null(),
            "could not create audio format ({status})"
        );
        let format: CFRetained<CMFormatDescription> =
            CFRetained::from_raw(NonNull::new_unchecked(format as *mut _));

        let mut block: *mut CMBlockBuffer = std::ptr::null_mut();
        let status = CMBlockBuffer::create_with_memory_block(
            None,
            std::ptr::null_mut(),
            bytes,
            None,
            std::ptr::null(),
            0,
            bytes,
            kCMBlockBufferAssureMemoryNowFlag as CMBlockBufferFlags,
            NonNull::from(&mut block),
        );
        ensure!(
            status == 0 && !block.is_null(),
            "could not allocate audio buffer ({status})"
        );
        let block: CFRetained<CMBlockBuffer> = CFRetained::from_raw(NonNull::new_unchecked(block));
        let status = CMBlockBuffer::replace_data_bytes(
            NonNull::new(pcm.as_ptr() as *mut _).context("null buffer")?,
            &block,
            0,
            bytes,
        );
        ensure!(status == 0, "could not copy audio data ({status})");

        let mut sample: *mut CMSampleBuffer = std::ptr::null_mut();
        let status = CMAudioSampleBufferCreateWithPacketDescriptions(
            None,
            Some(&block),
            true,
            None,
            std::ptr::null_mut(),
            &format,
            frames as _,
            CMTime::new(first_frame, SAMPLE_RATE as i32),
            std::ptr::null(),
            NonNull::from(&mut sample),
        );
        ensure!(
            status == 0 && !sample.is_null(),
            "could not create audio sample buffer ({status})"
        );
        Ok(Retained::from_raw(sample).expect("not null"))
    }
}

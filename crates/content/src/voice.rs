//! Spoken lines' sound files. The games keep them as `.WAV` files: plain PCM, ADPCM, or MP3 in a
//! WAV wrapper (format tag 0x55), which WAV readers rarely take, so that one is unwrapped first.

use std::io::Cursor;
use std::time::Duration;

use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;

/// `WAVE_FORMAT_MPEGLAYER3`: the `data` chunk is an MP3 stream.
const MPEG_LAYER_3: u16 = 0x0055;

/// A decoded sound: samples from -1 to 1, the channels' interleaved.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub channels: u16,
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

impl Sound {
    pub fn duration(&self) -> Duration {
        let frames = self.samples.len() / usize::from(self.channels.max(1));
        Duration::from_secs_f64(frames as f64 / f64::from(self.sample_rate.max(1)))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error("not a WAV file")]
    NotWav,
    #[error("the file holds no sound")]
    Silent,
    #[error(transparent)]
    Decode(#[from] DecodeError),
}

/// Decodes a `.WAV` file of the games.
pub fn decode(data: &[u8]) -> Result<Sound, VoiceError> {
    let (format_tag, body) = chunks(data).ok_or(VoiceError::NotWav)?;
    let (source, extension) =
        if format_tag == MPEG_LAYER_3 { (body, "mp3") } else { (data, "wav") };

    let stream = MediaSourceStream::new(Box::new(Cursor::new(source)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(extension);
    let mut format = symphonia::default::get_probe().probe(
        &hint,
        stream,
        Default::default(),
        Default::default(),
    )?;
    let (track_id, mut decoder) = {
        let track = format.default_track(TrackType::Audio).ok_or(VoiceError::Silent)?;
        let params = (track.codec_params.as_ref())
            .and_then(|params| params.audio())
            .ok_or(VoiceError::Silent)?;
        let decoder =
            symphonia::default::get_codecs().make_audio_decoder(params, &Default::default())?;
        (track.id, decoder)
    };

    let (mut channels, mut sample_rate, mut samples) = (0, 0, Vec::new());
    while let Some(packet) = format.next_packet()? {
        if packet.track_id != track_id {
            continue;
        }
        let buffer = match decoder.decode(&packet) {
            Ok(buffer) => buffer,
            // A damaged frame is skipped, as players do.
            Err(DecodeError::DecodeError(_)) => continue,
            Err(error) => return Err(error.into()),
        };
        let spec = buffer.spec();
        channels = u16::try_from(spec.channels().count()).unwrap_or(0);
        sample_rate = spec.rate();
        let start = samples.len();
        samples.resize(start + buffer.samples_interleaved(), 0.0);
        buffer.copy_to_slice_interleaved(&mut samples[start..]);
    }
    if channels == 0 || sample_rate == 0 || samples.is_empty() {
        return Err(VoiceError::Silent);
    }
    Ok(Sound { channels, sample_rate, samples })
}

/// The format tag of a RIFF WAVE file's `fmt ` chunk, and its `data` chunk.
fn chunks(data: &[u8]) -> Option<(u16, &[u8])> {
    if data.get(0..4)? != b"RIFF" || data.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut format_tag, mut body) = (12, None, None);
    while let Some(header) = data.get(at..at + 8) {
        let len = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
        let start = at + 8;
        let end = start.saturating_add(len).min(data.len());
        match &header[0..4] {
            b"fmt " if end >= start + 2 => {
                format_tag = Some(u16::from_le_bytes([data[start], data[start + 1]]));
            }
            b"data" => body = Some(&data[start..end]),
            _ => {}
        }
        // Chunks are padded to an even length.
        at = end.saturating_add(len & 1);
    }
    Some((format_tag?, body?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tones of a quarter of a second, made with ffmpeg in each format the games' voices use.
    fn sample(name: &str) -> Vec<u8> {
        let path = format!("{}/tests/voices/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read(path).unwrap()
    }

    #[test]
    fn decodes_every_format() {
        for name in ["pcm.wav", "ima.wav", "msadpcm.wav", "mp3.wav"] {
            let sound = decode(&sample(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((sound.channels, sound.sample_rate), (1, 22050), "{name}");
            let seconds = sound.duration().as_secs_f64();
            assert!((0.2..0.35).contains(&seconds), "{name}: {seconds}s");
            let loudest = sound.samples.iter().fold(0f32, |m, s| m.max(s.abs()));
            assert!(loudest > 0.1 && loudest <= 1.0, "{name}: {loudest}");
        }
    }

    #[test]
    fn finds_the_chunks() {
        let data = sample("mp3.wav");
        let (tag, body) = chunks(&data).unwrap();
        assert_eq!(tag, MPEG_LAYER_3);
        assert_eq!(body.len(), 1254);
        assert!(chunks(b"RIFF\0\0\0\0WAVE").is_none());
        assert!(matches!(decode(b"not a sound"), Err(VoiceError::NotWav)));
    }
}

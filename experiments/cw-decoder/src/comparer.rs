//! Headless input for the MorseRipper comparer. Each request contains a little-endian
//! u32 sample count and that many mono f32 samples at 8 kHz. Zero finishes the stream.
//! Each reply is one JSON line with the full transcript, or null between updates.

use cw_decoder_poc::append_decode::AppendEventDecoder;
use cw_decoder_poc::envelope_decoder::{LiveEnvelopeStreamer, VizEventKind, VizFrame};
use cw_decoder_poc::region_transcript::RegionTranscript;
use std::io::{self, BufRead, Write};

const RATE: u32 = 8000;
const CAPTURE: usize = RATE as usize / 20;
const DECODE: usize = RATE as usize / 2;
const MAX_SAMPLES: usize = 8192;

fn samples_after_word_gap(frame: &VizFrame) -> Option<usize> {
    let len = frame
        .window_end_sample
        .checked_sub(frame.window_start_sample)?;
    let guard = (frame.dot_seconds * 8.0).max(0.1);
    let gap = frame.events.iter().rev().find(|e| {
        matches!(e.kind, VizEventKind::OffWord)
            && e.start_s > 0.0
            && e.end_s + guard <= len as f32 / RATE as f32
    })?;
    let midpoint = ((gap.start_s + gap.end_s) * 0.5 * RATE as f32).round() as u64;
    len.checked_sub(midpoint).map(|n| n as usize)
}

fn stream(mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut envelope = LiveEnvelopeStreamer::new(RATE);
    let mut append = AppendEventDecoder::new();
    let mut regions = RegionTranscript::new(RATE, None, 0.6, 2000, Some(5.0));
    let mut bytes = vec![0; MAX_SAMPLES * 4];
    let mut buffered = Vec::with_capacity(CAPTURE);
    let mut elapsed = 0;
    writeln!(output, "qsoripper-v3-pcm-1")?;
    output.flush()?;

    while !input.fill_buf()?.is_empty() {
        let mut header = [0; 4];
        input.read_exact(&mut header)?;
        let count = u32::from_le_bytes(header) as usize;
        if count > MAX_SAMPLES {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        if count == 0 {
            regions.ingest(&buffered);
            serde_json::to_writer(&mut output, &regions.finish())?;
            writeln!(output)?;
            return output.flush();
        }
        let block = &mut bytes[..count * 4];
        input.read_exact(block)?;
        let mut transcript = None;
        for raw in block.chunks_exact(4) {
            let sample = f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            if !(-1.0..=1.0).contains(&sample) {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            buffered.push(sample);
            // Match the 50 ms capture pump and 500 ms GUI decode cadence,
            // independent of WebSocket packet sizes.
            if buffered.len() == CAPTURE {
                envelope.feed(&buffered);
                regions.ingest(&buffered);
                buffered.clear();
                elapsed += CAPTURE;
                if elapsed == DECODE {
                    elapsed = 0;
                    let snapshot = envelope.flush_with_viz();
                    let events = snapshot
                        .viz
                        .as_ref()
                        .map(|v| append.ingest_viz(v))
                        .unwrap_or_default();
                    regions.bound_comparison_audio(
                        snapshot.viz.as_ref().and_then(samples_after_word_gap),
                    );
                    transcript = Some(regions.update(&events.decoded_text, &snapshot.transcript).0);
                }
            }
        }
        serde_json::to_writer(&mut output, &transcript)?;
        writeln!(output)?;
        output.flush()?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    stream(io::stdin().lock(), io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(input: &mut Vec<u8>, count: u32) {
        input.extend(count.to_le_bytes());
        input.resize(input.len() + count as usize * 4, 0);
    }

    #[test]
    fn flushes_partial_capture_and_observes_sample_clock() {
        let mut input = Vec::new();
        for count in [3999, 2, 8192, 0] {
            frame(&mut input, count);
        }
        let mut output = Vec::new();
        stream(&input[..], &mut output).unwrap();
        assert_eq!(output, b"qsoripper-v3-pcm-1\nnull\n\"\"\n\"\"\n\"\"\n");
    }

    #[test]
    fn splits_at_a_stable_word_gap_in_the_rolling_window() {
        use cw_decoder_poc::envelope_decoder::{
            decode_envelope_with_viz, EnvelopeConfig, VizEvent,
        };

        let (_, mut view) =
            decode_envelope_with_viz(&[0.0; 8000], RATE, &EnvelopeConfig::default());
        view.window_start_sample = 232_000;
        view.window_end_sample = 240_000;
        view.dot_seconds = 0.05;
        view.events = vec![
            VizEvent {
                start_s: 0.1,
                end_s: 0.4,
                duration_s: 0.3,
                kind: VizEventKind::OffWord,
            },
            VizEvent {
                start_s: 0.45,
                end_s: 0.55,
                duration_s: 0.1,
                kind: VizEventKind::OffChar,
            },
            VizEvent {
                start_s: 0.65,
                end_s: 0.95,
                duration_s: 0.3,
                kind: VizEventKind::OffWord,
            },
        ];
        assert_eq!(samples_after_word_gap(&view), Some(6000));
        view.events.remove(0);
        assert_eq!(samples_after_word_gap(&view), None);
    }

    #[test]
    fn rejects_invalid_frames_and_nonfinite_audio() {
        let mut invalid = 1u32.to_le_bytes().to_vec();
        invalid.extend(f32::NAN.to_le_bytes());
        for bytes in [&8193u32.to_le_bytes()[..], &[1, 0, 0, 0, 0], &invalid] {
            assert!(stream(bytes, io::sink()).is_err());
        }
    }
}

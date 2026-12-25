//! Shared transcript selection for live capture, file replay, and streamed PCM.

use crate::ditdah_streaming;
use crate::region_streamer::{RegionStreamer, RegionStreamerConfig};

/// Combines stable bursts, provisional text, and continuous CW from the envelope.
pub struct RegionTranscript {
    regions: RegionStreamer,
    commit_samples: u64,
    since_commit: u64,
    keep_back_s: Option<f32>,
    best: String,
}

impl RegionTranscript {
    pub fn new(
        rate: u32,
        pin_wpm: Option<f32>,
        stable_latency_s: f32,
        commit_ms: u64,
        keep_back_s: Option<f32>,
    ) -> Self {
        // The streaming defaults keep nearby bursts separate at different speeds.
        let mut config = RegionStreamerConfig::default();
        config.region.pin_wpm = pin_wpm;
        config.stable_latency_s = stable_latency_s.max(0.0);
        Self {
            regions: RegionStreamer::with_config(rate, config),
            commit_samples: (u64::from(rate) * commit_ms.max(1) / 1000).max(1),
            since_commit: 0,
            keep_back_s,
            best: String::new(),
        }
    }

    pub fn ingest(&mut self, pcm: &[f32]) {
        self.regions.ingest(pcm);
        self.since_commit += pcm.len() as u64;
    }

    /// Limit the work of each provisional decode on the single-CPU comparer.
    /// A continuous CQ can suppress ordinary commits indefinitely. Use a
    /// measured word gap before resorting to a limit on gapless audio.
    pub fn bound_comparison_audio(&mut self, samples_after_gap: Option<usize>) {
        let seconds = self.regions.buffered_seconds();
        if seconds < 30.0 {
            return;
        }
        let gap = samples_after_gap.filter(|&n| n < self.regions.buffer().len() / 2);
        if gap.is_some() || seconds >= 60.0 {
            let tail = gap.unwrap_or(0);
            self.regions.finish_window(tail);
            self.since_commit = tail as u64;
        }
    }

    /// Return the current full transcript and newly committed region text.
    pub fn update(&mut self, append: &str, window: &str) -> (String, String) {
        let mut appended = String::new();
        // A previous CQ can stay in the transcript for the whole contact.
        // Keep committing completed bursts so the next sender becomes visible.
        if self.since_commit >= self.commit_samples {
            self.since_commit = 0;
            let commits = self.regions.try_commit();
            if let Some(keep) = self.keep_back_s {
                self.regions.trim_committed(keep);
            }
            appended = commits
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
        }
        let region = self.regions.transcript_with_provisional();
        let continuous = crop_and_repair_continuous_cw_transcript(append);
        let mut text = select_region_effective_text(&region, &continuous);
        if text.is_empty() {
            text = window.to_string();
        }
        if !self.best.is_empty() {
            text = select_region_effective_text(&text, &self.best);
        }
        if !text.is_empty() {
            self.best.clone_from(&text);
        }
        (text, appended)
    }

    pub fn finish(&mut self) -> String {
        self.regions.flush();
        select_region_effective_text(self.regions.transcript(), &self.best)
    }
}

fn select_region_effective_text(region_text: &str, append_text: &str) -> String {
    let region = region_text.trim();
    let append = append_text.trim();
    if append.is_empty() {
        return region.to_string();
    }
    if region.is_empty() {
        return append.to_string();
    }

    let region_chars = useful_transcript_chars(region);
    let append_chars = useful_transcript_chars(append);
    // A CQ can settle a close choice, but cannot outrank a longer exchange.
    let append_has_cq_anchor = append_chars.saturating_add(6) > region_chars
        && has_token_phrase(append, &["CQ", "DE"])
        && !has_token_phrase(region, &["CQ", "DE"]);
    let append_is_much_richer =
        append_chars >= region_chars.saturating_add(6) || append_chars >= region_chars * 2;
    if append_has_cq_anchor || append_is_much_richer {
        append.to_string()
    } else {
        region.to_string()
    }
}

fn has_token_phrase(text: &str, phrase: &[&str]) -> bool {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    tokens.windows(phrase.len()).any(|window| window == phrase)
}

fn crop_and_repair_continuous_cw_transcript(text: &str) -> String {
    let normalized = ditdah_streaming::normalize_snapshot_text(text);
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    let Some(start) = find_continuous_cw_start(&tokens) else {
        return String::new();
    };
    repair_split_cw_tokens(&tokens[start..])
}

fn find_continuous_cw_start(tokens: &[&str]) -> Option<usize> {
    tokens.iter().position(|token| *token == "CQ").or_else(|| {
        tokens
            .windows(3)
            .position(|window| window == ["C", "Q", "DE"])
    })
}

fn repair_split_cw_tokens(tokens: &[&str]) -> String {
    const KNOWN_COMPACT: &[&str] = &[
        "AGN", "ANT", "BK", "CQ", "CUL", "DE", "DX", "ES", "FB", "FER", "HI", "HPE", "HR", "HW",
        "NAME", "NW", "OM", "OP", "PSE", "QRM", "QRN", "QRP", "QSL", "QTH", "RIG", "RST", "SRI",
        "STN", "TNX", "TU", "UR", "WKD", "WX",
    ];

    let mut repaired = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        if tokens[i] == "=" {
            repaired.push("BT".to_string());
            i += 1;
            continue;
        }
        if tokens[i] == "?"
            && repaired.last().is_some_and(|token| token == "ES")
            && tokens.get(i + 1).is_some_and(|token| *token == "CUL")
        {
            repaired.push("BK".to_string());
            i += 1;
            continue;
        }

        let mut matched = false;
        for width in (2..=4).rev() {
            if i + width > tokens.len() {
                continue;
            }
            if !tokens[i..i + width]
                .iter()
                .all(|token| token.len() == 1 && token.chars().all(|ch| ch.is_ascii_alphabetic()))
            {
                continue;
            }
            let candidate = tokens[i..i + width].join("");
            if KNOWN_COMPACT.contains(&candidate.as_str()) {
                repaired.push(candidate);
                i += width;
                matched = true;
                break;
            }
        }
        if !matched {
            repaired.push(tokens[i].to_string());
            i += 1;
        }
    }
    repaired.join(" ")
}

fn useful_transcript_chars(text: &str) -> usize {
    text.chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '+' | '='))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_cq_does_not_keep_unlimited_comparison_audio() {
        let mut transcript = RegionTranscript::new(8000, None, 0.6, 2000, Some(5.0));
        transcript.best = "CQ CQ DE W7ABC W7ABC K".to_owned();
        let silence = vec![0.0; 8000 * 30];
        transcript.ingest(&silence);
        transcript.bound_comparison_audio(None);
        assert_eq!(transcript.regions.buffer(), silence);
        transcript.ingest(&silence);
        transcript.bound_comparison_audio(None);
        assert!(transcript.regions.buffer().is_empty());
        assert_eq!(transcript.finish(), "CQ CQ DE W7ABC W7ABC K");
    }

    #[test]
    fn comparison_keeps_samples_after_the_word_break() {
        let mut transcript = RegionTranscript::new(8000, None, 0.6, 2000, Some(5.0));
        transcript.ingest(&vec![0.0; 8000 * 29]);
        transcript.bound_comparison_audio(Some(6000));
        assert_eq!(transcript.regions.buffered_seconds(), 29.0);
        transcript.ingest(&[0.25; 8000]);
        transcript.bound_comparison_audio(Some(6000));
        assert_eq!(transcript.regions.buffer(), &[0.25; 6000]);
        assert_eq!(transcript.since_commit, 6000);
    }

    #[test]
    fn continuous_cw_crop_drops_voice_preamble_and_repairs_split_tokens() {
        let raw = "B N A W5 I E T A D IT A AEE E ? I I ENIIEE C Q DE K UR 73 TNX R S T R T U = O M F B P S E N A M E QTH RIG ANT WX HR FER ES ? CUL";
        assert_eq!(
            crop_and_repair_continuous_cw_transcript(raw),
            "CQ DE K UR 73 TNX RST R TU BT OM FB PSE NAME QTH RIG ANT WX HR FER ES BK CUL"
        );
    }

    #[test]
    fn old_cq_does_not_override_a_longer_exchange() {
        let later = "W7XYZ DE K1ABC UR 579 579 TNX FER CALL NAME MIKE";
        let earlier = "W7XYZ DE K1ABC CQ CQ DE";
        assert_eq!(select_region_effective_text(later, earlier), later);
    }

    #[test]
    fn region_effective_text_prefers_much_richer_append_copy() {
        assert_eq!(
            select_region_effective_text("CQ K U R 73", "CQ DE K UR 73 TNX RST"),
            "CQ DE K UR 73 TNX RST"
        );
        assert_eq!(
            select_region_effective_text("CQ K U R 73 TNX ETE EEE T", "CQ DE K UR 73 TNX RST R"),
            "CQ DE K UR 73 TNX RST R"
        );
        assert_eq!(
            select_region_effective_text("IHU NVCHU", "IHU"),
            "IHU NVCHU"
        );
    }
}

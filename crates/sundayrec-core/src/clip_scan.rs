//! Where did the RECORDING clip? (v0.36 «Låst skjerm», clip marks on the waveform.)
//!
//! A clip mark is a moment where the source itself reached full scale — the damage a level
//! change after the fact cannot undo. The scan reads the decoded recording in planar blocks
//! ([`crate::pcm_stream::for_each_block`]) and notes every sample at or above [`CLIP_LEVEL`];
//! hits closer together than [`MERGE_SECS`] are one mark, so a long overload is one flag on the
//! waveform and not a hundred. Pure and streaming: nothing but the mark list is kept.

/// A sample at or above this magnitude (−0.009 dBFS) counts as clipped.
pub const CLIP_LEVEL: f32 = 0.999;
/// Hits closer than this to the previous hit join its mark, seconds.
pub const MERGE_SECS: f64 = 0.5;
/// The most marks one scan keeps: a recording that clips this often needs no more flags.
pub const MAX_MARKS: usize = 5_000;

/// One mark: a run of clipping, seconds from the start of the source. `end_sec == start_sec`
/// for a single hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipRun {
    pub start_sec: f64,
    pub end_sec: f64,
}

/// Streaming clip scanner: feed planar blocks in order, then [`finish`](Self::finish).
#[derive(Debug, Clone)]
pub struct ClipScanner {
    rate: f64,
    merge_frames: u64,
    frame: u64,
    /// The run being built: first and last hit, in frames.
    open: Option<(u64, u64)>,
    runs: Vec<ClipRun>,
}

impl ClipScanner {
    /// A scanner for a source at `sample_rate` Hz.
    pub fn new(sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate.max(1));
        Self {
            rate,
            merge_frames: (MERGE_SECS * rate).round() as u64,
            frame: 0,
            open: None,
            runs: Vec::new(),
        }
    }

    fn close(&mut self) {
        if let Some((start, end)) = self.open.take()
            && self.runs.len() < MAX_MARKS
        {
            self.runs.push(ClipRun {
                start_sec: start as f64 / self.rate,
                end_sec: end as f64 / self.rate,
            });
        }
    }

    /// The next block, one `Vec` per channel (all the same length).
    pub fn feed(&mut self, planar: &[Vec<f32>]) {
        let frames = planar.iter().map(Vec::len).min().unwrap_or(0);
        for i in 0..frames {
            if planar.iter().any(|ch| ch[i].abs() >= CLIP_LEVEL) {
                let at = self.frame + i as u64;
                match self.open {
                    Some((start, last)) if at - last <= self.merge_frames => {
                        self.open = Some((start, at));
                    }
                    _ => {
                        self.close();
                        self.open = Some((at, at));
                    }
                }
            }
        }
        self.frame += frames as u64;
    }

    /// The runs, seconds from the start of the source, ascending.
    pub fn finish(mut self) -> Vec<ClipRun> {
        self.close();
        self.runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts(runs: Vec<ClipRun>) -> Vec<f64> {
        runs.iter().map(|r| r.start_sec).collect()
    }

    fn block(rate: usize, secs: f64, hits: &[f64]) -> Vec<Vec<f32>> {
        let n = (secs * rate as f64) as usize;
        let mut l = vec![0.1f32; n];
        for h in hits {
            l[(h * rate as f64) as usize] = 1.0;
        }
        vec![l, vec![0.1; n]]
    }

    #[test]
    fn a_clean_signal_has_no_marks() {
        let mut s = ClipScanner::new(1000);
        s.feed(&block(1000, 5.0, &[]));
        assert!(s.finish().is_empty());
    }

    #[test]
    fn hits_become_marks_at_their_time() {
        let mut s = ClipScanner::new(1000);
        s.feed(&block(1000, 10.0, &[1.0, 5.25]));
        assert_eq!(starts(s.finish()), vec![1.0, 5.25]);
    }

    #[test]
    fn hits_within_half_a_second_merge_into_the_first() {
        let mut s = ClipScanner::new(1000);
        // 2.0, 2.4 and 2.8 chain (each within 0.5 s of the one before), 4.0 is apart.
        s.feed(&block(1000, 10.0, &[2.0, 2.4, 2.8, 4.0]));
        let runs = s.finish();
        assert_eq!(starts(runs.clone()), vec![2.0, 4.0]);
        // The chained hits are ONE run that ends at its last hit.
        assert_eq!(runs[0].end_sec, 2.8);
        assert_eq!(runs[1].end_sec, 4.0);
    }

    #[test]
    fn a_run_that_crosses_block_edges_is_one_mark() {
        let mut s = ClipScanner::new(1000);
        s.feed(&block(1000, 1.0, &[0.999]));
        s.feed(&block(1000, 1.0, &[0.1]));
        // Block two starts at 1.0 s: the hit at 1.1 s is 0.2 s after the one at 0.999.
        assert_eq!(starts(s.finish()), vec![0.999]);
    }

    #[test]
    fn the_right_channel_counts_and_negative_peaks_too() {
        let mut s = ClipScanner::new(1000);
        let mut b = block(1000, 2.0, &[]);
        b[1][500] = -1.0;
        s.feed(&b);
        assert_eq!(starts(s.finish()), vec![0.5]);
    }

    #[test]
    fn just_below_the_line_is_not_a_clip() {
        let mut s = ClipScanner::new(1000);
        let mut b = block(1000, 1.0, &[]);
        b[0][10] = 0.998;
        s.feed(&b);
        assert!(s.finish().is_empty());
    }

    #[test]
    fn the_list_is_capped() {
        let mut s = ClipScanner::new(10);
        let n = (MAX_MARKS + 50) * 10;
        let mut l = vec![0.0f32; n * 2];
        for k in 0..(MAX_MARKS + 50) {
            l[k * 20] = 1.0; // every 2 s
        }
        s.feed(&[l]);
        assert_eq!(s.finish().len(), MAX_MARKS);
    }
}

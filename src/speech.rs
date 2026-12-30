//! FS-28: bounded lossless utterance accumulator and single-flight preview scheduler.
pub const FRAME: usize = 320;
pub const PREVIEW_STEP: usize = 6400;
pub const MAX_SAMPLES: usize = 160_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Listening,
    Ending,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    pub ticket: u64,
    pub samples: usize,
    pub final_text: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultEvent {
    Stale,
    Unchanged,
    Preview,
    Final,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechError {
    State,
    Input,
    Capacity,
    Exhausted,
}
#[derive(Debug)]
pub struct SpeechStream {
    audio: Vec<f32>,
    preview: String,
    phase: Phase,
    epoch: u64,
    next: u64,
    // Hold the actual worker slot until completion, even after cancellation.
    busy: Option<(u64, Job)>,
    last_preview: usize,
}
impl Default for SpeechStream {
    fn default() -> Self {
        Self::new()
    }
}
impl SpeechStream {
    pub fn new() -> Self {
        Self {
            audio: Vec::with_capacity(MAX_SAMPLES),
            preview: String::with_capacity(4096),
            phase: Phase::Idle,
            epoch: 0,
            next: 0,
            busy: None,
            last_preview: 0,
        }
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn begin(&mut self) -> Result<(), SpeechError> {
        if self.phase != Phase::Idle {
            return Err(SpeechError::State);
        }
        self.epoch = self.epoch.checked_add(1).ok_or(SpeechError::Exhausted)?;
        self.audio.clear();
        self.preview.clear();
        self.last_preview = 0;
        self.phase = Phase::Listening;
        Ok(())
    }
    pub fn cancel(&mut self) {
        self.phase = Phase::Idle;
        self.audio.clear();
        self.preview.clear();
    }
    pub fn push(&mut self, pcm: &[f32]) -> Result<(), SpeechError> {
        if self.phase != Phase::Listening {
            return Err(SpeechError::State);
        }
        if pcm.is_empty()
            || pcm.len() > FRAME
            || pcm
                .iter()
                .any(|v| !v.is_finite() || !(-1.0..=1.0).contains(v))
        {
            self.cancel();
            return Err(SpeechError::Input);
        }
        if pcm.len() > MAX_SAMPLES - self.audio.len() {
            self.cancel();
            return Err(SpeechError::Capacity);
        }
        self.audio.extend_from_slice(pcm);
        Ok(())
    }
    pub fn end(&mut self) -> Result<(), SpeechError> {
        if self.phase != Phase::Listening {
            return Err(SpeechError::State);
        }
        if self.audio.is_empty() {
            self.cancel();
            return Err(SpeechError::Input);
        }
        self.phase = Phase::Ending;
        Ok(())
    }
    /// Copy into caller-owned worker scratch only when a job actually becomes eligible.
    pub fn take(&mut self, out: &mut [f32]) -> Result<Option<Job>, SpeechError> {
        if self.busy.is_some() || self.phase == Phase::Idle {
            return Ok(None);
        }
        let final_text = self.phase == Phase::Ending;
        if !final_text && self.audio.len() - self.last_preview < PREVIEW_STEP {
            return Ok(None);
        }
        if out.len() < self.audio.len() {
            return Err(SpeechError::Capacity);
        }
        let ticket = self.next.checked_add(1).ok_or(SpeechError::Exhausted)?;
        let job = Job {
            ticket,
            samples: self.audio.len(),
            final_text,
        };
        out[..job.samples].copy_from_slice(&self.audio);
        self.next = ticket;
        self.busy = Some((self.epoch, job));
        self.last_preview = job.samples;
        Ok(Some(job))
    }
    /// A mismatched ticket cannot release another worker slot. Valid final emits once.
    pub fn complete(&mut self, ticket: u64, text: Option<&str>) -> ResultEvent {
        let Some((epoch, job)) = self.busy else {
            return ResultEvent::Stale;
        };
        if ticket != job.ticket {
            return ResultEvent::Stale;
        }
        self.busy = None;
        if epoch != self.epoch || self.phase == Phase::Idle {
            return ResultEvent::Stale;
        }
        let valid = text.filter(|s| {
            !s.trim().is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control)
        });
        if job.final_text {
            self.cancel();
            return if valid.is_some() {
                ResultEvent::Final
            } else {
                ResultEvent::Failed
            };
        }
        // A preview arriving after endpoint is superseded by the final job.
        if self.phase == Phase::Ending {
            return ResultEvent::Stale;
        }
        match valid {
            None => ResultEvent::Failed,
            Some(s) if self.preview == s => ResultEvent::Unchanged,
            Some(s) => {
                self.preview.clear();
                self.preview.push_str(s);
                ResultEvent::Preview
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn frames(s: &mut SpeechStream, n: usize, v: f32) {
        for _ in 0..n {
            s.push(&[v; FRAME]).unwrap();
        }
    }
    #[test]
    fn coalesces_and_final_has_all_pcm() {
        let mut s = SpeechStream::new();
        let mut out = vec![0.; MAX_SAMPLES];
        s.begin().unwrap();
        frames(&mut s, 20, 0.1);
        let a = s.take(&mut out).unwrap().unwrap();
        assert_eq!(a.samples, 6400);
        frames(&mut s, 40, 0.2);
        assert!(s.take(&mut out).unwrap().is_none());
        assert_eq!(s.complete(a.ticket, Some("화면")), ResultEvent::Preview);
        let b = s.take(&mut out).unwrap().unwrap();
        assert_eq!(b.samples, 19200);
        assert!(out[..6400].iter().all(|v| *v == 0.1));
        assert!(out[6400..19200].iter().all(|v| *v == 0.2));
        s.end().unwrap();
        assert_eq!(s.complete(b.ticket, Some("화면 상태")), ResultEvent::Stale);
        let f = s.take(&mut out).unwrap().unwrap();
        assert!(f.final_text);
        assert_eq!(f.samples, 19200);
        assert_eq!(
            s.complete(f.ticket, Some("화면 상태 조회")),
            ResultEvent::Final
        );
        assert_eq!(s.complete(f.ticket, Some("duplicate")), ResultEvent::Stale);
        assert!(s.take(&mut out).unwrap().is_none());
    }
    #[test]
    fn cancel_does_not_release_worker() {
        let mut s = SpeechStream::new();
        let mut out = vec![0.; MAX_SAMPLES];
        s.begin().unwrap();
        frames(&mut s, 20, 0.1);
        let a = s.take(&mut out).unwrap().unwrap();
        s.cancel();
        s.begin().unwrap();
        frames(&mut s, 20, 0.2);
        assert_eq!(s.complete(a.ticket + 1, Some("fake")), ResultEvent::Stale);
        assert!(s.take(&mut out).unwrap().is_none());
        assert_eq!(s.complete(a.ticket, Some("stale")), ResultEvent::Stale);
        let b = s.take(&mut out).unwrap().unwrap();
        assert_ne!(a.ticket, b.ticket);
        assert!(out[..b.samples].iter().all(|v| *v == 0.2));
    }
    #[test]
    fn error_and_limits() {
        let mut s = SpeechStream::new();
        let mut out = vec![0.; MAX_SAMPLES];
        s.begin().unwrap();
        frames(&mut s, 20, 0.1);
        assert_eq!(s.take(&mut [0.; 1]), Err(SpeechError::Capacity));
        let a = s.take(&mut out).unwrap().unwrap();
        assert_eq!(s.complete(a.ticket, Some("same")), ResultEvent::Preview);
        frames(&mut s, 20, 0.1);
        let b = s.take(&mut out).unwrap().unwrap();
        assert_eq!(s.complete(b.ticket, Some("same")), ResultEvent::Unchanged);
        s.end().unwrap();
        let f = s.take(&mut out).unwrap().unwrap();
        assert_eq!(s.complete(f.ticket, None), ResultEvent::Failed);
        s.begin().unwrap();
        assert_eq!(s.push(&[f32::NAN]), Err(SpeechError::Input));
        assert_eq!(s.phase(), Phase::Idle);
        s.begin().unwrap();
        frames(&mut s, MAX_SAMPLES / FRAME, 0.1);
        assert_eq!(s.push(&[0.1]), Err(SpeechError::Capacity));
        assert_eq!(s.phase(), Phase::Idle);
    }
}

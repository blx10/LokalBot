use std::num::NonZero;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::Mutex;

use crate::decode::TrackReader;
use crate::output::{
    default_output_key, format_sink_error, open_default_sink, should_reopen_on_error,
};
use crate::stretch::{SampleSource, Wsola};
use crate::wav::SAMPLE_RATE;

pub const MIN_SPEED: f32 = 0.75;
pub const MAX_SPEED: f32 = 2.0;
const BLOCK: usize = SAMPLE_RATE as usize / 50;

struct Track {
    reader: TrackReader,
    gain: f32,
    frames: u64,
    cursor: u64,
}

struct Mix {
    tracks: Vec<Track>,
    cache: Vec<f32>,
    cache_start: i64,
    block: Vec<f32>,
}

impl Mix {
    fn frames(&self) -> u64 {
        self.tracks.iter().map(|t| t.frames).max().unwrap_or(0)
    }

    fn fill_cache(&mut self, start: i64, len: usize) {
        let end = start + len as i64;
        let cache_end = self.cache_start + self.cache.len() as i64;
        if start < self.cache_start || start > cache_end {
            self.cache.clear();
            self.cache_start = start;
        } else if start > self.cache_start + 4 * SAMPLE_RATE as i64 {
            let drop = (start - self.cache_start - SAMPLE_RATE as i64) as usize;
            self.cache.drain(..drop.min(self.cache.len()));
            self.cache_start += drop as i64;
        }
        let have_until = self.cache_start + self.cache.len() as i64;
        if end <= have_until {
            return;
        }
        let from = have_until;
        let need = (end - from) as usize;
        let read_len = need.max(BLOCK * 8);
        let mut mixed = vec![0.0f32; read_len];
        let lead = if from < 0 {
            ((-from) as usize).min(read_len)
        } else {
            0
        };
        let track_from = (from + lead as i64) as u64;
        for track in &mut self.tracks {
            if lead == read_len || track_from >= track.frames {
                continue;
            }
            if track.cursor != track_from {
                if track.reader.seek_frame(track_from).is_err() {
                    continue;
                }
                track.cursor = track_from;
            }
            self.block.clear();
            let available = (track.frames - track_from).min((read_len - lead) as u64) as usize;
            if let Ok(read) = track.reader.read_mono(available, &mut self.block) {
                track.cursor += read as u64;
                for (out, sample) in mixed[lead..].iter_mut().zip(&self.block) {
                    *out += sample * track.gain;
                }
            }
        }
        self.cache
            .extend(mixed.into_iter().map(|s| s.clamp(-1.0, 1.0)));
    }
}

impl SampleSource for Mix {
    fn read(&mut self, start: i64, out: &mut [f32]) {
        self.fill_cache(start, out.len());
        let offset = (start - self.cache_start) as usize;
        out.copy_from_slice(&self.cache[offset..offset + out.len()]);
    }
}

struct State {
    mix: Mix,
    playing: bool,
    speed: f32,
    position: u64,
    stretch: Option<Wsola>,
    end_at: Option<u64>,
    window_start: u64,
    window_end: u64,
}

impl State {
    fn current_frame(&self) -> u64 {
        match &self.stretch {
            Some(wsola) => wsola.position().max(0.0) as u64,
            None => self.position,
        }
    }

    fn set_frame(&mut self, frame: u64) {
        self.position = frame;
        self.stretch = (self.speed != 1.0).then(|| Wsola::new(frame as i64));
    }

    fn render(&mut self, out: &mut Vec<f32>) {
        out.clear();
        if !self.playing {
            return;
        }
        let upper = self.window_end.min(self.mix.frames());
        let lower = self.window_start.min(upper);
        let end = self.end_at.unwrap_or(upper).min(upper);
        if self.current_frame() >= end {
            self.playing = false;
            self.end_at = None;
            self.set_frame(end.clamp(lower, upper));
            return;
        }
        match self.stretch.as_mut() {
            Some(wsola) => {
                while out.len() < BLOCK && (wsola.position().max(0.0) as u64) < end {
                    wsola.render(&mut self.mix, self.speed as f64, out);
                }
            }
            None => {
                let len = BLOCK.min((end - self.position) as usize);
                out.resize(len, 0.0);
                self.mix.read(self.position as i64, out);
                self.position += len as u64;
            }
        }
    }
}

struct Output {
    _stop: crossbeam_channel::Sender<()>,
    device_key: Arc<Mutex<Option<String>>>,
    alive: Arc<AtomicBool>,
}

struct AliveGuard(Arc<AtomicBool>);

impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn should_reuse_output(alive: bool, opened_key: Option<&str>, current_key: Option<&str>) -> bool {
    alive && opened_key.is_some() && opened_key == current_key
}

struct PlayerSource {
    state: Arc<Mutex<State>>,
    block: Vec<f32>,
    index: usize,
}

impl Iterator for PlayerSource {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.block.len() {
            let mut state = self.state.lock();
            state.render(&mut self.block);
            self.index = 0;
            if self.block.is_empty() {
                return Some(0.0);
            }
        }
        let sample = self.block[self.index];
        self.index += 1;
        Some(sample)
    }
}

impl rodio::Source for PlayerSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        NonZero::new(1).expect("one channel")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        NonZero::new(SAMPLE_RATE).expect("non-zero rate")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

pub struct Player {
    state: Arc<Mutex<State>>,
    output: Mutex<Option<Output>>,
    duration: f64,
}

impl Player {
    pub fn open(mic: Option<&Path>, system: Option<&Path>) -> Result<Player> {
        let both = mic.is_some() && system.is_some();
        let mut tracks = Vec::new();
        for (path, gain) in [
            (system, if both { 0.80 } else { 1.0 }),
            (mic, 1.0),
        ] {
            let Some(path) = path else { continue };
            let reader = TrackReader::open(path)
                .with_context(|| format!("could not open {}", path.display()))?;
            if reader.sample_rate() != SAMPLE_RATE {
                bail!("{} is not a 16 kHz track", path.display());
            }
            let frames = reader.frames();
            tracks.push(Track {
                reader,
                gain,
                frames,
                cursor: 0,
            });
        }
        if tracks.is_empty() {
            bail!("This meeting has no audio.");
        }
        let mix = Mix {
            tracks,
            cache: Vec::new(),
            cache_start: 0,
            block: Vec::new(),
        };
        let duration = mix.frames() as f64 / SAMPLE_RATE as f64;
        let window_end = mix.frames();
        let state = State {
            mix,
            playing: false,
            speed: 1.0,
            position: 0,
            stretch: None,
            end_at: None,
            window_start: 0,
            window_end,
        };
        Ok(Player {
            state: Arc::new(Mutex::new(state)),
            output: Mutex::new(None),
            duration,
        })
    }

    fn ensure_output(&self) -> Result<()> {
        let mut output = self.output.lock();
        let current_key = default_output_key();
        if let Some(existing) = output.as_ref() {
            let opened_key = existing.device_key.lock().clone();
            if should_reuse_output(
                existing.alive.load(Ordering::Acquire),
                opened_key.as_deref(),
                current_key.as_deref(),
            ) {
                return Ok(());
            }
            *output = None;
        }
        let (stop_tx, stop_rx) = crossbeam_channel::bounded::<()>(0);
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<(), String>>(1);
        let (reconnect_tx, reconnect_rx) = crossbeam_channel::bounded::<()>(1);
        let alive = Arc::new(AtomicBool::new(true));
        let device_key = Arc::new(Mutex::new(None));
        let alive_thread = Arc::clone(&alive);
        let device_key_thread = Arc::clone(&device_key);
        let state = Arc::clone(&self.state);
        std::thread::Builder::new()
            .name("lokalbot-playback".into())
            .spawn(move || {
                let _guard = AliveGuard(alive_thread);
                let open_for_state = || {
                    let tx = reconnect_tx.clone();
                    let (mut sink, key) = open_default_sink(move |err| {
                        if should_reopen_on_error(&err) {
                            let _ = tx.try_send(());
                        }
                    })?;
                    sink.log_on_drop(false);
                    sink.mixer().add(PlayerSource {
                        state: Arc::clone(&state),
                        block: Vec::new(),
                        index: 0,
                    });
                    Ok::<_, rodio::DeviceSinkError>((sink, key))
                };
                let (sink, initial_key) = match open_for_state() {
                    Ok(opened) => opened,
                    Err(error) => {
                        let _ = ready_tx.send(Err(format_sink_error(&error)));
                        return;
                    }
                };
                *device_key_thread.lock() = initial_key;
                let _ = ready_tx.send(Ok(()));

                let reopen = |current_sink: &mut Option<rodio::MixerDeviceSink>| -> bool {
                    *current_sink = None;
                    for attempt in 0..10 {
                        if attempt > 0 {
                            match stop_rx.recv_timeout(Duration::from_millis(150)) {
                                Ok(()) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                                    return false;
                                }
                                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                            }
                        }
                        if let Ok((new_sink, new_key)) = open_for_state() {
                            *current_sink = Some(new_sink);
                            *device_key_thread.lock() = new_key;
                            return true;
                        }
                    }
                    false
                };

                let mut active_sink = Some(sink);
                loop {
                    crossbeam_channel::select! {
                        recv(stop_rx) -> _ => break,
                        recv(reconnect_rx) -> _ => {
                            while reconnect_rx.try_recv().is_ok() {}
                            if !reopen(&mut active_sink) {
                                state.lock().playing = false;
                                break;
                            }
                        }
                        recv(crossbeam_channel::after(Duration::from_secs(1))) -> _ => {
                            if !state.lock().playing {
                                break;
                            }
                            let now_key = default_output_key();
                            let opened_key = device_key_thread.lock().clone();
                            if now_key.is_some() && now_key != opened_key {
                                if !reopen(&mut active_sink) {
                                    state.lock().playing = false;
                                    break;
                                }
                            }
                        }
                    }
                }
            })
            .context("could not start playback")?;
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => {
                *output = Some(Output {
                    _stop: stop_tx,
                    device_key,
                    alive,
                });
                Ok(())
            }
            Ok(Err(error)) => Err(anyhow!("Could not open the speakers: {error}")),
            Err(_) => Err(anyhow!(
                "Could not open the speakers: the audio system did not respond"
            )),
        }
    }

    pub fn play(&self) -> Result<()> {
        self.ensure_output()?;
        self.play_in_state();
        Ok(())
    }

    fn play_in_state(&self) {
        let mut state = self.state.lock();
        state.end_at = None;
        let upper = state.window_end.min(state.mix.frames());
        let lower = state.window_start.min(upper);
        let cur = state.current_frame();
        if cur < lower || cur >= upper {
            state.set_frame(lower);
        }
        state.playing = true;
    }

    pub fn play_range(&self, start: f64, end: f64) -> Result<()> {
        if !(start.is_finite() && end.is_finite() && end > start) {
            bail!("invalid passage");
        }
        self.ensure_output()?;
        self.play_range_in_state(start, end)
    }

    fn play_range_in_state(&self, start: f64, end: f64) -> Result<()> {
        if !(start.is_finite() && end.is_finite() && end > start) {
            bail!("invalid passage");
        }
        let mut state = self.state.lock();
        let upper = state.window_end.min(state.mix.frames());
        let lower = state.window_start.min(upper);
        let start = ((start.max(0.0) * SAMPLE_RATE as f64).round() as u64).clamp(lower, upper);
        let end = ((end.max(0.0) * SAMPLE_RATE as f64).round() as u64).clamp(lower, upper);
        if end <= start {
            bail!("invalid passage");
        }
        state.set_frame(start);
        state.end_at = Some(end);
        state.playing = true;
        Ok(())
    }

    pub fn pause(&self) {
        {
            let mut state = self.state.lock();
            state.playing = false;
            state.end_at = None;
        }
        *self.output.lock() = None;
    }

    pub fn toggle(&self) -> Result<()> {
        if self.is_playing() {
            self.pause();
            Ok(())
        } else {
            self.play()
        }
    }

    pub fn seek(&self, seconds: f64) {
        let mut state = self.state.lock();
        let upper = state.window_end.min(state.mix.frames());
        let lower = state.window_start.min(upper);
        let frame = if seconds.is_finite() {
            ((seconds.max(0.0) * SAMPLE_RATE as f64).round() as u64).clamp(lower, upper)
        } else {
            lower
        };
        state.set_frame(frame);
    }

    pub fn set_playback_range(&self, range: Option<(f64, f64)>) {
        let mut state = self.state.lock();
        let frames = state.mix.frames();
        let raw = frames as f64 / SAMPLE_RATE as f64;
        if let Some((start, end)) = range
            && start.is_finite()
            && end.is_finite()
            && start >= 0.0
            && end > start
            && frames > 0
            && start < raw
        {
            let start_frame = ((start * SAMPLE_RATE as f64).round() as u64).min(frames);
            let min_end = (((start + 0.05) * SAMPLE_RATE as f64).round() as u64).min(frames);
            let end_frame = ((end * SAMPLE_RATE as f64).round() as u64)
                .max(min_end)
                .min(frames);
            state.window_start = start_frame;
            state.window_end = end_frame.max(start_frame);
        } else {
            state.window_start = 0;
            state.window_end = frames;
        }
        let cur = state.current_frame();
        if cur < state.window_start || cur > state.window_end {
            if state.playing && cur >= state.window_end {
                state.playing = false;
                state.end_at = None;
            }
            let clamped = cur.clamp(state.window_start, state.window_end);
            state.set_frame(clamped);
        }
    }

    pub fn window_start(&self) -> f64 {
        self.state.lock().window_start as f64 / SAMPLE_RATE as f64
    }

    pub fn window_end(&self) -> f64 {
        self.state.lock().window_end as f64 / SAMPLE_RATE as f64
    }

    pub fn raw_duration(&self) -> f64 {
        self.duration
    }

    pub fn set_speed(&self, speed: f32) {
        let speed = if speed.is_finite() {
            speed.clamp(MIN_SPEED, MAX_SPEED)
        } else {
            1.0
        };
        let mut state = self.state.lock();
        if (state.speed - speed).abs() < f32::EPSILON {
            return;
        }
        let frame = state.current_frame();
        state.speed = speed;
        state.set_frame(frame);
    }

    pub fn speed(&self) -> f32 {
        self.state.lock().speed
    }

    pub fn position(&self) -> f64 {
        self.state.lock().current_frame() as f64 / SAMPLE_RATE as f64
    }

    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn is_playing(&self) -> bool {
        self.state.lock().playing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::write_wav_16k;

    fn player_with(mic: &[f32], system: &[f32]) -> (tempfile::TempDir, Player) {
        let dir = tempfile::tempdir().unwrap();
        let mic_path = dir.path().join("mic.wav");
        let system_path = dir.path().join("system.wav");
        write_wav_16k(&mic_path, mic).unwrap();
        write_wav_16k(&system_path, system).unwrap();
        let player = Player::open(Some(&mic_path), Some(&system_path)).unwrap();
        (dir, player)
    }

    fn drain(player: &Player, max_blocks: usize) -> Vec<f32> {
        let mut out = Vec::new();
        let mut block = Vec::new();
        for _ in 0..max_blocks {
            player.state.lock().render(&mut block);
            if block.is_empty() {
                break;
            }
            out.extend_from_slice(&block);
        }
        out
    }

    #[test]
    fn mixes_both_tracks_with_meeting_gains() {
        let (_dir, player) = player_with(&vec![0.5; 16_000], &vec![0.5; 32_000]);
        assert!((player.duration() - 2.0).abs() < 1e-9);
        player.state.lock().playing = true;
        let out = drain(&player, 1_000);
        assert_eq!(out.len(), 32_000);
        assert!(
            (out[100] - 0.5 * (1.0 + 0.80)).abs() < 1e-3,
            "{}",
            out[100]
        );
        assert!((out[20_000] - 0.5 * 0.80).abs() < 1e-3);
        assert!(!player.is_playing());
        assert!((player.position() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn mixes_both_tracks_clamps_and_prioritizes_mic() {
        let (_dir, player) = player_with(&vec![0.8; 16_000], &vec![0.8; 16_000]);
        player.state.lock().playing = true;
        let out = drain(&player, 1_000);
        assert_eq!(out.len(), 16_000);
        assert!((out[100] - 1.0).abs() < 1e-3, "{}", out[100]);

        let (_dir2, mic_only_loud) = player_with(&vec![0.6; 16_000], &vec![0.0; 16_000]);
        let (_dir3, sys_only_loud) = player_with(&vec![0.0; 16_000], &vec![0.6; 16_000]);
        mic_only_loud.state.lock().playing = true;
        sys_only_loud.state.lock().playing = true;
        let mic_out = drain(&mic_only_loud, 1_000);
        let sys_out = drain(&sys_only_loud, 1_000);
        assert!(mic_out[100] > sys_out[100]);
    }

    #[test]
    fn seek_range_and_speed() {
        let (_dir, player) = player_with(&vec![0.25; 16_000 * 4], &vec![0.0; 16_000 * 4]);
        player.seek(1.0);
        assert!((player.position() - 1.0).abs() < 1e-9);
        {
            let mut state = player.state.lock();
            state.end_at = Some(16_000 * 2);
            state.playing = true;
        }
        assert_eq!(drain(&player, 1_000).len(), 16_000);
        player.seek(0.0);
        player.set_speed(2.0);
        player.state.lock().playing = true;
        let fast = drain(&player, 1_000);
        assert!((fast.len() as i64 - 32_000).abs() < 1_000, "{}", fast.len());
        player.set_speed(5.0);
        assert_eq!(player.speed(), MAX_SPEED);
    }

    #[test]
    fn set_playback_range_clamps_seek_position_and_restores_full_range() {
        let (_dir, player) = player_with(&vec![0.25; 16_000 * 2], &vec![0.0; 16_000 * 2]);
        assert!((player.raw_duration() - 2.0).abs() < 1e-9);
        assert!((player.duration() - 2.0).abs() < 1e-9);
        assert!((player.window_start() - 0.0).abs() < 1e-9);
        assert!((player.window_end() - 2.0).abs() < 1e-9);

        player.set_playback_range(Some((0.5, 1.5)));
        assert!((player.window_start() - 0.5).abs() < 1e-9);
        assert!((player.window_end() - 1.5).abs() < 1e-9);
        assert!((player.position() - 0.5).abs() < 1e-9);

        player.seek(0.1);
        assert!((player.position() - 0.5).abs() < 1e-9);
        player.seek(1.9);
        assert!((player.position() - 1.5).abs() < 1e-9);
        player.seek(f64::NAN);
        assert!((player.position() - 0.5).abs() < 1e-9);

        player.set_playback_range(None);
        assert!((player.window_start() - 0.0).abs() < 1e-9);
        assert!((player.window_end() - 2.0).abs() < 1e-9);
        player.seek(0.1);
        assert!((player.position() - 0.1).abs() < 1e-9);
    }

    #[test]
    fn playback_stops_at_window_end_and_play_restarts_from_window_start() {
        let (_dir, player) = player_with(&vec![0.25; 16_000 * 2], &vec![0.0; 16_000 * 2]);
        player.set_playback_range(Some((0.5, 1.2)));
        player.play_in_state();
        let out = drain(&player, 1_000);
        assert_eq!(out.len(), 11_200);
        assert!(!player.is_playing());
        assert!((player.position() - 1.2).abs() < 1e-9);

        player.play_in_state();
        assert!((player.position() - 0.5).abs() < 1e-9);
        let out2 = drain(&player, 1_000);
        assert_eq!(out2.len(), 11_200);
    }

    #[test]
    fn set_playback_range_minimum_window_and_invalid_ranges() {
        let (_dir, player) = player_with(&vec![0.25; 16_000 * 2], &vec![0.0; 16_000 * 2]);
        player.set_playback_range(Some((0.5, 0.51)));
        assert!((player.window_start() - 0.5).abs() < 1e-9);
        assert!((player.window_end() - 0.55).abs() < 1e-9);

        for invalid in [
            (-1.0, 1.0),
            (1.5, 1.0),
            (5.0, 6.0),
            (f64::NAN, 1.0),
            (0.5, f64::INFINITY),
        ] {
            player.set_playback_range(Some(invalid));
            assert!((player.window_start() - 0.0).abs() < 1e-9, "{invalid:?}");
            assert!((player.window_end() - 2.0).abs() < 1e-9, "{invalid:?}");
        }
    }

    #[test]
    fn play_range_respects_untrimmed_and_bounded_windows() {
        let (_dir, player) = player_with(&vec![0.25; 16_000 * 2], &vec![0.0; 16_000 * 2]);
        player.play_range_in_state(0.2, 0.8).unwrap();
        let untrimmed = drain(&player, 1_000);
        assert_eq!(untrimmed.len(), 9_600);
        assert!((player.position() - 0.8).abs() < 1e-9);

        player.set_playback_range(Some((0.5, 1.0)));
        player.play_range_in_state(0.7, 1.5).unwrap();
        let bounded = drain(&player, 1_000);
        assert_eq!(bounded.len(), 4_800);
        assert!((player.position() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn speed_playback_stops_at_window_end() {
        let (_dir, player) = player_with(&vec![0.25; 16_000 * 3], &vec![0.0; 16_000 * 3]);
        player.set_playback_range(Some((0.5, 1.5)));
        player.set_speed(1.5);
        player.play_in_state();
        let fast = drain(&player, 1_000);
        assert!(!player.is_playing());
        assert!((player.position() - 1.5).abs() < 1e-9);
        assert!(fast.len() > 8_000 && fast.len() < 14_000, "{}", fast.len());
    }

    #[test]
    fn player_render_drain_clamps_to_playback_window() {
        let (_dir, player) = player_with(&vec![0.4; 16_000 * 3], &vec![0.0; 16_000 * 3]);
        player.set_playback_range(Some((1.0, 1.75)));
        player.play_in_state();
        let rendered = drain(&player, 1_000);
        assert_eq!(rendered.len(), 12_000);
        assert!(!player.is_playing());
        assert!((player.position() - 1.75).abs() < 1e-9);
    }

    #[test]
    fn should_reuse_output_requires_alive_and_matching_device_key() {
        assert!(should_reuse_output(
            true,
            Some("id-1|Headset"),
            Some("id-1|Headset")
        ));
        assert!(!should_reuse_output(
            true,
            Some("id-0|Speakers"),
            Some("id-1|Headset")
        ));
        assert!(!should_reuse_output(
            false,
            Some("id-1|Headset"),
            Some("id-1|Headset")
        ));
        assert!(!should_reuse_output(true, None, Some("id-1|Headset")));
        assert!(!should_reuse_output(true, Some("id-1|Headset"), None));
    }

    #[test]
    fn pause_releases_cached_output_handle() {
        let (_dir, player) = player_with(&vec![0.25; 16_000], &vec![0.0; 16_000]);
        let (stop_tx, _stop_rx) = crossbeam_channel::bounded::<()>(0);
        *player.output.lock() = Some(Output {
            _stop: stop_tx,
            device_key: Arc::new(Mutex::new(Some("id-0|Speakers".to_string()))),
            alive: Arc::new(AtomicBool::new(true)),
        });
        player.state.lock().playing = true;

        player.pause();

        assert!(!player.is_playing());
        assert!(player.output.lock().is_none());
    }
}

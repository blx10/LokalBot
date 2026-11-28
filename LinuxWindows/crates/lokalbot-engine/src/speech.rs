use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use lokalbot_ai::remote_transcription::Client;
use lokalbot_core::remote_transcription::{RemoteTranscription, request_key};
use lokalbot_core::{LibraryPaths, Settings};
use parking_lot::Mutex;

use lokalbot_speech::models::{
    WHISPER_TURBO_MODEL, WHISPER_TURBO_TR_KHAN_MODEL, ZIPFORMER_OAYK_MODEL, accepts_vocabulary,
    is_remote,
};
use lokalbot_speech::{
    ComputeDevice, ModelSlotConfig, MultiSttProgress, MultiSttResult, MultiSttRunner, SpeechServer,
    TranscribeOptions, Transcriber,
};

use crate::Shared;

const IDLE_UNLOAD: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionDevice {
    IGpu,
    Cpu,
}

impl ExecutionDevice {
    pub fn from_config_str(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("cpu") {
            Self::Cpu
        } else {
            Self::IGpu
        }
    }

    pub fn to_speech(self) -> ComputeDevice {
        match self {
            Self::IGpu => ComputeDevice::Igpu,
            Self::Cpu => ComputeDevice::Cpu,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SttModelSlot {
    pub id: String,
    pub device: ExecutionDevice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiSttConfig {
    pub enabled: bool,
    pub primary: SttModelSlot,
    pub tr_backup: SttModelSlot,
    pub fast_helper: SttModelSlot,
    pub language: Option<String>,
    pub cpu_threads: usize,
    pub auto_fallback_to_cpu: bool,
    pub diarize: bool,
    pub microphone_is_user: bool,
    pub models_dir: Option<PathBuf>,
    pub whisper_server_bin: Option<PathBuf>,
}

#[allow(clippy::derivable_impls)]
impl Default for MultiSttConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            ..Self::bundled_default()
        }
    }
}

impl MultiSttConfig {
    pub fn bundled_default() -> Self {
        Self {
            enabled: true,
            primary: SttModelSlot {
                id: WHISPER_TURBO_MODEL.to_string(),
                device: ExecutionDevice::IGpu,
            },
            tr_backup: SttModelSlot {
                id: WHISPER_TURBO_TR_KHAN_MODEL.to_string(),
                device: ExecutionDevice::IGpu,
            },
            fast_helper: SttModelSlot {
                id: ZIPFORMER_OAYK_MODEL.to_string(),
                device: ExecutionDevice::Cpu,
            },
            language: Some("tr".to_string()),
            cpu_threads: 6,
            auto_fallback_to_cpu: true,
            diarize: true,
            microphone_is_user: true,
            models_dir: None,
            whisper_server_bin: None,
        }
    }

    pub fn from_settings(settings: &Settings) -> Self {
        let legacy_mode = settings
            .other
            .get("transcription")
            .and_then(|tx| tx.get("mode"))
            .and_then(|v| v.as_str())
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("asymmetric_multi_stt"));
        let legacy_multi = settings
            .other
            .get("multiStt")
            .and_then(|m| m.get("enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let enabled = settings.transcription_mode
            == lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt
            || legacy_mode
            || legacy_multi;
        let slot = |cfg: &lokalbot_core::config_profile::SttModelSlot, fallback: &str| {
            let trimmed = cfg.id.trim();
            SttModelSlot {
                id: if trimmed.is_empty() {
                    fallback.to_string()
                } else {
                    trimmed.to_string()
                },
                device: ExecutionDevice::from_config_str(&cfg.device),
            }
        };
        let language = Some(settings.transcription_language.trim().to_string())
            .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("auto"))
            .or_else(|| enabled.then(|| "tr".to_string()));
        Self {
            enabled,
            primary: slot(&settings.transcription_models.primary, WHISPER_TURBO_MODEL),
            tr_backup: slot(
                &settings.transcription_models.tr_backup,
                WHISPER_TURBO_TR_KHAN_MODEL,
            ),
            fast_helper: slot(
                &settings.transcription_models.fast_helper,
                ZIPFORMER_OAYK_MODEL,
            ),
            language,
            cpu_threads: settings.transcription_cpu_threads.max(1),
            auto_fallback_to_cpu: settings.transcription_auto_fallback_to_cpu,
            diarize: settings.multi_speaker_diarization,
            microphone_is_user: settings.microphone_is_user,
            models_dir: None,
            whisper_server_bin: None,
        }
    }

    pub fn to_speech_config(&self) -> lokalbot_speech::MultiSttConfig {
        lokalbot_speech::MultiSttConfig {
            primary: ModelSlotConfig {
                id: self.primary.id.clone(),
                device: self.primary.device.to_speech(),
            },
            tr_backup: ModelSlotConfig {
                id: self.tr_backup.id.clone(),
                device: self.tr_backup.device.to_speech(),
            },
            fast_helper: ModelSlotConfig {
                id: self.fast_helper.id.clone(),
                device: self.fast_helper.device.to_speech(),
            },
            cpu_threads: self.cpu_threads,
            auto_fallback_to_cpu: self.auto_fallback_to_cpu,
            models_dir: self.models_dir.clone(),
            whisper_server_bin: self.whisper_server_bin.clone(),
        }
    }
}

#[derive(Default)]
pub struct SpeechCache {
    loaded: Mutex<Option<Loaded>>,
    urgent: AtomicUsize,
    dictation_terms: Mutex<Option<(String, Vec<String>)>>,
    voice_loaded: AtomicBool,
    background_transcriber: Mutex<Option<Arc<Transcriber>>>,
}

struct Loaded {
    model_id: String,
    transcriber: Arc<Transcriber>,
    last_used: Instant,
}

struct Urgent<'a>(&'a AtomicUsize);

impl<'a> Urgent<'a> {
    fn begin(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Urgent<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn server_client(settings: &Settings) -> Result<Client> {
    let key = request_key(
        &settings.remote_transcription_base_url,
        &settings.openai_base_url,
        &crate::secrets::remote_transcription_api_key().unwrap_or_default(),
        || crate::secrets::resolve_openai_api_key(settings).unwrap_or_default(),
    );
    Ok(Client::new(
        &RemoteTranscription::from_settings(settings),
        key,
    )?)
}

struct ServerClient(Client);

impl SpeechServer for ServerClient {
    fn transcribe(
        &self,
        samples: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<String> {
        let wav = lokalbot_audio::wav_bytes(samples, lokalbot_audio::SAMPLE_RATE);
        Ok(self.0.transcribe(&wav, language, prompt, cancel)?)
    }

    fn provides_word_timings(&self) -> bool {
        self.0.provides_word_timings()
    }

    fn transcribe_timed(
        &self,
        samples: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<lokalbot_core::remote_transcription::WindowTranscription> {
        let wav = lokalbot_audio::wav_bytes(samples, lokalbot_audio::SAMPLE_RATE);
        Ok(self.0.transcribe_timed(&wav, language, prompt, cancel)?)
    }
}

impl SpeechCache {
    pub(crate) fn with<T>(
        &self,
        shared: &Shared,
        model_id: &str,
        f: impl FnOnce(&Transcriber) -> Result<T>,
    ) -> Result<T> {
        let transcriber = self.transcriber(shared, model_id)?;
        let _urgent = Urgent::begin(&self.urgent);
        let result = f(&transcriber);
        self.used(&transcriber);
        result
    }

    pub(crate) fn with_in_background<T>(
        &self,
        shared: &Shared,
        model_id: &str,
        f: impl FnOnce(&Transcriber) -> Result<T>,
    ) -> Result<T> {
        let transcriber = self.transcriber(shared, model_id)?;
        let result = f(&transcriber);
        self.used(&transcriber);
        result
    }

    pub(crate) fn with_in_background_cancellable<T>(
        &self,
        shared: &Shared,
        model_id: &str,
        cancel: &Arc<AtomicBool>,
        f: impl FnOnce(&Transcriber) -> Result<T>,
    ) -> Result<T> {
        if cancel.load(Ordering::Relaxed) {
            return Err(lokalbot_speech::SpeechError::Cancelled.into());
        }
        let transcriber = self.transcriber(shared, model_id)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(lokalbot_speech::SpeechError::Cancelled.into());
        }
        struct ActiveGuard<'a>(&'a Mutex<Option<Arc<Transcriber>>>);
        impl Drop for ActiveGuard<'_> {
            fn drop(&mut self) {
                *self.0.lock() = None;
            }
        }
        *self.background_transcriber.lock() = Some(transcriber.clone());
        let _guard = ActiveGuard(&self.background_transcriber);
        let result = f(&transcriber);
        self.used(&transcriber);
        result
    }

    pub fn cancel_background(&self) {
        if let Some(transcriber) = self.background_transcriber.lock().clone() {
            transcriber.cancel();
        }
    }

    pub fn unload(&self) {
        let mut loaded = self.loaded.lock();
        while loaded
            .as_ref()
            .is_some_and(|l| Arc::strong_count(&l.transcriber) > 1)
        {
            drop(loaded);
            std::thread::sleep(Duration::from_millis(50));
            loaded = self.loaded.lock();
        }
        *loaded = None;
    }

    pub fn run_multi_stt(
        &self,
        paths: &LibraryPaths,
        config: &MultiSttConfig,
        mic: Option<&Path>,
        system: Option<&Path>,
        options: &TranscribeOptions,
        progress: &mut dyn FnMut(MultiSttProgress),
    ) -> Result<MultiSttResult> {
        self.stand_aside();
        self.unload();
        let runner = MultiSttRunner::new(paths.clone(), config.to_speech_config());
        runner.transcribe_meeting_multi(mic, system, options, progress)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_multi_stt_with_shared_cancellable(
        &self,
        shared: &Shared,
        config: &MultiSttConfig,
        mic: Option<&Path>,
        system: Option<&Path>,
        options: &TranscribeOptions,
        cancel: &Arc<AtomicBool>,
        progress: &mut dyn FnMut(MultiSttProgress),
    ) -> Result<MultiSttResult> {
        self.stand_aside_cancellable(cancel)?;
        self.unload();
        let runner = MultiSttRunner::new(shared.library.paths().clone(), config.to_speech_config())
            .with_cancel(cancel.clone());
        let mut wrapped = |event: MultiSttProgress| {
            if matches!(event, MultiSttProgress::Transcribing { .. }) {
                let _ = self.stand_aside_cancellable(cancel);
            }
            progress(event);
        };
        runner.transcribe_meeting_multi(mic, system, options, &mut wrapped)
    }

    pub fn stand_aside(&self) {
        while self.urgent.load(Ordering::SeqCst) > 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stand_aside_cancellable(&self, cancel: &AtomicBool) -> Result<()> {
        while self.urgent.load(Ordering::SeqCst) > 0 {
            if cancel.load(Ordering::Relaxed) {
                return Err(lokalbot_speech::SpeechError::Cancelled.into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(lokalbot_speech::SpeechError::Cancelled.into());
        }
        Ok(())
    }

    fn transcriber(&self, shared: &Shared, model_id: &str) -> Result<Arc<Transcriber>> {
        let settings = shared.settings();
        let server = is_remote(model_id)
            .then(|| server_client(&settings))
            .transpose()?;
        let identity = match &server {
            Some(client) => format!("{model_id}|{}", client.identity()),
            None => model_id.to_string(),
        };
        let mut loaded = self.loaded.lock();
        while loaded
            .as_ref()
            .is_some_and(|l| l.model_id != identity && Arc::strong_count(&l.transcriber) > 1)
        {
            drop(loaded);
            std::thread::sleep(Duration::from_millis(50));
            loaded = self.loaded.lock();
        }
        if loaded.as_ref().is_none_or(|l| l.model_id != identity) {
            *loaded = None;
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().clamp(2, 8))
                .unwrap_or(4);
            let paths = shared.library.paths();
            let transcriber = match server {
                Some(client) => Transcriber::with_server(
                    paths,
                    threads,
                    RemoteTranscription::from_settings(&settings).transcript_engine(),
                    Arc::new(ServerClient(client)),
                ),
                None => Transcriber::load(paths, model_id, threads)?,
            };
            *loaded = Some(Loaded {
                model_id: identity,
                transcriber: Arc::new(transcriber),
                last_used: Instant::now(),
            });
        }
        let entry = loaded.as_mut().expect("loaded above");
        entry.last_used = Instant::now();
        Ok(entry.transcriber.clone())
    }

    fn used(&self, transcriber: &Arc<Transcriber>) {
        if let Some(entry) = self.loaded.lock().as_mut()
            && Arc::ptr_eq(&entry.transcriber, transcriber)
        {
            entry.last_used = Instant::now();
        }
    }

    pub fn is_loaded(&self, model_id: &str) -> bool {
        self.loaded
            .try_lock()
            .is_some_and(|loaded| loaded.as_ref().is_some_and(|l| l.model_id == model_id))
    }

    pub fn set_voice_loaded(&self, loaded: bool) {
        self.voice_loaded.store(loaded, Ordering::Relaxed);
    }

    pub fn loaded_models(&self) -> Vec<(&'static str, String)> {
        let mut models = Vec::new();
        if let Some(loaded) = self.loaded.try_lock()
            && let Some(loaded) = loaded.as_ref()
            && !is_remote(loaded.model_id.split('|').next().unwrap_or_default())
        {
            models.push((
                "Speech recognition",
                loaded.transcriber.display_name().to_string(),
            ));
        }
        if self.voice_loaded.load(Ordering::Relaxed) {
            models.push(("Speech synthesis", "Kokoro 82M".to_string()));
        }
        models
    }

    pub(crate) fn dictation_prompt(&self, shared: &Shared, settings: &Settings) -> String {
        if !settings.auto_transcription_vocabulary
            || !accepts_vocabulary(&settings.transcription_model)
        {
            return settings.transcription_prompt.clone();
        }
        let meetings = shared.library.list_all_meetings().unwrap_or_default();
        let key = format!(
            "{}|{}|{:?}",
            chrono::Local::now().date_naive(),
            meetings.len(),
            meetings.iter().map(|m| m.started_at).max()
        );
        let mut cached = self.dictation_terms.lock();
        let terms = match cached.as_ref() {
            Some((cached_key, terms)) if *cached_key == key => terms.clone(),
            _ => {
                let terms =
                    lokalbot_core::vocabulary::terms(&lokalbot_core::vocabulary::recent_sources(
                        &meetings,
                        shared.library.paths(),
                        chrono::Utc::now(),
                    ));
                *cached = Some((key, terms.clone()));
                terms
            }
        };
        lokalbot_core::vocabulary::prompt(&settings.transcription_prompt, &terms)
    }

    pub fn release_if_idle(&self) {
        if let Some(mut loaded) = self.loaded.try_lock()
            && loaded.as_ref().is_some_and(|l| {
                Arc::strong_count(&l.transcriber) == 1 && l.last_used.elapsed() > IDLE_UNLOAD
            })
        {
            *loaded = None;
        }
    }
}

pub fn start_idle_release(cache: Arc<SpeechCache>, shared: Arc<Shared>) {
    std::thread::spawn(move || {
        while !shared.is_shutting_down() {
            std::thread::sleep(Duration::from_secs(30));
            cache.release_if_idle();
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    const MODEL: &str = lokalbot_speech::models::DEFAULT_TRANSCRIPTION_MODEL;

    struct NoWords;

    impl SpeechServer for NoWords {
        fn transcribe(
            &self,
            _samples: &[f32],
            _language: Option<&str>,
            _prompt: Option<&str>,
            _cancel: &AtomicBool,
        ) -> Result<String> {
            Ok(String::new())
        }
    }

    fn loaded() -> (tempfile::TempDir, Arc<Shared>) {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Settings::default(), |_| {});
        let transcriber =
            Transcriber::with_server(shared.library.paths(), 1, "test".into(), Arc::new(NoWords));
        *shared.speech.loaded.lock() = Some(Loaded {
            model_id: MODEL.into(),
            transcriber: Arc::new(transcriber),
            last_used: Instant::now(),
        });
        (dir, shared)
    }

    #[test]
    fn a_dictation_is_answered_while_a_meeting_pass_has_the_model() {
        let (_dir, shared) = loaded();
        let (started, pass_started) = channel();
        let (finish, finished) = channel::<()>();
        let pass = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared.speech.with_in_background(&shared, MODEL, |_| {
                    started.send(()).unwrap();
                    let _ = finished.recv();
                    Ok(())
                })
            })
        };
        pass_started.recv().unwrap();

        let (answered, answer) = channel();
        {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let text = shared.speech.with(&shared, MODEL, |_| Ok(7));
                let _ = answered.send(text.ok());
            });
        }
        let got = answer.recv_timeout(Duration::from_secs(5));
        finish.send(()).unwrap();
        pass.join().unwrap().unwrap();
        assert_eq!(got, Ok(Some(7)), "the dictation waited for the pass to end");
    }

    #[test]
    fn a_meeting_pass_stands_aside_until_the_dictation_has_its_text() {
        let (_dir, shared) = loaded();
        let (entered, dictating) = channel();
        let (release, released) = channel::<()>();
        let dictation = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared.speech.with(&shared, MODEL, |_| {
                    entered.send(()).unwrap();
                    let _ = released.recv();
                    Ok(())
                })
            })
        };
        dictating.recv().unwrap();

        let resumed = Arc::new(AtomicBool::new(false));
        let pass = {
            let (shared, resumed) = (shared.clone(), resumed.clone());
            std::thread::spawn(move || {
                shared.speech.stand_aside();
                resumed.store(true, Ordering::SeqCst);
            })
        };
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            !resumed.load(Ordering::SeqCst),
            "the pass went on while the dictation was being transcribed"
        );
        release.send(()).unwrap();
        dictation.join().unwrap().unwrap();
        pass.join().unwrap();
        assert!(resumed.load(Ordering::SeqCst));
        shared.speech.stand_aside();
    }

    #[test]
    fn a_call_for_another_model_waits_for_the_pass_and_does_not_stop_it() {
        let (_dir, shared) = loaded();
        let (started, pass_started) = channel();
        let (go_on, told) = channel::<()>();
        let pass = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared.speech.with_in_background(&shared, MODEL, |_| {
                    started.send(()).unwrap();
                    let _ = told.recv();
                    shared.speech.stand_aside();
                    Ok(())
                })
            })
        };
        pass_started.recv().unwrap();

        let (answered, answer) = channel();
        {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let other = shared.speech.with(&shared, "parakeet-v3", |_| Ok(()));
                let _ = answered.send(other.is_err());
            });
        }
        assert!(
            answer.recv_timeout(Duration::from_millis(300)).is_err(),
            "the first model was dropped while the pass still used it"
        );
        go_on.send(()).unwrap();
        pass.join().unwrap().unwrap();
        assert_eq!(answer.recv_timeout(Duration::from_secs(5)), Ok(true));
    }

    #[test]
    fn speech_cache_unloads_previous_model_before_multi_stt() {
        let (dir, shared) = loaded();
        assert!(shared.speech.is_loaded(MODEL));
        let wav = dir.path().join("short.wav");
        lokalbot_audio::write_wav_16k(&wav, &vec![0.0f32; 1600]).unwrap();
        let res = shared
            .speech
            .run_multi_stt(
                shared.library.paths(),
                &MultiSttConfig::bundled_default(),
                None,
                Some(&wav),
                &TranscribeOptions::default(),
                &mut |_| {},
            )
            .unwrap();
        assert!(res.segments.is_empty());
        assert!(!shared.speech.is_loaded(MODEL));
    }

    #[test]
    fn multi_stt_config_from_settings_reads_typed_fields_and_legacy_fallback() {
        let settings = Settings {
            transcription_mode:
                lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt,
            transcription_language: "tr".into(),
            transcription_cpu_threads: 4,
            transcription_auto_fallback_to_cpu: false,
            ..Default::default()
        };
        let cfg = MultiSttConfig::from_settings(&settings);
        assert!(cfg.enabled);
        assert_eq!(cfg.language.as_deref(), Some("tr"));
        assert_eq!(cfg.cpu_threads, 4);
        assert!(!cfg.auto_fallback_to_cpu);
        assert_eq!(cfg.primary.device, ExecutionDevice::IGpu);
        assert_eq!(cfg.fast_helper.device, ExecutionDevice::Cpu);

        let mut legacy = Settings::default();
        legacy.other.insert(
            "transcription".into(),
            serde_json::json!({ "mode": "asymmetric_multi_stt" }),
        );
        let legacy_cfg = MultiSttConfig::from_settings(&legacy);
        assert!(legacy_cfg.enabled);
        assert_eq!(legacy_cfg.language.as_deref(), Some("tr"));

        let auto_multi = Settings {
            transcription_mode:
                lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt,
            transcription_language: "auto".into(),
            ..Default::default()
        };
        assert_eq!(
            MultiSttConfig::from_settings(&auto_multi).language.as_deref(),
            Some("tr")
        );

        let empty_multi = Settings {
            transcription_mode:
                lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt,
            transcription_language: "".into(),
            ..Default::default()
        };
        assert_eq!(
            MultiSttConfig::from_settings(&empty_multi).language.as_deref(),
            Some("tr")
        );

        let explicit_en = Settings {
            transcription_mode:
                lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt,
            transcription_language: "en".into(),
            ..Default::default()
        };
        assert_eq!(
            MultiSttConfig::from_settings(&explicit_en).language.as_deref(),
            Some("en")
        );

        let single_auto = Settings {
            transcription_mode: lokalbot_core::config_profile::TranscriptionMode::Single,
            transcription_language: "auto".into(),
            ..Default::default()
        };
        assert_eq!(MultiSttConfig::from_settings(&single_auto).language, None);
    }
}

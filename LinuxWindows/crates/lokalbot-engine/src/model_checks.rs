use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use anyhow::{Result, anyhow};
use lokalbot_ai::think::ModelCapabilities;
use lokalbot_core::Settings;
use lokalbot_core::access::remote_block_reason;
use lokalbot_core::remote_transcription::RemoteTranscription;
use lokalbot_core::settings::{ReasoningLevel, SummarizerBackend};
use parking_lot::Mutex;
use sha2::{Digest as _, Sha256};

use crate::models::{Models, RUNTIME_ID};
use crate::{ConnectionCheck, EngineEvent, ModelCheckResult, ModelCheckStatus, ModelRole, Shared};

const SPOKEN_SAMPLE: &[u8] = include_bytes!("../assets/model-check-speech.wav");
const WAV_HEADER_BYTES: usize = 44;

fn spoken_samples() -> Vec<f32> {
    let (pairs, _) = SPOKEN_SAMPLE[WAV_HEADER_BYTES..].as_chunks::<2>();
    pairs
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32_768.0)
        .collect()
}

pub(crate) fn identity(role: ModelRole, settings: &Settings, api_key: &str) -> Vec<String> {
    let entry_identity = |id: &str| match lokalbot_ai::catalog::entry(id) {
        Some(entry) => format!("{id}\n{}\n{}\n{}", entry.file, entry.url(), entry.sha256),
        None => id.to_string(),
    };
    match role {
        ModelRole::Transcribe => {
            let mut parts = vec![
                settings.transcription_model.clone(),
                settings.transcription_language.clone(),
                settings.transcription_prompt.clone(),
            ];
            if lokalbot_speech::models::is_remote(&settings.transcription_model) {
                let server = RemoteTranscription::from_settings(settings);
                parts.push(settings.remote_transcription_base_url.clone());
                parts.push(settings.remote_transcription_model.clone());
                parts.push(server.is_ready().to_string());
            }
            parts
        }
        ModelRole::Think => {
            let backend = format!("{:?}", settings.summarizer_backend);
            match settings.summarizer_backend {
                SummarizerBackend::BuiltIn => {
                    vec![backend, entry_identity(&settings.built_in_model_id)]
                }
                SummarizerBackend::Ollama => vec![
                    backend,
                    settings.ollama_base_url.clone(),
                    settings.ollama_model.clone(),
                    remote_block_reason(
                        &settings.ollama_base_url,
                        &settings.approved_remote_inference_origins,
                    )
                    .unwrap_or_default(),
                ],
                SummarizerBackend::OpenAICompatible => vec![
                    backend,
                    settings.openai_base_url.clone(),
                    settings.openai_model.clone(),
                    format!("{:?}", settings.open_router_data_policy),
                    remote_block_reason(
                        &settings.openai_base_url,
                        &settings.approved_remote_inference_origins,
                    )
                    .unwrap_or_default(),
                    hex::encode(Sha256::digest(api_key.as_bytes())),
                ],
                SummarizerBackend::ChatGptPlan
                | SummarizerBackend::ClaudePlan
                | SummarizerBackend::AntigravityPlan
                | SummarizerBackend::GeminiPlan => {
                    let plan = settings.think_plan();
                    vec![
                        backend,
                        plan.map(|plan| plan.model(settings).to_string())
                            .unwrap_or_default(),
                        plan.is_some_and(|plan| plan.is_approved(settings))
                            .to_string(),
                    ]
                }
            }
        }
        ModelRole::Autocomplete => vec![entry_identity(&settings.cotyping_built_in_model_id)],
    }
}

fn post_correction_identity(settings: &Settings) -> Vec<String> {
    let pc = crate::post_correction::post_correction_config(settings);
    let (online_url, online_model) = crate::post_correction::online_service_endpoint(settings);
    let (base_url, judge) = match pc {
        Some(cfg) => (cfg.base_url, cfg.primary_judge_model),
        None => {
            let judge = if settings.post_correction_use_online_service {
                online_model
            } else if !settings.post_correction_primary_judge_model.trim().is_empty() {
                settings.post_correction_primary_judge_model.trim().to_string()
            } else {
                settings.built_in_model_id.trim().to_string()
            };
            let base = if settings.post_correction_use_online_service {
                online_url
            } else {
                settings.post_correction_base_url.clone()
            };
            (base, judge)
        }
    };
    let resolved_key = crate::secrets::resolve_post_correction_api_key(settings).unwrap_or_default();
    vec![
        base_url.clone(),
        judge,
        format!("{:?}", settings.open_router_data_policy),
        remote_block_reason(&base_url, &settings.approved_remote_inference_origins)
            .unwrap_or_default(),
        hex::encode(Sha256::digest(resolved_key.as_bytes())),
    ]
}

fn connection_identity(settings: &Settings, backend: SummarizerBackend) -> Vec<String> {
    let mut config = settings.clone();
    config.summarizer_backend = backend;
    identity(
        ModelRole::Think,
        &config,
        &crate::secrets::resolve_openai_api_key(&config).unwrap_or_default(),
    )
}

fn has_words(text: &str) -> bool {
    text.chars().any(char::is_alphabetic)
}

#[derive(Clone)]
pub struct ModelChecks {
    inner: Arc<Inner>,
}

struct Inner {
    shared: Arc<Shared>,
    models: Models,
    status: Mutex<ModelCheckStatus>,
    generation: AtomicU64,
    connection_generation: AtomicU64,
    post_correction_connection_generation: AtomicU64,
}

impl ModelChecks {
    pub fn new(shared: Arc<Shared>, models: Models) -> Self {
        Self {
            inner: Arc::new(Inner {
                shared,
                models,
                status: Mutex::new(ModelCheckStatus::default()),
                generation: AtomicU64::new(0),
                connection_generation: AtomicU64::new(0),
                post_correction_connection_generation: AtomicU64::new(0),
            }),
        }
    }

    pub fn run(&self, roles: Vec<ModelRole>) {
        {
            let mut status = self.inner.status.lock();
            if status.running {
                return;
            }
            status.running = true;
        }
        let token = self.inner.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            for role in roles {
                if inner.generation.load(Ordering::Relaxed) != token {
                    return;
                }
                if !inner.is_ready(role) {
                    continue;
                }
                inner.check_one(role, token);
            }
            if inner.generation.load(Ordering::Relaxed) == token {
                inner.update(|status| {
                    status.testing = None;
                    status.running = false;
                });
            }
        });
    }

    pub fn cancel(&self) {
        self.inner.generation.fetch_add(1, Ordering::Relaxed);
        self.inner.update(|status| {
            status.testing = None;
            status.running = false;
        });
    }

    pub fn settings_changed(&self) {
        let settings = self.inner.shared.settings();
        let key = openai_key_for(&settings);
        let changed = {
            let mut status = self.inner.status.lock();
            let before = status.results.len();
            status
                .results
                .retain(|result| result.identity == identity(result.role, &settings, &key));
            status.results.len() != before
        };
        if changed {
            self.inner.update(|_| {});
        }
    }

    pub fn check_connection(&self, backend: SummarizerBackend) {
        let inner = self.inner.clone();
        let token = inner.connection_generation.fetch_add(1, Ordering::Relaxed) + 1;
        inner
            .shared
            .emit(EngineEvent::ConnectionCheck(ConnectionCheck {
                running: true,
                backend: Some(backend),
                ..Default::default()
            }));
        std::thread::spawn(move || {
            let mut config = inner.shared.settings();
            let before = connection_identity(&config, backend);
            config.summarizer_backend = backend;
            let result = inner.ask_think(&config);
            if inner.connection_generation.load(Ordering::Relaxed) != token {
                return;
            }
            let latest = inner.shared.settings();
            let same = before == connection_identity(&latest, backend);
            let (reply, error) = match result {
                _ if !same => (None, None),
                Ok(reply) => (Some(reply), None),
                Err(error) => (None, Some(format!("{error:#}"))),
            };
            inner
                .shared
                .emit(EngineEvent::ConnectionCheck(ConnectionCheck {
                    running: false,
                    backend: Some(backend),
                    reply,
                    error,
                }));
        });
    }

    pub fn check_post_correction_connection(&self) {
        let inner = self.inner.clone();
        let token = inner
            .post_correction_connection_generation
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        inner
            .shared
            .emit(EngineEvent::PostCorrectionConnectionCheck(ConnectionCheck {
                running: true,
                backend: None,
                ..Default::default()
            }));
        std::thread::spawn(move || {
            let settings = inner.shared.settings();
            let before = post_correction_identity(&settings);
            let result = inner.ask_post_correction(&settings);
            if inner
                .post_correction_connection_generation
                .load(Ordering::Relaxed)
                != token
            {
                return;
            }
            let latest = inner.shared.settings();
            let same = before == post_correction_identity(&latest);
            let (reply, error) = match result {
                _ if !same => (None, None),
                Ok(reply) => (Some(reply), None),
                Err(error) => (None, Some(format!("{error:#}"))),
            };
            inner
                .shared
                .emit(EngineEvent::PostCorrectionConnectionCheck(ConnectionCheck {
                    running: false,
                    backend: None,
                    reply,
                    error,
                }));
        });
    }
}

fn openai_key_for(settings: &Settings) -> String {
    if settings.summarizer_backend == SummarizerBackend::OpenAICompatible {
        crate::secrets::resolve_openai_api_key(settings).unwrap_or_default()
    } else {
        String::new()
    }
}

impl Inner {
    fn update(&self, change: impl FnOnce(&mut ModelCheckStatus)) {
        let snapshot = {
            let mut status = self.status.lock();
            change(&mut status);
            status.clone()
        };
        self.shared.emit(EngineEvent::ModelChecks(snapshot));
    }

    fn is_ready(&self, role: ModelRole) -> bool {
        let settings = self.shared.settings();
        match role {
            ModelRole::Transcribe => {
                self.models
                    .missing(&self.models.dictation_requirements())
                    .is_empty()
                    && !self.models.transcription_server_blocked()
            }
            ModelRole::Think => self
                .models
                .missing(&self.models.think_requirements())
                .is_empty(),
            ModelRole::Autocomplete => self
                .models
                .missing(&[
                    settings.cotyping_built_in_model_id.clone(),
                    RUNTIME_ID.to_string(),
                ])
                .is_empty(),
        }
    }

    fn check_one(&self, role: ModelRole, token: u64) {
        let config = self.shared.settings();
        let key = openai_key_for(&config);
        let id = identity(role, &config, &key);
        self.update(|status| {
            status.testing = Some(role);
            status.results.retain(|result| result.role != role);
        });
        let started = Instant::now();
        let failure = self.check(role, &config).err().map(|e| format!("{e:#}"));
        if self.generation.load(Ordering::Relaxed) != token {
            return;
        }
        let latest = self.shared.settings();
        if !self.is_ready(role) || id != identity(role, &latest, &openai_key_for(&latest)) {
            return;
        }
        let result = ModelCheckResult {
            role,
            checked_at: chrono::Local::now(),
            elapsed_seconds: started.elapsed().as_secs_f64(),
            failure,
            identity: id,
        };
        self.update(|status| status.results.push(result));
    }

    fn check(&self, role: ModelRole, config: &Settings) -> Result<()> {
        match role {
            ModelRole::Transcribe => self.check_transcription(config),
            ModelRole::Think => self.ask_think(config).map(|_| ()),
            ModelRole::Autocomplete => self.check_autocomplete(config),
        }
    }

    fn check_transcription(&self, config: &Settings) -> Result<()> {
        let language = Some(config.transcription_language.as_str())
            .filter(|language| *language != "auto" && !language.is_empty());
        let samples = spoken_samples();
        let segments =
            self.shared
                .speech
                .with(&self.shared, &config.transcription_model, |transcriber| {
                    transcriber.transcribe_samples(
                        &samples,
                        language,
                        Some(&config.transcription_prompt),
                    )
                })?;
        if segments.iter().any(|segment| has_words(&segment.text)) {
            Ok(())
        } else {
            Err(anyhow!(
                "The model returned no words for the spoken sample. Check the selected language and try again."
            ))
        }
    }

    fn ask_post_correction(&self, settings: &Settings) -> Result<String> {
        let (online_url, online_model) = crate::post_correction::online_service_endpoint(settings);
        let (base_url, judge) = match crate::post_correction::post_correction_config(settings) {
            Some(cfg) => (cfg.base_url, cfg.primary_judge_model),
            None => {
                let judge = if settings.post_correction_use_online_service {
                    online_model
                } else if !settings.post_correction_primary_judge_model.trim().is_empty() {
                    settings.post_correction_primary_judge_model.trim().to_string()
                } else {
                    settings.built_in_model_id.trim().to_string()
                };
                let base = if settings.post_correction_use_online_service {
                    online_url
                } else {
                    settings.post_correction_base_url.trim().to_string()
                };
                (base, judge)
            }
        };
        if !settings.post_correction_use_online_service
            && lokalbot_ai::post_correction::is_local_catalog_model(&judge)
        {
            let local_settings = Settings {
                summarizer_backend: SummarizerBackend::BuiltIn,
                built_in_model_id: judge,
                think_reasoning_level: settings.think_reasoning_level,
                ..Settings::default()
            };
            return self.ask_think(&local_settings);
        }
        let base_url = base_url.trim();
        if base_url.is_empty() {
            return Err(anyhow!("Online service server URL is empty."));
        }
        if judge.trim().is_empty() {
            return Err(anyhow!("Online service model ID is empty."));
        }
        let api_key = crate::secrets::resolve_post_correction_api_key(settings);
        let client = lokalbot_ai::ThinkClient::openai_compatible(
            base_url,
            &judge,
            api_key,
            &settings.approved_remote_inference_origins,
        )?
        .with_openrouter_data_policy(settings.open_router_data_policy)
        .with_priority(
            lokalbot_ai::remote_gate::Priority::Interactive,
            "post-correction connection check",
        );
        let reply = client.complete(&lokalbot_ai::ChatRequest::new(
            lokalbot_ai::prompts::CONNECTIVITY_TEST_SYSTEM,
            lokalbot_ai::prompts::CONNECTIVITY_TEST_PROMPT,
        ))?;
        if reply.trim().is_empty() {
            return Err(anyhow!(
                "The model returned an empty response. Try another check."
            ));
        }
        Ok(format_capabilities(&client.capabilities()))
    }

    fn ask_think(&self, config: &Settings) -> Result<String> {
        let think = self.shared.think(config)?.with_priority(
            lokalbot_ai::remote_gate::Priority::Interactive,
            "model setup check",
        );
        let reply = think.complete(&lokalbot_ai::ChatRequest::new(
            lokalbot_ai::prompts::CONNECTIVITY_TEST_SYSTEM,
            lokalbot_ai::prompts::CONNECTIVITY_TEST_PROMPT,
        ))?;
        if reply.trim().is_empty() {
            return Err(anyhow!(
                "The model returned an empty response. Try another check."
            ));
        }
        Ok(format_capabilities(&think.capabilities()))
    }

    fn check_autocomplete(&self, config: &Settings) -> Result<()> {
        let client = lokalbot_ai::CompletionClient::from_settings(&self.shared.runtime, config)?;
        let request = lokalbot_ai::CompletionRequest::cotyping(
            "The local model setup is",
            config.cotyping_max_words,
            false,
        );
        client.complete(&request).map(|_| ())
    }
}

fn format_token_count(tokens: u32) -> String {
    let digits = tokens.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn reasoning_level_label(level: ReasoningLevel) -> &'static str {
    match level {
        ReasoningLevel::Automatic => "automatic",
        ReasoningLevel::Off => "off",
        ReasoningLevel::Minimal => "minimal",
        ReasoningLevel::Low => "low",
        ReasoningLevel::Medium => "medium",
        ReasoningLevel::High => "high",
        ReasoningLevel::Xhigh => "xhigh",
        ReasoningLevel::Max => "max",
    }
}

pub(crate) fn format_capabilities(caps: &ModelCapabilities) -> String {
    let model = if caps.model_id.is_empty() || caps.model_name == caps.model_id {
        caps.model_name.clone()
    } else {
        format!("{} ({})", caps.model_name, caps.model_id)
    };
    let context = format!(
        "{} ctx ({})",
        format_token_count(caps.context_tokens),
        caps.context_source.label()
    );
    let streaming = if caps.streaming {
        "streaming"
    } else {
        "no streaming"
    };
    let structured = if caps.structured_output {
        "JSON schema"
    } else {
        "no JSON schema"
    };
    let reasoning = if caps.reasoning_levels.is_empty() {
        "no reasoning".to_string()
    } else {
        let levels: Vec<&str> = caps
            .reasoning_levels
            .iter()
            .copied()
            .map(reasoning_level_label)
            .collect();
        format!("reasoning: {}", levels.join("/"))
    };
    [
        model,
        context,
        streaming.to_string(),
        structured.to_string(),
        reasoning,
    ]
    .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spoken_sample_is_the_macs_ten_seconds() {
        assert_eq!(&SPOKEN_SAMPLE[..4], b"RIFF");
        assert_eq!(&SPOKEN_SAMPLE[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes(SPOKEN_SAMPLE[24..28].try_into().unwrap()),
            16_000
        );
        assert_eq!(
            u16::from_le_bytes(SPOKEN_SAMPLE[22..24].try_into().unwrap()),
            1
        );
        assert_eq!(
            u16::from_le_bytes(SPOKEN_SAMPLE[34..36].try_into().unwrap()),
            16
        );
        let samples = spoken_samples();
        assert_eq!(samples.len(), 160_000);
        assert!(samples.iter().any(|s| s.abs() > 0.05));
    }

    #[test]
    fn identities_ignore_unrelated_settings() {
        let settings = Settings::default();
        let mut changed = settings.clone();
        changed.day_digest_custom_prompt = "unrelated".into();
        changed.openai_model = "other".into();
        assert_eq!(
            identity(ModelRole::Transcribe, &settings, ""),
            identity(ModelRole::Transcribe, &changed, "")
        );
        assert_eq!(
            identity(ModelRole::Think, &settings, ""),
            identity(ModelRole::Think, &changed, "")
        );

        changed.transcription_language = "de".into();
        assert_ne!(
            identity(ModelRole::Transcribe, &settings, ""),
            identity(ModelRole::Transcribe, &changed, "")
        );
        assert_eq!(
            identity(ModelRole::Autocomplete, &settings, ""),
            identity(ModelRole::Autocomplete, &changed, "")
        );
    }

    #[test]
    fn a_servers_identity_covers_its_key_and_approval() {
        let mut settings = Settings {
            summarizer_backend: SummarizerBackend::OpenAICompatible,
            openai_base_url: "https://x.example/v1".into(),
            ..Default::default()
        };
        let unapproved = identity(ModelRole::Think, &settings, "a");
        assert_ne!(unapproved, identity(ModelRole::Think, &settings, "b"));
        settings
            .approved_remote_inference_origins
            .push("https://x.example".into());
        assert_ne!(unapproved, identity(ModelRole::Think, &settings, "a"));
    }

    #[test]
    fn a_transcription_servers_identity_covers_its_approval() {
        let mut settings = Settings {
            transcription_model: lokalbot_core::remote_transcription::MODEL_ID.into(),
            remote_transcription_base_url: "https://x.example/v1".into(),
            ..Default::default()
        };
        let unapproved = identity(ModelRole::Transcribe, &settings, "");
        settings
            .approved_remote_transcription_origins
            .push("https://x.example".into());
        assert_ne!(unapproved, identity(ModelRole::Transcribe, &settings, ""));
    }

    #[test]
    fn words_need_letters() {
        assert!(has_words("Hello"));
        assert!(has_words("会议"));
        assert!(!has_words(" 12, 3. "));
        assert!(!has_words(""));
    }

    #[test]
    fn format_capabilities_includes_model_id_context_source_and_features() {
        let caps = ModelCapabilities {
            model_name: "Qwen 3.5 4B".into(),
            model_id: "qwen3.5-4b".into(),
            context_tokens: 32_768,
            context_source: lokalbot_ai::think::ContextSource::Configured,
            streaming: true,
            structured_output: true,
            reasoning_levels: vec![
                ReasoningLevel::Off,
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High,
            ],
        };
        assert_eq!(
            format_capabilities(&caps),
            "Qwen 3.5 4B (qwen3.5-4b) · 32,768 ctx (configured) · streaming · JSON schema · reasoning: off/low/medium/high"
        );

        let same_id = ModelCapabilities {
            model_name: "gpt-4o".into(),
            model_id: "gpt-4o".into(),
            context_tokens: 16_384,
            context_source: lokalbot_ai::think::ContextSource::Fallback,
            streaming: false,
            structured_output: false,
            reasoning_levels: Vec::new(),
        };
        assert_eq!(
            format_capabilities(&same_id),
            "gpt-4o · 16,384 ctx (fallback) · no streaming · no JSON schema · no reasoning"
        );
    }

    #[test]
    fn capabilities_reports_discovered_configured_and_fallback_context() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.contains("GET /v1/models") {
                    r#"{"data":[{"id":"qwen3-8b","max_model_len":65536},{"id":"plain-model"}]}"#
                } else {
                    r#"{"error":{"message":"not found"}}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let runtime = lokalbot_ai::RuntimeManager::new(
            lokalbot_core::LibraryPaths::new(std::env::temp_dir()),
            &Settings::default(),
        );
        let base_url = format!("http://{addr}/v1");

        let discovered_settings = Settings {
            summarizer_backend: SummarizerBackend::OpenAICompatible,
            openai_base_url: base_url.clone(),
            openai_model: "qwen3-8b".into(),
            ..Default::default()
        };
        let discovered = lokalbot_ai::ThinkClient::new(&runtime, &discovered_settings)
            .unwrap()
            .capabilities();
        assert_eq!(discovered.model_id, "qwen3-8b");
        assert_eq!(discovered.context_tokens, 65_536);
        assert_eq!(
            discovered.context_source,
            lokalbot_ai::think::ContextSource::Discovered
        );
        assert!(discovered.streaming);
        assert!(discovered.structured_output);
        assert!(!discovered.reasoning_levels.is_empty());

        let configured_settings = Settings {
            summarizer_backend: SummarizerBackend::OpenAICompatible,
            openai_base_url: base_url.clone(),
            openai_model: "plain-model".into(),
            openai_context_tokens: Some(49_152),
            ..Default::default()
        };
        let configured = lokalbot_ai::ThinkClient::new(&runtime, &configured_settings)
            .unwrap()
            .capabilities();
        assert_eq!(configured.context_tokens, 49_152);
        assert_eq!(
            configured.context_source,
            lokalbot_ai::think::ContextSource::Configured
        );

        let fallback_settings = Settings {
            summarizer_backend: SummarizerBackend::OpenAICompatible,
            openai_base_url: base_url,
            openai_model: "plain-model".into(),
            openai_context_tokens: None,
            ..Default::default()
        };
        let fallback = lokalbot_ai::ThinkClient::new(&runtime, &fallback_settings)
            .unwrap()
            .capabilities();
        assert_eq!(fallback.context_tokens, 16_384);
        assert_eq!(
            fallback.context_source,
            lokalbot_ai::think::ContextSource::Fallback
        );
        assert_eq!(
            fallback.reasoning_levels,
            vec![
                ReasoningLevel::Off,
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High,
            ]
        );

        let _ = handle.join();
    }
}

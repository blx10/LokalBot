use crate::i18n::h_flex;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _, FontWeight,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, Subscription, Window, div, px,
};
use lokalbot_agent::session::reasoning_name;
use lokalbot_core::Settings;
use lokalbot_core::settings::{
    GenerationBudget, ReasoningLevel, SubscriptionPlan, SummarizerBackend,
};

use super::model_setup::{ModelPatch, ModelSetup};
use super::status::Role;
use super::{Section, SettingsPage};
use crate::state::{AppData, AppEvent};
use crate::theme::{LbThemeExt as _, ty};
use crate::ui::{self, Ico, settings_row};

type ModelChoice = (SharedString, bool, ModelPatch, String);

const DEFAULT_SPEECH_MODEL: &str = lokalbot_speech::models::DEFAULT_TRANSCRIPTION_MODEL;

pub const RUNTIME_ID: &str = "llama-runtime";

pub fn model_name(id: &str) -> String {
    if let Some(entry) = lokalbot_ai::catalog::entry(id) {
        return entry.display_name.to_string();
    }
    if id == RUNTIME_ID {
        return "llama.cpp runtime".into();
    }
    if id == lokalbot_ai::ocr::OCR_MODEL_ID {
        return lokalbot_ai::ocr::OCR_DISPLAY_NAME.into();
    }
    if id == lokalbot_ai::ocr::OCR_LANGUAGES_ID {
        return lokalbot_ai::ocr::OCR_LANGUAGES_DISPLAY_NAME.into();
    }
    if lokalbot_speech::models::is_remote(id) {
        return lokalbot_i18n::tr("Transcription server").into();
    }
    lokalbot_speech::models::find(id)
        .map(|m| m.display_name.to_string())
        .unwrap_or_else(|| id.to_string())
}

pub fn speech_needs(settings: &Settings) -> Vec<String> {
    let mut ids = Vec::new();
    if !lokalbot_speech::models::is_remote(&settings.transcription_model) {
        ids.push(settings.transcription_model.clone());
    }
    ids.extend(lokalbot_speech::models::supporting_ids(
        settings.multi_speaker_diarization,
    ));
    ids
}

pub fn model_bytes(id: &str, settings: &Settings) -> u64 {
    if let Some(entry) = lokalbot_ai::catalog::entry(id) {
        return entry.size_bytes;
    }
    if id == RUNTIME_ID {
        return lokalbot_ai::runtime::download_bytes(&settings.llama_backend);
    }
    if id == lokalbot_ai::ocr::OCR_MODEL_ID {
        return lokalbot_ai::ocr::total_size();
    }
    if id == lokalbot_ai::ocr::OCR_LANGUAGES_ID {
        return lokalbot_ai::ocr::languages_size();
    }
    lokalbot_speech::models::find(id)
        .map(|m| m.archive.size)
        .unwrap_or(0)
}

pub fn models_in_use(settings: &Settings) -> Vec<String> {
    let mut ids = speech_needs(settings);
    if settings.transcription_mode
        == lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt
    {
        for slot_id in [
            &settings.transcription_models.primary.id,
            &settings.transcription_models.tr_backup.id,
            &settings.transcription_models.fast_helper.id,
        ] {
            if !slot_id.trim().is_empty() && !ids.contains(slot_id) {
                ids.push(slot_id.clone());
            }
        }
    }
    let built_in = settings.summarizer_backend == SummarizerBackend::BuiltIn
        && !settings.disable_local_llama_server;
    if built_in {
        ids.push(settings.built_in_model_id.clone());
    }
    let mut post_correction_local = false;
    if settings.post_correction_enabled {
        let judge = settings.post_correction_primary_judge_model.trim();
        if lokalbot_ai::post_correction::is_local_catalog_model(judge) {
            post_correction_local = true;
            if !ids.iter().any(|id| id == judge) {
                ids.push(judge.to_string());
            }
        }
        for critic in &settings.post_correction_support_critic_models {
            let trimmed = critic.trim();
            if lokalbot_ai::post_correction::is_local_catalog_model(trimmed) {
                post_correction_local = true;
                if !ids.iter().any(|id| id == trimmed) {
                    ids.push(trimmed.to_string());
                }
            }
        }
    }
    if settings.semantic_search_enabled {
        ids.push(lokalbot_ai::catalog::EMBEDDING_MODEL_ID.to_string());
    }
    let autocomplete_on_device = settings.cotyping_enabled
        && settings.cotyping_backend == lokalbot_core::settings::CotypingBackend::OnDevice;
    if autocomplete_on_device {
        ids.push(settings.cotyping_built_in_model_id.clone());
    }
    if built_in || post_correction_local || settings.semantic_search_enabled || autocomplete_on_device
    {
        ids.push(RUNTIME_ID.to_string());
    }
    if settings.screen_context_capture_mode != lokalbot_core::ScreenContextMode::ActivityOnly {
        ids.push(lokalbot_ai::ocr::OCR_MODEL_ID.to_string());
        ids.push(lokalbot_ai::ocr::OCR_LANGUAGES_ID.to_string());
    }
    ids
}

pub fn autocomplete_needs(settings: &Settings) -> Vec<String> {
    if settings.cotyping_backend != lokalbot_core::settings::CotypingBackend::OnDevice {
        return Vec::new();
    }
    vec![
        settings.cotyping_built_in_model_id.clone(),
        RUNTIME_ID.to_string(),
    ]
}

pub fn unused_models(settings: &Settings, installed: &[String]) -> Vec<String> {
    let in_use = models_in_use(settings);
    installed
        .iter()
        .filter(|id| !in_use.contains(id) && id.as_str() != lokalbot_speech::models::KOKORO_MODEL)
        .cloned()
        .collect()
}

pub(super) fn model_purpose(id: &str) -> &'static str {
    if id == RUNTIME_ID {
        return lokalbot_i18n::tr("Runs Think, Autocomplete and search models");
    }
    if id == lokalbot_ai::catalog::EMBEDDING_MODEL_ID {
        return lokalbot_i18n::tr("Search by meaning");
    }
    if id == lokalbot_ai::ocr::OCR_MODEL_ID || id == lokalbot_ai::ocr::OCR_LANGUAGES_ID {
        return lokalbot_i18n::tr("Reads screen text");
    }
    if let Some(entry) = lokalbot_ai::catalog::entry(id) {
        return if entry.think {
            lokalbot_i18n::tr("Think model")
        } else {
            lokalbot_i18n::tr("Autocomplete model")
        };
    }
    match lokalbot_speech::models::find(id).map(|m| m.kind) {
        Some(lokalbot_speech::models::ModelKind::Transcription(_)) => {
            lokalbot_i18n::tr("Transcribe model")
        }
        Some(lokalbot_speech::models::ModelKind::VoiceActivity) => {
            lokalbot_i18n::tr("Finds speech in recordings")
        }
        Some(lokalbot_speech::models::ModelKind::SpeechSynthesis) => {
            lokalbot_i18n::tr("Used by Read aloud")
        }
        Some(_) => lokalbot_i18n::tr("Separates speakers"),
        None => lokalbot_i18n::tr("Model"),
    }
}

fn downloadable_model_id(patch: &ModelPatch) -> Option<&str> {
    if let Some(id) = patch.transcription.as_deref() {
        if lokalbot_speech::models::is_remote(id) {
            return None;
        }
        return Some(id);
    }
    patch
        .assistant_model_id
        .as_deref()
        .or(patch.autocomplete_model_id.as_deref())
}

fn shows_download_mark(checked: bool, model_id: Option<&str>, installed: &[String]) -> bool {
    !checked && model_id.is_some_and(|id| !installed.iter().any(|have| have == id))
}

pub fn size_label(bytes: u64) -> String {
    let gb = bytes as f64 / 1_000_000_000.0;
    if gb >= 1.0 {
        lokalbot_i18n::format("{gb} GB", &[("gb", format!("{:.1}", gb))])
    } else {
        lokalbot_i18n::format(
            "{0} MB",
            &[("0", format!("{}", (bytes as f64 / 1_000_000.0).round()))],
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Balanced,
    Lightweight,
    AsymmetricMultiStt,
}

impl Preset {
    pub const ALL: [Preset; 3] = [
        Preset::Balanced,
        Preset::Lightweight,
        Preset::AsymmetricMultiStt,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Preset::Balanced => lokalbot_ai::catalog::PRESETS[0].name,
            Preset::Lightweight => lokalbot_ai::catalog::PRESETS[1].name,
            Preset::AsymmetricMultiStt => "Asymmetric Multi-STT",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Preset::Balanced => lokalbot_ai::catalog::PRESETS[0].description,
            Preset::Lightweight => lokalbot_ai::catalog::PRESETS[1].description,
            Preset::AsymmetricMultiStt => {
                "Runs 3 speech models sequentially with Whisper large-v3 turbo as primary."
            }
        }
    }

    pub fn models(self) -> (&'static str, &'static str) {
        let index = match self {
            Preset::Balanced | Preset::AsymmetricMultiStt => 0,
            Preset::Lightweight => 1,
        };
        let speech = match self {
            Preset::AsymmetricMultiStt => lokalbot_speech::models::WHISPER_TURBO_MODEL,
            Preset::Balanced | Preset::Lightweight => DEFAULT_SPEECH_MODEL,
        };
        (speech, lokalbot_ai::catalog::PRESETS[index].think)
    }

    pub fn summary(self) -> String {
        if self == Preset::AsymmetricMultiStt {
            return lokalbot_i18n::format(
                "Transcribe: {0}, Backup: {1}, Helper: {2}",
                &[
                    (
                        "0",
                        model_name(lokalbot_speech::models::WHISPER_TURBO_MODEL),
                    ),
                    (
                        "1",
                        model_name(lokalbot_speech::models::WHISPER_TURBO_TR_KHAN_MODEL),
                    ),
                    (
                        "2",
                        model_name(lokalbot_speech::models::ZIPFORMER_OAYK_MODEL),
                    ),
                ],
            );
        }
        let (speech, think) = self.models();
        lokalbot_i18n::format(
            "Transcribe: {0}, Think: {1}",
            &[
                ("0", model_name(speech).to_string()),
                ("1", model_name(think).to_string()),
            ],
        )
    }

    pub fn matches(self, settings: &Settings) -> bool {
        if self == Preset::AsymmetricMultiStt {
            return settings.transcription_mode
                == lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt;
        }
        let (speech, think) = self.models();
        settings.transcription_mode
            == lokalbot_core::config_profile::TranscriptionMode::Single
            && !settings.post_correction_enabled
            && !settings.disable_local_llama_server
            && settings.summarizer_backend == SummarizerBackend::BuiltIn
            && settings.transcription_model == speech
            && settings.built_in_model_id == think
    }

    pub(crate) fn patch(self) -> ModelPatch {
        if self == Preset::AsymmetricMultiStt {
            return ModelPatch {
                transcription: Some(lokalbot_speech::models::WHISPER_TURBO_MODEL.to_string()),
                transcription_mode: Some(
                    lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt,
                ),
                transcription_primary_model: Some(
                    lokalbot_speech::models::WHISPER_TURBO_MODEL.to_string(),
                ),
                transcription_backup_model: Some(
                    lokalbot_speech::models::WHISPER_TURBO_TR_KHAN_MODEL.to_string(),
                ),
                transcription_fast_helper_model: Some(
                    lokalbot_speech::models::ZIPFORMER_OAYK_MODEL.to_string(),
                ),
                ..Default::default()
            };
        }
        let (speech, think) = self.models();
        ModelPatch {
            transcription: Some(speech.to_string()),
            transcription_mode: Some(lokalbot_core::config_profile::TranscriptionMode::Single),
            backend: Some(SummarizerBackend::BuiltIn),
            assistant_model_id: Some(think.to_string()),
            post_correction_enabled: Some(false),
            disable_local_llama_server: Some(false),
            ..Default::default()
        }
    }
}

pub(super) fn budget_label(budget: GenerationBudget) -> &'static str {
    match budget {
        GenerationBudget::Conservative => lokalbot_i18n::tr("Conservative"),
        GenerationBudget::Standard => lokalbot_i18n::tr("Default"),
        GenerationBudget::Generous => lokalbot_i18n::tr("Generous"),
        GenerationBudget::Unlimited => lokalbot_i18n::tr("Unlimited"),
    }
}

pub(super) fn budget_detail(budget: GenerationBudget) -> &'static str {
    match budget {
        GenerationBudget::Conservative => lokalbot_i18n::tr(
            "Half the normal time and tokens. Long meetings may need a second pass.",
        ),
        GenerationBudget::Standard => lokalbot_i18n::tr(
            "Balanced limits that grow with meeting length, so most meetings finish in one pass.",
        ),
        GenerationBudget::Generous => lokalbot_i18n::tr(
            "Three times the normal limits for very long meetings or slower servers.",
        ),
        GenerationBudget::Unlimited => {
            lokalbot_i18n::tr("Runs until finished, with a 6-hour safety stop.")
        }
    }
}

pub(super) const BUDGETS: [GenerationBudget; 4] = [
    GenerationBudget::Conservative,
    GenerationBudget::Standard,
    GenerationBudget::Generous,
    GenerationBudget::Unlimited,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelsPage {
    Active,
    Connections,
    PostCorrection,
    Downloaded,
    Other,
    ReadAloud,
    TranscriptionOptions,
    TranscriptionServer,
    Checks,
    Browse,
}

impl ModelsPage {
    pub fn for_setting(id: &str) -> Self {
        match id {
            "settings.summarizerBackend"
            | "settings.openAIBaseURL"
            | "settings.openAIModel"
            | "settings.ollamaBaseURL" => ModelsPage::Connections,
            "settings.postCorrection" => ModelsPage::PostCorrection,
            "settings.unusedModels" => ModelsPage::Downloaded,
            "settings.semanticSearchEnabled" => ModelsPage::Other,
            "settings.speechVoice" | "settings.speechSpeed" => ModelsPage::ReadAloud,
            "settings.transcriptionLanguage"
            | "settings.transcriptionPrompt"
            | "settings.autoTranscriptionVocabulary" => ModelsPage::TranscriptionOptions,
            "settings.remoteTranscription" => ModelsPage::TranscriptionServer,
            super::status::MODEL_CHECKS_FOCUS => ModelsPage::Checks,
            "settings.modelBrowse" => ModelsPage::Browse,
            _ => ModelsPage::Active,
        }
    }
}

pub struct ModelsState {
    pub page: ModelsPage,
    pub(super) advanced_open: bool,
    connection: SummarizerBackend,
    pub(super) plans: super::plans::PlansState,
    openai_url: Entity<InputState>,
    openai_model: Entity<InputState>,
    openai_context_tokens: Entity<InputState>,
    api_key: Entity<InputState>,
    think_config_key: Entity<InputState>,
    think_config_key_dirty: bool,
    post_correction_url: Entity<InputState>,
    pub(super) post_correction_key: Entity<InputState>,
    pub(super) post_correction_key_dirty: bool,
    pub(super) post_correction_key_saved: Option<bool>,
    post_correction_judge: Entity<InputState>,
    post_correction_critics: Entity<InputState>,
    post_correction_saved: Option<SharedString>,
    ollama_url: Entity<InputState>,
    ollama_model: Entity<InputState>,
    saved: Option<SharedString>,
    pub(super) options: super::model_options::OptionsState,
    pub(super) setup: ModelSetup,
    pub(super) browse: super::model_browse::BrowseState,
    reasoning_asked: Option<String>,
    ollama_models: Vec<String>,
    listing_ollama: bool,
    ollama_list_problem: Option<SharedString>,
}

impl ModelsState {
    pub fn new(settings: &Settings, window: &mut Window, cx: &mut Context<SettingsPage>) -> Self {
        let field = |placeholder: &'static str,
                     value: &str,
                     window: &mut Window,
                     cx: &mut Context<SettingsPage>| {
            let value = value.to_string();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(crate::i18n::placeholder(placeholder, window, cx))
                    .default_value(value)
            })
        };
        Self {
            page: ModelsPage::Active,
            advanced_open: false,
            connection: match settings.summarizer_backend {
                SummarizerBackend::BuiltIn => SummarizerBackend::OpenAICompatible,
                other => other,
            },
            plans: Default::default(),
            openai_url: field(
                "https://example.com/v1",
                &settings.openai_base_url,
                window,
                cx,
            ),
            openai_model: field(
                "Provider model identifier",
                &settings.openai_model,
                window,
                cx,
            ),
            openai_context_tokens: field(
                "Optional, e.g. 65536",
                &settings
                    .openai_context_tokens
                    .filter(|&n| n > 0)
                    .map(format_context_tokens)
                    .unwrap_or_default(),
                window,
                cx,
            ),
            api_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(crate::i18n::placeholder("API key (optional)", window, cx))
                    .masked(true)
            }),
            think_config_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(crate::i18n::placeholder("API key (optional)", window, cx))
                    .masked(true)
                    .default_value(lokalbot_core::text::mask_api_key(&settings.think_api_key))
            }),
            think_config_key_dirty: false,
            post_correction_url: field(
                "https://example.com/v1",
                &settings.post_correction_base_url,
                window,
                cx,
            ),
            post_correction_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(crate::i18n::placeholder("API key (optional)", window, cx))
                    .masked(true)
                    .default_value(lokalbot_core::text::mask_api_key(
                        &settings.post_correction_api_key,
                    ))
            }),
            post_correction_key_dirty: false,
            post_correction_key_saved: None,
            post_correction_judge: field(
                "Qwen3.8-27B",
                &settings.post_correction_primary_judge_model,
                window,
                cx,
            ),
            post_correction_critics: field(
                "gemma-4-31B-it, gpt-oss-120b",
                &settings.post_correction_support_critic_models.join(", "),
                window,
                cx,
            ),
            post_correction_saved: None,
            ollama_url: field(
                "http://localhost:11434",
                &settings.ollama_base_url,
                window,
                cx,
            ),
            ollama_model: field("Ollama model name", &settings.ollama_model, window, cx),
            saved: None,
            options: super::model_options::OptionsState::new(settings, window, cx),
            setup: ModelSetup::default(),
            browse: super::model_browse::BrowseState::new(window, cx),
            reasoning_asked: None,
            ollama_models: Vec::new(),
            listing_ollama: false,
            ollama_list_problem: None,
        }
    }

    pub fn subscribe(
        state: &Self,
        window: &mut Window,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<Subscription> {
        let mut subscriptions: Vec<Subscription> = [
            &state.openai_url,
            &state.openai_model,
            &state.ollama_url,
            &state.ollama_model,
        ]
        .into_iter()
        .map(|input| {
            cx.subscribe_in(input, window, |page, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    page.models.saved = None;
                    cx.notify();
                }
            })
        })
        .collect();
        subscriptions.push(cx.subscribe_in(
            &state.openai_context_tokens,
            window,
            |page, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let (raw, cursor) = {
                        let state = input.read(cx);
                        (state.value().to_string(), state.cursor())
                    };
                    let (formatted, new_cursor) = format_context_tokens_editing(&raw, cursor);
                    if raw != formatted {
                        input.update(cx, |field, cx| {
                            field.set_value(formatted, window, cx);
                            field.set_selected_range(new_cursor..new_cursor, cx);
                        });
                    }
                    page.models.saved = None;
                    cx.notify();
                }
            },
        ));
        for input in [
            &state.post_correction_url,
            &state.post_correction_judge,
            &state.post_correction_critics,
        ] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |page, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        page.models.post_correction_saved = None;
                        cx.notify();
                    }
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &state.think_config_key,
            window,
            |page, input, event: &InputEvent, window, cx| match event {
                InputEvent::Focus => {
                    if !page.models.think_config_key_dirty
                        && lokalbot_core::text::is_masked_api_key(&input.read(cx).value())
                    {
                        input.update(cx, |field, cx| field.set_value("", window, cx));
                    }
                }
                InputEvent::Change => {
                    if input.read(cx).focus_handle(cx).is_focused(window) {
                        page.models.think_config_key_dirty = true;
                        page.models.saved = None;
                        cx.notify();
                    }
                }
                InputEvent::Blur => {
                    let stored = !page.data.read(cx).settings.think_api_key.trim().is_empty();
                    if !page.models.think_config_key_dirty
                        && stored
                        && input.read(cx).value().trim().is_empty()
                    {
                        input.update(cx, |field, cx| {
                            field.set_value(lokalbot_core::text::API_KEY_MASK, window, cx)
                        });
                    }
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &state.post_correction_key,
            window,
            |page, input, event: &InputEvent, window, cx| match event {
                InputEvent::Focus => {
                    if !page.models.post_correction_key_dirty
                        && lokalbot_core::text::is_masked_api_key(&input.read(cx).value())
                    {
                        input.update(cx, |field, cx| field.set_value("", window, cx));
                    }
                }
                InputEvent::Change => {
                    if input.read(cx).focus_handle(cx).is_focused(window) {
                        page.models.post_correction_key_dirty = true;
                        page.models.post_correction_saved = None;
                        cx.notify();
                    }
                }
                InputEvent::Blur => {
                    let stored = page.models.post_correction_key_saved.unwrap_or(false)
                        || !page
                            .data
                            .read(cx)
                            .settings
                            .post_correction_api_key
                            .trim()
                            .is_empty();
                    if !page.models.post_correction_key_dirty
                        && stored
                        && input.read(cx).value().trim().is_empty()
                    {
                        input.update(cx, |field, cx| {
                            field.set_value(lokalbot_core::text::API_KEY_MASK, window, cx)
                        });
                    }
                }
                _ => {}
            },
        ));
        cx.spawn_in(window, async move |page, cx| {
            let saved = cx
                .background_spawn(async {
                    lokalbot_engine::secrets::post_correction_api_key().is_some()
                })
                .await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.models.post_correction_key_saved = Some(saved);
                if saved
                    && !page.models.post_correction_key_dirty
                    && page.models.post_correction_key.read(cx).value().trim().is_empty()
                {
                    page.models.post_correction_key.update(cx, |field, cx| {
                        field.set_value(lokalbot_core::text::API_KEY_MASK, window, cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
        subscriptions.extend(state.options.subscribe(window, cx));
        subscriptions.extend(state.browse.subscribe(window, cx));
        subscriptions
    }

    pub fn sync(
        &mut self,
        old: &Settings,
        new: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsPage>,
    ) {
        if old.summarizer_backend != new.summarizer_backend {
            self.connection = match new.summarizer_backend {
                SummarizerBackend::BuiltIn => SummarizerBackend::OpenAICompatible,
                other => other,
            };
        }
        for (input, before, after) in [
            (&self.openai_url, &old.openai_base_url, &new.openai_base_url),
            (&self.openai_model, &old.openai_model, &new.openai_model),
            (&self.ollama_url, &old.ollama_base_url, &new.ollama_base_url),
            (&self.ollama_model, &old.ollama_model, &new.ollama_model),
            (
                &self.post_correction_url,
                &old.post_correction_base_url,
                &new.post_correction_base_url,
            ),
            (
                &self.post_correction_judge,
                &old.post_correction_primary_judge_model,
                &new.post_correction_primary_judge_model,
            ),
        ] {
            if before != after {
                super::sync_input(input, after, window, cx);
            }
        }
        if old.openai_context_tokens != new.openai_context_tokens {
            let text = new
                .openai_context_tokens
                .filter(|&n| n > 0)
                .map(format_context_tokens)
                .unwrap_or_default();
            super::sync_input(&self.openai_context_tokens, &text, window, cx);
        }
        let old_critics = old.post_correction_support_critic_models.join(", ");
        let new_critics = new.post_correction_support_critic_models.join(", ");
        if old_critics != new_critics {
            super::sync_input(&self.post_correction_critics, &new_critics, window, cx);
        }
        if old.think_api_key != new.think_api_key {
            self.think_config_key_dirty = false;
            super::sync_input(
                &self.think_config_key,
                lokalbot_core::text::mask_api_key(&new.think_api_key),
                window,
                cx,
            );
        }
        if old.post_correction_api_key != new.post_correction_api_key {
            self.post_correction_key_dirty = false;
            super::sync_input(
                &self.post_correction_key,
                lokalbot_core::text::mask_api_key(&new.post_correction_api_key),
                window,
                cx,
            );
        }
        self.options.sync(new, window, cx);
    }

    fn draft(&self, cx: &App) -> (String, String) {
        let (url, model) = match self.connection {
            SummarizerBackend::Ollama => (&self.ollama_url, &self.ollama_model),
            _ => (&self.openai_url, &self.openai_model),
        };
        (
            url.read(cx).value().trim().to_string(),
            model.read(cx).value().trim().to_string(),
        )
    }

    fn draft_openai_context_tokens(&self, cx: &App) -> Option<u32> {
        parse_context_tokens(&self.openai_context_tokens.read(cx).value())
    }

    fn has_changes(&self, settings: &Settings, cx: &App) -> bool {
        let (url, model) = self.draft(cx);
        match self.connection {
            SummarizerBackend::Ollama => {
                url != settings.ollama_base_url || model != settings.ollama_model
            }
            SummarizerBackend::OpenAICompatible => {
                url != settings.openai_base_url
                    || model != settings.openai_model
                    || self.draft_openai_context_tokens(cx) != settings.openai_context_tokens
                    || self.think_config_key_dirty
            }
            SummarizerBackend::BuiltIn
            | SummarizerBackend::ChatGptPlan
            | SummarizerBackend::ClaudePlan
            | SummarizerBackend::AntigravityPlan
            | SummarizerBackend::GeminiPlan => false,
        }
    }

    pub(super) fn has_post_correction_changes(&self, settings: &Settings, cx: &App) -> bool {
        let url = self
            .post_correction_url
            .read(cx)
            .value()
            .trim()
            .to_string();
        let judge = self
            .post_correction_judge
            .read(cx)
            .value()
            .trim()
            .to_string();
        let critics: Vec<String> = self
            .post_correction_critics
            .read(cx)
            .value()
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect();
        url != settings.post_correction_base_url.trim()
            || (!judge.is_empty() && judge != settings.post_correction_primary_judge_model.trim())
            || critics != settings.post_correction_support_critic_models
            || self.post_correction_key_dirty
    }
}

pub(crate) fn resolve_masked_api_key_edit(stored: &str, input_value: &str, dirty: bool) -> String {
    let trimmed = input_value.trim();
    if lokalbot_core::text::is_masked_api_key(trimmed) || (!dirty && trimmed.is_empty()) {
        stored.to_string()
    } else {
        trimmed.to_string()
    }
}

impl SettingsPage {
    pub(super) fn models_sections(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Section> {
        match self.models.page {
            ModelsPage::Active => self.models_overview(window, cx),
            ModelsPage::Connections => self.connections(window, cx),
            ModelsPage::PostCorrection => self.post_correction_page(cx),
            ModelsPage::Downloaded => self.downloaded_models_page(cx),
            ModelsPage::Other => self.other_models_page(cx),
            ModelsPage::ReadAloud => self.read_aloud_page(cx),
            ModelsPage::TranscriptionOptions => self.transcription_options_page(cx),
            ModelsPage::TranscriptionServer => self.transcription_server_page(cx),
            ModelsPage::Checks => self.model_checks_page(cx),
            ModelsPage::Browse => self.model_browse_page(cx),
        }
    }

    pub(super) fn look_up_reasoning(&mut self, cx: &mut Context<Self>) {
        let settings = self.data.read(cx).settings.clone();
        let key = lokalbot_ai::think::reasoning_lookup_key(&settings);
        if self.models.reasoning_asked.as_ref() == Some(&key) {
            return;
        }
        self.models.reasoning_asked = Some(key);
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move {
                lokalbot_ai::think::refresh_reasoning_choices(&settings);
            })
            .await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn change_button(&self, role: Role, cx: &mut Context<Self>) -> AnyElement {
        enum MenuEntry {
            Header(&'static str),
            Separator,
            Item(ModelChoice),
        }

        let (settings, config_profile, installed) = {
            let data = self.data.read(cx);
            (
                data.settings.clone(),
                data.config_profile.clone(),
                data.models.installed.clone(),
            )
        };
        let page = cx.entity();
        let options: Vec<MenuEntry> = match role {
            Role::Transcribe => lokalbot_speech::models::visible_transcription_models(
                Some(&settings.transcription_model),
                &installed,
            )
            .map(|m| {
                let primary = (settings.transcription_mode
                    == lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt)
                    .then(|| m.id.to_string());
                MenuEntry::Item((
                    SharedString::from(format!(
                        "{} · {}",
                        m.display_name,
                        size_label(m.archive.size)
                    )),
                    settings.transcription_model == m.id,
                    ModelPatch {
                        transcription: Some(m.id.to_string()),
                        transcription_primary_model: primary,
                        ..Default::default()
                    },
                    m.display_name.to_string(),
                ))
            })
            .collect(),
            Role::Think => {
                let (remote_url, remote_models) =
                    configured_remote_think_models(&settings, config_profile.as_ref());
                let mut items = vec![MenuEntry::Header(lokalbot_i18n::tr("Remote"))];
                for model in &remote_models {
                    items.push(MenuEntry::Item((
                        SharedString::from(remote_think_model_label(model, remote_url.as_deref())),
                        settings.summarizer_backend == SummarizerBackend::OpenAICompatible
                            && settings.openai_model == *model,
                        ModelPatch {
                            backend: Some(SummarizerBackend::OpenAICompatible),
                            openai_base_url: remote_url.clone(),
                            openai_model: Some(model.clone()),
                            ..Default::default()
                        },
                        model.clone(),
                    )));
                }
                let server = |title: &'static str, backend, checked| -> MenuEntry {
                    MenuEntry::Item((
                        lokalbot_i18n::tr(title).into(),
                        checked,
                        ModelPatch {
                            backend: Some(backend),
                            ..Default::default()
                        },
                        lokalbot_i18n::tr(title).to_string(),
                    ))
                };
                items.push(server(
                    "OpenAI-compatible server",
                    SummarizerBackend::OpenAICompatible,
                    settings.summarizer_backend == SummarizerBackend::OpenAICompatible
                        && !remote_models.iter().any(|m| m == &settings.openai_model),
                ));
                items.push(server(
                    "Ollama server",
                    SummarizerBackend::Ollama,
                    settings.summarizer_backend == SummarizerBackend::Ollama,
                ));
                for plan in SubscriptionPlan::ALL {
                    items.push(server(
                        plan.title(),
                        plan.backend(),
                        settings.summarizer_backend == plan.backend(),
                    ));
                }
                items.push(MenuEntry::Separator);
                items.push(MenuEntry::Header(lokalbot_i18n::tr("On this PC")));
                let kept = (settings.summarizer_backend == SummarizerBackend::BuiltIn)
                    .then_some(settings.built_in_model_id.as_str());
                for m in lokalbot_ai::catalog::visible_think_entries(kept, &installed) {
                    items.push(MenuEntry::Item((
                        SharedString::from(format!(
                            "{} · {}",
                            m.display_name,
                            size_label(m.size_bytes)
                        )),
                        settings.summarizer_backend == SummarizerBackend::BuiltIn
                            && settings.built_in_model_id == m.id,
                        ModelPatch {
                            backend: Some(SummarizerBackend::BuiltIn),
                            assistant_model_id: Some(m.id.to_string()),
                            ..Default::default()
                        },
                        m.display_name.to_string(),
                    )));
                }
                items
            }
            Role::Autocomplete => lokalbot_ai::catalog::visible_autocomplete_entries(
                Some(&settings.cotyping_built_in_model_id),
                &installed,
            )
            .map(|m| {
                MenuEntry::Item((
                    SharedString::from(format!(
                        "{} · {}",
                        m.display_name,
                        size_label(m.size_bytes)
                    )),
                    settings.cotyping_built_in_model_id == m.id,
                    ModelPatch {
                        autocomplete_model_id: Some(m.id.to_string()),
                        ..Default::default()
                    },
                    m.display_name.to_string(),
                ))
            })
            .collect(),
        };
        let options = std::rc::Rc::new(options);
        let links: &'static [(&'static str, ChangeLink)] = match role {
            Role::Transcribe => &[
                (
                    "Transcription server…",
                    ChangeLink::Page(ModelsPage::TranscriptionServer),
                ),
                (
                    "Language & vocabulary…",
                    ChangeLink::Page(ModelsPage::TranscriptionOptions),
                ),
            ],
            Role::Think => &[("Browse Hugging Face…", ChangeLink::Page(ModelsPage::Browse))],
            Role::Autocomplete => &[(
                "Where autocomplete runs…",
                ChangeLink::Reveal("settings.cotypingBackend"),
            )],
        };
        let server_checked = match role {
            Role::Transcribe => lokalbot_speech::models::is_remote(&settings.transcription_model),
            Role::Autocomplete => {
                settings.cotyping_backend != lokalbot_core::settings::CotypingBackend::OnDevice
            }
            Role::Think => false,
        };
        Button::new(SharedString::from(format!("{}-change", role_setting(role))))
            .outline()
            .small()
            .label(lokalbot_i18n::tr("Change…"))
            .disabled(self.models.setup.is_switching())
            .dropdown_menu(move |mut menu, _, cx| {
                let data = page.read(cx).data.clone();
                let installed = data.read(cx).models.installed.clone();
                menu = menu.scrollable(options.len() > 12);
                for entry in options.iter() {
                    match entry {
                        MenuEntry::Header(title) => {
                            menu = menu.label(*title);
                        }
                        MenuEntry::Separator => {
                            menu = menu.separator();
                        }
                        MenuEntry::Item((label, checked, patch, title)) => {
                            let page = page.clone();
                            let patch = patch.clone();
                            let title = title.clone();
                            let already = *checked;
                            let needs_download = shows_download_mark(
                                already,
                                downloadable_model_id(&patch),
                                &installed,
                            );
                            menu = menu.item(
                                PopupMenuItem::new(label.clone())
                                    .checked(*checked)
                                    .when(needs_download, |item| item.icon(Icon::new(Ico::Download)))
                                    .on_click(move |_, _, cx| {
                                        if already {
                                            return;
                                        }
                                        page.update(cx, |page, cx| {
                                            let data = page.data.clone();
                                            page.models.setup.apply(
                                                patch.clone(),
                                                title.clone(),
                                                &data,
                                                cx,
                                            );
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                    }
                }
                if !links.is_empty() {
                    menu = menu.separator();
                }
                for (title, link) in links {
                    let page = page.clone();
                    let link = *link;
                    let checked = matches!(
                        link,
                        ChangeLink::Page(ModelsPage::TranscriptionServer) | ChangeLink::Reveal(_)
                    ) && server_checked;
                    menu = menu.item(
                        PopupMenuItem::new(lokalbot_i18n::tr(title))
                            .checked(checked)
                            .on_click(move |_, window, cx| {
                                page.update(cx, |page, cx| match link {
                                    ChangeLink::Page(target) => {
                                        page.models.page = target;
                                        cx.notify();
                                    }
                                    ChangeLink::Reveal(id) => page.reveal(id, window, cx),
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn speech_slot_change_button(
        &self,
        id: &'static str,
        current_model: &str,
        make_patch: fn(String) -> ModelPatch,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = cx.entity();
        let options: Vec<(SharedString, bool, ModelPatch, String)> =
            lokalbot_speech::models::transcription_models()
                .iter()
                .map(|m| {
                    (
                        SharedString::from(format!(
                            "{} · {}",
                            m.display_name,
                            size_label(m.archive.size)
                        )),
                        current_model == m.id,
                        make_patch(m.id.to_string()),
                        m.display_name.to_string(),
                    )
                })
                .collect();
        let options = std::rc::Rc::new(options);
        Button::new(id)
            .outline()
            .small()
            .label(lokalbot_i18n::tr("Change…"))
            .disabled(self.models.setup.is_switching())
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.scrollable(options.len() > 12);
                for (label, checked, patch, title) in options.iter() {
                    let page = page.clone();
                    let patch = patch.clone();
                    let title = title.clone();
                    let already = *checked;
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(*checked)
                            .on_click(move |_, _, cx| {
                                if already {
                                    return;
                                }
                                page.update(cx, |page, cx| {
                                    let data = page.data.clone();
                                    page.models.setup.apply(
                                        patch.clone(),
                                        title.clone(),
                                        &data,
                                        cx,
                                    );
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn reasoning_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let lb = cx.lb().clone();
        let settings = self.data.read(cx).settings.clone();
        let support = lokalbot_agent::session::ReasoningChoices::for_settings(&settings);
        if !support.is_adjustable() {
            return div()
                .text_size(ty::SECONDARY)
                .text_color(lb.text_secondary)
                .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                    "Set by the model",
                )))
                .into_any_element();
        }
        let data = self.data.clone();
        let shown = support.displayed(settings.think_reasoning_level);
        let automatic = match support.default_level {
            Some(default) => lokalbot_i18n::format(
                "Automatic ({level})",
                &[("level", lokalbot_i18n::tr(reasoning_name(default)).into())],
            ),
            None => lokalbot_i18n::tr("Automatic").to_string(),
        };
        let title = if shown == ReasoningLevel::Automatic {
            automatic.clone()
        } else {
            lokalbot_i18n::tr(reasoning_name(shown)).to_string()
        };
        Button::new("settings-reasoning")
            .outline()
            .small()
            .label(title)
            .dropdown_caret(true)
            .tooltip(lokalbot_i18n::tr("How much the Think model reasons before it answers in summaries and Ask. The levels are the ones this model accepts. Automatic lets the model use its own default. A level applies to every task except quick ones, such as Compose and selection actions, which always skip reasoning. Agent Mode follows this unless you pick its own level in the Agent composer."))
            .dropdown_menu(move |mut menu, _, _| {
                let choose = |level: ReasoningLevel| {
                    let data = data.clone();
                    move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                        data.update(cx, |data, cx| {
                            data.update_settings(|s| s.think_reasoning_level = level, cx)
                        })
                    }
                };
                menu = menu.item(
                    PopupMenuItem::new(automatic.clone())
                        .checked(shown == ReasoningLevel::Automatic)
                        .on_click(choose(ReasoningLevel::Automatic)),
                );
                for level in support.levels.iter().copied() {
                    menu = menu.item(
                        PopupMenuItem::new(lokalbot_i18n::tr(reasoning_name(level)))
                            .checked(shown == level)
                            .on_click(choose(level)),
                    );
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn budget_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.data.read(cx).settings.clone();
        let data = self.data.clone();
        settings_row::picker(
            "settings-budget",
            budget_label(settings.generation_budget_preset),
            BUDGETS
                .iter()
                .map(|budget| {
                    (
                        SharedString::from(budget_label(*budget)),
                        *budget == settings.generation_budget_preset,
                    )
                })
                .collect(),
            move |index, _, cx| {
                let budget = BUDGETS[index.min(BUDGETS.len() - 1)];
                data.update(cx, |data, cx| {
                    data.update_settings(|s| s.generation_budget_preset = budget, cx)
                });
            },
        )
        .into_any_element()
    }

    fn connections(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Section> {
        let _ = window;
        let lb = cx.lb().clone();
        let settings = self.data.read(cx).settings.clone();
        let page = cx.entity();
        let connection = self.models.connection;
        let is_ollama = connection == SummarizerBackend::Ollama;
        let plan = SubscriptionPlan::for_backend(connection);
        let used = settings.summarizer_backend == connection;
        let (draft_url, _) = self.models.draft(cx);
        let has_changes = self.models.has_changes(&settings, cx);

        let header = v_flex()
            .gap(px(4.))
            .child(
                div()
                    .text_size(ty::SECTION)
                    .font_weight(FontWeight::BOLD)
                    .text_color(lb.text)
                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                        "Model connections",
                    ))),
            )
            .child(settings_row::help(
                lokalbot_i18n::tr(
                    "Manage servers and credentials. To use one, choose it with Change… beside Think.",
                ),
                cx,
            ));
        let bar = Section::bare(super::subpage::bar(
            "settings-models-back",
            lokalbot_i18n::tr("Models"),
            lokalbot_i18n::tr("Online services"),
            move |_, cx| {
                page.update(cx, |page, cx| {
                    page.models.page = ModelsPage::Active;
                    cx.notify();
                })
            },
            cx,
        ));
        let approvals = self.approvals_section(cx);
        let page = cx.entity();

        let tab_page = page.clone();
        const TABS: [SummarizerBackend; 6] = [
            SummarizerBackend::OpenAICompatible,
            SummarizerBackend::Ollama,
            SummarizerBackend::ChatGptPlan,
            SummarizerBackend::ClaudePlan,
            SummarizerBackend::AntigravityPlan,
            SummarizerBackend::GeminiPlan,
        ];
        let tabs = settings_row::segmented(
            "settings-connection",
            &[
                lokalbot_i18n::tr("OpenAI-compatible"),
                lokalbot_i18n::tr("Ollama"),
                lokalbot_i18n::tr("ChatGPT plan"),
                lokalbot_i18n::tr("Claude plan"),
                lokalbot_i18n::tr("Antigravity plan"),
                lokalbot_i18n::tr("Gemini plan"),
            ],
            TABS.iter().position(|tab| *tab == connection).unwrap_or(0),
            move |index, _, cx| {
                tab_page.update(cx, |page, cx| {
                    page.models.connection = TABS[index];
                    page.models.saved = None;
                    cx.notify();
                })
            },
            cx,
        );
        let usable = plan.is_none_or(|plan| plan.is_approved(&settings));
        let use_data = self.data.clone();
        let used_row = h_flex()
            .gap(px(8.))
            .items_center()
            .child(ui::icon(
                if used { Ico::CircleCheck } else { Ico::Network },
                px(14.),
                lb.text_secondary,
            ))
            .child(
                div()
                    .text_size(ty::BODY)
                    .text_color(lb.text_secondary)
                    .child(if used {
                        lokalbot_i18n::tr("Used by Think")
                    } else {
                        lokalbot_i18n::tr("Available for Think")
                    }),
            )
            .when(!used, |this| {
                this.child(
                    Button::new("settings-use-connection")
                        .outline()
                        .xsmall()
                        .label(lokalbot_i18n::tr("Use for Think"))
                        .disabled(!usable)
                        .on_click(move |_, _, cx| {
                            use_data.update(cx, |data, cx| {
                                data.update_settings(|s| s.summarizer_backend = connection, cx)
                            })
                        }),
                )
            });

        let field = |label: &'static str, input: &Entity<InputState>, cx: &App| {
            v_flex()
                .gap(px(5.))
                .child(
                    div()
                        .text_size(ty::BODY)
                        .text_color(cx.lb().text)
                        .child(label),
                )
                .child(Input::new(input))
        };
        let mut form = v_flex().w_full().gap(px(14.)).child(tabs).child(used_row);
        if let Some(plan) = plan {
            let form = form.child(self.plan_form(plan, cx));
            return vec![
                bar,
                approvals,
                Section::new(None).row(
                    "settings.summarizerBackend",
                    settings_row::content_row(
                        "settings.summarizerBackend",
                        v_flex().gap(px(14.)).child(header).child(form.py(px(4.))),
                        self.is_focused("settings.summarizerBackend"),
                        cx,
                    ),
                ),
            ];
        }
        if is_ollama {
            form = form
                .child(field(
                    lokalbot_i18n::tr("Server URL"),
                    &self.models.ollama_url,
                    cx,
                ))
                .child(field(
                    lokalbot_i18n::tr("Model ID"),
                    &self.models.ollama_model,
                    cx,
                ))
                .child(self.ollama_model_list(has_changes, cx));
        } else {
            let key_data = self.data.clone();
            let key_input = self.models.api_key.clone();
            let cfg_key_input = self.models.think_config_key.clone();
            let cfg_key_field = if self.models.think_config_key_dirty {
                Input::new(&self.models.think_config_key).mask_toggle()
            } else {
                Input::new(&self.models.think_config_key)
            };
            let cfg_page = page.clone();
            let clear_cfg_key_input = self.models.think_config_key.clone();
            let clear_cfg_page = page.clone();
            let has_think_cfg_key =
                !settings.think_api_key.trim().is_empty() || self.models.think_config_key_dirty;
            let disable_data = self.data.clone();
            form = form
                .child(field(lokalbot_i18n::tr("Server URL"), &self.models.openai_url, cx))
                .child(field(lokalbot_i18n::tr("Model ID"), &self.models.openai_model, cx))
                .child(
                    v_flex()
                        .gap(px(5.))
                        .child(field(
                            lokalbot_i18n::tr("Context limit (tokens)"),
                            &self.models.openai_context_tokens,
                            cx,
                        ))
                        .child(settings_row::help(
                            lokalbot_i18n::tr("Optional fallback used only when the server's /models endpoint does not report a context limit."),
                            cx,
                        )),
                )
                .child(
                    v_flex()
                        .gap(px(5.))
                        .child(div().text_size(ty::BODY).text_color(lb.text).child(crate::ui::text::paragraph(lokalbot_i18n::tr("Config API key"))))
                        .child(
                            h_flex()
                                .gap(px(8.))
                                .child(div().flex_1().min_w_0().child(cfg_key_field))
                                .child(Button::new("settings-save-config-key").outline().small().label(lokalbot_i18n::tr("Save to config")).on_click(move |_, window, cx| {
                                    let raw = cfg_key_input.read(cx).value().to_string();
                                    let mut restored_key = None;
                                    cfg_page.update(cx, |page, cx| {
                                        let dirty = page.models.think_config_key_dirty;
                                        page.models.think_config_key_dirty = false;
                                        page.data.update(cx, |data, cx| {
                                            data.update_config_and_settings(|profile, settings| {
                                                let resolved = resolve_masked_api_key_edit(
                                                    &profile.think.api_key,
                                                    &raw,
                                                    dirty,
                                                );
                                                restored_key = Some(resolved.clone());
                                                profile.think.api_key = resolved.clone();
                                                settings.think_api_key = resolved;
                                            }, cx);
                                            data.show_message(lokalbot_i18n::tr("Saved to lokalbot-config.toml."), cx);
                                        });
                                        cx.notify();
                                    });
                                    if let Some(resolved) = restored_key
                                        && !resolved.is_empty()
                                        && raw.trim().is_empty()
                                    {
                                        cfg_key_input.update(cx, |field, cx| {
                                            field.set_value(lokalbot_core::text::API_KEY_MASK, window, cx)
                                        });
                                    }
                                }))
                                .when(has_think_cfg_key, |row| {
                                    row.child(
                                        Button::new("settings-clear-config-key")
                                            .outline()
                                            .small()
                                            .label(lokalbot_i18n::tr("Clear"))
                                            .on_click(move |_, window, cx| {
                                                clear_cfg_page.update(cx, |page, cx| {
                                                    page.models.think_config_key_dirty = false;
                                                    page.models.saved = None;
                                                    page.data.update(cx, |data, cx| {
                                                        data.update_config_and_settings(|profile, settings| {
                                                            profile.think.api_key.clear();
                                                            settings.think_api_key.clear();
                                                        }, cx);
                                                        data.show_message(lokalbot_i18n::tr("Saved to lokalbot-config.toml."), cx);
                                                    });
                                                    cx.notify();
                                                });
                                                clear_cfg_key_input.update(cx, |field, cx| {
                                                    field.set_value("", window, cx)
                                                });
                                            }),
                                    )
                                }),
                        )
                        .child(settings_row::help(lokalbot_i18n::tr("Stored in lokalbot-config.toml and masked in the UI."), cx)),
                )
                .child(
                    h_flex()
                        .gap(px(12.))
                        .items_center()
                        .child(
                            settings_row::label(
                                lokalbot_i18n::tr("Disable local llama-server"),
                                Some(lokalbot_i18n::tr("Skip launching local llama-server when using a remote Think server.").into()),
                                cx,
                            )
                            .flex_1(),
                        )
                        .child(settings_row::switch(
                            "settings.disableLocalLlamaServer",
                            settings.disable_local_llama_server,
                            move |on, _, cx| {
                                disable_data.update(cx, |data, cx| {
                                    data.update_settings(|s| s.disable_local_llama_server = on, cx)
                                })
                            },
                        )),
                )
                .child(
                    v_flex()
                        .gap(px(5.))
                        .child(div().text_size(ty::BODY).text_color(lb.text).child(crate::ui::text::paragraph(lokalbot_i18n::tr("API key"))))
                        .child(
                            h_flex()
                                .gap(px(8.))
                                .child(div().flex_1().min_w_0().child(Input::new(&self.models.api_key).mask_toggle()))
                                .child(Button::new("settings-save-key").outline().small().label(lokalbot_i18n::tr("Save key")).on_click(move |_, window, cx| {
                                    let key = key_input.read(cx).value().trim().to_string();
                                    if key.is_empty() {
                                        return;
                                    }
                                    key_data.update(cx, |data, cx| data.request(AppEvent::SaveApiKey(key), cx));
                                    key_input.update(cx, |input, cx| input.set_value("", window, cx));
                                })),
                        )
                        .child(settings_row::help(lokalbot_i18n::tr("Kept in the system credential store only when you choose Save key. Leave empty for a server that needs no key."), cx)),
                );
        }
        if !is_ollama {
            if lokalbot_ai::think::Dialect::inferred(&draft_url)
                == lokalbot_ai::think::Dialect::OpenRouter
            {
                form = form.child(super::plans::openrouter_policy(self.data.clone(), cx));
            }
            if lokalbot_ai::anthropic::is_anthropic(&draft_url) {
                form = form.child(super::plans::anthropic_note(cx));
            }
        }
        form = form.child(self.endpoint_disclosure(&draft_url, cx));
        let connection_check = self.connection_check_row(connection, has_changes, cx);

        let save_page = page.clone();
        form = form.child(
            h_flex()
                .gap(px(12.))
                .items_center()
                .child(
                    Button::new("settings-save-connection")
                        .primary()
                        .small()
                        .label(lokalbot_i18n::tr("Save connection"))
                        .disabled(!has_changes)
                        .on_click(move |_, window, cx| {
                            save_page.update(cx, |page, cx| page.save_connection(window, cx))
                        }),
                )
                .when_some(self.models.saved.clone(), |this, saved| {
                    this.child(
                        div()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(saved),
                    )
                }),
        );
        form = form.child(connection_check);

        vec![
            bar,
            approvals,
            Section::new(None).row(
                "settings.summarizerBackend",
                settings_row::content_row(
                    "settings.summarizerBackend",
                    v_flex().gap(px(14.)).child(header).child(form.py(px(4.))),
                    self.is_focused("settings.summarizerBackend"),
                    cx,
                ),
            ),
        ]
    }

    fn approvals_section(&self, cx: &mut Context<Self>) -> Section {
        let lb = cx.lb().clone();
        let settings = self.data.read(cx).settings.clone();
        let mut section = Section::new(lokalbot_i18n::tr("Approved to receive your data"));
        if settings.approved_remote_inference_origins.is_empty() {
            section = section.row(
                "settings.remoteHelp",
                settings_row::content_row(
                    "settings.remoteHelp",
                    v_flex()
                        .gap(px(6.))
                        .child(
                            h_flex()
                                .gap(px(8.))
                                .items_center()
                                .child(ui::icon(Ico::ShieldCheck, px(15.), lb.text_secondary))
                                .child(
                                    div()
                                        .text_size(ty::BODY)
                                        .text_color(lb.text_secondary)
                                        .child(lokalbot_i18n::tr("No remote servers approved")),
                                ),
                        )
                        .child(settings_row::help(
                            lokalbot_i18n::tr("Local models process on this PC. Each remote server requires its own approval before context can leave this PC."),
                            cx,
                        )),
                    false,
                    cx,
                ),
            );
        }
        let origin_row = |id: SharedString,
                          icon: Ico,
                          name: String,
                          button: Button,
                          notice: &'static str,
                          cx: &mut Context<Self>| {
            settings_row::content_row(
                id,
                v_flex()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .child(ui::icon(icon, px(15.), lb.attention_text))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(ty::BODY)
                                    .text_color(lb.text)
                                    .child(name),
                            )
                            .child(button),
                    )
                    .child(settings_row::help(notice, cx)),
                false,
                cx,
            )
        };
        for origin in settings.approved_remote_inference_origins.clone() {
            let data = self.data.clone();
            let revoke = origin.clone();
            let button = Button::new(SharedString::from(format!("revoke-{origin}")))
                .outline()
                .small()
                .label(lokalbot_i18n::tr("Revoke…"))
                .on_click(move |_, window, cx| {
                    confirm_revoke(data.clone(), revoke.clone(), window, cx)
                });
            section = section.row(
                "settings.remoteOrigin",
                origin_row(
                    SharedString::from(format!("settings-origin-{origin}")),
                    Ico::Network,
                    origin_display_name(&origin),
                    button,
                    approved_origin_notice(),
                    cx,
                ),
            );
        }
        for origin in settings.approved_remote_transcription_origins.clone() {
            let data = self.data.clone();
            let revoke = origin.clone();
            let button = Button::new(SharedString::from(format!("revoke-audio-{origin}")))
                .outline()
                .small()
                .label(lokalbot_i18n::tr("Revoke…"))
                .on_click(move |_, window, cx| {
                    confirm_revoke_audio(data.clone(), revoke.clone(), window, cx)
                });
            section = section.row(
                "settings.remoteOrigin",
                origin_row(
                    SharedString::from(format!("settings-audio-origin-{origin}")),
                    Ico::AudioLines,
                    origin.clone(),
                    button,
                    approved_audio_origin_notice(),
                    cx,
                ),
            );
        }
        section
    }

    fn endpoint_disclosure(&self, raw_url: &str, cx: &mut Context<Self>) -> Div {
        let lb = cx.lb().clone();
        let settings = self.data.read(cx).settings.clone();
        if raw_url.is_empty() || lokalbot_core::access::is_loopback_url(raw_url) {
            return h_flex()
                .gap(px(8.))
                .items_center()
                .child(ui::icon(Ico::ShieldCheck, px(14.), lb.success_text))
                .child(settings_row::help(
                    lokalbot_i18n::tr("Loopback server: inference context stays on this PC."),
                    cx,
                ));
        }
        let Some(origin) = lokalbot_core::access::origin_of(raw_url) else {
            return h_flex().child(settings_row::help(
                lokalbot_i18n::tr("The server URL is not valid."),
                cx,
            ));
        };
        if !origin.starts_with("https://") {
            return h_flex()
                .gap(px(8.))
                .items_start()
                .child(ui::icon(Ico::Lock, px(14.), lb.attention_text))
                .child(
                    div()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.attention_text)
                        .child(crate::ui::text::paragraph(lokalbot_i18n::tr("Blocked: remote inference must use HTTPS so transcripts and screen text are encrypted in transit."))),
                );
        }
        let approved = settings
            .approved_remote_inference_origins
            .iter()
            .any(|o| o.eq_ignore_ascii_case(&origin));
        let host = origin
            .split_once("://")
            .map(|(_, h)| h.to_string())
            .unwrap_or(origin.clone());
        let data = self.data.clone();
        let toggle_origin = origin.clone();
        v_flex()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(lb.status_fill(lb.attention))
            .border_1()
            .border_color(lb.status_stroke(lb.attention))
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(ui::icon(Ico::Network, px(14.), lb.attention_text))
                    .child(
                        div()
                            .text_size(ty::BODY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(lb.text)
                            .child(crate::ui::text::paragraph(lokalbot_i18n::format(
                                "Remote processing · {host}",
                                &[("host", host.to_string())],
                            ))),
                    ),
            )
            .child(settings_row::help(remote_processing_notice(), cx))
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(ty::BODY)
                            .text_color(lb.text)
                            .child(crate::ui::text::paragraph(lokalbot_i18n::format(
                                "Allow sending context to {origin}",
                                &[("origin", origin.to_string())],
                            ))),
                    )
                    .child(settings_row::switch(
                        "settings-remote-consent",
                        approved,
                        move |on, _, cx| {
                            let origin = toggle_origin.clone();
                            data.update(cx, |data, cx| {
                                data.update_settings(
                                    |s| {
                                        s.approved_remote_inference_origins
                                            .retain(|o| !o.eq_ignore_ascii_case(&origin));
                                        if on {
                                            s.approved_remote_inference_origins.push(origin);
                                        }
                                    },
                                    cx,
                                )
                            })
                        },
                    )),
            )
    }

    fn ollama_model_list(&self, has_changes: bool, cx: &mut Context<Self>) -> Div {
        let lb = cx.lb().clone();
        let listing = self.models.listing_ollama;
        let models = self.models.ollama_models.clone();
        let chosen = self.models.ollama_model.read(cx).value().to_string();
        let input = self.models.ollama_model.clone();
        v_flex()
            .gap(px(5.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        Button::new("settings-ollama-list")
                            .outline()
                            .small()
                            .label(if listing {
                                lokalbot_i18n::tr("Loading…")
                            } else {
                                lokalbot_i18n::tr("List server models")
                            })
                            .disabled(listing || has_changes)
                            .on_click(cx.listener(|page, _, _, cx| page.list_ollama_models(cx))),
                    )
                    .when(!models.is_empty(), |this| {
                        this.child(
                            Button::new("settings-ollama-models")
                                .outline()
                                .small()
                                .label(if chosen.is_empty() {
                                    lokalbot_i18n::tr("Choose a model").to_string()
                                } else {
                                    chosen.clone()
                                })
                                .dropdown_caret(true)
                                .tooltip(lokalbot_i18n::tr("Available models"))
                                .dropdown_menu(move |mut menu, _, _| {
                                    for model in &models {
                                        let input = input.clone();
                                        let name = model.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(model.clone())
                                                .checked(*model == chosen)
                                                .on_click(move |_, window, cx| {
                                                    input.update(cx, |input, cx| {
                                                        input.set_value(name.clone(), window, cx)
                                                    });
                                                }),
                                        );
                                    }
                                    menu
                                }),
                        )
                    }),
            )
            .when_some(self.models.ollama_list_problem.clone(), |this, problem| {
                this.child(
                    div()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.attention_text)
                        .child(crate::ui::text::paragraph(problem)),
                )
            })
    }

    fn list_ollama_models(&mut self, cx: &mut Context<Self>) {
        let settings = self.data.read(cx).settings.clone();
        let (url, approved) = (
            settings.ollama_base_url,
            settings.approved_remote_inference_origins,
        );
        self.models.listing_ollama = true;
        self.models.ollama_list_problem = None;
        cx.notify();
        cx.spawn(async move |page, cx| {
            let asked = url.clone();
            let listed = cx
                .background_spawn(async move {
                    lokalbot_ai::think::list_ollama_models(&asked, &approved)
                })
                .await;
            let _ = page.update(cx, |page, cx| {
                page.models.listing_ollama = false;
                if page.data.read(cx).settings.ollama_base_url != url {
                    cx.notify();
                    return;
                }
                match listed {
                    Ok(models) => {
                        if models.is_empty() {
                            page.models.ollama_list_problem = Some(lokalbot_i18n::tr("No models returned. Check that the Ollama server is running and has a model installed.").into());
                        }
                        page.models.ollama_models = models;
                    }
                    Err(err) => page.models.ollama_list_problem = Some(format!("{err:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (url, model) = self.models.draft(cx);
        let context_tokens = self.models.draft_openai_context_tokens(cx);
        let ollama = self.models.connection == SummarizerBackend::Ollama;
        let raw_cfg_key = self.models.think_config_key.read(cx).value().to_string();
        let dirty = self.models.think_config_key_dirty;
        self.models.think_config_key_dirty = false;
        let mut restored_key = String::new();
        self.data.update(cx, |data, cx| {
            data.update_config_and_settings(
                |profile, s| {
                    if ollama {
                        s.ollama_base_url = url;
                        s.ollama_model = model;
                    } else {
                        s.openai_base_url = url;
                        s.openai_model = model;
                        s.openai_context_tokens = context_tokens;
                        let resolved = resolve_masked_api_key_edit(
                            &profile.think.api_key,
                            &raw_cfg_key,
                            dirty,
                        );
                        restored_key = resolved.clone();
                        profile.think.api_key = resolved.clone();
                        s.think_api_key = resolved;
                    }
                    profile.sync_from_settings(s);
                },
                cx,
            );
        });
        if !ollama {
            let normalized = context_tokens.map(format_context_tokens).unwrap_or_default();
            if self.models.openai_context_tokens.read(cx).value().trim() != normalized {
                self.models.openai_context_tokens.update(cx, |field, cx| {
                    field.set_value(normalized, window, cx);
                });
            }
        }
        if !ollama && !dirty && raw_cfg_key.trim().is_empty() && !restored_key.is_empty() {
            self.models.think_config_key.update(cx, |field, cx| {
                field.set_value(lokalbot_core::text::API_KEY_MASK, window, cx);
            });
        }
        self.models.saved = Some(lokalbot_i18n::tr("Saved").into());
        cx.notify();
    }

    pub(super) fn post_correction_page(&self, cx: &mut Context<Self>) -> Vec<Section> {
        let settings = self.data.read(cx).settings.clone();
        let page = cx.entity();
        let bar = Section::bare(super::subpage::bar(
            "settings-post-correction-back",
            lokalbot_i18n::tr("Models"),
            lokalbot_i18n::tr("Post-correction"),
            move |_, cx| {
                page.update(cx, |page, cx| {
                    page.models.page = ModelsPage::Active;
                    cx.notify();
                })
            },
            cx,
        ));
        let form = self.post_correction_form(&settings, cx);
        vec![
            bar,
            self.approvals_section(cx),
            Section::new(None).row(
                "settings.postCorrection",
                settings_row::content_row(
                    "settings.postCorrection",
                    form.py(px(4.)),
                    self.is_focused("settings.postCorrection"),
                    cx,
                ),
            ),
        ]
    }

    pub(super) fn post_correction_form(&self, settings: &Settings, cx: &mut Context<Self>) -> Div {
        let lb = cx.lb().clone();
        let data = self.data.clone();
        let draft_url = self
            .models
            .post_correction_url
            .read(cx)
            .value()
            .trim()
            .to_string();
        let draft_judge = self
            .models
            .post_correction_judge
            .read(cx)
            .value()
            .trim()
            .to_string();
        let draft_critics: Vec<String> = self
            .models
            .post_correction_critics
            .read(cx)
            .value()
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect();
        let needs_remote = !lokalbot_ai::post_correction::is_local_catalog_model(&draft_judge)
            || draft_critics
                .iter()
                .any(|m| !lokalbot_ai::post_correction::is_local_catalog_model(m));
        let has_pc_changes = self.models.has_post_correction_changes(settings, cx);
        let pc_key_field = if self.models.post_correction_key_dirty {
            Input::new(&self.models.post_correction_key).mask_toggle()
        } else {
            Input::new(&self.models.post_correction_key)
        };
        let clear_pc_page = cx.entity();
        let clear_pc_key_input = self.models.post_correction_key.clone();
        let pc_key_in_keyring = self.models.post_correction_key_saved.unwrap_or(false);
        let has_pc_key = pc_key_in_keyring
            || !settings.post_correction_api_key.trim().is_empty()
            || self.models.post_correction_key_dirty;
        let pc_key_help = if pc_key_in_keyring {
            lokalbot_i18n::tr("Saved in the system credential store.")
        } else {
            lokalbot_i18n::tr(
                "Kept in the system credential store. Leave empty to fall back to your Think key.",
            )
        };
        let field = |label: &'static str, input: &Entity<InputState>, _cx: &App| {
            v_flex()
                .gap(px(5.))
                .child(div().text_size(ty::BODY).text_color(lb.text).child(label))
                .child(Input::new(input))
        };
        let mut remote_models: Vec<String> = Vec::new();
        let mut push_remote_model = |candidate: &str| {
            let trimmed = candidate.trim();
            if !trimmed.is_empty()
                && !lokalbot_ai::post_correction::is_local_catalog_model(trimmed)
                && !remote_models.iter().any(|existing| existing == trimmed)
            {
                remote_models.push(trimmed.to_string());
            }
        };
        push_remote_model(&draft_judge);
        for critic in &draft_critics {
            push_remote_model(critic);
        }
        push_remote_model(&settings.post_correction_primary_judge_model);
        for critic in &settings.post_correction_support_critic_models {
            push_remote_model(critic);
        }
        push_remote_model(&settings.openai_model);
        let default_pc = lokalbot_ai::post_correction::PostCorrectionConfig::default();
        push_remote_model(&default_pc.primary_judge_model);
        for critic in &default_pc.support_critic_models {
            push_remote_model(critic);
        }

        let judge_input = self.models.post_correction_judge.clone();
        let judge_page = cx.entity();
        let judge_current = draft_judge.clone();
        let judge_remote = remote_models.clone();
        let judge_local_picker = Button::new("settings-pc-judge-local")
            .outline()
            .small()
            .label(lokalbot_i18n::tr("Change…"))
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                let entries: Vec<_> = lokalbot_ai::catalog::think_entries().collect();
                menu = menu
                    .scrollable(entries.len() + judge_remote.len() > 12)
                    .label(lokalbot_i18n::tr("Local"));
                for entry in entries {
                    let input = judge_input.clone();
                    let page = judge_page.clone();
                    let id = entry.id.to_string();
                    let label = format!("{} · {}", entry.display_name, size_label(entry.size_bytes));
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(judge_current == entry.id)
                            .on_click(move |_, window, cx| {
                                input.update(cx, |field, cx| {
                                    field.set_value(id.clone(), window, cx);
                                });
                                page.update(cx, |page, cx| {
                                    page.models.post_correction_saved = None;
                                    cx.notify();
                                });
                            }),
                    );
                }
                if !judge_remote.is_empty() {
                    menu = menu.separator().label(lokalbot_i18n::tr("Remote Server"));
                    for model in &judge_remote {
                        let input = judge_input.clone();
                        let page = judge_page.clone();
                        let id = model.clone();
                        menu = menu.item(
                            PopupMenuItem::new(model.clone())
                                .checked(judge_current == *model)
                                .on_click(move |_, window, cx| {
                                    input.update(cx, |field, cx| {
                                        field.set_value(id.clone(), window, cx);
                                    });
                                    page.update(cx, |page, cx| {
                                        page.models.post_correction_saved = None;
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                }
                menu
            });
        let critics_input = self.models.post_correction_critics.clone();
        let critics_page = cx.entity();
        let critics_current = draft_critics.clone();
        let critics_remote = remote_models;
        let critics_local_picker = Button::new("settings-pc-critics-local")
            .outline()
            .small()
            .label(lokalbot_i18n::tr("Change…"))
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                let entries: Vec<_> = lokalbot_ai::catalog::think_entries().collect();
                menu = menu
                    .scrollable(entries.len() + critics_remote.len() > 12)
                    .label(lokalbot_i18n::tr("Local"));
                for entry in entries {
                    let input = critics_input.clone();
                    let page = critics_page.clone();
                    let id = entry.id.to_string();
                    let checked = critics_current.iter().any(|m| m == entry.id);
                    let label = format!("{} · {}", entry.display_name, size_label(entry.size_bytes));
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(checked)
                            .on_click(move |_, window, cx| {
                                input.update(cx, |field, cx| {
                                    let mut items: Vec<String> = field
                                        .value()
                                        .split(',')
                                        .map(str::trim)
                                        .filter(|m| !m.is_empty())
                                        .map(str::to_string)
                                        .collect();
                                    if items.iter().any(|m| m == &id) {
                                        items.retain(|m| m != &id);
                                    } else {
                                        items.push(id.clone());
                                    }
                                    field.set_value(items.join(", "), window, cx);
                                });
                                page.update(cx, |page, cx| {
                                    page.models.post_correction_saved = None;
                                    cx.notify();
                                });
                            }),
                    );
                }
                if !critics_remote.is_empty() {
                    menu = menu.separator().label(lokalbot_i18n::tr("Remote Server"));
                    for model in &critics_remote {
                        let input = critics_input.clone();
                        let page = critics_page.clone();
                        let id = model.clone();
                        let checked = critics_current.iter().any(|m| m == model);
                        menu = menu.item(
                            PopupMenuItem::new(model.clone())
                                .checked(checked)
                                .on_click(move |_, window, cx| {
                                    input.update(cx, |field, cx| {
                                        let mut items: Vec<String> = field
                                            .value()
                                            .split(',')
                                            .map(str::trim)
                                            .filter(|m| !m.is_empty())
                                            .map(str::to_string)
                                            .collect();
                                        if items.iter().any(|m| m == &id) {
                                            items.retain(|m| m != &id);
                                        } else {
                                            items.push(id.clone());
                                        }
                                        field.set_value(items.join(", "), window, cx);
                                    });
                                    page.update(cx, |page, cx| {
                                        page.models.post_correction_saved = None;
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                }
                menu
            });
        let stepper = |id_prefix: &'static str,
                       label: &'static str,
                       value: usize,
                       step: usize,
                       min: usize,
                       max: usize,
                       on_set: fn(&mut Settings, usize),
                       cx: &App| {
            let dec_data = data.clone();
            let inc_data = data.clone();
            h_flex()
                .gap(px(10.))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .text_size(ty::BODY)
                        .text_color(cx.lb().text)
                        .child(label),
                )
                .child(
                    Button::new(SharedString::from(format!("{id_prefix}-dec")))
                        .outline()
                        .xsmall()
                        .label("-")
                        .disabled(value <= min)
                        .on_click(move |_, _, cx| {
                            let next = value.saturating_sub(step).max(min);
                            dec_data.update(cx, |d, cx| d.update_settings(|s| on_set(s, next), cx));
                        }),
                )
                .child(
                    div()
                        .min_w(px(36.))
                        .text_size(ty::BODY)
                        .text_color(cx.lb().text)
                        .child(value.to_string()),
                )
                .child(
                    Button::new(SharedString::from(format!("{id_prefix}-inc")))
                        .outline()
                        .xsmall()
                        .label("+")
                        .disabled(value >= max)
                        .on_click(move |_, _, cx| {
                            let next = value.saturating_add(step).min(max);
                            inc_data.update(cx, |d, cx| d.update_settings(|s| on_set(s, next), cx));
                        }),
                )
        };
        let enabled_data = self.data.clone();
        let critic_fail_data = self.data.clone();
        let save_page = cx.entity();
        let mut form = v_flex()
            .w_full()
            .gap(px(14.))
            .child(
                h_flex()
                    .gap(px(12.))
                    .items_center()
                    .child(
                        settings_row::label(
                            lokalbot_i18n::tr("Enable LLM post-correction"),
                            Some(
                                lokalbot_i18n::tr(
                                    "Two-stage LLM repair after Multi-STT transcription",
                                )
                                .into(),
                            ),
                            cx,
                        )
                        .flex_1(),
                    )
                    .child(settings_row::switch(
                        "settings.postCorrectionEnabled",
                        settings.post_correction_enabled,
                        move |on, _, cx| {
                            enabled_data.update(cx, |d, cx| {
                                d.update_settings(|s| s.post_correction_enabled = on, cx)
                            });
                        },
                    )),
            )
            .child(field(
                lokalbot_i18n::tr("Server URL"),
                &self.models.post_correction_url,
                cx,
            ))
            .child(
                v_flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(ty::BODY)
                            .text_color(lb.text)
                            .child(lokalbot_i18n::tr("API key")),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(pc_key_field))
                            .when(has_pc_key, |row| {
                                row.child(
                                    Button::new("settings-clear-post-correction-key")
                                        .outline()
                                        .small()
                                        .label(lokalbot_i18n::tr("Clear"))
                                        .on_click(move |_, window, cx| {
                                            clear_pc_page.update(cx, |page, cx| {
                                                page.models.post_correction_key_dirty = false;
                                                page.models.post_correction_key_saved = Some(false);
                                                page.models.post_correction_saved = None;
                                                page.data.update(cx, |data, cx| {
                                                    data.update_config_and_settings(
                                                        |profile, settings| {
                                                            profile
                                                                .transcription
                                                                .post_correction
                                                                .api_key
                                                                .clear();
                                                            settings
                                                                .post_correction_api_key
                                                                .clear();
                                                        },
                                                        cx,
                                                    );
                                                });
                                                cx.notify();
                                            });
                                            clear_pc_key_input.update(cx, |field, cx| {
                                                field.set_value("", window, cx)
                                            });
                                            let err_page = clear_pc_page.clone();
                                            cx.spawn(async move |cx| {
                                                let result = cx
                                                    .background_spawn(async {
                                                        lokalbot_engine::secrets::save_post_correction_api_key("")
                                                    })
                                                    .await;
                                                if let Err(err) = result {
                                                    err_page.update(cx, |page, cx| {
                                                        page.data.update(cx, |data, cx| {
                                                            data.show_error(
                                                                lokalbot_i18n::format(
                                                                    "The API key was not removed: {err}",
                                                                    &[("err", format!("{err:#}"))],
                                                                ),
                                                                cx,
                                                            );
                                                        });
                                                    });
                                                }
                                            })
                                            .detach();
                                        }),
                                )
                            }),
                    )
                    .child(settings_row::help(pc_key_help, cx)),
            )
            .child(
                v_flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(ty::BODY)
                            .text_color(lb.text)
                            .child(lokalbot_i18n::tr("Judge model")),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.models.post_correction_judge)),
                            )
                            .child(judge_local_picker),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(ty::BODY)
                            .text_color(lb.text)
                            .child(lokalbot_i18n::tr("Critic models (comma-separated)")),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.models.post_correction_critics)),
                            )
                            .child(critics_local_picker),
                    ),
            )
            .child(stepper(
                "pc-segments",
                lokalbot_i18n::tr("Segments per batch"),
                settings.post_correction_segments_per_batch,
                1,
                1,
                100,
                |s, v| s.post_correction_segments_per_batch = v,
                cx,
            ))
            .child(stepper(
                "pc-timeout",
                lokalbot_i18n::tr("Request timeout (seconds)"),
                settings.post_correction_request_timeout_sec as usize,
                15,
                15,
                3600,
                |s, v| s.post_correction_request_timeout_sec = v as u64,
                cx,
            ))
            .child(stepper(
                "pc-concurrency",
                lokalbot_i18n::tr("Max concurrent batches"),
                settings.post_correction_max_concurrent_batches,
                1,
                1,
                32,
                |s, v| s.post_correction_max_concurrent_batches = v,
                cx,
            ))
            .child(
                h_flex()
                    .gap(px(12.))
                    .items_center()
                    .child(
                        settings_row::label(
                            lokalbot_i18n::tr("Continue if a critic fails"),
                            None,
                            cx,
                        )
                        .flex_1(),
                    )
                    .child(settings_row::switch(
                        "settings.postCorrectionContinueOnCriticFailure",
                        settings.post_correction_continue_on_critic_failure,
                        move |on, _, cx| {
                            critic_fail_data.update(cx, |d, cx| {
                                d.update_settings(
                                    |s| s.post_correction_continue_on_critic_failure = on,
                                    cx,
                                )
                            });
                        },
                    )),
            );
        if needs_remote || !draft_url.is_empty() {
            form = form.child(self.endpoint_disclosure(&draft_url, cx));
        }
        form = form
            .child(
                h_flex()
                    .gap(px(12.))
                    .items_center()
                    .child(
                        Button::new("settings-save-post-correction")
                            .primary()
                            .small()
                            .label(lokalbot_i18n::tr("Save post-correction"))
                            .on_click(move |_, window, cx| {
                                save_page
                                    .update(cx, |page, cx| page.save_post_correction(window, cx))
                            }),
                    )
                    .when_some(self.models.post_correction_saved.clone(), |this, saved| {
                        this.child(
                            div()
                                .text_size(ty::SECONDARY)
                                .text_color(lb.text_secondary)
                                .child(saved),
                        )
                    }),
            )
            .child(self.post_correction_connection_check_row(has_pc_changes, cx));
        form
    }

    fn save_post_correction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self
            .models
            .post_correction_url
            .read(cx)
            .value()
            .trim()
            .to_string();
        let raw_key = self.models.post_correction_key.read(cx).value().to_string();
        let judge = self
            .models
            .post_correction_judge
            .read(cx)
            .value()
            .trim()
            .to_string();
        let critics: Vec<String> = self
            .models
            .post_correction_critics
            .read(cx)
            .value()
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect();
        let dirty = self.models.post_correction_key_dirty;
        self.models.post_correction_key_dirty = false;
        let trimmed_key = raw_key.trim().to_string();
        let key_update =
            (dirty && !lokalbot_core::text::is_masked_api_key(&trimmed_key)).then_some(trimmed_key);
        self.data.update(cx, |data, cx| {
            data.update_config_and_settings(
                move |profile, settings| {
                    profile.transcription.post_correction.api_key.clear();
                    settings.post_correction_api_key.clear();
                    settings.post_correction_base_url = url;
                    if !judge.is_empty() {
                        settings.post_correction_primary_judge_model = judge;
                    }
                    settings.post_correction_support_critic_models = critics;
                    profile.sync_from_settings(settings);
                },
                cx,
            );
        });
        if let Some(new_key) = key_update {
            let has_key = !new_key.is_empty();
            cx.spawn_in(window, async move |page, cx| {
                let key_for_bg = new_key.clone();
                let result = cx
                    .background_spawn(async move {
                        lokalbot_engine::secrets::save_post_correction_api_key(&key_for_bg)
                    })
                    .await;
                let _ = page.update_in(cx, |page, window, cx| match result {
                    Ok(()) => {
                        page.models.post_correction_key_saved = Some(has_key);
                        if has_key {
                            page.models.post_correction_key.update(cx, |field, cx| {
                                field.set_value(lokalbot_core::text::API_KEY_MASK, window, cx);
                            });
                        }
                        page.models.post_correction_saved = Some(lokalbot_i18n::tr("Saved").into());
                        cx.notify();
                    }
                    Err(err) => {
                        page.data.update(cx, |data, cx| {
                            data.show_error(
                                lokalbot_i18n::format(
                                    "The API key was not saved: {err}",
                                    &[("err", format!("{err:#}"))],
                                ),
                                cx,
                            );
                        });
                    }
                });
            })
            .detach();
        } else {
            self.models.post_correction_saved = Some(lokalbot_i18n::tr("Saved").into());
            cx.notify();
        }
    }
}

fn plan_model_name(settings: &Settings) -> String {
    let Some(plan) = settings.think_plan() else {
        return String::new();
    };
    let title = lokalbot_i18n::tr(plan.title());
    let model = plan.model(settings);
    if model.is_empty() {
        title.to_string()
    } else {
        format!("{model} · {title}")
    }
}

#[derive(Clone, Copy)]
enum ChangeLink {
    Page(ModelsPage),
    Reveal(&'static str),
}

pub(super) fn role_setting(role: Role) -> &'static str {
    match role {
        Role::Transcribe => "settings.transcriptionModel",
        Role::Think => "settings.builtInModelID",
        Role::Autocomplete => "settings.cotypingBuiltInModelID",
    }
}

pub(crate) fn configured_remote_think_models(
    settings: &Settings,
    config_profile: Option<&lokalbot_core::ConfigProfile>,
) -> (Option<String>, Vec<String>) {
    let remote_url = [
        Some(settings.openai_base_url.as_str())
            .filter(|u| !lokalbot_core::access::is_loopback_url(u)),
        config_profile.map(|c| c.think.base_url.as_str()),
        Some(settings.post_correction_base_url.as_str()),
        Some(settings.openai_base_url.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|u| !u.is_empty())
    .map(str::to_string);

    let mut models = Vec::new();
    let mut push = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !lokalbot_ai::post_correction::is_local_catalog_model(trimmed)
            && !models.iter().any(|existing: &String| existing == trimmed)
        {
            models.push(trimmed.to_string());
        }
    };
    push(&settings.openai_model);
    if let Some(profile) = config_profile {
        push(&profile.think.model);
    }
    push(&settings.post_correction_primary_judge_model);
    for critic in &settings.post_correction_support_critic_models {
        push(critic);
    }
    (remote_url, models)
}

pub(crate) fn remote_think_model_label(model: &str, remote_url: Option<&str>) -> String {
    let location = remote_url
        .and_then(lokalbot_core::access::host_of)
        .unwrap_or_else(|| lokalbot_i18n::tr("Remote API").to_string());
    format!("{model} · {location}")
}

pub(super) fn think_name(settings: &Settings) -> String {
    match settings.summarizer_backend {
        SummarizerBackend::BuiltIn => model_name(&settings.built_in_model_id),
        SummarizerBackend::Ollama => {
            if settings.ollama_model.is_empty() {
                lokalbot_i18n::tr("Ollama").into()
            } else {
                settings.ollama_model.clone()
            }
        }
        SummarizerBackend::OpenAICompatible => {
            if settings.openai_model.is_empty() {
                lokalbot_i18n::tr("OpenAI-compatible server").into()
            } else {
                settings.openai_model.clone()
            }
        }
        SummarizerBackend::ChatGptPlan
        | SummarizerBackend::ClaudePlan
        | SummarizerBackend::AntigravityPlan
        | SummarizerBackend::GeminiPlan => plan_model_name(settings),
    }
}

pub(super) fn confirm_preset(
    page: Entity<SettingsPage>,
    preset: Preset,
    download: u64,
    window: &mut Window,
    cx: &mut App,
) {
    let detail = if download > 0 {
        lokalbot_i18n::format(
            "{0} Estimated new download: {1}. Existing models are kept.",
            &[
                ("0", preset.summary().to_string()),
                ("1", size_label(download).to_string()),
            ],
        )
    } else {
        lokalbot_i18n::format(
            "{0} Every model is already on this PC.",
            &[("0", preset.summary().to_string())],
        )
    };
    window.open_alert_dialog(cx, move |alert, _, _| {
        let page = page.clone();
        alert
            .title(lokalbot_i18n::format(
                "Use {0}?",
                &[("0", preset.title().to_string())],
            ))
            .description(detail.clone())
            .confirm()
            .ok_text(if download > 0 {
                lokalbot_i18n::tr("Download and apply")
            } else {
                lokalbot_i18n::tr("Apply preset")
            })
            .cancel_text(lokalbot_i18n::tr("Cancel"))
            .on_ok(move |_, _, cx| {
                page.update(cx, |page, cx| {
                    let data = page.data.clone();
                    page.models
                        .setup
                        .apply(preset.patch(), preset.title(), &data, cx);
                    cx.notify();
                });
                true
            })
    });
}

pub(super) fn confirm_remove(data: Entity<AppData>, id: String, window: &mut Window, cx: &mut App) {
    let name = model_name(&id);
    let size = size_label(model_bytes(&id, &data.read(cx).settings));
    window.open_alert_dialog(cx, move |alert, _, _| {
        let data = data.clone();
        let id = id.clone();
        alert
            .title(lokalbot_i18n::format("Remove {name}?", &[("name", name.to_string())]))
            .description(lokalbot_i18n::format("This deletes {name} ({size}) from this PC. Your current settings don't use it, and you can download it again later.", &[("name", name.to_string()), ("size", size.to_string())]))
            .confirm()
            .ok_text(lokalbot_i18n::tr("Remove"))
            .ok_variant(ButtonVariant::Danger)
            .cancel_text(lokalbot_i18n::tr("Cancel"))
            .on_ok(move |_, _, cx| {
                let id = id.clone();
                data.update(cx, |data, cx| {
                    if !models_in_use(&data.settings).contains(&id) {
                        data.request(AppEvent::DeleteModel(id), cx);
                    }
                });
                true
            })
    });
}

pub(super) fn origin_display_name(origin: &str) -> String {
    match SubscriptionPlan::for_consent_key(origin) {
        Some(plan) => format!(
            "{} · {}",
            lokalbot_i18n::tr(plan.title()),
            plan.destination_host()
        ),
        None => origin.to_string(),
    }
}

pub(super) fn confirm_revoke(
    data: Entity<AppData>,
    origin: String,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let data = data.clone();
        let origin = origin.clone();
        alert
            .title(lokalbot_i18n::format("Revoke access to {origin}?", &[("origin", origin.to_string())]))
            .description(lokalbot_i18n::tr("This also revokes scheduled processing for this origin. Any model using it will require approval again."))
            .confirm()
            .ok_text(lokalbot_i18n::tr("Revoke Access"))
            .ok_variant(ButtonVariant::Danger)
            .cancel_text(lokalbot_i18n::tr("Cancel"))
            .on_ok(move |_, _, cx| {
                let origin = origin.clone();
                data.update(cx, |data, cx| {
                    data.update_settings(|s| s.approved_remote_inference_origins.retain(|o| o != &origin), cx)
                });
                true
            })
    });
}

fn remote_processing_notice() -> &'static str {
    lokalbot_i18n::tr(
        "Think may send meeting transcripts, screen text, what you told Ask to remember about you, Agent context, and inherited dictation requests to this server when you use those features. Scheduled daily summaries and overnight review also run here and can send activity titles, captured screen text, meeting evidence, and retained Dream memory without a prompt each time.",
    )
}

pub(super) fn approved_origin_notice() -> &'static str {
    lokalbot_i18n::tr(
        "Includes scheduled daily summaries and overnight review, which can send activity titles, captured screen text, meeting evidence, and retained Dream memory to this origin without a prompt each time.",
    )
}

pub(super) fn approved_audio_origin_notice() -> &'static str {
    lokalbot_i18n::tr(
        "Transcription server. Receives meeting and dictation audio, the language hint, and transcription vocabulary, including automatic processing after meetings.",
    )
}

fn revoke_audio_origin(settings: &mut Settings, origin: &str) {
    settings
        .approved_remote_transcription_origins
        .retain(|o| o != origin);
}

pub(super) fn confirm_revoke_audio(
    data: Entity<AppData>,
    origin: String,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let data = data.clone();
        let origin = origin.clone();
        alert
            .title(lokalbot_i18n::format("Stop sending audio to {origin}?", &[("origin", origin.to_string())]))
            .description(lokalbot_i18n::tr("Meetings will wait for transcription until you approve this server again or choose a model on this computer."))
            .confirm()
            .ok_text(lokalbot_i18n::tr("Revoke Access"))
            .ok_variant(ButtonVariant::Danger)
            .cancel_text(lokalbot_i18n::tr("Cancel"))
            .on_ok(move |_, _, cx| {
                let origin = origin.clone();
                data.update(cx, |data, cx| {
                    data.update_settings(|s| revoke_audio_origin(s, &origin), cx)
                });
                true
            })
    });
}

#[cfg(target_os = "windows")]
unsafe extern "system" {
    fn GetLocaleInfoEx(
        lpLocaleName: *const u16,
        LCType: u32,
        lpLCData: *mut u16,
        cchData: i32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
fn windows_thousands_separator() -> Option<char> {
    const LOCALE_STHOUSAND: u32 = 0x0000_000F;
    let mut buf = [0u16; 16];
    let len = unsafe {
        GetLocaleInfoEx(
            std::ptr::null(),
            LOCALE_STHOUSAND,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    if len <= 1 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]);
    s.chars().next().filter(|ch| !ch.is_ascii_digit())
}

#[cfg(not(target_os = "windows"))]
fn windows_thousands_separator() -> Option<char> {
    None
}

fn thousands_separator_for_locale(tag: &str) -> char {
    let primary = tag
        .split(['.', '@', '_', '-'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match primary.as_str() {
        "tr" | "de" | "es" | "it" | "nl" | "pt" | "el" | "da" | "ro" | "vi" | "id" => '.',
        _ => ',',
    }
}

fn thousands_separator() -> char {
    if let Some(sep) = windows_thousands_separator() {
        return sep;
    }
    for key in ["LC_ALL", "LC_NUMERIC", "LANG"] {
        if let Ok(val) = std::env::var(key)
            && !val.trim().is_empty()
        {
            return thousands_separator_for_locale(&val);
        }
    }
    thousands_separator_for_locale(lokalbot_i18n::current().code)
}

fn format_digits_with_separator(digits: &str, sep: char) -> String {
    let len = digits.len();
    if len <= 3 {
        return digits.to_string();
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(ch);
    }
    out
}

fn format_context_tokens(value: u32) -> String {
    format_digits_with_separator(&value.to_string(), thousands_separator())
}

fn format_context_tokens_editing_with_sep(raw: &str, cursor: usize, sep: char) -> (String, usize) {
    let clamped = cursor.min(raw.len());
    let digits_before = raw
        .char_indices()
        .take_while(|(idx, _)| *idx < clamped)
        .filter(|(_, ch)| ch.is_ascii_digit())
        .count();
    let digits: String = raw.chars().filter(|ch| ch.is_ascii_digit()).collect();
    let formatted = format_digits_with_separator(&digits, sep);
    if digits_before == 0 {
        return (formatted, 0);
    }
    let mut seen = 0usize;
    let mut new_cursor = formatted.len();
    for (idx, ch) in formatted.char_indices() {
        if ch.is_ascii_digit() {
            seen += 1;
            if seen == digits_before {
                new_cursor = idx + ch.len_utf8();
                break;
            }
        }
    }
    (formatted, new_cursor)
}

fn format_context_tokens_editing(raw: &str, cursor: usize) -> (String, usize) {
    format_context_tokens_editing_with_sep(raw, cursor, thousands_separator())
}

fn parse_context_tokens(raw: &str) -> Option<u32> {
    let digits: String = raw.chars().filter(|ch| ch.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u32>().ok().filter(|&n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_think_approval_names_what_is_sent() {
        let notice = remote_processing_notice();
        for sent in [
            "screen text",
            "what you told Ask to remember about you",
            "Agent context",
            "captured screen text",
            "retained Dream memory",
        ] {
            assert!(notice.contains(sent), "{sent}");
        }
        for sent in ["captured screen text", "retained Dream memory"] {
            assert!(approved_origin_notice().contains(sent), "{sent}");
        }
        assert!(approved_audio_origin_notice().contains("audio"));
    }

    #[test]
    fn revoking_audio_leaves_think_alone() {
        let mut settings = Settings {
            approved_remote_inference_origins: vec!["https://gpu.example".into()],
            approved_remote_transcription_origins: vec![
                "https://gpu.example".into(),
                "https://audio.example".into(),
            ],
            ..Settings::default()
        };
        revoke_audio_origin(&mut settings, "https://gpu.example");
        assert_eq!(
            settings.approved_remote_transcription_origins,
            ["https://audio.example"]
        );
        assert_eq!(
            settings.approved_remote_inference_origins,
            ["https://gpu.example"]
        );
    }

    #[test]
    fn the_change_menu_marks_only_models_that_still_need_a_download() {
        let installed = ["qwen3.5-0.8b".to_string()];
        assert!(!shows_download_mark(true, Some("qwen3.5-0.8b"), &installed));
        assert!(!shows_download_mark(
            false,
            Some("qwen3.5-0.8b"),
            &installed
        ));
        assert!(shows_download_mark(false, Some("qwen3.5-4b"), &installed));
        assert!(!shows_download_mark(true, Some("qwen3.5-4b"), &installed));
        assert!(!shows_download_mark(false, None, &installed));
        let server = ModelPatch {
            backend: Some(SummarizerBackend::Ollama),
            ..ModelPatch::default()
        };
        assert!(downloadable_model_id(&server).is_none());
        let local = ModelPatch {
            assistant_model_id: Some("qwen3.5-4b".into()),
            ..ModelPatch::default()
        };
        assert_eq!(downloadable_model_id(&local), Some("qwen3.5-4b"));
        let autocomplete = ModelPatch {
            autocomplete_model_id: Some("gemma4-e2b-lokalbot-v4-q5".into()),
            ..ModelPatch::default()
        };
        assert_eq!(
            downloadable_model_id(&autocomplete),
            Some("gemma4-e2b-lokalbot-v4-q5")
        );
        let remote = ModelPatch {
            transcription: Some(lokalbot_core::remote_transcription::MODEL_ID.into()),
            ..ModelPatch::default()
        };
        assert!(downloadable_model_id(&remote).is_none());
        let speech = ModelPatch {
            transcription: Some("qwen3-asr-0.6b".into()),
            ..ModelPatch::default()
        };
        assert_eq!(downloadable_model_id(&speech), Some("qwen3-asr-0.6b"));
    }

    #[test]
    fn presets_round_trip() {
        let mut settings = Settings::default();
        Preset::Balanced.patch().apply(&mut settings);
        assert!(Preset::Balanced.matches(&settings));
        assert!(!Preset::Lightweight.matches(&settings));
        assert_eq!(size_label(2_740_937_888), "2.7 GB");
        assert_eq!(size_label(730_895_584), "731 MB");
        assert_eq!(model_name("qwen3.5-4b"), "Qwen3.5 4B");

        Preset::AsymmetricMultiStt.patch().apply(&mut settings);
        assert_eq!(
            settings.transcription_mode,
            lokalbot_core::config_profile::TranscriptionMode::AsymmetricMultiStt
        );
        assert_eq!(
            settings.transcription_model,
            lokalbot_speech::models::WHISPER_TURBO_MODEL
        );
        assert_eq!(
            settings.transcription_models.primary.id,
            lokalbot_speech::models::WHISPER_TURBO_MODEL
        );
        assert_eq!(
            settings.transcription_models.tr_backup.id,
            lokalbot_speech::models::WHISPER_TURBO_TR_KHAN_MODEL
        );
        assert_eq!(
            settings.transcription_models.fast_helper.id,
            lokalbot_speech::models::ZIPFORMER_OAYK_MODEL
        );
        assert!(Preset::AsymmetricMultiStt.matches(&settings));
        assert!(!Preset::Balanced.matches(&settings));

        Preset::Balanced.patch().apply(&mut settings);
        assert_eq!(
            settings.transcription_mode,
            lokalbot_core::config_profile::TranscriptionMode::Single
        );
        assert!(Preset::Balanced.matches(&settings));
    }

    #[test]
    fn local_preset_disables_remote_post_correction_and_clears_privacy_line() {
        let mut settings = Settings {
            post_correction_enabled: true,
            post_correction_base_url: "https://ai-gateway.example/v1".into(),
            post_correction_primary_judge_model: "Qwen3.8-27B".into(),
            ..Settings::default()
        };
        assert!(!Preset::Balanced.matches(&settings));
        assert_eq!(
            crate::state::remote_ai_hosts(&settings),
            vec!["ai-gateway.example".to_string()]
        );

        Preset::Balanced.patch().apply(&mut settings);
        assert!(!settings.post_correction_enabled);
        assert!(Preset::Balanced.matches(&settings));
        assert!(crate::state::remote_ai_hosts(&settings).is_empty());
        assert_eq!(
            crate::state::PrivacyLine::new(&settings),
            crate::state::PrivacyLine::Local
        );
    }

    #[test]
    fn masked_api_key_edit_preserves_or_replaces_correctly() {
        assert_eq!(
            resolve_masked_api_key_edit("sk-real-123", lokalbot_core::text::API_KEY_MASK, false),
            "sk-real-123"
        );
        assert_eq!(
            resolve_masked_api_key_edit("sk-real-123", "  ••••••••  ", true),
            "sk-real-123"
        );
        assert_eq!(
            resolve_masked_api_key_edit("sk-real-123", "", false),
            "sk-real-123"
        );
        assert_eq!(
            resolve_masked_api_key_edit("sk-real-123", "   ", false),
            "sk-real-123"
        );
        assert_eq!(
            resolve_masked_api_key_edit("sk-real-123", "sk-new-456", true),
            "sk-new-456"
        );
        assert_eq!(resolve_masked_api_key_edit("sk-real-123", "", true), "");
    }

    #[test]
    fn configured_remote_think_models_reads_config_without_local_sizes() {
        let mut settings = Settings {
            post_correction_base_url: "https://ai-gateway.example.local/v1".into(),
            post_correction_primary_judge_model: "Qwen/Qwen3.8-27B".into(),
            post_correction_support_critic_models: vec![
                "gemma-4-31B-it".into(),
                "qwen3.5-4b".into(),
                "gpt-oss-120b".into(),
            ],
            ..Settings::default()
        };
        let mut profile = lokalbot_core::ConfigProfile::default();
        profile.think.model = "Qwen3.8-27B".into();

        let (url, models) = configured_remote_think_models(&settings, Some(&profile));
        assert_eq!(url.as_deref(), Some("https://ai-gateway.example.local/v1"));
        assert_eq!(
            models,
            vec![
                "Qwen3.8-27B",
                "Qwen/Qwen3.8-27B",
                "gemma-4-31B-it",
                "gpt-oss-120b",
            ]
        );
        let label = remote_think_model_label(&models[0], url.as_deref());
        assert_eq!(label, "Qwen3.8-27B · ai-gateway.example.local");
        assert!(!label.contains("GB"));
        assert!(!label.contains("MB"));

        settings.openai_model = "gpt-oss-120b".into();
        let (_, deduped) = configured_remote_think_models(&settings, Some(&profile));
        assert_eq!(
            deduped,
            vec![
                "gpt-oss-120b",
                "Qwen3.8-27B",
                "Qwen/Qwen3.8-27B",
                "gemma-4-31B-it",
            ]
        );
    }

    #[test]
    fn local_presets_reenable_local_llama_server_and_require_it_for_matching() {
        for preset in [Preset::Balanced, Preset::Lightweight] {
            let mut settings = Settings {
                disable_local_llama_server: true,
                ..Settings::default()
            };
            settings
                .other
                .insert("disable_local_llama_server".into(), serde_json::json!(true));
            assert!(!preset.matches(&settings));

            let patch = preset.patch();
            assert_eq!(patch.disable_local_llama_server, Some(false));
            patch.apply(&mut settings);
            assert!(!settings.disable_local_llama_server);
            assert!(!settings.other.contains_key("disable_local_llama_server"));
            assert!(preset.matches(&settings));

            settings.disable_local_llama_server = true;
            assert!(!preset.matches(&settings));
        }
    }

    #[test]
    fn context_tokens_formatting_and_parsing_respect_separators_and_cursor() {
        assert_eq!(thousands_separator_for_locale("tr_TR.UTF-8"), '.');
        assert_eq!(thousands_separator_for_locale("de-DE"), '.');
        assert_eq!(thousands_separator_for_locale("en_US.UTF-8"), ',');

        assert_eq!(format_digits_with_separator("200000", '.'), "200.000");
        assert_eq!(format_digits_with_separator("65536", ','), "65,536");
        assert_eq!(format_digits_with_separator("512", '.'), "512");

        assert_eq!(
            format_context_tokens_editing_with_sep("200000", 6, '.'),
            ("200.000".to_string(), 7)
        );
        assert_eq!(
            format_context_tokens_editing_with_sep("2050.000", 3, '.'),
            ("2.050.000".to_string(), 4)
        );
        assert_eq!(
            format_context_tokens_editing_with_sep("200.000", 0, '.'),
            ("200.000".to_string(), 0)
        );

        assert_eq!(parse_context_tokens("200.000"), Some(200_000));
        assert_eq!(parse_context_tokens("200,000"), Some(200_000));
        assert_eq!(parse_context_tokens("  65536 "), Some(65_536));
        assert_eq!(parse_context_tokens("0"), None);
        assert_eq!(parse_context_tokens(""), None);
    }
}

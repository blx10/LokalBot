use crate::i18n::h_flex;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::calendar::{Calendar, CalendarEvent, CalendarState, Date};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use lokalbot_core::{ActionCorrection, Meeting, Transcript};
use uuid::Uuid;

use super::model::{MeetingAction, ReviewSpeaker};
use crate::state::{AppData, AppEvent, MeetingTab};
use crate::theme::{LbThemeExt as _, ty};
use crate::ui::Ico;

pub(crate) fn confirm_delete(
    data: Entity<AppData>,
    ids: Vec<Uuid>,
    window: &mut Window,
    cx: &mut App,
) {
    let recording = data.read(cx).recording.meeting().map(|meeting| meeting.id);
    let ids = super::model::deletable(ids, recording);
    if ids.is_empty() {
        return;
    }
    let title: SharedString = if ids.len() == 1 {
        lokalbot_i18n::tr("Delete 1 meeting?").into()
    } else {
        lokalbot_i18n::format("Delete {0} meetings?", &[("0", format!("{}", ids.len()))]).into()
    };
    window.open_dialog(cx, move |dialog, _, cx| {
        let lb = cx.lb().clone();
        let ids = ids.clone();
        let data = data.clone();
        dialog
            .w(px(440.))
            .title(
                div()
                    .text_size(ty::COLUMN_TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child(title.clone()),
            )
            .child(
                div()
                    .text_size(ty::BODY)
                    .text_color(lb.text_secondary)
                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                        "This permanently deletes the audio, transcript and summary files.",
                    ))),
            )
            .footer(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        crate::ui::controls::bordered("delete-cancel", lokalbot_i18n::tr("Cancel"))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("delete-confirm")
                            .danger()
                            .label(lokalbot_i18n::tr(
                                "Delete (removes recordings & transcripts)",
                            ))
                            .on_click(move |_, window, cx| {
                                let ids = ids.clone();
                                data.update(cx, |data, cx| {
                                    for id in ids {
                                        data.delete_meeting(id, cx);
                                    }
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

const OWNER_ME: &str = "Me";
const OWNER_UNRESOLVED: &str = "Unresolved speaker";

fn owner_choices(language: &str, suggestions: &[String]) -> Vec<(SharedString, String)> {
    let tr = |key: &'static str| lokalbot_i18n::translate(language, key);
    let mut choices = vec![(tr("You").into(), OWNER_ME.to_string())];
    choices.extend(
        suggestions
            .iter()
            .map(|name| (name.clone().into(), name.clone())),
    );
    choices.push((
        tr("Unresolved speaker").into(),
        OWNER_UNRESOLVED.to_string(),
    ));
    choices.push((tr("Unassigned").into(), String::new()));
    choices
}

fn owner_title(language: &str, owner: &str) -> SharedString {
    let tr = |key: &'static str| lokalbot_i18n::translate(language, key);
    let trimmed = owner.trim();
    if trimmed.is_empty() {
        tr("Unassigned").into()
    } else if trimmed.eq_ignore_ascii_case(OWNER_ME) {
        tr("You").into()
    } else if trimmed.eq_ignore_ascii_case(OWNER_UNRESOLVED) {
        tr("Unresolved speaker").into()
    } else {
        owner.to_string().into()
    }
}

pub(crate) struct CorrectionSheet {
    data: Entity<AppData>,
    meeting: Meeting,
    action: MeetingAction,
    suggestions: Vec<String>,
    text: Entity<InputState>,
    owner: Entity<InputState>,
    due: Entity<InputState>,
    resolve: Option<Entity<CalendarState>>,
    resolved_day: Option<chrono::NaiveDate>,
    error: Option<SharedString>,
    _subscriptions: Vec<gpui_kit::Subscription>,
}

impl CorrectionSheet {
    pub(crate) fn open(
        data: Entity<AppData>,
        meeting: Meeting,
        action: MeetingAction,
        speakers: &[ReviewSpeaker],
        window: &mut Window,
        cx: &mut App,
    ) {
        Self::open_sheet(data, meeting, action, speakers, None, window, cx)
    }

    pub(crate) fn open_with_date(
        data: Entity<AppData>,
        meeting: Meeting,
        action: MeetingAction,
        resolved: Option<chrono::NaiveDate>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let day = resolved.unwrap_or_else(|| chrono::Local::now().date_naive());
        Self::open_sheet(data, meeting, action, &[], Some(day), window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn open_sheet(
        data: Entity<AppData>,
        meeting: Meeting,
        action: MeetingAction,
        speakers: &[ReviewSpeaker],
        resolve_from: Option<chrono::NaiveDate>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let suggestions: Vec<String> = {
            let mut seen = Vec::<String>::new();
            for speaker in speakers.iter().filter(|s| s.is_named && !s.is_user) {
                if !seen.iter().any(|n| n.eq_ignore_ascii_case(&speaker.name)) {
                    seen.push(speaker.name.clone());
                }
            }
            seen
        };
        let sheet = cx.new(|cx| {
            let text = cx.new(|cx| InputState::new(window, cx).default_value(action.text.clone()));
            let owner = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(crate::i18n::placeholder("Owner", window, cx))
                    .default_value(action.owner.clone().unwrap_or_default())
            });
            let due = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(crate::i18n::placeholder("Due date as agreed", window, cx))
                    .default_value(action.due.clone().unwrap_or_default())
            });
            let resolve = resolve_from.map(|day| {
                cx.new(|cx| {
                    let mut calendar = CalendarState::new(window, cx);
                    calendar.set_date(Date::Single(Some(day)), window, cx);
                    calendar
                })
            });
            let subscriptions = resolve
                .iter()
                .map(|calendar| {
                    cx.subscribe_in(
                        calendar,
                        window,
                        |this: &mut Self, _, event: &CalendarEvent, _, cx| {
                            if let CalendarEvent::Selected(Date::Single(day)) = event {
                                this.resolved_day = *day;
                                cx.notify();
                            }
                        },
                    )
                })
                .collect();
            Self {
                data,
                meeting,
                action,
                suggestions,
                text,
                owner,
                due,
                resolve,
                resolved_day: resolve_from,
                error: None,
                _subscriptions: subscriptions,
            }
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(460.)).close_button(false).child(sheet.clone())
        });
    }

    fn use_resolved_date(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(day) = self.resolved_day else {
            return;
        };
        let value = day.format("%Y-%m-%d").to_string();
        self.due
            .update(cx, |input, cx| input.set_value(value, window, cx));
    }

    fn set_owner(&mut self, owner: &str, window: &mut Window, cx: &mut Context<Self>) {
        let owner = owner.to_string();
        self.owner
            .update(cx, |input, cx| input.set_value(owner, window, cx));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value().trim().to_string();
        let owner = self.owner.read(cx).value().trim().to_string();
        let due = self.due.read(cx).value().trim().to_string();
        let text_change =
            (!text.is_empty() && text != self.action.original_text && text != self.action.text)
                .then_some(text);
        let owner_change = (owner != self.action.owner.clone().unwrap_or_default()).then(|| {
            (!owner.is_empty() && owner != lokalbot_i18n::tr("Unassigned")).then_some(owner)
        });
        let due_change = (due != self.action.due.clone().unwrap_or_default())
            .then(|| (!due.is_empty()).then_some(due));
        if text_change.is_none() && owner_change.is_none() && due_change.is_none() {
            window.close_dialog(cx);
            return;
        }
        let library = self.data.read(cx).library.clone();
        let meeting = self.meeting.clone();
        let action_id = self.action.id.clone();
        let data = self.data.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    library.correct_action(
                        &meeting,
                        &action_id,
                        ActionCorrection {
                            text: text_change,
                            owner: owner_change,
                            due: due_change,
                        },
                    )
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    data.update(cx, |data, cx| data.mark_library_changed(cx));
                    window.close_dialog(cx);
                }
                Err(err) => {
                    this.error = Some(
                        lokalbot_i18n::format(
                            "The correction could not be saved. {err}",
                            &[("err", format!("{:#}", err))],
                        )
                        .into(),
                    );
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for CorrectionSheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let owner_label = owner_title(lokalbot_i18n::current().code, &self.owner.read(cx).value());
        let suggestions = self.suggestions.clone();
        let sheet = cx.entity().downgrade();
        let label = |text: &'static str| {
            div()
                .text_size(ty::SECONDARY)
                .font_weight(FontWeight::MEDIUM)
                .text_color(lb.text_secondary)
                .child(text)
        };
        v_flex()
            .gap(px(14.))
            .child(
                div()
                    .text_size(ty::QUESTION)
                    .font_weight(FontWeight::BOLD)
                    .text_color(lb.text)
                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                        "Correct action details",
                    ))),
            )
            .child(
                v_flex()
                    .gap(px(6.))
                    .child(label(lokalbot_i18n::tr("Corrected wording")))
                    .child(Input::new(&self.text)),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(div().flex_1().child(label(lokalbot_i18n::tr("Owner"))))
                    .child(
                        Button::new("correction-owner-menu")
                            .outline()
                            .small()
                            .label(owner_label)
                            .dropdown_caret(true)
                            .dropdown_menu(move |mut menu, _, _| {
                                let choices =
                                    owner_choices(lokalbot_i18n::current().code, &suggestions);
                                for (label, value) in choices {
                                    let sheet = sheet.clone();
                                    menu = menu.item(PopupMenuItem::new(label).on_click(
                                        move |_: &gpui_kit::ClickEvent,
                                              window: &mut Window,
                                              cx: &mut App| {
                                            let _ = sheet.update(cx, |this, cx| {
                                                this.set_owner(&value, window, cx)
                                            });
                                        },
                                    ));
                                }
                                menu
                            }),
                    ),
            )
            .child(Input::new(&self.owner))
            .child(
                v_flex()
                    .gap(px(6.))
                    .child(label(lokalbot_i18n::tr("Due date as agreed")))
                    .child(Input::new(&self.due)),
            )
            .when_some(self.resolve.clone(), |this, calendar| {
                let picked = self
                    .resolved_day
                    .map(|d| {
                        d.format_localized(
                            lokalbot_i18n::date_pattern("%b %-d, %Y"),
                            lokalbot_i18n::date_locale(),
                        )
                        .to_string()
                    })
                    .unwrap_or_else(|| lokalbot_i18n::tr("Select date").to_string());
                this.child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .child(label(lokalbot_i18n::tr("Resolve date"))),
                        )
                        .child(
                            Popover::new("correction-resolve-date")
                                .trigger(
                                    Button::new("correction-resolve-button")
                                        .outline()
                                        .small()
                                        .icon(Icon::new(Ico::Calendar))
                                        .label(picked),
                                )
                                .content(move |_, _, _| {
                                    Calendar::new(&calendar)
                                        .small()
                                        .first_day_of_week(lokalbot_i18n::first_weekday())
                                }),
                        )
                        .child(
                            Button::new("correction-use-date")
                                .outline()
                                .small()
                                .label(lokalbot_i18n::tr("Use date"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.use_resolved_date(window, cx)
                                })),
                        ),
                )
            })
            .child(
                div()
                    .text_size(ty::SECONDARY)
                    .text_color(lb.text_secondary)
                    .child(crate::ui::text::paragraph(if self.resolve.is_some() {
                        lokalbot_i18n::tr(
                            "The original action, due phrase and citations stay available.",
                        )
                    } else {
                        lokalbot_i18n::tr(
                            "This correction is stored separately from the extracted source.",
                        )
                    })),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.attention_text)
                        .child(error),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        crate::ui::controls::bordered(
                            "correction-cancel",
                            lokalbot_i18n::tr("Cancel"),
                        )
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }),
                    )
                    .child(
                        Button::new("correction-save")
                            .primary()
                            .label(lokalbot_i18n::tr("Save correction"))
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

pub(crate) struct NameSpeakerSheet {
    data: Entity<AppData>,
    meeting: Meeting,
    transcript: Transcript,
    speaker: ReviewSpeaker,
    name: Entity<InputState>,
    pub(super) suggestions: super::speaker_suggestions::SpeakerSuggestions,
    error: Option<SharedString>,
    pub(super) identity: Option<lokalbot_core::voice::IdentityState>,
    pub(super) remembered_profiles: Vec<lokalbot_core::voice::VoiceProfile>,
    pub(super) live_voice_suggestions: Vec<lokalbot_core::voice::NameMatch>,
    pub(super) notice: Option<String>,
    pub(super) profile_id: Option<uuid::Uuid>,
    ad_results: Vec<lokalbot_platform::directory::AdPerson>,
    ad_query: String,
    ad_selected: Option<lokalbot_platform::directory::AdPerson>,
    ad_task: Option<gpui_kit::Task<()>>,
    ignored: bool,
    scroll: gpui_kit::ScrollHandle,
    pub(super) busy: bool,
    pub(super) page: gpui_kit::WeakEntity<super::MeetingsPage>,
}

impl NameSpeakerSheet {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open(
        data: Entity<AppData>,
        meeting: Meeting,
        transcript: Transcript,
        speaker: ReviewSpeaker,
        identity: Option<lokalbot_core::voice::IdentityState>,
        remembered_profiles: Vec<lokalbot_core::voice::VoiceProfile>,
        live_voice_suggestions: Vec<lokalbot_core::voice::NameMatch>,
        notice: Option<String>,
        page: gpui_kit::WeakEntity<super::MeetingsPage>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let current = transcript
            .speaker_aliases
            .get(&speaker.key)
            .cloned()
            .unwrap_or_default();
        let folder = data.read(cx).library.meeting_dir(&meeting);
        let ignored = lokalbot_core::ignored_speakers::load(&folder).contains(&speaker.key);
        let sheet = cx.new(|cx| {
            let name = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(crate::i18n::placeholder("Name this speaker", window, cx))
                    .default_value(current)
            });
            let suggestions = super::speaker_suggestions::SpeakerSuggestions::new(
                &meeting,
                &transcript,
                &speaker.key,
            );
            cx.subscribe_in(
                &name,
                window,
                |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let typed = input.read(cx).value().to_string();
                        this.suggestions.query = typed.clone();
                        this.refresh_ad(&typed, window, cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let name = input.read(cx).value().to_string();
                        if let Some(index) = this.suggestions.return_choice(&name) {
                            this.choose_suggestion(index, window, cx);
                        } else if !name.trim().is_empty() {
                            this.save(Some(name), window, cx);
                        }
                    }
                    _ => {}
                },
            )
            .detach();
            Self {
                data,
                meeting,
                transcript,
                speaker,
                name,
                suggestions,
                error: None,
                identity,
                remembered_profiles,
                live_voice_suggestions,
                notice,
                profile_id: None,
                ad_results: Vec::new(),
                ad_query: String::new(),
                ad_selected: None,
                ad_task: None,
                ignored,
                scroll: gpui_kit::ScrollHandle::new(),
                busy: false,
                page,
            }
        });
        let focus = sheet.read(cx).name.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(560.)).close_button(false).child(sheet.clone())
        });
        focus.update(cx, |input, cx| input.focus(window, cx));
    }

    fn save(&mut self, alias: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        use lokalbot_core::voice::{Choice, DecisionAction};
        let alias = alias.filter(|a| !a.trim().is_empty());
        if let Some(name) = &alias
            && lokalbot_core::voice::safe_name(name, &|text| {
                lokalbot_ai::sanitize::redaction(text).1 > 0
            })
            .is_none()
        {
            self.error = Some(
                lokalbot_i18n::tr("Enter a person's name, not an address, link or secret.").into(),
            );
            cx.notify();
            return;
        }
        let action = if alias.is_some() {
            DecisionAction::Assign
        } else {
            DecisionAction::Reset
        };
        let mut choice = Choice::new(&self.speaker.key, alias, action);
        choice.calendar_identity_id = self.suggestions.identity_for_save();
        let chosen = self.profile_id.take();
        choice.profile_id = chosen.filter(|profile| {
            self.matching_profile_name(*profile)
                .is_some_and(|name| Some(&name) == choice.name.as_ref())
        });
        if let Some(ad) = &self.ad_selected
            && choice.name.as_deref().is_some_and(|name| {
                lokalbot_core::voice::name_key(name)
                    == lokalbot_core::voice::name_key(&ad.display_name)
            })
        {
            choice.ad_object_guid = ad.object_guid.clone();
            choice.ad_distinguished_name = ad.distinguished_name.clone();
            choice.ad_user_principal_name = ad.user_principal_name.clone();
        }
        choice.expected_revision = self.identity.as_ref().map(|state| state.revision);
        self.perform(choice, window, cx);
    }

    pub(super) fn perform(
        &mut self,
        choice: lokalbot_core::voice::Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let library = self.data.read(cx).library.clone();
        let meeting = self.meeting.clone();
        let transcript = self.transcript.clone();
        let data = self.data.clone();
        let closes = choice.action.changes_attribution();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let saved = lokalbot_engine::voice::save_choice(
                        &library,
                        &choice,
                        &meeting,
                        &transcript,
                    )?;
                    let memory = lokalbot_engine::voice::memory(&library);
                    anyhow::Ok((
                        saved,
                        memory.state(&meeting).ok(),
                        memory.notice_for(meeting.id),
                    ))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok((saved, identity, notice)) => {
                        this.transcript = saved;
                        this.identity = identity;
                        this.notice = notice;
                        data.update(cx, |data, cx| {
                            data.mark_library_changed(cx);
                            if closes {
                                data.request(crate::state::AppEvent::LearnSpeakerVoices, cx);
                            }
                        });
                        if closes {
                            window.close_dialog(cx);
                        }
                    }
                    Err(err) => {
                        this.error = Some(
                            lokalbot_i18n::format(
                                "Could not save speaker name: {err}",
                                &[("err", format!("{err:#}"))],
                            )
                            .into(),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_ignored(&mut self, ignored: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let folder = self.data.read(cx).library.meeting_dir(&self.meeting);
        let speaker_key = self.speaker.key.clone();
        let data = self.data.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    lokalbot_core::ignored_speakers::set_ignored(&folder, &speaker_key, ignored)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        this.ignored = ignored;
                        data.update(cx, |data, cx| data.mark_library_changed(cx));
                        window.close_dialog(cx);
                    }
                    Err(err) => {
                        this.error = Some(format!("{err:#}").into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn speaker_key(&self) -> &str {
        &self.speaker.key
    }

    pub(super) fn speaker_identity_facts(&self) -> (bool, bool) {
        let key = &self.speaker.key;
        let from_microphone = self.transcript.segments.iter().any(|segment| {
            Transcript::canonical_speaker_key(&segment.speaker) == *key
                && Transcript::resolved_attribution(segment).source
                    == lokalbot_core::AttributionSource::Microphone
        });
        (
            self.transcript.can_confirm_speaker(key),
            self.speaker.is_user && from_microphone,
        )
    }

    pub(super) fn typed_name(&self, cx: &App) -> Option<String> {
        Some(self.name.read(cx).value().trim().to_string()).filter(|name| !name.is_empty())
    }

    pub(super) fn fill_name(
        &mut self,
        name: String,
        profile_id: Option<uuid::Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profile_id = profile_id;
        self.ad_selected = None;
        self.suggestions.selected = None;
        self.suggestions.query.clear();
        self.name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        cx.notify();
    }

    pub(super) fn delete_evidence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let library = self.data.read(cx).library.clone();
        let meeting = self.meeting.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let memory = lokalbot_engine::voice::memory(&library);
                    memory.delete_evidence(&meeting)?;
                    anyhow::Ok(memory.state(&meeting).ok())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(identity) => this.identity = identity,
                    Err(err) => this.notice = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl NameSpeakerSheet {
    pub(super) fn choose_suggestion(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(choice) = self.suggestions.choices.get(index) else {
            return;
        };
        let name = choice.name.clone().unwrap_or_default();
        self.suggestions.selected = choice.calendar.as_ref().map(|guest| guest.id.clone());
        self.suggestions.query.clear();
        self.profile_id = None;
        self.ad_selected = None;
        self.name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        cx.notify();
    }

    pub(super) fn voice_matches(&self) -> Vec<lokalbot_core::voice::NameMatch> {
        let mut combined = self.live_voice_suggestions.clone();
        if let Some(offered) = self
            .identity
            .as_ref()
            .and_then(|state| state.suggestions.get(&self.speaker.key))
        {
            for item in offered {
                let duplicate = combined.iter().any(|existing| {
                    (existing.profile_id.is_some() && existing.profile_id == item.profile_id)
                        || existing.name.eq_ignore_ascii_case(&item.name)
                });
                if !duplicate {
                    combined.push(item.clone());
                }
            }
        }
        combined
    }

    fn matching_profile_name(&self, profile: uuid::Uuid) -> Option<String> {
        self.identity
            .as_ref()
            .and_then(|state| state.suggestions.get(&self.speaker.key))
            .and_then(|offered| offered.iter().find(|m| m.profile_id == Some(profile)))
            .map(|m| m.name.clone())
            .or_else(|| {
                self.live_voice_suggestions
                    .iter()
                    .find(|m| m.profile_id == Some(profile))
                    .map(|m| m.name.clone())
            })
            .or_else(|| {
                self.remembered_profiles
                    .iter()
                    .find(|p| p.id == profile)
                    .map(|p| p.name.clone())
            })
    }

    fn filtered_remembered_profiles(
        &self,
        voice_matches: &[lokalbot_core::voice::NameMatch],
        query: &str,
    ) -> Vec<lokalbot_core::voice::VoiceProfile> {
        let trimmed = query.trim().to_lowercase();
        let mut profiles: Vec<_> = self
            .remembered_profiles
            .iter()
            .filter(|person| {
                let in_voice_matches = voice_matches.iter().any(|m| {
                    m.profile_id == Some(person.id)
                        || m.name.eq_ignore_ascii_case(person.name.trim())
                });
                if trimmed.is_empty() {
                    !in_voice_matches
                } else {
                    person.name.to_lowercase().contains(&trimmed)
                }
            })
            .cloned()
            .collect();
        profiles.sort_by(|a, b| {
            let a_latest = a.contributions.iter().map(|c| c.confirmed_at).max();
            let b_latest = b.contributions.iter().map(|c| c.confirmed_at).max();
            b_latest
                .cmp(&a_latest)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        profiles.truncate(8);
        profiles
    }

    fn render_voice_matches(
        &self,
        matches: &[lokalbot_core::voice::NameMatch],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if matches.is_empty() {
            return None;
        }
        let lb = cx.lb().clone();
        let mut row = h_flex().flex_wrap().gap(px(6.));
        for (ix, item) in matches.iter().enumerate() {
            let percent = super::presentation::NamingDraft::similarity_percent(item);
            let label = format!("{} · {percent}%", item.name);
            let name = item.name.clone();
            let profile_id = item.profile_id;
            let selected = profile_id.is_some() && self.profile_id == profile_id;
            let mut button = Button::new(("speaker-voice-match", ix))
                .small()
                .label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.fill_name(name.clone(), profile_id, window, cx);
                }));
            button = if selected {
                button.primary()
            } else {
                button.outline()
            };
            row = row.child(button);
        }
        Some(
            v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(ty::SECONDARY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(lb.text)
                        .child(lokalbot_i18n::tr("Similar Voices")),
                )
                .child(row)
                .into_any_element(),
        )
    }

    fn render_remembered_profiles(
        &self,
        profiles: &[lokalbot_core::voice::VoiceProfile],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if profiles.is_empty() {
            return None;
        }
        let lb = cx.lb().clone();
        let mut row = h_flex().flex_wrap().gap(px(6.));
        for (ix, person) in profiles.iter().enumerate() {
            let name = person.name.clone();
            let profile_id = person.id;
            let selected = self.profile_id == Some(profile_id);
            let mut button = Button::new(("speaker-remembered", ix))
                .small()
                .label(person.name.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.fill_name(name.clone(), Some(profile_id), window, cx);
                }));
            button = if selected {
                button.primary()
            } else {
                button.ghost()
            };
            row = row.child(button);
        }
        Some(
            v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(ty::SECONDARY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(lb.text)
                        .child(lokalbot_i18n::tr("Remembered People")),
                )
                .child(row)
                .into_any_element(),
        )
    }

    fn refresh_ad(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        let query = raw.trim().to_string();
        if self.ad_selected.as_ref().is_some_and(|ad| {
            lokalbot_core::voice::name_key(&ad.display_name)
                != lokalbot_core::voice::name_key(&query)
        }) {
            self.ad_selected = None;
        }
        if !self.data.read(cx).settings.ad_directory_enabled || query.chars().count() < 3 {
            self.ad_query.clear();
            self.ad_results.clear();
            self.ad_task = None;
            return;
        }
        if self.ad_query == query {
            return;
        }
        self.ad_query = query.clone();
        let expected = query.clone();
        self.ad_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
            let found = cx
                .background_spawn(async move {
                    lokalbot_platform::directory::search_ad_people(&query, 8)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.ad_query == expected {
                    this.ad_results = found;
                    cx.notify();
                }
            });
        }));
    }

    fn render_ad_results(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.ad_results.is_empty() || self.ad_query.chars().count() < 3 {
            return None;
        }
        let lb = cx.lb().clone();
        let mut row = h_flex().flex_wrap().gap(px(6.));
        for (ix, person) in self.ad_results.iter().enumerate() {
            let label = match &person.user_principal_name {
                Some(upn) => format!("{} ({upn})", person.display_name),
                None => person.display_name.clone(),
            };
            let selected = self.ad_selected.as_ref() == Some(person);
            let chosen = person.clone();
            let mut button = Button::new(("speaker-ad-match", ix))
                .small()
                .label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.fill_name(chosen.display_name.clone(), None, window, cx);
                    this.ad_selected = Some(chosen.clone());
                    this.ad_query = chosen.display_name.clone();
                    cx.notify();
                }));
            button = if selected {
                button.primary()
            } else {
                button.outline()
            };
            row = row.child(button);
        }
        Some(
            v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(ty::SECONDARY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(lb.text)
                        .child(lokalbot_i18n::tr("Active Directory")),
                )
                .child(
                    div()
                        .id("speaker-ad-list")
                        .max_h(px(140.))
                        .overflow_y_scroll()
                        .child(row),
                )
                .into_any_element(),
        )
    }
}

impl Render for NameSpeakerSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let typed = self.name.read(cx).value().to_string();
        let voice_matches = self.voice_matches();
        let remembered = self.filtered_remembered_profiles(&voice_matches, &typed);
        let body_max_h = (window.viewport_size().height - px(240.)).clamp(px(240.), px(520.));
        let body = v_flex()
            .flex_none()
            .w_full()
            .gap(px(14.))
            .pb(px(8.))
            .child(match &self.speaker.sample {
                Some((start, text)) => v_flex()
                    .gap(px(4.))
                    .p(px(12.))
                    .rounded(px(10.))
                    .bg(lb.group_fill)
                    .border_1()
                    .border_color(lb.group_stroke)
                    .child(div().text_size(ty::BODY).text_color(lb.text).child(format!("“{text}”")))
                    .child(
                        div()
                            .text_size(ty::CAPTION)
                            .text_color(lb.text_secondary)
                            .child(lokalbot_core::time::stamp(*start)),
                    )
                    .into_any_element(),
                None => div()
                    .text_size(ty::SECONDARY)
                    .text_color(lb.text_secondary)
                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr("No clear voice excerpt available. Check the transcript before confirming this speaker.")))
                    .into_any_element(),
            })
            .child(
                v_flex()
                    .gap(px(6.))
                    .child(div().text_size(ty::SECONDARY).text_color(lb.text_secondary).child(crate::ui::text::paragraph(lokalbot_i18n::tr("Name"))))
                    .child(Input::new(&self.name)),
            )
            .children(self.render_ad_results(cx))
            .children(self.render_voice_matches(&voice_matches, cx))
            .children(self.render_remembered_profiles(&remembered, cx))
            .children(self.suggestions.render(&typed, cx))
            .child(self.render_identity_review(cx))
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_start()
                    .child(crate::ui::icon(crate::ui::Ico::ShieldCheck, px(14.), lb.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .text_size(ty::CAPTION)
                            .text_color(lb.text_secondary)
                            .child(crate::ui::text::paragraph(lokalbot_i18n::tr("Names you save also teach LokalBot this voice, so it can suggest the person in later meetings. Voices stay encrypted on this computer."))),
                    ),
            )
            .when_some(self.notice.clone(), |this, notice| {
                this.child(div().text_size(ty::SECONDARY).text_color(lb.text_secondary).child(lokalbot_i18n::tr(&notice).to_string()))
            })
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_size(ty::SECONDARY).text_color(lb.attention_text).child(error))
            });
        v_flex()
            .gap(px(12.))
            .child(div().text_size(ty::QUESTION).font_weight(FontWeight::BOLD).text_color(lb.text).child(crate::ui::text::paragraph(lokalbot_i18n::tr("Name Speaker"))))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        div()
                            .id("name-speaker-body")
                            .w_full()
                            .max_h(body_max_h)
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .pr(px(12.))
                            .child(body),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("speaker-unidentified")
                            .ghost()
                            .label(lokalbot_i18n::tr("Leave Unidentified"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.save(None, window, cx))),
                    )
                    .child(
                        Button::new("speaker-ignore")
                            .ghost()
                            .label(if self.ignored {
                                lokalbot_i18n::tr("Restore")
                            } else {
                                lokalbot_i18n::tr("Ignore")
                            })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = !this.ignored;
                                this.set_ignored(next, window, cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(crate::ui::controls::bordered("speaker-cancel", lokalbot_i18n::tr("Cancel")).on_click(|_, window, cx| {
                        window.close_dialog(cx);
                    }))
                    .child(
                        Button::new("speaker-save").primary().label(lokalbot_i18n::tr("Save")).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| {
                            let name = this.name.read(cx).value().to_string();
                            this.save(Some(name), window, cx)
                        })),
                    ),
            )
    }
}

pub(crate) struct MergeSheet {
    data: Entity<AppData>,
    meetings: Vec<Meeting>,
    title: Entity<InputState>,
    has_transcript: bool,
    summarize: bool,
    working: bool,
    error: Option<SharedString>,
}

impl MergeSheet {
    pub(crate) fn open(
        data: Entity<AppData>,
        mut meetings: Vec<Meeting>,
        window: &mut Window,
        cx: &mut App,
    ) {
        meetings.sort_by_key(|m| m.started_at);
        let library = data.read(cx).library.clone();
        let has_transcript = meetings.iter().any(|m| {
            library
                .meeting_dir(m)
                .join(lokalbot_core::library::TRANSCRIPT_FILE)
                .is_file()
        });
        let first = meetings
            .first()
            .map(|m| m.display_title())
            .unwrap_or_default();
        let sheet = cx.new(|cx| Self {
            title: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(crate::i18n::placeholder("Merged meeting", window, cx))
                    .default_value(first)
            }),
            data,
            meetings,
            has_transcript,
            summarize: has_transcript,
            working: false,
            error: None,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(560.)).close_button(false).child(sheet.clone())
        });
    }

    fn merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let busy = self
            .meetings
            .iter()
            .find(|m| self.data.read(cx).is_processing(m.id));
        if let Some(meeting) = busy {
            self.error = Some(
                lokalbot_core::merge::MergeError::ProcessingInProgress(meeting.display_title())
                    .localized()
                    .into(),
            );
            cx.notify();
            return;
        }
        self.working = true;
        self.error = None;
        cx.notify();
        let library = self.data.read(cx).library.clone();
        let meetings = self.meetings.clone();
        let title = self.title.read(cx).value().to_string();
        let summarize = self.summarize && self.has_transcript;
        let data = self.data.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    lokalbot_engine::library_ops::merge_meetings(&library, &meetings, &title)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(merged) => {
                    data.update(cx, |data, cx| {
                        if summarize {
                            data.request(
                                AppEvent::ProcessMeeting {
                                    meeting_id: merged.meeting.id,
                                    transcribe: !merged.transcript_coverage_complete,
                                    summarize: true,
                                },
                                cx,
                            );
                        }
                        data.reload(cx);
                        data.open_meeting(merged.meeting.id, MeetingTab::Summary, None, cx);
                    });
                    window.close_dialog(cx);
                }
                Err(err) => {
                    this.working = false;
                    this.error = Some(err.localized().into());
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for MergeSheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let count = self.meetings.len().to_string();
        let total: f64 = self
            .meetings
            .iter()
            .map(|m| {
                let raw = m.duration_seconds();
                m.valid_content_range()
                    .map_or(raw, |r| r.end.min(raw) - r.start.min(raw))
            })
            .sum();
        let label = |text: &str| {
            div()
                .text_size(ty::SECONDARY)
                .font_weight(FontWeight::MEDIUM)
                .text_color(lb.text_secondary)
                .child(crate::ui::text::paragraph(text.to_string()))
        };
        let sources = self.meetings.iter().enumerate().map(|(index, meeting)| {
            h_flex()
                .gap(px(10.))
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .size(px(22.))
                        .rounded_full()
                        .bg(lb.accent_fill.opacity(0.14))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(ty::CAPTION)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(lb.accent_text)
                        .child((index + 1).to_string()),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(ty::BODY)
                                .text_color(lb.text)
                                .child(meeting.display_title()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(ty::CAPTION)
                                .text_color(lb.text_secondary)
                                .child(format!(
                                    "{} · {}",
                                    crate::state::day_label(meeting.started_at),
                                    super::model::row_detail(meeting, false)
                                )),
                        ),
                )
        });
        let summarize = self.summarize;
        v_flex()
            .gap(px(14.))
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(crate::ui::icon_tile(crate::ui::Ico::Group, lb.accent_fill, px(32.)))
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(ty::QUESTION)
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(lb.text)
                                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                                        "Merge meetings",
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(ty::SECONDARY)
                                    .text_color(lb.text_secondary)
                                    .child(crate::ui::text::paragraph(lokalbot_i18n::format(
                                        "Create one reviewable timeline from {count} recordings.",
                                        &[("count", count.clone())],
                                    ))),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(6.))
                    .child(label(lokalbot_i18n::tr("New meeting name")))
                    .child(Input::new(&self.title)),
            )
            .child(
                v_flex()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .justify_between()
                            .child(label(lokalbot_i18n::tr("Sources")))
                            .child(
                                div()
                                    .text_size(ty::CAPTION)
                                    .text_color(lb.text_secondary)
                                    .child(lokalbot_i18n::format(
                                        "{count} recordings · {duration}",
                                        &[
                                            ("count", count),
                                            (
                                                "duration",
                                                lokalbot_core::time::meeting_duration_label(total),
                                            ),
                                        ],
                                    )),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap(px(8.))
                            .p(px(12.))
                            .rounded(px(10.))
                            .bg(lb.group_fill)
                            .border_1()
                            .border_color(lb.group_stroke)
                            .children(sources),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(ty::BODY)
                                    .text_color(lb.text)
                                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                                        "Generate a fresh combined summary",
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(ty::CAPTION)
                                    .text_color(lb.text_secondary)
                                    .child(crate::ui::text::paragraph(if self.has_transcript {
                                        lokalbot_i18n::tr(
                                            "Runs on the merged transcript after the new meeting is created.",
                                        )
                                    } else {
                                        lokalbot_i18n::tr(
                                            "No source transcript is available, so there is nothing to summarize yet.",
                                        )
                                    })),
                            ),
                    )
                    .child(
                        gpui_kit::component::switch::Switch::new("merge-summarize")
                            .checked(summarize && self.has_transcript)
                            .disabled(!self.has_transcript)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.summarize = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_start()
                    .child(crate::ui::icon(crate::ui::Ico::ShieldCheck, px(14.), lb.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(ty::CAPTION)
                            .text_color(lb.text_secondary)
                            .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                                "Original audio, transcripts, summaries, and speaker decisions stay preserved in their source folders. After the merge, those source rows are folded into one meeting, and each speaker keeps a source label so identities do not get mixed automatically.",
                            ))),
                    ),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.attention_text)
                        .child(crate::ui::text::paragraph(error)),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .justify_end()
                    .child(
                        crate::ui::controls::bordered("merge-cancel", lokalbot_i18n::tr("Cancel"))
                            .disabled(self.working)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(if self.working {
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(gpui_kit::component::spinner::Spinner::new().small())
                            .child(lokalbot_i18n::tr("Building merged meeting…"))
                            .into_any_element()
                    } else {
                        Button::new("merge-confirm")
                            .primary()
                            .label(lokalbot_i18n::tr("Merge meetings"))
                            .on_click(cx.listener(|this, _, window, cx| this.merge(window, cx)))
                            .into_any_element()
                    }),
            )
    }
}

pub(crate) fn confirm_undo_merge(
    data: Entity<AppData>,
    meeting: &Meeting,
    window: &mut Window,
    cx: &mut App,
) {
    let id = meeting.id;
    let count = meeting
        .merged_source_meeting_ids
        .as_ref()
        .map_or(0, |ids| ids.len())
        .to_string();
    window.open_dialog(cx, move |dialog, _, cx| {
        let lb = cx.lb().clone();
        let data = data.clone();
        dialog
            .w(px(440.))
            .title(
                div()
                    .text_size(ty::COLUMN_TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child(lokalbot_i18n::tr("Undo this merge?")),
            )
            .child(
                div()
                    .text_size(ty::BODY)
                    .text_color(lb.text_secondary)
                    .child(crate::ui::text::paragraph(lokalbot_i18n::format(
                        "Remove this merged meeting and restore {count} original meetings? Their source folders will stay intact.",
                        &[("count", count.clone())],
                    ))),
            )
            .footer(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        crate::ui::controls::bordered("undo-merge-cancel", lokalbot_i18n::tr("Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("undo-merge-confirm")
                            .danger()
                            .label(lokalbot_i18n::tr("Undo merge"))
                            .on_click(move |_, window, cx| {
                                data.update(cx, |data, cx| data.undo_merge(id, cx));
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

pub(crate) struct BoundarySheet {
    data: Entity<AppData>,
    meeting: Meeting,
    start: Entity<InputState>,
    end: Entity<InputState>,
    working: bool,
    error: Option<SharedString>,
}

fn parse_seconds(raw: &str) -> Option<f64> {
    let raw = raw.trim().replace(',', ".");
    raw.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .or_else(|| lokalbot_core::time::parse_stamp(&raw))
}

fn seconds_text(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl BoundarySheet {
    pub(crate) fn open(data: Entity<AppData>, meeting: Meeting, window: &mut Window, cx: &mut App) {
        let duration = meeting.duration_seconds();
        let range = meeting.valid_content_range();
        let start = range.map_or(0.0, |r| r.start);
        let end = range.map_or(duration, |r| r.end);
        let sheet = cx.new(|cx| Self {
            start: cx.new(|cx| InputState::new(window, cx).default_value(seconds_text(start))),
            end: cx.new(|cx| InputState::new(window, cx).default_value(seconds_text(end))),
            data,
            meeting,
            working: false,
            error: None,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(480.)).close_button(false).child(sheet.clone())
        });
    }

    fn range(&self, cx: &App) -> Option<lokalbot_core::ContentRange> {
        let start = parse_seconds(&self.start.read(cx).value())?;
        let end = parse_seconds(&self.end.read(cx).value())?;
        Some(lokalbot_core::ContentRange { start, end }).filter(|r| r.is_valid())
    }

    fn use_full_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let end = seconds_text(self.meeting.duration_seconds());
        self.start
            .update(cx, |input, cx| input.set_value("0", window, cx));
        self.end
            .update(cx, |input, cx| input.set_value(end, window, cx));
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(range) = self.range(cx) else { return };
        if self.data.read(cx).is_processing(self.meeting.id) {
            self.error = Some(
                lokalbot_i18n::tr(
                    "Wait for meeting processing to finish before changing its boundaries.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        self.working = true;
        self.error = None;
        cx.notify();
        let library = self.data.read(cx).library.clone();
        let meeting = self.meeting.clone();
        let data = self.data.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    lokalbot_engine::library_ops::set_meeting_boundaries(&library, &meeting, range)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(updated) => {
                    data.update(cx, |data, cx| {
                        data.request(
                            AppEvent::ProcessMeeting {
                                meeting_id: updated.id,
                                transcribe: true,
                                summarize: true,
                            },
                            cx,
                        );
                        data.reload(cx);
                    });
                    window.close_dialog(cx);
                }
                Err(err) => {
                    this.working = false;
                    this.error = Some(if err.is::<lokalbot_core::library::BoundaryError>() {
                        lokalbot_i18n::tr(
                            "Choose a start and end within the recorded audio, with the end after the start.",
                        )
                        .into()
                    } else {
                        lokalbot_i18n::format(
                            "The boundaries could not be saved. {err}",
                            &[("err", format!("{err:#}"))],
                        )
                        .into()
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for BoundarySheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let valid = self.range(cx).is_some();
        let field = |label: &str, input: &Entity<InputState>| {
            v_flex()
                .flex_1()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(ty::SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(lb.text_secondary)
                        .child(crate::ui::text::paragraph(label.to_string())),
                )
                .child(Input::new(input))
        };
        v_flex()
            .gap(px(14.))
            .child(
                div()
                    .text_size(ty::QUESTION)
                    .font_weight(FontWeight::BOLD)
                    .text_color(lb.text)
                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr("Meeting boundaries"))),
            )
            .child(
                div()
                    .text_size(ty::BODY)
                    .text_color(lb.text_secondary)
                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                        "Keep the part that belongs to this meeting. Transcripts, summaries, and search will be rebuilt. The full audio stays available for playback.",
                    ))),
            )
            .child(
                h_flex()
                    .gap(px(12.))
                    .child(field(lokalbot_i18n::tr("Start (seconds)"), &self.start))
                    .child(field(lokalbot_i18n::tr("End (seconds)"), &self.end)),
            )
            .child(
                div()
                    .text_size(ty::CAPTION)
                    .text_color(lb.text_secondary)
                    .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                        "Use the original playback timeline; for example, 2:30 is 150 seconds.",
                    ))),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.attention_text)
                        .child(crate::ui::text::paragraph(error)),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("boundaries-full")
                            .ghost()
                            .label(lokalbot_i18n::tr("Use full recording"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.use_full_recording(window, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        crate::ui::controls::bordered("boundaries-cancel", lokalbot_i18n::tr("Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("boundaries-save")
                            .primary()
                            .label(lokalbot_i18n::tr("Save & rebuild"))
                            .disabled(!valid || self.working)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

pub(crate) struct RenameMeetingSheet {
    data: Entity<AppData>,
    meeting: Meeting,
    title: Entity<InputState>,
    working: bool,
    error: Option<SharedString>,
    _subscription: gpui_kit::Subscription,
}

impl RenameMeetingSheet {
    pub(crate) fn open(
        data: Entity<AppData>,
        meeting: Meeting,
        window: &mut Window,
        cx: &mut App,
    ) {
        let current = meeting.display_title();
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::i18n::placeholder("Meeting title", window, cx))
                .default_value(current)
        });
        let sheet = cx.new(|cx| {
            let subscription = cx.subscribe_in(&title, window, |this: &mut Self, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save(window, cx);
                }
            });
            Self {
                data,
                meeting,
                title,
                working: false,
                error: None,
                _subscription: subscription,
            }
        });
        let focus = sheet.read(cx).title.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(460.)).close_button(false).child(sheet.clone())
        });
        focus.update(cx, |input, cx| input.focus(window, cx));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let next = self.title.read(cx).value().trim().to_string();
        if next.is_empty() {
            self.error = Some("Meeting title cannot be empty.".into());
            cx.notify();
            return;
        }
        self.working = true;
        self.error = None;
        cx.notify();
        let library = self.data.read(cx).library.clone();
        let meeting = self.meeting.clone();
        let data = self.data.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    lokalbot_engine::library_ops::rename_meeting(&library, &meeting, &next)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(updated) => {
                    data.update(cx, |data, cx| {
                        data.reload(cx);
                        data.show_message(
                            format!("Meeting renamed to \"{}\".", updated.display_title()),
                            cx,
                        );
                    });
                    window.close_dialog(cx);
                }
                Err(err) => {
                    this.working = false;
                    this.error = Some(err.to_string().into());
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for RenameMeetingSheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let empty = self.title.read(cx).value().trim().is_empty();
        v_flex()
            .gap(px(14.))
            .child(
                div()
                    .text_size(ty::QUESTION)
                    .font_weight(FontWeight::BOLD)
                    .text_color(lb.text)
                    .child("Rename meeting"),
            )
            .child(
                v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child("Meeting title"),
                    )
                    .child(Input::new(&self.title)),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.attention_text)
                        .child(crate::ui::text::paragraph(error)),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .justify_end()
                    .child(
                        crate::ui::controls::bordered(
                            "rename-meeting-cancel",
                            lokalbot_i18n::tr("Cancel"),
                        )
                        .disabled(self.working)
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("rename-meeting-save")
                            .primary()
                            .label(lokalbot_i18n::tr("Save"))
                            .disabled(empty || self.working)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

pub(crate) struct CalendarMatchSheet {
    data: Entity<AppData>,
    meeting: Meeting,
    events: Vec<lokalbot_core::calendar::CalendarEvent>,
    working: bool,
    error: Option<SharedString>,
}

impl CalendarMatchSheet {
    pub(crate) fn open(
        data: Entity<AppData>,
        meeting: Meeting,
        events: Vec<lokalbot_core::calendar::CalendarEvent>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let sheet = cx.new(|_| Self {
            data,
            meeting,
            events,
            working: false,
            error: None,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(520.)).close_button(false).child(sheet.clone())
        });
    }

    fn choose(
        &mut self,
        event: lokalbot_core::calendar::CalendarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.working {
            return;
        }
        self.working = true;
        self.error = None;
        cx.notify();
        let (library, use_agenda) = {
            let data = self.data.read(cx);
            (data.library.clone(), data.settings.use_calendar_agenda)
        };
        let meeting = self.meeting.clone();
        let data = self.data.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    lokalbot_engine::library_ops::apply_calendar_event(
                        &library,
                        &meeting,
                        &event,
                        use_agenda,
                    )
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(updated) => {
                    data.update(cx, |data, cx| {
                        data.reload(cx);
                        data.show_message(
                            format!("Meeting renamed to \"{}\".", updated.display_title()),
                            cx,
                        );
                    });
                    window.close_dialog(cx);
                }
                Err(err) => {
                    this.working = false;
                    this.error = Some(err.to_string().into());
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for CalendarMatchSheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let hover = lb.hover;
        let rows: Vec<AnyElement> = self
            .events
            .iter()
            .enumerate()
            .map(|(ix, event)| {
                let start = event
                    .start
                    .with_timezone(&chrono::Local)
                    .format("%H:%M")
                    .to_string();
                let end = event
                    .end
                    .with_timezone(&chrono::Local)
                    .format("%H:%M")
                    .to_string();
                let mut meta = vec![format!("{start} – {end}")];
                if let Some(cal) = event
                    .source_calendar_title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                {
                    meta.push(cal.to_string());
                } else if !event.provider.is_empty() {
                    meta.push(event.provider.clone());
                }
                if !event.participant_names.is_empty() {
                    meta.push(format!("{} participants", event.participant_names.len()));
                }
                let chosen = event.clone();
                h_flex()
                    .id(("calendar-match-event", ix))
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(lb.group_stroke)
                    .bg(lb.group_fill)
                    .when(!self.working, |this| {
                        this.cursor_pointer().hover(move |s| s.bg(hover))
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ty::BODY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(lb.text)
                                    .child(event.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ty::CAPTION)
                                    .text_color(lb.text_secondary)
                                    .child(meta.join(" · ")),
                            ),
                    )
                    .child(crate::ui::icon(Ico::ChevronRight, px(14.), lb.supporting))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose(chosen.clone(), window, cx);
                    }))
                    .into_any_element()
            })
            .collect();

        v_flex()
            .gap(px(14.))
            .child(
                v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(ty::QUESTION)
                            .font_weight(FontWeight::BOLD)
                            .text_color(lb.text)
                            .child("Choose calendar event"),
                    )
                    .child(
                        div()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(crate::ui::text::paragraph(
                                "Multiple calendar events matched this meeting's time. Select one to apply its title and details.",
                            )),
                    ),
            )
            .child(
                div()
                    .id("calendar-match-list")
                    .max_h(px(320.))
                    .overflow_y_scrollbar()
                    .child(v_flex().w_full().gap(px(8.)).children(rows)),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.attention_text)
                        .child(crate::ui::text::paragraph(error)),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .justify_end()
                    .child(
                        crate::ui::controls::bordered(
                            "calendar-match-cancel",
                            lokalbot_i18n::tr("Cancel"),
                        )
                        .disabled(self.working)
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_times_accept_seconds_and_clock_times() {
        assert_eq!(parse_seconds("150"), Some(150.0));
        assert_eq!(parse_seconds(" 12,5 "), Some(12.5));
        assert_eq!(parse_seconds("2:30"), Some(150.0));
        assert_eq!(parse_seconds("1:00:00"), Some(3_600.0));
        assert_eq!(parse_seconds("soon"), None);
        assert_eq!(seconds_text(851.5), "851.5");
        assert_eq!(seconds_text(900.0), "900");
    }

    #[test]
    fn owner_menu_stores_canonical_owners_in_any_language() {
        let choices = owner_choices("de", &["Ana".to_string()]);
        let labels: Vec<&str> = choices.iter().map(|(label, _)| label.as_ref()).collect();
        let values: Vec<&str> = choices.iter().map(|(_, value)| value.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Du",
                "Ana",
                "Ungeklärte sprechende Person",
                "Nicht zugewiesen"
            ]
        );
        assert_eq!(values, ["Me", "Ana", "Unresolved speaker", ""]);

        assert_eq!(owner_title("de", "Me").as_ref(), "Du");
        assert_eq!(
            owner_title("de", "Unresolved speaker").as_ref(),
            "Ungeklärte sprechende Person"
        );
        assert_eq!(owner_title("de", " ").as_ref(), "Nicht zugewiesen");
        assert_eq!(owner_title("de", "Ana").as_ref(), "Ana");
        assert_eq!(owner_title("sr-Latn", "me").as_ref(), "Vi");
    }
}

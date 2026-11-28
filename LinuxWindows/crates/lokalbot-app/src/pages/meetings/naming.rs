use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div, px, white,
};
use lokalbot_core::calendar::SpeakerSuggestion;
use lokalbot_core::{Meeting, Transcript};

use super::MeetingsPage;
use super::model::MeetingDoc;
use super::presentation::{self, NamingDraft, NamingKnown, NamingVoice, Pick};
use crate::i18n::h_flex;
use crate::state::AppData;
use crate::theme::{LbThemeExt as _, ty};
use crate::ui;

pub(crate) struct NamingSheet {
    data: Entity<AppData>,
    meeting: Meeting,
    transcript: Transcript,
    voices: Vec<NamingVoice>,
    known: Vec<NamingKnown>,
    suggestions: Vec<SpeakerSuggestion>,
    remembered_people: Vec<lokalbot_core::voice::VoiceProfile>,
    assigned: HashSet<String>,
    draft: NamingDraft,
    typed: HashMap<String, Entity<InputState>>,
    ad_selected: HashMap<String, lokalbot_platform::directory::AdPerson>,
    ad_queries: HashMap<String, String>,
    ad_results: HashMap<String, Vec<lokalbot_platform::directory::AdPerson>>,
    ad_tasks: HashMap<String, gpui_kit::Task<()>>,
    can_play: bool,
    busy: bool,
    notice: Option<String>,
    error: Option<SharedString>,
    scroll: gpui_kit::ScrollHandle,
    page: WeakEntity<MeetingsPage>,
}

impl NamingSheet {
    pub(crate) fn open(
        data: Entity<AppData>,
        doc: Rc<MeetingDoc>,
        can_play: bool,
        page: WeakEntity<MeetingsPage>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(transcript) = doc.transcript.clone() else {
            return;
        };
        let recognized: HashMap<String, String> = doc
            .recognized
            .iter()
            .map(|(label, found)| (label.clone(), found.name.clone()))
            .collect();
        let (voices, known) = presentation::naming_lists(
            &doc.speakers,
            &doc.review,
            &doc.speech,
            &recognized,
            &doc.recognized_before,
            &doc.live_voice_suggestions,
        );
        let draft = NamingDraft::new(&voices, &doc.suggestions);
        let assigned = transcript
            .speaker_calendar_identity_ids
            .values()
            .cloned()
            .collect();
        let sheet = cx.new(|_| Self {
            data,
            meeting: doc.meeting.clone(),
            transcript,
            voices,
            known,
            suggestions: doc.suggestions.clone(),
            remembered_people: doc.remembered_profiles.clone(),
            assigned,
            draft,
            typed: HashMap::new(),
            ad_selected: HashMap::new(),
            ad_queries: HashMap::new(),
            ad_results: HashMap::new(),
            ad_tasks: HashMap::new(),
            can_play,
            busy: false,
            notice: doc.speaker_notice.clone(),
            error: None,
            scroll: gpui_kit::ScrollHandle::new(),
            page,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(600.)).close_button(false).child(sheet.clone())
        });
    }

    fn typed_name(&self, speaker: &str, cx: &App) -> String {
        self.typed
            .get(speaker)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default()
    }

    fn choices(&self, cx: &App) -> Vec<presentation::NamingChoice> {
        self.draft
            .choices(self.voices.iter().map(|v| v.key.as_str()), |speaker| {
                self.typed_name(speaker, cx)
            })
    }

    fn begin_typing(&mut self, speaker: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.type_name(speaker);
        if self.draft.is_typing(speaker) {
            let input = match self.typed.get(speaker) {
                Some(input) => input.clone(),
                None => {
                    let input = cx.new(|cx| {
                        InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                            "Name this speaker",
                            window,
                            cx,
                        ))
                    });
                    let speaker_key = speaker.to_string();
                    cx.subscribe_in(
                        &input,
                        window,
                        move |this, input, event: &InputEvent, window, cx| match event {
                            InputEvent::Change => {
                                let typed = input.read(cx).value().to_string();
                                let key_match = SpeakerSuggestion::name_key(&typed);
                                this.draft.typed_profile_ids.retain(|s, pid| {
                                    s != &speaker_key
                                        || this.remembered_people.iter().any(|p| {
                                            p.id == *pid
                                                && SpeakerSuggestion::name_key(&p.name) == key_match
                                        })
                                });
                                this.refresh_ad(&speaker_key, &typed, window, cx);
                                cx.notify();
                            }
                            InputEvent::PressEnter { .. } => this.save(window, cx),
                            _ => {}
                        },
                    )
                    .detach();
                    self.typed.insert(speaker.to_string(), input.clone());
                    input
                }
            };
            input.update(cx, |input, cx| input.focus(window, cx));
            self.scroll_voice_into_view(speaker);
        }
        cx.notify();
    }

    fn scroll_voice_into_view(&self, speaker: &str) {
        if let Some(ix) = self.voices.iter().position(|voice| voice.key == speaker) {
            if ix + 1 == self.voices.len() && self.known.is_empty() {
                self.scroll.scroll_to_bottom();
            } else {
                self.scroll.scroll_to_item(ix);
            }
        }
    }

    fn play(&mut self, start: f64, cx: &mut Context<Self>) {
        let _ = self
            .page
            .update(cx, |page, cx| page.play_excerpt(start, start + 12., cx));
    }

    fn change(&mut self, speaker: String, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        let page = self.page.clone();
        window.defer(cx, move |window, cx| {
            let _ = page.update(cx, |page, cx| {
                page.open_name_speaker_key(&speaker, window, cx)
            });
        });
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use lokalbot_core::voice::{Choice, DecisionAction};
        let choices = self.choices(cx);
        if self.busy || choices.is_empty() {
            return;
        }
        if choices.iter().any(|choice| {
            lokalbot_core::voice::safe_name(&choice.name, &|text| {
                lokalbot_ai::sanitize::redaction(text).1 > 0
            })
            .is_none()
        }) {
            self.error = Some(
                lokalbot_i18n::tr("Enter a person's name, not an address, link or secret.").into(),
            );
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let library = self.data.read(cx).library.clone();
        let meeting = self.meeting.clone();
        let transcript = self.transcript.clone();
        let data = self.data.clone();
        let ad_selected = self.ad_selected.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut current = transcript;
                    for choice in choices {
                        let speaker = choice.speaker.clone();
                        let choice_name = choice.name;
                        let mut decision = Choice::new(
                            &speaker,
                            Some(choice_name.clone()),
                            DecisionAction::Assign,
                        );
                        decision.calendar_identity_id = choice.calendar_identity_id;
                        if current.can_confirm_speaker(&speaker) {
                            decision.profile_id = choice.profile_id;
                        }
                        if let Some(ad) = ad_selected.get(&speaker)
                            && SpeakerSuggestion::name_key(&ad.display_name)
                                == SpeakerSuggestion::name_key(&choice_name)
                        {
                            decision.ad_object_guid = ad.object_guid.clone();
                            decision.ad_distinguished_name = ad.distinguished_name.clone();
                            decision.ad_user_principal_name = ad.user_principal_name.clone();
                        }
                        current = lokalbot_engine::voice::save_choice(
                            &library, &decision, &meeting, &current,
                        )?;
                    }
                    anyhow::Ok(current)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                data.update(cx, |data, cx| {
                    data.mark_library_changed(cx);
                    if result.is_ok() {
                        data.request(crate::state::AppEvent::LearnSpeakerVoices, cx);
                    }
                });
                match result {
                    Ok(_) => window.close_dialog(cx),
                    Err(err) => {
                        this.error = Some(
                            lokalbot_i18n::format(
                                "Could not save speaker names: {err}",
                                &[("err", format!("{err:#}"))],
                            )
                            .into(),
                        );
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn is_used(&self, suggestion: &SpeakerSuggestion, speaker: &str) -> bool {
        self.draft.is_taken_elsewhere(&suggestion.id, speaker)
            || suggestion
                .calendar
                .as_ref()
                .is_some_and(|guest| self.assigned.contains(&guest.id))
    }

    fn speech_summary(voice: &NamingVoice) -> String {
        let speech = lokalbot_i18n::mac(
            "%lld min of speech",
            &[&presentation::speech_minutes(voice.speech_seconds).to_string()],
        );
        match voice.action_count {
            0 => speech,
            1 => format!("{speech} · {}", lokalbot_i18n::tr("1 action")),
            many => format!(
                "{speech} · {}",
                lokalbot_i18n::mac("%lld actions", &[&lokalbot_i18n::number(many)])
            ),
        }
    }

    fn chip(
        &self,
        id: SharedString,
        label: String,
        pick: Pick,
        speaker: &str,
        dimmed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.draft.is_picked(&pick.id, speaker);
        let speaker = speaker.to_string();
        name_chip(id, label, selected, cx)
            .when(dimmed && !selected, |this| this.opacity(0.45))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.draft.toggle(pick.clone(), &speaker);
                cx.notify();
            }))
            .into_any_element()
    }

    fn voice_row(&self, ix: usize, voice: &NamingVoice, cx: &mut Context<Self>) -> AnyElement {
        let lb = cx.lb().clone();
        let can_play = voice.sample.is_some() && self.can_play;
        let start = voice.sample.as_ref().map(|(start, _)| *start).unwrap_or(0.);
        let named: Vec<&SpeakerSuggestion> = self
            .suggestions
            .iter()
            .filter(|s| s.name.is_some())
            .collect();
        let mut chips: Vec<AnyElement> = Vec::new();
        if !voice.voice_suggestions.is_empty() {
            chips.push(
                div()
                    .text_size(ty::SECONDARY)
                    .text_color(lb.supporting)
                    .child(lokalbot_i18n::tr("Similar voice"))
                    .into_any_element(),
            );
            for (match_ix, found) in voice.voice_suggestions.iter().enumerate() {
                let percent = NamingDraft::similarity_percent(found);
                let pick = voice
                    .recognized_name
                    .as_ref()
                    .filter(|rec| {
                        SpeakerSuggestion::name_key(rec) == SpeakerSuggestion::name_key(&found.name)
                    })
                    .map(|rec| {
                        let mut pick =
                            presentation::recognized_pick(rec, &voice.key, &self.suggestions);
                        pick.profile_id = found.profile_id;
                        pick
                    })
                    .unwrap_or_else(|| Pick {
                        id: found
                            .profile_id
                            .map(|id| format!("voice:{id}"))
                            .unwrap_or_else(|| format!("voice:{}", found.participant_reference)),
                        name: found.name.clone(),
                        calendar_identity_id: None,
                        profile_id: found.profile_id,
                    });
                let dimmed = self.draft.is_taken_elsewhere(&pick.id, &voice.key);
                chips.push(self.chip(
                    format!("naming-voice-match-{ix}-{match_ix}").into(),
                    format!("{} · {percent}%", found.name),
                    pick,
                    &voice.key,
                    dimmed,
                    cx,
                ));
            }
        } else if let Some(recognized) = &voice.recognized_name {
            let pick = presentation::recognized_pick(recognized, &voice.key, &self.suggestions);
            if !named.iter().any(|s| s.id == pick.id) {
                let tooltip: SharedString =
                    lokalbot_i18n::tr("Recognized from earlier meetings").into();
                chips.push(
                    div()
                        .id(("naming-recognized-tip", ix))
                        .child(self.chip(
                            format!("naming-recognized-{ix}").into(),
                            recognized.clone(),
                            pick,
                            &voice.key,
                            false,
                            cx,
                        ))
                        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                        .into_any_element(),
                );
            }
        }
        if named.iter().any(|s| s.calendar.is_some()) {
            chips.push(
                div()
                    .text_size(ty::SECONDARY)
                    .text_color(lb.supporting)
                    .child(lokalbot_i18n::tr("Invited"))
                    .into_any_element(),
            );
        }
        for (suggestion_ix, suggestion) in named.iter().enumerate() {
            let pick = Pick {
                id: suggestion.id.clone(),
                name: suggestion.name.clone().unwrap_or_default(),
                calendar_identity_id: suggestion.calendar.as_ref().map(|guest| guest.id.clone()),
                profile_id: None,
            };
            let dimmed = self.is_used(suggestion, &voice.key);
            chips.push(self.chip(
                format!("naming-choice-{ix}-{suggestion_ix}").into(),
                pick.name.clone(),
                pick,
                &voice.key,
                dimmed,
                cx,
            ));
        }
        let quick_remembered = self.quick_pick_profiles(&named, &voice.voice_suggestions);
        if !quick_remembered.is_empty() {
            chips.push(
                div()
                    .text_size(ty::SECONDARY)
                    .text_color(lb.supporting)
                    .child(lokalbot_i18n::tr("Remembered"))
                    .into_any_element(),
            );
            for (person_ix, person) in quick_remembered.iter().enumerate() {
                let pick = Pick {
                    id: format!("profile:{}", person.id),
                    name: person.name.clone(),
                    calendar_identity_id: None,
                    profile_id: Some(person.id),
                };
                let dimmed = self.draft.is_taken_elsewhere(&pick.id, &voice.key);
                chips.push(self.chip(
                    format!("naming-profile-{ix}-{person_ix}").into(),
                    person.name.clone(),
                    pick,
                    &voice.key,
                    dimmed,
                    cx,
                ));
            }
        }
        let typing = self.draft.is_typing(&voice.key);
        let key = voice.key.clone();
        chips.push(
            name_chip(
                format!("naming-other-{ix}").into(),
                lokalbot_i18n::tr("Someone else…").to_string(),
                typing,
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| this.begin_typing(&key, window, cx)))
            .into_any_element(),
        );
        h_flex()
            .flex_none()
            .w_full()
            .items_start()
            .gap(px(12.))
            .py(px(12.))
            .border_b_1()
            .border_color(lb.separator)
            .child(
                div()
                    .id(("naming-play", ix))
                    .flex_none()
                    .size(px(26.))
                    .rounded_full()
                    .bg(lb.accent_fill)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!can_play, |this| this.opacity(0.4))
                    .when(can_play, |this| {
                        this.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.play(start, cx)))
                    })
                    .child(crate::ui::waveform::play_glyph(px(10.), white()))
                    .tooltip(|window, cx| {
                        Tooltip::new(lokalbot_i18n::tr("Play Voice")).build(window, cx)
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .gap(px(7.))
                            .items_center()
                            .child(ui::status_dot(
                                super::speaker_color(voice.color, cx),
                                px(7.),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(ty::BODY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(lb.text)
                                    .child(voice.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(ty::SECONDARY)
                                    .text_color(lb.supporting)
                                    .child(Self::speech_summary(voice)),
                            ),
                    )
                    .when_some(voice.sample.clone(), |this, (_, text)| {
                        this.child(
                            div()
                                .text_size(ty::BODY)
                                .text_color(lb.text)
                                .line_clamp(3)
                                .child(format!("“{text}”")),
                        )
                    })
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .items_center()
                            .children(chips),
                    )
                    .when_some(
                        self.typed.get(&voice.key).filter(|_| typing).cloned(),
                        |this, input| {
                            let query = input.read(cx).value().to_string();
                            let matches = self.matching_profiles(&query);
                            let ad_matches =
                                self.ad_results.get(&voice.key).cloned().unwrap_or_default();
                            let speaker_key = voice.key.clone();
                            this.child(
                                v_flex()
                                    .gap(px(6.))
                                    .child(div().max_w(px(280.)).child(Input::new(&input).small()))
                                    .when(!matches.is_empty(), |col| {
                                        col.child(h_flex().flex_wrap().gap(px(6.)).children(
                                            matches.into_iter().enumerate().map(
                                                |(m_ix, person)| {
                                                    let selected = self
                                                        .draft
                                                        .typed_profile_ids
                                                        .get(&speaker_key)
                                                        == Some(&person.id);
                                                    let speaker_for_click = speaker_key.clone();
                                                    let input_for_click = input.clone();
                                                    let person_name = person.name.clone();
                                                    let person_id = person.id;
                                                    name_chip(
                                                        format!("naming-auto-{ix}-{m_ix}").into(),
                                                        person.name.clone(),
                                                        selected,
                                                        cx,
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.ad_selected
                                                                .remove(&speaker_for_click);
                                                            this.draft.typed_profile_ids.insert(
                                                                speaker_for_click.clone(),
                                                                person_id,
                                                            );
                                                            input_for_click.update(
                                                                cx,
                                                                |state, cx| {
                                                                    state.set_value(
                                                                        person_name.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            );
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .into_any_element()
                                                },
                                            ),
                                        ))
                                    })
                                    .when(!ad_matches.is_empty(), |col| {
                                        let speaker_for_ad = speaker_key.clone();
                                        col.child(
                                            v_flex()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .text_size(ty::CAPTION)
                                                        .text_color(lb.text_secondary)
                                                        .child(lokalbot_i18n::tr(
                                                            "Active Directory",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id(("naming-ad-list", ix))
                                                        .max_h(px(140.))
                                                        .overflow_y_scroll()
                                                        .child(h_flex().flex_wrap().gap(px(6.)).children(
                                                            ad_matches.into_iter().enumerate().map(
                                                                |(a_ix, person)| {
                                                                    let selected = self
                                                                        .ad_selected
                                                                        .get(&speaker_for_ad)
                                                                        == Some(&person);
                                                                    let speaker_for_click =
                                                                        speaker_for_ad.clone();
                                                                    let input_for_click = input.clone();
                                                                    let chosen = person.clone();
                                                                    let label = match &person
                                                                        .user_principal_name
                                                                    {
                                                                        Some(upn) => format!(
                                                                            "{} ({upn})",
                                                                            person.display_name
                                                                        ),
                                                                        None => person.display_name.clone(),
                                                                    };
                                                                    name_chip(
                                                                        format!("naming-ad-{ix}-{a_ix}")
                                                                            .into(),
                                                                        label,
                                                                        selected,
                                                                        cx,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, window, cx| {
                                                                            this.draft
                                                                                .typed_profile_ids
                                                                                .remove(&speaker_for_click);
                                                                            this.ad_selected.insert(
                                                                                speaker_for_click.clone(),
                                                                                chosen.clone(),
                                                                            );
                                                                            this.ad_queries.insert(
                                                                                speaker_for_click.clone(),
                                                                                chosen.display_name.clone(),
                                                                            );
                                                                            input_for_click.update(
                                                                                cx,
                                                                                |state, cx| {
                                                                                    state.set_value(
                                                                                        chosen
                                                                                            .display_name
                                                                                            .clone(),
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                            cx.notify();
                                                                        },
                                                                    ))
                                                                    .into_any_element()
                                                                },
                                                            ),
                                                        )),
                                                ),
                                        )
                                    }),
                            )
                        },
                    ),
            )
            .into_any_element()
    }

    fn refresh_ad(
        &mut self,
        speaker: &str,
        raw: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = raw.trim().to_string();
        if self.ad_selected.get(speaker).is_some_and(|ad| {
            SpeakerSuggestion::name_key(&ad.display_name) != SpeakerSuggestion::name_key(&query)
        }) {
            self.ad_selected.remove(speaker);
        }
        if !self.data.read(cx).settings.ad_directory_enabled || query.chars().count() < 3 {
            self.ad_queries.remove(speaker);
            self.ad_results.remove(speaker);
            self.ad_tasks.remove(speaker);
            return;
        }
        if self.ad_queries.get(speaker).is_some_and(|q| q == &query) {
            return;
        }
        let speaker_key = speaker.to_string();
        let expected_speaker = speaker_key.clone();
        self.ad_queries.insert(speaker_key.clone(), query.clone());
        let expected = query.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
            let found = cx
                .background_spawn(async move {
                    lokalbot_platform::directory::search_ad_people(&query, 8)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.ad_queries.get(&expected_speaker) == Some(&expected) {
                    let has_results = !found.is_empty();
                    this.ad_results.insert(expected_speaker.clone(), found);
                    if has_results {
                        this.scroll_voice_into_view(&expected_speaker);
                    }
                    cx.notify();
                }
            });
        });
        self.ad_tasks.insert(speaker_key, task);
    }

    fn sorted_profiles(&self) -> Vec<lokalbot_core::voice::VoiceProfile> {
        let mut profiles = self.remembered_people.clone();
        profiles.sort_by(|a, b| {
            b.contributions
                .len()
                .cmp(&a.contributions.len())
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        profiles
    }

    fn quick_pick_profiles(
        &self,
        named: &[&SpeakerSuggestion],
        voice_matches: &[lokalbot_core::voice::NameMatch],
    ) -> Vec<lokalbot_core::voice::VoiceProfile> {
        let mut existing: HashSet<String> = named
            .iter()
            .filter_map(|s| s.name.as_deref().map(SpeakerSuggestion::name_key))
            .collect();
        for found in voice_matches {
            existing.insert(SpeakerSuggestion::name_key(&found.name));
        }
        self.sorted_profiles()
            .into_iter()
            .filter(|p| existing.insert(SpeakerSuggestion::name_key(&p.name)))
            .take(8)
            .collect()
    }

    fn matching_profiles(&self, raw_query: &str) -> Vec<lokalbot_core::voice::VoiceProfile> {
        let trimmed = raw_query.trim();
        let profiles = self.sorted_profiles();
        if trimmed.is_empty() {
            return profiles.into_iter().take(6).collect();
        }
        let needle = lokalbot_core::voice::name_key(trimmed);
        let words: Vec<&str> = needle.split_whitespace().collect();
        profiles
            .into_iter()
            .filter(|p| {
                let hay = lokalbot_core::voice::name_key(&p.name);
                words.iter().all(|word| hay.contains(word))
            })
            .take(6)
            .collect()
    }

    fn known_row(&self, ix: usize, known: &NamingKnown, cx: &mut Context<Self>) -> AnyElement {
        let lb = cx.lb().clone();
        let key = known.key.clone();
        h_flex()
            .flex_none()
            .w_full()
            .gap(px(7.))
            .items_center()
            .pl(px(26. + 12.))
            .py(px(12.))
            .border_b_1()
            .border_color(lb.separator)
            .child(ui::status_dot(
                super::speaker_color(known.color, cx),
                px(7.),
            ))
            .child(
                div()
                    .flex_none()
                    .text_size(ty::BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(lb.text)
                    .child(known.name.clone()),
            )
            .when(known.was_recognized, |this| {
                this.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.supporting)
                        .child(lokalbot_i18n::tr("Recognized from earlier meetings")),
                )
            })
            .child(div().flex_1())
            .child(
                div().flex_none().child(
                    ui::link(
                        ("naming-change", ix),
                        lokalbot_i18n::tr("Change…"),
                        {
                            let sheet = cx.entity().downgrade();
                            move |window, cx| {
                                let key = key.clone();
                                let _ = sheet.update(cx, |this, cx| this.change(key, window, cx));
                            }
                        },
                        cx,
                    )
                    .text_size(ty::SECONDARY),
                ),
            )
            .into_any_element()
    }
}

fn name_chip(
    id: SharedString,
    label: String,
    selected: bool,
    cx: &Context<NamingSheet>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let lb = cx.lb();
    let hover = lb.hover;
    div()
        .id(id)
        .flex_none()
        .px(px(10.))
        .py(px(4.))
        .rounded(px(10.))
        .border_1()
        .cursor_pointer()
        .text_size(ty::SECONDARY)
        .when(selected, |this| {
            this.bg(lb.accent_fill)
                .border_color(lb.accent_fill)
                .text_color(white())
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!selected, |this| {
            this.border_color(lb.text.opacity(0.18))
                .text_color(lb.text)
                .hover(move |s| s.bg(hover))
        })
        .child(div().truncate().child(label))
}

impl Render for NamingSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let voices = self.voices.clone();
        let known = self.known.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (ix, voice) in voices.iter().enumerate() {
            rows.push(self.voice_row(ix, voice, cx));
        }
        for (ix, speaker) in known.iter().enumerate() {
            rows.push(self.known_row(ix, speaker, cx));
        }
        let list_max_h = (window.viewport_size().height - px(250.)).clamp(px(220.), px(460.));
        let can_save = !self.choices(cx).is_empty() && !self.busy;
        let footer_note: SharedString = self
            .error
            .clone()
            .or_else(|| {
                self.notice
                    .clone()
                    .map(|n| lokalbot_i18n::tr(&n).to_string().into())
            })
            .unwrap_or_else(|| lokalbot_i18n::tr("Skip any voice you are not sure about.").into());
        v_flex()
            .id("meeting-naming-sheet")
            .child(
                v_flex()
                    .gap(px(4.))
                    .pb(px(10.))
                    .child(
                        div()
                            .text_size(ty::QUESTION)
                            .font_weight(FontWeight::BOLD)
                            .text_color(lb.text)
                            .child(lokalbot_i18n::tr("Name speakers")),
                    )
                    .child(
                        div()
                            .text_size(ty::BODY)
                            .text_color(lb.supporting)
                            .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                                "Play a voice, then pick who it is. LokalBot learns each voice for later meetings. Voices stay encrypted on this computer.",
                            ))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        v_flex()
                            .id("meeting-naming-list")
                            .w_full()
                            .max_h(list_max_h)
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .pr(px(12.))
                            .pb(px(16.))
                            .children(rows),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .pt(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(ty::SECONDARY)
                            .text_color(if self.error.is_some() {
                                lb.attention_text
                            } else {
                                lb.supporting
                            })
                            .child(crate::ui::text::paragraph(footer_note)),
                    )
                    .child(
                        crate::ui::controls::bordered("meeting-naming-cancel", lokalbot_i18n::tr("Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("meeting-naming-save")
                            .primary()
                            .label(lokalbot_i18n::tr("Save names"))
                            .disabled(!can_save)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

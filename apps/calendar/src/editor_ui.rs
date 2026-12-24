//! The event editor: a window of its own (Outlook's appointment window), on the same Office
//! scaffold as the main window - its title row, a ribbon (Save & Close, Delete, Delete This
//! Occurrence, Add AzMeet Link, Close) and the form (`editor.rs` holds what it edits): subject,
//! location, attendees, start and end (date and time), all day, repeat (azul's
//! `DateRepeatPicker`: frequency, every N, weekdays or the month's day, the end), reminder,
//! calendar, "Add AzMeet link", notes.
//!
//! One editor window at a time: the window's layout callback reads `CalState::editor`, so two
//! windows would show one form; asking for a second says so in the main window instead. The
//! window's id is `azcalendar-editor`, what a script routes its requests by. Save writes the
//! event (a new AzMeet link is made here, pending: the main window's sync timer registers it),
//! closes the window and rebuilds the main one.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, CloseGuardDirtyCheckCallbackType,
        CloseGuardOnEventCallbackType,
        DatePickerOnChangeCallbackType, DateRepeatPickerOnChangeCallbackType,
        SegmentedOnChangeCallbackType, TextAreaOnTextInputCallbackType,
        TimePickerOnChangeCallbackType, TokenInputOnEventCallbackType,
        TokenInputOnValidateCallbackType,
    },
    dom::VirtualKeyCode,
    prelude::*,
    shells::{OfficeShell, ShellPane, ShellPaneKind, ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    vec::StringVec,
    widgets::{
        ButtonType, CheckBoxState, CloseGuardDocumentState, CloseGuardEvent,
        CloseGuardEventKind, DatePicker,
        DatePickerState,
        OnTextInputReturn, DateRepeatPicker, DateRepeatRule, Ribbon, RibbonGroup,
        RibbonItem, RibbonTab, Segmented, SegmentedState, TextArea, TextAreaState,
        TextInputState, TimePicker, TimePickerState, Titlebar, TokenInput, TokenInputEvent,
        TokenInputEventKind, TokenInputState, TokenInputVerdict,
    },
    window::WindowDecorations,
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg, DateStyle},
    ribbon::callback_button,
};
use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};

use crate::{
    editor::{self, EditorForm, Repeat},
    event, ids, timegrid, week, CalState, BODY, EDITOR_WINDOW_ID, ERROR, PAGE, SECONDARY,
};

// ==== Opening ====

/// Ribbon / menu "New Appointment".
pub(crate) extern "C" fn on_new_appointment(mut data: RefAny, mut info: CallbackInfo) -> Update {
    open_new(&mut data, &mut info, false)
}

/// Ribbon / menu "New Meeting": an appointment with attendees and an AzMeet link.
pub(crate) extern "C" fn on_new_meeting(mut data: RefAny, mut info: CallbackInfo) -> Update {
    open_new(&mut data, &mut info, true)
}

/// A new appointment (or meeting) where `crate::new_slot` puts it.
pub(crate) fn open_new(data: &mut RefAny, info: &mut CallbackInfo, meeting: bool) -> Update {
    let Some(slot) = data
        .downcast_ref::<CalState>()
        .map(|s| crate::new_slot(&s, chrono::Local::now().time()))
    else {
        return Update::DoNothing;
    };
    open_new_at(data, info, slot.0, slot.1, slot.2, meeting)
}

/// A new appointment (or meeting) on `date` from `start` to `end`, in the first calendar shown.
pub(crate) fn open_new_at(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    date: NaiveDate,
    start: NaiveTime,
    end: NaiveTime,
    meeting: bool,
) -> Update {
    let form = {
        let Some(mut s) = data.downcast_mut::<CalState>() else {
            return Update::DoNothing;
        };
        s.editors_opened += 1;
        let calendar = s.calendar_for_new();
        let id = event::new_event_id();
        if meeting {
            EditorForm::new_meeting(s.editors_opened, &id, date, start, end, &calendar)
        } else {
            EditorForm::new_event(s.editors_opened, &id, date, start, end, &calendar)
        }
    };
    open_form(data, info, form, None)
}

/// The event `id`, opened on its occurrence of `date`.
pub(crate) fn open_event(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    id: &str,
    date: NaiveDate,
) -> Update {
    let opened = {
        let Some(mut s) = data.downcast_mut::<CalState>() else {
            return Update::DoNothing;
        };
        s.editors_opened += 1;
        let serial = s.editors_opened;
        s.selected = Some((id.to_string(), date));
        s.events.iter().find(|e| e.id == id).map(|e| {
            // A repeating event opens on the occurrence it was opened from, editing that
            // occurrence alone until "The whole series" is chosen (Outlook's "Open this
            // occurrence").
            let occurrence = e.repeat.is_some().then_some(date);
            let form = match occurrence {
                Some(day) => EditorForm::from_occurrence(serial, e, day),
                None => EditorForm::from_event(serial, e),
            };
            (form, occurrence)
        })
    };
    match opened {
        Some((form, occurrence)) => open_form(data, info, form, occurrence),
        None => Update::RefreshDom,
    }
}

/// Opens the editor window on `form` (`occurrence`: the day of the repeating event's
/// occurrence it was opened on). While one is open, says so instead.
pub(crate) fn open_form(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    form: EditorForm,
    occurrence: Option<NaiveDate>,
) -> Update {
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    if s.editor.is_some() {
        s.notice = azul_appkit::l10n::Text::key("azcalendar-editor-already-open");
        return Update::RefreshDom;
    }
    let title = form.window_title();
    // a phone shows it over the whole screen (the engine's pushed view); a desktop run asked to look
    // like a phone gets the phone's window
    let size = if crate::ui_frame::phone_now(&s) {
        crate::ui_frame::PHONE_WINDOW
    } else {
        (760.0, 820.0)
    };
    s.editor_opened = Some(form.clone());
    s.editor_event = s.events.iter().find(|e| e.id == form.id).cloned();
    s.editor_asking = false;
    s.editor = Some(form);
    s.from_server.forget_base();
    s.editor_occurrence = occurrence;
    s.draft = None;
    s.notice = azul_appkit::l10n::Text::default();
    println!("AZCAL_EDITOR open");
    let mut window = WindowCreateOptions::create(editor_layout);
    window.window_state.size.dimensions = LogicalSize::create(size.0, size.1);
    window.window_state.title = AzString::from(title.as_str());
    window.window_state.window_id = AzString::from(EDITOR_WINDOW_ID);
    window.window_state.flags.decorations = WindowDecorations::NoTitle;
    // The editor belongs to the calendar: above it, minimised with it, asked to close with
    // it (its own "save changes?" still answers).
    window.owned = true;
    info.create_window(window);
    Update::RefreshDom
}

/// The editor is gone (saved, cancelled, deleted, its window closed): the main window shows the
/// calendar as it is now.
fn closed(s: &mut CalState) {
    if s.editor.take().is_some() {
        println!("AZCAL_EDITOR closed");
    }
    s.from_server.forget_base();
    s.editor_opened = None;
    s.editor_event = None;
    s.editor_asking = false;
    s.editor_occurrence = None;
}

// ==== The window ====

extern "C" fn editor_layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window.
    let _mode = info.get_mode();
    let app = data.clone();
    let Some(guard) = data.downcast_ref::<CalState>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    // A phone shows the editor as a pushed view over the whole screen: no title row and no ribbon,
    // the form's own buttons (Save & Close, Cancel, Delete) are its actions.
    let phone = crate::ui_frame::is_phone(s.form, info.get_window_width(), crate::ui_frame::touch_platform());
    let shell = match &s.editor {
        Some(form) if phone => phone_editor(s, form, &app),
        Some(form) => OfficeShell::create()
            .with_title_row(
                Titlebar::create(form.window_title().as_str())
                    .without_border_bottom()
                    .dom(),
            )
            .with_ribbon(ribbon(s, form, &app))
            .with_pane(
                ShellPane::create(ids::EDITOR_FORM, form_dom(s, form, &app, false))
                    .with_kind(ShellPaneKind::Main)
                    .with_label(form.window_title().as_str()),
            )
            .dom(),
        None => Dom::create_div()
            .with_css(PAGE)
            .with_child(Dom::create_span_with_text(label(
                "azcalendar-editor-closed",
            ))),
    };
    // "Save changes?" over the window: the close guard holds a close while the form differs
    // from the one it opened with - asked when the close comes (`editor_dirty_check`), so the
    // close a Save & Close makes right after its save passes (WIDGETS7's dirty check).
    let shell = match &s.editor {
        Some(form) => azul_appkit::ui::close_guard(shell, &form.window_title())
            .with_dirty_check(app.clone(), editor_dirty_check as CloseGuardDirtyCheckCallbackType)
            .with_asking(s.editor_asking)
            .with_on_event(app.clone(), on_editor_answer as CloseGuardOnEventCallbackType)
            .dom(),
        None => shell,
    };
    Dom::create_body()
        .with_css(BODY)
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            app.clone(),
            on_editor_close_requested,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app.clone(),
            on_editor_key,
        )
        .with_child(
            ShellThemeScope::create(shell)
                .with_accent(ShellThemeAccent::Blue)
                .dom(),
        )
}

/// The editor on a phone: its name over the form, one column, the form's buttons at the foot.
fn phone_editor(s: &CalState, form: &EditorForm, app: &RefAny) -> Dom {
    // The header: the name (it gives way with an ellipsis), Cancel and Save: a long form must
    // not hide them at its foot.
    let header = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 12px 16px 0 16px; min-width: 0px;")
        .with_child(
            Dom::create_span_with_text(form.short_title().as_str()).with_css(
                "font-size: 1.125rem; font-weight: bold; flex-grow: 1; flex-shrink: 1; min-width: 0px; \
                 overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin-right: 8px;",
            ),
        )
        .with_child(
            Button::create(label("kit-button-cancel"))
                .with_on_click(app.clone(), on_cancel)
                .dom()
                .with_id(ids::EDITOR_CANCEL)
                .with_css("flex-shrink: 0; margin-right: 8px;"),
        )
        .with_child(
            Button::with_type(label("azcalendar-save"), ButtonType::Primary)
                .with_on_click(app.clone(), on_save)
                .dom()
                .with_id(ids::EDITOR_SAVE)
                .with_css("flex-shrink: 0;"),
        );
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0;")
        .with_id(ids::EDITOR_FORM)
        .with_child(header)
        .with_child(form_dom(s, form, app, true))
}

/// The editor's ribbon: APPOINTMENT (or MEETING) - Save & Close, Delete, Delete This
/// Occurrence; Add AzMeet Link; Close.
fn ribbon(s: &CalState, form: &EditorForm, app: &RefAny) -> Dom {
    let button = |icon: &str, text: &str, cb: ButtonOnClickCallbackType| {
        callback_button(icon, text, app.clone(), cb)
    };
    let mut actions = RibbonGroup::create(label("azcalendar-editor-actions")).with_item(
        RibbonItem::LargeButton(button("save", "azcalendar-save-close", on_save)),
    );
    if form.existing {
        actions = actions.with_item(RibbonItem::LargeButton(button(
            "delete",
            crate::ui_sheet::delete_label(s.editor_occurrence.is_some()),
            on_delete,
        )));
        if s.editor_occurrence.is_some() {
            actions = actions.with_item(RibbonItem::LargeButton(button(
                "event_busy",
                "azcalendar-delete-occurrence",
                on_delete_occurrence,
            )));
        }
    }
    let meeting =
        RibbonGroup::create(label("azcalendar-kind-meeting")).with_item(RibbonItem::LargeButton(
            button("video_call", "azcalendar-ribbon-add-meet", on_meet_label)
                .with_toggled(form.add_meet),
        ));
    let close = RibbonGroup::create(label("azcalendar-close")).with_item(RibbonItem::LargeButton(
        button("close", "azcalendar-close", on_cancel),
    ));
    let tab = if form.meeting_request || !form.attendees.trim().is_empty() {
        "azcalendar-tab-meeting"
    } else {
        "azcalendar-tab-appointment"
    };
    Ribbon::create(vec![RibbonTab::create(label(tab))
        .with_group(actions)
        .with_group(meeting)
        .with_group(close)])
    .dom_desktop()
}

/// One labelled row of the form: on a desktop the label column, then the controls; on a phone the
/// label over its controls, which wrap where the line is full (a date, a time and "All day" do not
/// stand in one line of 411 dp).
fn row(phone: bool, text: &str, controls: Vec<Dom>) -> Dom {
    if phone {
        let mut line = Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center;");
        for c in controls {
            line.add_child(c);
        }
        return Dom::create_div()
            .with_css("display: flex; flex-direction: column; margin-top: 12px;")
            .with_child(
                Dom::create_span_with_text(label(text))
                    .with_css(format!("font-size: 0.8125rem; margin-bottom: 4px; {SECONDARY}")),
            )
            .with_child(line);
    }
    let mut line = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; margin-top: 10px;")
        .with_child(Dom::create_span_with_text(label(text)).with_css(format!(
            "width: 6rem; flex-shrink: 0; font-size: 0.8125rem; {SECONDARY}"
        )));
    for c in controls {
        line.add_child(c);
    }
    line
}

fn date_picker(
    s: &CalState,
    date: NaiveDate,
    name: &str,
    id: AzString,
    app: &RefAny,
    cb: DatePickerOnChangeCallbackType,
) -> Dom {
    DatePicker::create(date.year().max(1) as u32, date.month(), date.day())
        .with_week_start(azul_appkit::l10n::picker_week_start(s.week_first))
        .with_accessibility_name(label(name))
        .with_on_change(app.clone(), cb)
        .dom()
        .with_id(id)
        .with_css("margin-right: 8px;")
}

fn time_picker(
    time: NaiveTime,
    name: &str,
    id: AzString,
    app: &RefAny,
    cb: TimePickerOnChangeCallbackType,
) -> Dom {
    TimePicker::create(time.hour(), time.minute())
        .with_24h(true)
        .with_accessibility_name(label(name))
        .with_on_change(app.clone(), cb)
        .dom()
        .with_id(id)
        .with_css("margin-right: 8px;")
}

fn check(
    checked: bool,
    text: &str,
    id: AzString,
    app: &RefAny,
    cb: CheckBoxOnToggleCallbackType,
) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; margin-right: 12px;")
        .with_child(
            CheckBox::create(checked)
                .with_accessibility_name(label(text))
                .with_on_toggle(app.clone(), cb)
                .dom()
                .with_id(id),
        )
        .with_child(Dom::create_span_with_text(label(text)).with_css("margin-left: 6px;"))
}

/// The day a date picker shows for `date`.
fn picker_day(date: NaiveDate) -> DatePickerState {
    DatePickerState {
        year: u32::try_from(date.year()).unwrap_or(1),
        month: date.month(),
        day: date.day(),
    }
}

/// Whether the repeat picker can show the form's rule (every rule but an imported one with parts of its own).
fn shows_picker(form: &EditorForm) -> bool {
    let text = form.shown_rule().map(|rule| rule.to_rrule(true)).unwrap_or_default();
    DateRepeatRule::from_rrule(text, picker_day(form.date)).into_option().is_some()
}

/// The repeat row's controls: the date repeat picker (`ids::EDITOR_REPEAT`) on the form's rule, or -
/// for a rule of the event's own it cannot show - what the rule says and "Replace", which
/// starts a rule the editor can show.
fn repeat_rows(s: &CalState, form: &EditorForm, app: &RefAny) -> Vec<Dom> {
    // One occurrence does not repeat by itself: the series' rule is edited with the series.
    if form.edits_one_occurrence() {
        return vec![
            Dom::create_span_with_text(
                s.editor_event
                    .as_ref()
                    .and_then(|e| e.repeat.as_ref().map(|rule| azul_appkit::l10n::t_said(&rule.description(e.date))))
                    .unwrap_or_default(),
            )
            .with_id(ids::EDITOR_REPEAT_OCCURRENCE)
            .with_css(SECONDARY),
        ];
    }
    let text = form
        .shown_rule()
        .map(|rule| rule.to_rrule(true))
        .unwrap_or_default();
    match DateRepeatRule::from_rrule(text, picker_day(form.date)).into_option() {
        Some(rule) => vec![DateRepeatPicker::create(rule)
            .with_week_start(azul_appkit::l10n::picker_week_start(s.week_first))
            .with_accessibility_name(label("azcalendar-editor-repeat"))
            .with_on_change(app.clone(), on_repeat_rule as DateRepeatPickerOnChangeCallbackType)
            .dom()
            .with_id(ids::EDITOR_REPEAT)],
        None => vec![
            Dom::create_span_with_text(editor::repeat_label(
                Repeat::Custom,
                form.date,
                form.custom.as_ref(),
            ))
            .with_id(ids::EDITOR_REPEAT_CUSTOM)
            .with_css("margin-right: 8px;"),
            Button::create(label("azcalendar-replace"))
                .with_on_click(app.clone(), on_repeat_replace)
                .dom()
                .with_id(ids::EDITOR_REPEAT_REPLACE),
        ],
    }
}

/// The form (`ids::EDITOR_FORM` holds it): every field of `editor.rs`'s form, the error line and
/// the buttons.
fn form_dom(s: &CalState, form: &EditorForm, app: &RefAny, phone: bool) -> Dom {
    let mut page = Dom::create_div().with_css(PAGE);
    // Why it was not saved stands first: Save is at the top of a phone's window, and the form is longer than that.
    if !form.error.is_empty() {
        page.add_child(
            Dom::create_span_with_text(form.error.as_str())
                .with_id(ids::EDITOR_ERROR)
                .with_css(ERROR),
        );
    }
    // Opened on an occurrence of a series: this occurrence alone, or the whole series.
    if let Some(day) = form.occurrence {
        page.add_child(row(
            phone,
            "azcalendar-editor-edit",
            vec![Segmented::create(StringVec::from(vec![
                AzString::from(t_args(
                    "azcalendar-this-occurrence",
                    &[("day", Arg::from(crate::day_text(DateStyle::ShortDate, day)))],
                )),
                label("azcalendar-whole-series"),
            ]))
            .with_selected_index(usize::from(form.whole_series))
            .with_on_change(app.clone(), on_scope as SegmentedOnChangeCallbackType)
            .dom()
            .with_id(ids::EDITOR_SCOPE)],
        ));
    }
    page.add_child(row(
        phone,
        "azcalendar-editor-subject",
        // a new event starts with its title: the keyboard is there at once
        vec![crate::text_field_at_start(
            &form.title,
            "",
            "azcalendar-editor-subject",
            ids::EDITOR_TITLE,
            app.clone(),
            on_title,
            !form.existing,
        )],
    ));
    let attendees = || {
        row(
            phone,
            "azcalendar-editor-attendees",
            vec![attendees_input(app, form)],
        )
    };
    let location = || {
        row(
            phone,
            "azcalendar-editor-location",
            vec![crate::text_field(
                &form.location,
                "",
                "azcalendar-editor-location",
                ids::EDITOR_LOCATION,
                app.clone(),
                on_location,
            )],
        )
    };
    // A meeting asks who first, an appointment where.
    if form.meeting_request {
        page.add_child(attendees());
        page.add_child(location());
    } else {
        page.add_child(location());
        page.add_child(attendees());
    }
    let mut start = vec![date_picker(
        s,
        form.date,
        "azcalendar-start-date",
        ids::EDITOR_START_DATE,
        app,
        on_start_date,
    )];
    if !form.all_day {
        start.push(time_picker(
            form.start,
            "azcalendar-start-time",
            ids::EDITOR_START_TIME,
            app,
            on_start_time,
        ));
    }
    start.push(check(
        form.all_day,
        "azcalendar-all-day",
        ids::EDITOR_ALL_DAY,
        app,
        on_all_day,
    ));
    page.add_child(row(phone, "azcalendar-editor-start", start));
    let mut end = Vec::new();
    if form.all_day {
        end.push(date_picker(
            s,
            form.last_day,
            "azcalendar-end-date",
            ids::EDITOR_END_DATE,
            app,
            on_end_date,
        ));
    } else {
        end.push(time_picker(
            form.end,
            "azcalendar-end-time",
            ids::EDITOR_END_TIME,
            app,
            on_end_time,
        ));
    }
    page.add_child(row(phone, "azcalendar-editor-end", end));
    // Repeat: the date repeat picker (daily / weekly on days / monthly / yearly, every N, the
    // end), or the event's own rule when it is one the editor cannot show.
    let rows = repeat_rows(s, form, app);
    page.add_child(if form.edits_one_occurrence() || !shows_picker(form) {
        row(phone, "azcalendar-editor-repeat", rows)
    } else {
        // the picker names its own rows
        rows.into_iter()
            .fold(Dom::create_div().with_css("display: flex; flex-direction: column; margin-top: 10px;"), Dom::with_child)
    });

    let reminders: Vec<String> = editor::reminder_choices(form.all_day)
        .iter()
        .map(|(_, l)| l.to_string())
        .collect();
    page.add_child(row(
        phone,
        "azcalendar-editor-reminder",
        vec![crate::drop_down(
            reminders,
            editor::reminder_index(form.reminder, form.all_day),
            "azcalendar-editor-reminder",
            ids::EDITOR_REMINDER,
            app.clone(),
            on_reminder,
        )],
    ));
    let calendars: Vec<String> = s.calendars.iter().map(crate::calendar_name).collect();
    let calendar = s
        .calendars
        .iter()
        .position(|c| c.id == form.calendar)
        .unwrap_or(0);
    page.add_child(row(
        phone,
        "azcalendar-editor-calendar",
        vec![crate::drop_down(
            calendars,
            calendar,
            "azcalendar-editor-calendar",
            ids::EDITOR_CALENDAR,
            app.clone(),
            on_calendar,
        )],
    ));
    let mut meet = vec![check(
        form.add_meet,
        "azcalendar-add-meet-link",
        ids::EDITOR_MEET,
        app,
        on_meet,
    )];
    if form.add_meet {
        let text = match &form.meeting {
            Some(m) if m.pending => {
                t_args("azcalendar-link-waits", &[("link", Arg::from(&m.link))])
            }
            Some(m) => m.link.clone(),
            None => t(timegrid::WILL_MINT),
        };
        meet.push(
            Dom::create_span_with_text(text).with_css(format!("font-size: 0.75rem; {SECONDARY}")),
        );
    }
    page.add_child(row(phone, "AzMeet", meet));
    page.add_child(
        Dom::create_span_with_text(label("azcalendar-notes"))
            .with_css(format!("font-size: 0.8125rem; margin-top: 12px; margin-bottom: 4px; {SECONDARY}")),
    );
    page.add_child(
        TextArea::create()
            .with_text(form.notes.as_str())
            .with_accessibility_name(label("azcalendar-notes"))
            .with_on_text_input(app.clone(), on_notes as TextAreaOnTextInputCallbackType)
            .dom()
            .with_id(ids::EDITOR_NOTES)
            .with_css("min-height: 120px;"),
    );
    let mut buttons = Dom::create_div().with_css(if phone {
        "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px; margin-top: 20px;"
    } else {
        "display: flex; flex-direction: row; align-items: center; margin-top: 20px;"
    });
    if form.existing {
        // a repeating event: the date it was opened on first, the whole series after it
        if s.editor_occurrence.is_some() {
            buttons.add_child(
                Button::create(label("azcalendar-delete-occurrence"))
                    .with_on_click(app.clone(), on_delete_occurrence)
                    .dom()
                    .with_id(ids::EDITOR_DELETE_OCCURRENCE)
                    .with_css("margin-right: 8px;"),
            );
        }
        buttons.add_child(
            Button::with_type(label(crate::ui_sheet::delete_label(s.editor_occurrence.is_some())), ButtonType::Danger)
                .with_on_click(app.clone(), on_delete)
                .dom()
                .with_id(ids::EDITOR_DELETE)
                .with_css("margin-right: 8px;"),
        );
    }
    if !phone {
        buttons.add_child(Dom::create_div().with_css("flex-grow: 1;"));
        buttons.add_child(
            Button::create(label("kit-button-cancel"))
                .with_on_click(app.clone(), on_cancel)
                .dom()
                .with_id(ids::EDITOR_CANCEL)
                .with_css("margin-right: 8px;"),
        );
        buttons.add_child(
            Button::with_type(label("azcalendar-save-close"), ButtonType::Primary)
                .with_on_click(app.clone(), on_save)
                .dom()
                .with_id(ids::EDITOR_SAVE),
        );
    }
    page.with_child(buttons)
}

// ==== The form's callbacks ====

/// Runs `edit` on the open form; it answers whether the window is rebuilt.
fn with_form(data: &mut RefAny, edit: impl FnOnce(&mut EditorForm) -> bool) -> Update {
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let Some(form) = s.editor.as_mut() else {
        return Update::DoNothing;
    };
    form.error.clear();
    if edit(form) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

extern "C" fn on_title(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    with_form(&mut data, |f| {
        f.title = text;
        false
    });
    crate::typed()
}

extern "C" fn on_location(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    with_form(&mut data, |f| {
        f.location = text;
        false
    });
    crate::typed()
}

/// The attendees: azul's `TokenInput`, each attendee a token (`x` removes it), what is typed
/// checked as an address when a separator, Enter or Tab ends it (AzMail's To line's rule).
fn attendees_input(app: &RefAny, form: &EditorForm) -> Dom {
    let tokens = || {
        StringVec::from_vec(
            azul_pim::mail_address::split_address_line(&form.attendees)
                .into_iter()
                .map(AzString::from)
                .collect(),
        )
    };
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0; margin-right: 8px;")
        .with_child(
            TokenInput::create(tokens(), label("azcalendar-editor-attendees"))
                .with_state(TokenInputState::create(tokens()).with_text(form.attendees_typed.as_str()))
                .with_on_event(app.clone(), on_attendees_event as TokenInputOnEventCallbackType)
                .with_on_validate(app.clone(), on_validate_attendee as TokenInputOnValidateCallbackType)
                .dom()
                .with_id(ids::EDITOR_ATTENDEES),
        )
}

/// A token added or removed: the attendees line; typing: what is still typed; a refused entry:
/// the editor says why.
extern "C" fn on_attendees_event(
    mut data: RefAny,
    _info: CallbackInfo,
    event: TokenInputEvent,
) -> Update {
    let tokens: Vec<String> = event
        .state
        .tokens
        .as_slice()
        .iter()
        .map(|token| token.as_str().to_string())
        .collect();
    let typed = event.state.text.as_str().to_string();
    let refused = event.message.as_str().to_string();
    let kind = event.kind;
    with_form(&mut data, |f| {
        f.attendees_typed = typed;
        match kind {
            TokenInputEventKind::Add | TokenInputEventKind::Remove => {
                f.attendees = tokens.join(", ");
                true
            }
            TokenInputEventKind::Refuse => {
                f.error = refused;
                true
            }
            _ => false,
        }
    })
}

/// An attendee is a token only when it holds an address a person can be invited at.
extern "C" fn on_validate_attendee(
    _data: RefAny,
    _info: CallbackInfo,
    token: AzString,
) -> TokenInputVerdict {
    match azul_pim::mail_address::entry_token(token.as_str(), false) {
        Some(entry) => TokenInputVerdict::create_accepted(AzString::from(entry)),
        None => TokenInputVerdict::create_refused(AzString::from(editor::not_an_address(
            token.as_str(),
        ))),
    }
}

extern "C" fn on_notes(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextAreaState,
) -> OnTextInputReturn {
    let text: String = state.get_text().to_string();
    with_form(&mut data, |f| {
        f.notes = text;
        false
    });
    crate::typed()
}

/// The start date: the end date (an all-day event's) and a repeat's last date move along; the
/// repeat's labels name the new day.
extern "C" fn on_start_date(
    mut data: RefAny,
    _info: CallbackInfo,
    state: DatePickerState,
) -> Update {
    let Some(date) = crate::picked(state) else {
        return Update::DoNothing;
    };
    with_form(&mut data, |f| {
        f.set_date(date);
        true
    })
}

extern "C" fn on_end_date(mut data: RefAny, _info: CallbackInfo, state: DatePickerState) -> Update {
    let Some(date) = crate::picked(state) else {
        return Update::DoNothing;
    };
    with_form(&mut data, |f| {
        let turned = (date.year(), date.month()) != (f.last_day.year(), f.last_day.month());
        f.set_last_day(date);
        turned
    })
}

/// The time a time picker reports.
fn time_of(state: TimePickerState) -> Option<NaiveTime> {
    let hour = if state.is_24h {
        state.hour
    } else {
        state.hour % 12 + if state.is_pm { 12 } else { 0 }
    };
    NaiveTime::from_hms_opt(hour, state.minute, 0)
}

/// The start time: the end moves with it, keeping the event's length (held to the day).
extern "C" fn on_start_time(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TimePickerState,
) -> Update {
    let Some(start) = time_of(state) else {
        return Update::DoNothing;
    };
    with_form(&mut data, |f| {
        let length = week::minute_of_day(f.end).saturating_sub(week::minute_of_day(f.start));
        f.start = start;
        f.end = week::time_of_minute(week::minute_of_day(start) + length.max(15));
        true
    })
}

extern "C" fn on_end_time(mut data: RefAny, _info: CallbackInfo, state: TimePickerState) -> Update {
    let Some(end) = time_of(state) else {
        return Update::DoNothing;
    };
    with_form(&mut data, |f| {
        f.end = end;
        false
    })
}

extern "C" fn on_all_day(mut data: RefAny, _info: CallbackInfo, state: CheckBoxState) -> Update {
    with_form(&mut data, |f| {
        f.set_all_day(state.checked);
        true
    })
}

/// An RRULE's parts as the form's rows see them: INTERVAL and COUNT without their numbers
/// (typing a number changes no row), every other part as it is.
fn rows_of(rrule: &str) -> Vec<&str> {
    rrule
        .split(';')
        .map(|part| match part.split_once('=') {
            Some((key @ ("INTERVAL" | "COUNT"), _)) => key,
            _ => part,
        })
        .collect()
}

/// The date repeat picker changed the rule: the form takes it (a rule of the form's choices,
/// or one of its own). The window is rebuilt unless only a number was typed.
extern "C" fn on_repeat_rule(mut data: RefAny, _info: CallbackInfo, rule: DateRepeatRule) -> Update {
    let text = rule.to_rrule().as_str().to_string();
    let parsed = if text.is_empty() {
        None
    } else {
        match crate::rrule::Rule::parse(&text) {
            Ok(parsed) => Some(parsed),
            Err(e) => {
                eprintln!("[azcalendar] the date repeat picker's rule {text:?}: {e}");
                return Update::DoNothing;
            }
        }
    };
    with_form(&mut data, |f| {
        let before = f
            .shown_rule()
            .map(|r| r.to_rrule(true))
            .unwrap_or_default();
        f.set_rule(parsed);
        rows_of(&before) != rows_of(&text)
    })
}

/// "This occurrence" / "The whole series": the form moves to the occurrence's day or to the
/// series' first day.
extern "C" fn on_scope(mut data: RefAny, _info: CallbackInfo, state: SegmentedState) -> Update {
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(form) = s.editor.as_mut() else {
        return Update::DoNothing;
    };
    let Some(first) = s.events.iter().find(|e| e.id == form.id).map(|e| e.date) else {
        return Update::DoNothing;
    };
    form.error.clear();
    form.set_whole_series(state.selected_index == 1, first);
    Update::RefreshDom
}

/// "Replace" beside a rule the date repeat picker cannot show: the event no longer repeats by
/// it, and the editor shows, to make a new rule with.
extern "C" fn on_repeat_replace(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_form(&mut data, |f| {
        f.set_rule(None);
        true
    })
}

extern "C" fn on_reminder(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_form(&mut data, |f| {
        if let Some((minutes, _)) = editor::reminder_choices(f.all_day).get(index) {
            f.reminder = *minutes;
        }
        false
    })
}

extern "C" fn on_calendar(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(id) = s.calendars.get(index).map(|c| c.id.clone()) else {
        return Update::DoNothing;
    };
    if let Some(form) = s.editor.as_mut() {
        form.calendar = id;
    }
    Update::DoNothing
}

extern "C" fn on_meet(mut data: RefAny, _info: CallbackInfo, state: CheckBoxState) -> Update {
    with_form(&mut data, |f| {
        f.add_meet = state.checked;
        true
    })
}

/// The ribbon's "Add AzMeet Link": ticks or clears it.
extern "C" fn on_meet_label(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_form(&mut data, |f| {
        f.add_meet = !f.add_meet;
        true
    })
}

// ==== Save, delete, close ====

/// Save & Close (Ctrl / Cmd + S): writes the event (with "Add AzMeet link", a link made here,
/// pending until the main window's sync registers it), closes the window and shows the event
/// in the main one.
extern "C" fn on_save(mut data: RefAny, mut info: CallbackInfo) -> Update {
    save(&mut data, &mut info)
}

fn save(data: &mut RefAny, info: &mut CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let server = s.server.clone();
    let Some(form) = s.editor.as_mut() else {
        return Update::DoNothing;
    };
    form.error.clear();
    if form.add_meet && form.meeting.is_none() {
        form.meeting = crate::new_meeting(&server);
        if form.meeting.is_none() {
            form.error = t("azcalendar-no-random-bytes");
            eprintln!("[azcalendar] cannot save: {}", form.error);
            return Update::RefreshDom;
        }
    }
    let meeting = if form.add_meet { form.meeting.clone() } else { None };
    // One occurrence of a series: the series skips its day, the occurrence is an event of its
    // own. Anything else: the form's event.
    let made = if form.edits_one_occurrence() {
        match s.events.iter().find(|e| e.id == form.id) {
            Some(series) => form
                .occurrence_events(series, &event::new_event_id(), meeting)
                .map(|(kept, one)| vec![kept, one]),
            None => Err(t("azcalendar-series-gone")),
        }
    } else {
        form.event(meeting).map(|event| vec![event])
    };
    let events = match made {
        Ok(events) => events,
        Err(message) => {
            eprintln!("[azcalendar] cannot save: {message}");
            form.error = message;
            return Update::RefreshDom;
        }
    };
    let before = events.len();
    let events = crate::outside::with_changes_outside(&s.events, s.editor_event.as_ref(), events);
    let both = events.len() > before;
    // The window shows the last one next: the event, or the occurrence.
    let Some(last) = events.last().cloned() else {
        return Update::DoNothing;
    };
    let (date, start, title) = (last.date, last.start, last.title.clone());
    let stored = match crate::server_events::store_date(s, &events) {
        Some(stored) => stored,
        None => events.into_iter().try_for_each(|event| s.store_event(event).map(drop)),
    };
    if let Err(message) = stored {
        eprintln!("[azcalendar] {message}");
        if let Some(form) = s.editor.as_mut() {
            form.error = message;
        }
        return Update::RefreshDom;
    }
    crate::chrome::show_calendar_of(s, &last);
    // the event stands in the view: only what one does not see there is said
    s.notice = if both {
        crate::l10n::say("azcalendar-both-kept", &[("title", Arg::from(&title))])
    } else {
        azul_appkit::l10n::Text::default()
    };
    closed(s);
    timegrid::reveal(s, info, date, start);
    info.close_window();
    Update::RefreshDomAllWindows
}

/// Cancel / Close: the window goes, nothing is saved.
extern "C" fn on_cancel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // An edited appointment asks first (Outlook's "Do you want to save changes?"): the close
    // guard holds the close and asks; a clean one closes (`on_editor_close_requested`).
    if data.downcast_ref::<CalState>().is_none_or(|s| s.editor.is_none()) {
        return Update::DoNothing;
    }
    info.close_window();
    Update::DoNothing
}

/// Delete: the event's file goes (every occurrence of a repeating one).
extern "C" fn on_delete(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some((id, existing)) = s.editor.as_ref().map(|f| (f.id.clone(), f.existing)) else {
        return Update::DoNothing;
    };
    if existing {
        // As from the calendar: the notice offers Undo.
        crate::chrome::delete_event(s, &id);
    }
    closed(s);
    info.close_window();
    Update::RefreshDomAllWindows
}

/// Delete This Occurrence: the repeating event skips the day it was opened on.
extern "C" fn on_delete_occurrence(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let (Some(day), Some(id)) = (s.editor_occurrence, s.editor.as_ref().map(|f| f.id.clone()))
    else {
        return Update::DoNothing;
    };
    let Some(mut event) = s.events.iter().find(|e| e.id == id).cloned() else {
        return Update::DoNothing;
    };
    let previous = event.clone();
    event.except.push(day);
    let stored = event
        .check()
        .map_err(|e| editor::error_text(&e))
        .and_then(|event| s.store_event(event));
    match stored {
        Ok(_) => {
            s.selected = None;
            s.notice = crate::l10n::say(
                "azcalendar-occurrence-removed",
                &[(
                    "day",
                    Arg::from(crate::day_text(DateStyle::WeekdayDayMonth, day)),
                )],
            );
            s.undo_says = s.notice.clone();
            s.undo = Some(crate::Undo::Skipped(previous, day));
            closed(s);
            info.close_window();
            Update::RefreshDomAllWindows
        }
        Err(message) => {
            if let Some(form) = s.editor.as_mut() {
                form.error = message;
            }
            Update::RefreshDom
        }
    }
}

/// The window is closed by its close button (or the system): the form goes unsaved.
extern "C" fn on_editor_close_requested(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    // An edited appointment is not lost to the close button: the close guard holds the
    // close (its dirty check is `editor_dirty_check`) and asks "save changes?"
    // (`on_editor_answer` hears it). A clean one closes, and its form goes with it.
    if s.editor.is_none() || s.editor_dirty() {
        return Update::DoNothing;
    }
    closed(&mut s);
    Update::RefreshDomAllWindows
}

/// The close guard asks this when a close request arrives: does the form hold edits NOW (it
/// differs from the one the editor opened with)? A form just saved is gone, so a Save & Close
/// passes.
extern "C" fn editor_dirty_check(mut data: RefAny, _info: CallbackInfo) -> CloseGuardDocumentState {
    match data.downcast_ref::<CalState>() {
        Some(s) if s.editor_dirty() => CloseGuardDocumentState::Unsaved,
        _ => CloseGuardDocumentState::Saved,
    }
}

/// The answer to "save changes?": Save saves and closes (or shows why it cannot), Don't Save
/// drops the form (the guard closes the window), Cancel keeps the window as it is.
extern "C" fn on_editor_answer(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: CloseGuardEvent,
) -> Update {
    match event.kind {
        CloseGuardEventKind::Save => {
            if let Some(mut s) = data.downcast_mut::<CalState>() {
                s.editor_asking = false;
            }
            save(&mut data, &mut info)
        }
        CloseGuardEventKind::Discard => {
            let Some(mut s) = data.downcast_mut::<CalState>() else {
                return Update::DoNothing;
            };
            closed(&mut s);
            Update::RefreshDomAllWindows
        }
        // The guard held a close of an edited appointment: show the question.
        CloseGuardEventKind::Ask => {
            let Some(mut s) = data.downcast_mut::<CalState>() else {
                return Update::DoNothing;
            };
            s.editor_asking = true;
            println!("AZCAL_EDITOR asking");
            Update::RefreshDom
        }
        CloseGuardEventKind::Cancel => {
            let Some(mut s) = data.downcast_mut::<CalState>() else {
                return Update::DoNothing;
            };
            s.editor_asking = false;
            Update::RefreshDom
        }
    }
}

/// Ctrl / Cmd + S (or + Enter) saves and closes; Escape (a phone's BACK) closes, and an edited
/// appointment asks first (the close guard).
extern "C" fn on_editor_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    let m = info.get_key_modifiers();
    if m.primary_down()
        && matches!(
            key,
            Some(VirtualKeyCode::S | VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter)
        )
    {
        info.prevent_default();
        return save(&mut data, &mut info);
    }
    let asking = data.downcast_ref::<CalState>().is_none_or(|s| s.editor_asking);
    if key == Some(VirtualKeyCode::Escape) && !m.primary_down() && !m.alt && !asking {
        info.prevent_default();
        return on_cancel(data, info);
    }
    Update::DoNothing
}

use alloc::{string::String, vec, vec::Vec};

use azul_css::system::AudioMetrics;

use super::*;
use crate::{a11y::AccessibilityInfo, dom::TabIndex, refany::RefAny};

/// Both OS switches on: what a phone reports with "Touch sounds" enabled and the ringer up.
const SWITCHES_ON: AudioMetrics = AudioMetrics {
    event_sounds_enabled: true,
    input_feedback_sounds_enabled: true,
};

/// The route of `sound` on `platform` with the app's sounds on and the OS switches on.
fn plain(sound: SystemSound, platform: SoundPlatform) -> SoundRoute {
    route(sound, platform, SoundConfig::default(), SWITCHES_ON)
}

fn labels(platform: SoundPlatform) -> Vec<(&'static str, String)> {
    ALL_SYSTEM_SOUNDS
        .iter()
        .map(|sound| (sound.name(), plain(*sound, platform).label()))
        .collect()
}

fn label_of(sound: SystemSound, platform: SoundPlatform) -> String {
    plain(sound, platform).label()
}

#[test]
fn the_list_of_all_sounds_is_in_declaration_order_and_complete() {
    assert_eq!(ALL_SYSTEM_SOUNDS.len(), SYSTEM_SOUND_COUNT);
    for (position, sound) in ALL_SYSTEM_SOUNDS.iter().enumerate() {
        assert_eq!(
            sound.index(),
            position,
            "{sound:?} is not at its own index of ALL_SYSTEM_SOUNDS"
        );
    }
    // the last variant of the enum is the last of the list: a new variant has to be added to both
    assert_eq!(
        ALL_SYSTEM_SOUNDS[SYSTEM_SOUND_COUNT - 1],
        SystemSound::ScreenCapture
    );
    assert_eq!(SystemSound::ScreenCapture.index(), SYSTEM_SOUND_COUNT - 1);
}

#[test]
fn a_sound_is_found_by_its_name_in_any_case_and_an_unknown_name_is_not_a_sound() {
    for sound in &ALL_SYSTEM_SOUNDS {
        assert_eq!(SystemSound::from_name(sound.name()), Some(*sound));
        assert_eq!(
            SystemSound::from_name(&sound.name().to_ascii_lowercase()),
            Some(*sound)
        );
        assert_eq!(
            SystemSound::from_name(&alloc::format!("  {}  ", sound.name())),
            Some(*sound),
            "the surrounding spaces of a name are ignored"
        );
    }
    assert_eq!(SystemSound::from_name("Thunk"), None);
    assert_eq!(SystemSound::from_name(""), None);
}

#[test]
fn thirteen_sounds_are_input_feedback_and_twelve_are_events() {
    let input = ALL_SYSTEM_SOUNDS
        .iter()
        .filter(|sound| sound.class() == SoundClass::InputFeedback)
        .count();
    assert_eq!(input, 13);
    assert_eq!(SYSTEM_SOUND_COUNT - input, 12);
    assert_eq!(SystemSound::TabChange.class(), SoundClass::InputFeedback);
    assert_eq!(SystemSound::Notification.class(), SoundClass::Event);
    assert_eq!(SystemSound::CameraShutter.class(), SoundClass::Event);
}

#[test]
fn every_fallback_chain_ends_and_none_loops() {
    for start in &ALL_SYSTEM_SOUNDS {
        let mut seen = vec![*start];
        let mut current = start.fallback();
        while let Some(next) = current {
            assert!(
                !seen.contains(&next),
                "the fallback chain of {start:?} loops at {next:?}"
            );
            seen.push(next);
            assert!(
                seen.len() <= SYSTEM_SOUND_COUNT,
                "the chain of {start:?} is too long"
            );
            current = next.fallback();
        }
    }
}

#[test]
fn the_fallbacks_follow_the_meaning() {
    assert_eq!(SystemSound::DropReject.fallback(), Some(SystemSound::Error));
    assert_eq!(SystemSound::DropAccept.fallback(), Some(SystemSound::Click));
    assert_eq!(
        SystemSound::TrashEmpty.fallback(),
        Some(SystemSound::Delete)
    );
    assert_eq!(
        SystemSound::ScreenCapture.fallback(),
        Some(SystemSound::CameraShutter)
    );
    assert_eq!(SystemSound::Question.fallback(), Some(SystemSound::Info));
    assert_eq!(SystemSound::TabChange.fallback(), Some(SystemSound::Tick));
    assert_eq!(SystemSound::Tick.fallback(), Some(SystemSound::Click));
    assert_eq!(SystemSound::Click.fallback(), None);
}

#[test]
fn the_haptic_idiom_is_a_selection_for_the_toggles_and_the_notification_haptics_for_the_results() {
    for sound in [
        SystemSound::Tick,
        SystemSound::ToggleOn,
        SystemSound::ToggleOff,
        SystemSound::TabChange,
    ] {
        assert_eq!(sound.haptic(), Some(HapticPattern::Selection), "{sound:?}");
    }
    assert_eq!(SystemSound::Success.haptic(), Some(HapticPattern::Success));
    assert_eq!(SystemSound::Warning.haptic(), Some(HapticPattern::Warning));
    assert_eq!(SystemSound::Error.haptic(), Some(HapticPattern::Error));
    assert_eq!(SystemSound::DropReject.haptic(), Some(HapticPattern::Error));
    assert_eq!(
        SystemSound::Click.haptic(),
        None,
        "a click has no haptic idiom"
    );
    assert_eq!(SystemSound::Notification.haptic(), None);
}

// Android table

#[test]
fn the_whole_table_of_android() {
    let android = labels(SoundPlatform::Android);
    let expected = [
        ("Click", "system:android:FX_KEY_CLICK"),
        ("Tick", "system:android:FX_FOCUS_NAVIGATION_DOWN"),
        ("ToggleOn", "system:android:FX_KEY_CLICK"),
        ("ToggleOff", "system:android:FX_KEY_CLICK"),
        ("MenuOpen", "none:no-system-route"),
        ("MenuClose", "none:no-system-route"),
        ("Expand", "system:android:FX_KEY_CLICK"),
        ("Collapse", "system:android:FX_KEY_CLICK"),
        ("TabChange", "system:android:FX_KEY_CLICK"),
        ("Back", "system:android:FX_BACK"),
        ("DragStart", "none:no-system-route"),
        ("DropAccept", "system:android:FX_KEY_CLICK"),
        ("DropReject", "system:android:FX_KEYPRESS_INVALID"),
        ("Notification", "ringtone:android:notification"),
        ("Success", "ringtone:android:notification"),
        ("Info", "ringtone:android:notification"),
        ("Question", "ringtone:android:notification"),
        ("Warning", "system:android:FX_KEYPRESS_INVALID"),
        ("Error", "system:android:FX_KEYPRESS_INVALID"),
        ("Bell", "system:android:FX_KEYPRESS_INVALID"),
        ("Delete", "none:no-system-route"),
        ("TrashEmpty", "none:no-system-route"),
        ("Send", "none:no-system-route"),
        ("CameraShutter", "media-action:android:SHUTTER_CLICK"),
        ("ScreenCapture", "media-action:android:SHUTTER_CLICK"),
    ];
    assert_eq!(android.len(), expected.len());
    for ((name, label), (want_name, want_label)) in android.iter().zip(expected.iter()) {
        assert_eq!(name, want_name);
        assert_eq!(label, want_label, "the route of {name} on Android");
    }
}

#[test]
fn the_tick_and_the_back_name_a_second_constant_for_an_os_that_lacks_the_first() {
    assert_eq!(
        plain(SystemSound::Back, SoundPlatform::Android),
        SoundRoute::Effect {
            platform: SoundPlatform::Android,
            name: "FX_BACK",
            fallback: Some("FX_KEY_CLICK"),
        },
        "FX_BACK is API 31: an older OS plays the click"
    );
    assert_eq!(
        plain(SystemSound::Tick, SoundPlatform::Android),
        SoundRoute::Effect {
            platform: SoundPlatform::Android,
            name: "FX_FOCUS_NAVIGATION_DOWN",
            fallback: Some("FX_KEY_CLICK"),
        }
    );
}

#[test]
fn the_tab_change_of_a_pager_ticks_on_android_and_is_a_selection_on_ios() {
    assert_eq!(
        label_of(SystemSound::TabChange, SoundPlatform::Android),
        "system:android:FX_KEY_CLICK"
    );
    assert_eq!(
        label_of(SystemSound::TabChange, SoundPlatform::Ios),
        "haptic:Selection"
    );
    for desktop in [
        SoundPlatform::MacOs,
        SoundPlatform::Windows,
        SoundPlatform::Linux,
        SoundPlatform::Other,
    ] {
        assert_eq!(
            label_of(SystemSound::TabChange, desktop),
            "none:no-system-route",
            "{desktop:?} is silent under the native widget sounds"
        );
    }
}

// iOS table

#[test]
fn the_whole_table_of_ios_is_the_haptic_idiom_and_nothing_else() {
    let ios = labels(SoundPlatform::Ios);
    for (name, label) in &ios {
        let sound = SystemSound::from_name(name).expect("a name of the list");
        match sound.haptic() {
            Some(pattern) => assert_eq!(label, &alloc::format!("haptic:{pattern:?}"), "{name}"),
            None => assert_eq!(label, "none:no-system-route", "{name}"),
        }
        assert!(
            !label.starts_with("system:") && !label.starts_with("ringtone:"),
            "iOS plays no sound: the built-in ids are undocumented ({name}: {label})"
        );
    }
}

// Gating

#[test]
fn the_apps_mute_silences_every_sound_and_a_haptic_too() {
    let muted = SoundConfig {
        enabled: false,
        ..SoundConfig::default()
    };
    for platform in [
        SoundPlatform::Android,
        SoundPlatform::Ios,
        SoundPlatform::Linux,
    ] {
        for sound in &ALL_SYSTEM_SOUNDS {
            let routed = route(*sound, platform, muted, SWITCHES_ON);
            if matches!(routed, SoundRoute::MediaAction { .. }) {
                continue;
            }
            assert_eq!(
                routed,
                SoundRoute::Silent(Silence::AppMuted),
                "{sound:?} on {platform:?} must be silent when the app is muted"
            );
        }
    }
}

#[test]
fn the_camera_shutter_survives_the_mute_on_android_where_the_os_requires_it() {
    let muted = SoundConfig {
        enabled: false,
        ..SoundConfig::default()
    };
    for sound in [SystemSound::CameraShutter, SystemSound::ScreenCapture] {
        assert_eq!(
            route(sound, SoundPlatform::Android, muted, SWITCHES_ON),
            SoundRoute::MediaAction {
                platform: SoundPlatform::Android,
                name: "SHUTTER_CLICK",
                only_if_required: true,
            },
            "{sound:?}: the app's mute does not waive a sound the region requires"
        );
        assert_eq!(
            route(
                sound,
                SoundPlatform::Android,
                SoundConfig::default(),
                SWITCHES_ON
            ),
            SoundRoute::MediaAction {
                platform: SoundPlatform::Android,
                name: "SHUTTER_CLICK",
                only_if_required: false,
            }
        );
    }
}

#[test]
fn touch_sounds_off_silences_every_android_effect_even_the_error_that_is_an_event() {
    let touch_sounds_off = AudioMetrics {
        event_sounds_enabled: true,
        input_feedback_sounds_enabled: false,
    };
    for sound in [
        SystemSound::Click,
        SystemSound::Tick,
        SystemSound::TabChange,
        SystemSound::Back,
        SystemSound::Error,
        SystemSound::Warning,
        SystemSound::Bell,
    ] {
        assert_eq!(
            route(
                sound,
                SoundPlatform::Android,
                SoundConfig::default(),
                touch_sounds_off
            ),
            SoundRoute::Silent(Silence::OsInputFeedbackOff),
            "{sound:?} is played by AudioManager.playSoundEffect, which obeys Touch sounds"
        );
    }
    // the tone of the notification is not a touch sound: the ringer mode decides, not the switch
    assert_eq!(
        route(
            SystemSound::Notification,
            SoundPlatform::Android,
            SoundConfig::default(),
            touch_sounds_off
        )
        .label(),
        "ringtone:android:notification"
    );
}

#[test]
fn the_event_switch_silences_the_notification_tone_and_the_shutter_but_not_a_click() {
    let events_off = AudioMetrics {
        event_sounds_enabled: false,
        input_feedback_sounds_enabled: true,
    };
    for sound in [
        SystemSound::Notification,
        SystemSound::Success,
        SystemSound::CameraShutter,
    ] {
        assert_eq!(
            route(
                sound,
                SoundPlatform::Android,
                SoundConfig::default(),
                events_off
            ),
            SoundRoute::Silent(Silence::OsEventSoundsOff),
            "{sound:?}"
        );
    }
    assert_eq!(
        route(
            SystemSound::Click,
            SoundPlatform::Android,
            SoundConfig::default(),
            events_off
        )
        .label(),
        "system:android:FX_KEY_CLICK"
    );
}

#[test]
fn a_haptic_is_not_silenced_by_a_sound_switch() {
    let all_off = AudioMetrics {
        event_sounds_enabled: false,
        input_feedback_sounds_enabled: false,
    };
    assert_eq!(
        route(
            SystemSound::TabChange,
            SoundPlatform::Ios,
            SoundConfig::default(),
            all_off
        )
        .label(),
        "haptic:Selection"
    );
    assert_eq!(
        route(
            SystemSound::Error,
            SoundPlatform::Ios,
            SoundConfig::default(),
            all_off
        )
        .label(),
        "haptic:Error"
    );
}

#[test]
fn a_sound_with_no_route_says_so_and_does_not_borrow_another_gate() {
    let all_off = AudioMetrics {
        event_sounds_enabled: false,
        input_feedback_sounds_enabled: false,
    };
    assert_eq!(
        route(
            SystemSound::MenuOpen,
            SoundPlatform::Android,
            SoundConfig::default(),
            all_off
        ),
        SoundRoute::Silent(Silence::NoSystemRoute)
    );
    assert_eq!(
        route(
            SystemSound::Click,
            SoundPlatform::Windows,
            SoundConfig::default(),
            SWITCHES_ON
        ),
        SoundRoute::Silent(Silence::NoSystemRoute)
    );
}

#[test]
fn the_default_metrics_of_an_os_that_was_not_asked_keep_touch_sounds_off() {
    // `AudioMetrics::default()` is what a window has before its shell reads the OS: input
    // feedback is OFF, so a sound is not played on a guess.
    assert_eq!(
        route(
            SystemSound::Click,
            SoundPlatform::Android,
            SoundConfig::default(),
            AudioMetrics::default()
        ),
        SoundRoute::Silent(Silence::OsInputFeedbackOff)
    );
}

/// What each platform's own toolkit does by itself, and what the app makes of it.
#[test]
fn the_controls_make_the_sounds_of_the_platforms_own_toolkit_unless_the_app_decides() {
    let native = SoundConfig::default();
    for (platform, plays, silent) in [
        (SoundPlatform::Android, &[SystemSound::Click, SystemSound::ToggleOn, SystemSound::Tick][..], SystemSound::Error),
        (SoundPlatform::Ios, &[SystemSound::ToggleOn, SystemSound::ToggleOff, SystemSound::TabChange], SystemSound::Click),
        (SoundPlatform::Windows, &[SystemSound::Info, SystemSound::Question, SystemSound::Error], SystemSound::Click),
        (SoundPlatform::MacOs, &[], SystemSound::Error),
        (SoundPlatform::Linux, &[], SystemSound::Click),
        (SoundPlatform::Other, &[], SystemSound::Click),
    ] {
        for sound in plays {
            assert!(native.widgets_play(*sound, platform), "{sound:?} on {platform:?}");
        }
        assert!(!native.widgets_play(silent, platform), "{silent:?} on {platform:?}");
    }
    let on = SoundConfig { widget_sounds: WidgetSounds::On, ..native };
    let off = SoundConfig { widget_sounds: WidgetSounds::Off, ..native };
    let muted = SoundConfig { enabled: false, ..on };
    for sound in ALL_SYSTEM_SOUNDS {
        assert!(on.widgets_play(sound, SoundPlatform::Linux), "{sound:?}");
        assert!(!off.widgets_play(sound, SoundPlatform::Android), "{sound:?}");
        assert!(!muted.widgets_play(sound, SoundPlatform::Android), "{sound:?}");
    }
}

/// A control asks by itself: where the controls are silent it is not heard, and the recording says why. What the app asks
/// for is heard whatever the controls do.
#[test]
fn a_control_is_heard_where_the_controls_are_and_the_app_everywhere() {
    let asked = |asked_by, sound, platform, widget_sounds| {
        route_asked_by(asked_by, sound, platform, SoundConfig { widget_sounds, ..SoundConfig::default() }, SWITCHES_ON)
    };
    let heard = plain(SystemSound::Click, SoundPlatform::Android);
    let (android, windows) = (SoundPlatform::Android, SoundPlatform::Windows);
    assert_eq!(asked(SoundAskedBy::Control, SystemSound::Click, android, WidgetSounds::Native), heard);
    assert_eq!(asked(SoundAskedBy::App, SystemSound::Click, android, WidgetSounds::Off), heard);
    let silent = SoundRoute::Silent(Silence::ControlsSilent);
    assert_eq!(asked(SoundAskedBy::Control, SystemSound::Click, android, WidgetSounds::Off), silent);
    assert_eq!(asked(SoundAskedBy::Control, SystemSound::Click, windows, WidgetSounds::Native), silent);
    assert_eq!(silent.label(), "none:controls-silent");
    assert_eq!(
        route_asked_by(
            SoundAskedBy::Control,
            SystemSound::Click,
            android,
            SoundConfig { enabled: false, ..SoundConfig::default() },
            SWITCHES_ON,
        ),
        SoundRoute::Silent(Silence::AppMuted),
        "the app's mute is the reason, not the controls"
    );
}

/// A node with `role` and `states`.
fn a_node(role: AccessibilityRole, states: &[AccessibilityState]) -> NodeData {
    let info = AccessibilityInfo { role, states: states.to_vec().into(), ..AccessibilityInfo::default() };
    let mut node = NodeData::create_div();
    node.set_accessibility_info(info);
    node
}

/// A `div` that hears `filter`.
fn hearing(filter: HoverEventFilter) -> NodeData {
    NodeData::create_div().with_callback(EventFilter::Hover(filter), RefAny::new(0_u32), 0_usize)
}

/// The sound says what the press does to the state the control has now.
#[test]
fn a_press_sounds_like_what_it_does_to_the_control() {
    use AccessibilityRole as R;
    use AccessibilityState as S;
    for (role, states, sound) in [
        (R::Switch, &[S::CheckedFalse][..], SystemSound::ToggleOn),
        (R::Switch, &[S::CheckedTrue], SystemSound::ToggleOff),
        (R::CheckButton, &[S::CheckedFalse], SystemSound::ToggleOn),
        (R::CheckButton, &[S::CheckedMixed], SystemSound::ToggleOn),
        (R::CheckButton, &[S::CheckedTrue], SystemSound::ToggleOff),
        (R::RadioButton, &[S::CheckedFalse], SystemSound::ToggleOn),
        (R::RadioButton, &[S::CheckedTrue], SystemSound::Click),
        (R::PageTab, &[S::Unselected], SystemSound::TabChange),
        (R::PageTab, &[S::Selected], SystemSound::Click),
        (R::PushButton, &[], SystemSound::Click),
        (R::Link, &[], SystemSound::Click),
        (R::MenuItem, &[], SystemSound::Click),
        (R::PushButton, &[S::Collapsed], SystemSound::Expand),
        (R::PushButton, &[S::Expanded], SystemSound::Collapse),
    ] {
        assert_eq!(activation_sound(&a_node(role, states)), ActivationSound::Plays(sound), "{role:?} {states:?}");
    }
    let not_now = a_node(R::Switch, &[S::CheckedFalse, S::Unavailable]);
    assert_eq!(activation_sound(&not_now), ActivationSound::Silent, "a control that cannot be used");
}

/// What is a control: a button without a role too, and a `div` an app made into one (it hears `Click` and takes the focus).
#[test]
fn a_surface_is_no_control_and_a_field_is_silent() {
    let click = ActivationSound::Plays(SystemSound::Click);
    assert_eq!(activation_sound(&NodeData::create_button_no_a11y()), click);
    assert_eq!(activation_sound(&hearing(HoverEventFilter::Click).with_tab_index(TabIndex::Auto)), click);
    let none = ActivationSound::NoControl;
    assert_eq!(activation_sound(&NodeData::create_div()), none);
    assert_eq!(activation_sound(&hearing(HoverEventFilter::Click)), none, "a backdrop that closes on a click");
    let canvas = hearing(HoverEventFilter::LeftMouseUp).with_tab_index(TabIndex::Auto);
    assert_eq!(activation_sound(&canvas), none, "a canvas that takes the focus");
    let mut field = hearing(HoverEventFilter::Click).with_tab_index(TabIndex::Auto);
    field.set_contenteditable(true);
    assert_eq!(activation_sound(&field), ActivationSound::Silent);
    // A row of a tree that can be chosen: the press chooses it, whatever its arrow would do.
    let mut row = hearing(HoverEventFilter::Click).with_tab_index(TabIndex::Auto);
    row.set_accessibility_info(AccessibilityInfo {
        role: AccessibilityRole::OutlineItem,
        states: vec![AccessibilityState::Unselected, AccessibilityState::Collapsed].into(),
        ..AccessibilityInfo::default()
    });
    assert_eq!(activation_sound(&row), click);
}

#[test]
fn every_sound_has_a_route_on_every_platform_and_a_label() {
    for platform in [
        SoundPlatform::Android,
        SoundPlatform::Ios,
        SoundPlatform::MacOs,
        SoundPlatform::Windows,
        SoundPlatform::Linux,
        SoundPlatform::Other,
    ] {
        for sound in &ALL_SYSTEM_SOUNDS {
            for audio in [SWITCHES_ON, AudioMetrics::default()] {
                for enabled in [true, false] {
                    let config = SoundConfig {
                        enabled,
                        ..SoundConfig::default()
                    };
                    let routed = route(*sound, platform, config, audio);
                    assert!(!routed.label().is_empty(), "{sound:?} on {platform:?}");
                }
            }
        }
    }
}

// Manager

fn manager() -> SoundManager {
    SoundManager::new()
}

fn run(
    manager: &mut SoundManager,
    platform: SoundPlatform,
    now_ms: Option<u64>,
) -> Vec<SoundDecision> {
    manager.process(platform, SWITCHES_ON, now_ms)
}

#[test]
fn an_empty_manager_has_nothing_pending_and_an_empty_recording() {
    let mut m = manager();
    assert!(!m.has_pending());
    assert_eq!(m.record_count(), 0);
    assert!(run(&mut m, SoundPlatform::Android, None).is_empty());
    assert_eq!(m.config(), SoundConfig::default());
}

#[test]
fn a_request_is_recorded_with_its_route_and_returned_to_be_played() {
    let mut m = manager();
    m.play(SystemSound::TabChange);
    assert!(m.has_pending());
    let admitted = run(&mut m, SoundPlatform::Android, Some(1000));
    assert_eq!(admitted.len(), 1);
    assert_eq!(admitted[0].sound, SystemSound::TabChange);
    assert_eq!(admitted[0].route.label(), "system:android:FX_KEY_CLICK");
    assert!(!m.has_pending());

    let records: Vec<&SoundRecord> = m.records().collect();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].sequence, 1);
    assert_eq!(records[0].suppressed_by, None);
    assert_eq!(records[0].outcome, SoundOutcome::Pending);
    assert!(records[0].was_admitted());

    m.record_outcome(admitted[0].sequence, SoundOutcome::Played);
    assert_eq!(
        m.records().next().expect("one record").outcome,
        SoundOutcome::Played
    );
}

#[test]
fn identical_requests_of_one_pass_are_recorded_and_merged_into_the_first() {
    let mut m = manager();
    for _ in 0..60 {
        m.play(SystemSound::Tick);
    }
    let admitted = run(&mut m, SoundPlatform::Android, Some(500));
    assert_eq!(
        admitted.len(),
        1,
        "a per-frame callback plays one tick, not sixty"
    );
    assert_eq!(
        m.record_count(),
        60,
        "but every request is in the recording"
    );
    let coalesced = m
        .records()
        .filter(|record| record.suppressed_by == Some(COALESCED))
        .count();
    assert_eq!(coalesced, 59);
}

#[test]
fn a_different_sound_between_two_equal_ones_breaks_the_merge() {
    let mut m = manager();
    m.play(SystemSound::Tick);
    m.play(SystemSound::Click);
    m.play(SystemSound::Tick);
    let admitted = run(&mut m, SoundPlatform::Android, None);
    assert_eq!(admitted.len(), 3);
}

#[test]
fn the_same_sound_again_too_soon_is_dropped_by_its_minimum_interval() {
    let mut m = manager();
    m.play(SystemSound::Click);
    assert_eq!(run(&mut m, SoundPlatform::Android, Some(1000)).len(), 1);
    m.play(SystemSound::Click);
    let second = run(&mut m, SoundPlatform::Android, Some(1060));
    assert!(
        second.is_empty(),
        "60 ms after the click, the interval of a click is 100 ms"
    );
    assert_eq!(
        m.records().last().expect("a record").suppressed_by,
        Some(MIN_INTERVAL)
    );
    m.play(SystemSound::Click);
    assert_eq!(
        run(&mut m, SoundPlatform::Android, Some(1100)).len(),
        1,
        "100 ms after the first PLAY (the dropped one does not move the interval)"
    );
}

#[test]
fn a_fling_through_pages_ticks_once_per_page_when_the_pages_are_40_ms_apart_or_more() {
    let mut m = manager();
    let mut played = 0;
    // ten crossings, decelerating: 40, 50, 60 ... 130 ms apart
    let mut now = 10_000;
    let mut gap = 40;
    for _ in 0..10 {
        m.play(SystemSound::TabChange);
        played += run(&mut m, SoundPlatform::Android, Some(now)).len();
        now += gap;
        gap += 10;
    }
    assert_eq!(played, 10, "every crossing of the fling is heard");
    assert_eq!(SystemSound::TabChange.min_interval_ms(), 40);
    assert_eq!(SystemSound::Tick.min_interval_ms(), 40);
    assert_eq!(SystemSound::Click.min_interval_ms(), 100);
}

#[test]
fn crossings_faster_than_40_ms_are_thinned_out_not_stacked() {
    let mut m = manager();
    let mut played = 0;
    // a crossing every 15 ms for 300 ms
    for step in 0..20u64 {
        m.play(SystemSound::TabChange);
        played += run(&mut m, SoundPlatform::Android, Some(20_000 + step * 15)).len();
    }
    assert!(
        (7..=8).contains(&played),
        "300 ms at one play per 40 ms is 7 or 8 plays, got {played}"
    );
    assert_eq!(m.record_count(), 20);
}

#[test]
fn an_event_sound_is_not_repeated_more_than_twice_in_a_row() {
    let mut m = manager();
    let mut results = Vec::new();
    for step in 0..4u64 {
        m.play(SystemSound::Notification);
        results.push(run(&mut m, SoundPlatform::Android, Some(30_000 + step * 200)).len());
    }
    assert_eq!(
        results,
        vec![1, 1, 0, 0],
        "the third identical event in a row is dropped"
    );
    assert_eq!(
        m.records().last().expect("a record").suppressed_by,
        Some(REPEAT_LIMIT)
    );

    // a gap of a second ends the run
    m.play(SystemSound::Notification);
    assert_eq!(run(&mut m, SoundPlatform::Android, Some(32_500)).len(), 1);
}

#[test]
fn another_sound_between_two_events_ends_the_run() {
    let mut m = manager();
    let mut played = 0;
    for step in 0..6u64 {
        let sound = if step % 3 == 2 {
            SystemSound::Success
        } else {
            SystemSound::Notification
        };
        m.play(sound);
        played += run(&mut m, SoundPlatform::Android, Some(40_000 + step * 150)).len();
    }
    assert_eq!(played, 6, "no sound was the third identical one in a row");
}

#[test]
fn input_feedback_has_no_repeat_limit_a_tick_per_page_is_the_point() {
    let mut m = manager();
    let mut played = 0;
    for step in 0..12u64 {
        m.play(SystemSound::Click);
        played += run(&mut m, SoundPlatform::Android, Some(50_000 + step * 100)).len();
    }
    assert_eq!(played, 12);
}

#[test]
fn a_headless_run_records_every_request_with_no_pacing_and_plays_nothing() {
    let mut m = manager();
    for _ in 0..5 {
        m.play(SystemSound::TabChange);
        m.record_without_playing(SoundPlatform::Android, SWITCHES_ON, None, "headless");
    }
    assert_eq!(m.record_count(), 5);
    for record in m.records() {
        assert_eq!(record.suppressed_by, None, "no pacing without a clock");
        assert_eq!(
            record.outcome,
            SoundOutcome::Skipped(String::from("headless"))
        );
        assert_eq!(record.route.label(), "system:android:FX_KEY_CLICK");
    }
}

#[test]
fn a_muted_manager_records_the_request_as_app_muted() {
    let mut m = manager();
    m.set_muted(true);
    assert!(!m.config().enabled);
    m.play(SystemSound::Error);
    assert!(run(&mut m, SoundPlatform::Android, Some(1)).is_empty());
    assert_eq!(
        m.records().next().expect("a record").suppressed_by,
        Some("app-muted")
    );
    m.set_muted(false);
    assert!(m.config().enabled);
    m.play(SystemSound::Error);
    assert_eq!(run(&mut m, SoundPlatform::Android, Some(5000)).len(), 1);
}

#[test]
fn a_silenced_sound_does_not_use_up_the_interval_of_the_next_one() {
    let mut m = manager();
    m.play(SystemSound::Click);
    let off = AudioMetrics::default();
    assert!(m
        .process(SoundPlatform::Android, off, Some(1000))
        .is_empty());
    m.play(SystemSound::Click);
    assert_eq!(
        run(&mut m, SoundPlatform::Android, Some(1010)).len(),
        1,
        "the first click never played, so the second is not too soon after it"
    );
}

#[test]
fn the_recording_is_bounded_and_the_numbering_goes_on() {
    let mut m = manager();
    for _ in 0..(MAX_SOUND_RECORDS + 10) {
        m.play(SystemSound::Click);
        m.record_without_playing(SoundPlatform::Linux, SWITCHES_ON, None, "headless");
    }
    assert_eq!(m.record_count(), MAX_SOUND_RECORDS);
    let first = m.records().next().expect("a record").sequence;
    assert_eq!(first, 11, "the ten oldest were dropped");
    assert_eq!(
        m.records().last().expect("a record").sequence,
        (MAX_SOUND_RECORDS + 10) as u64
    );
    m.clear_records();
    assert_eq!(m.record_count(), 0);
    m.play(SystemSound::Click);
    m.record_without_playing(SoundPlatform::Linux, SWITCHES_ON, None, "headless");
    assert_eq!(
        m.records().next().expect("a record").sequence,
        (MAX_SOUND_RECORDS + 11) as u64
    );
}

#[test]
fn the_queue_is_bounded_and_the_dropped_requests_are_counted_once() {
    let mut m = manager();
    for index in 0..(MAX_PENDING_SOUNDS + 5) {
        // alternate so that the merge of equal neighbors does not hide the bound
        m.play(if index % 2 == 0 {
            SystemSound::Click
        } else {
            SystemSound::Tick
        });
    }
    assert_eq!(m.take_dropped(), 5);
    assert_eq!(m.take_dropped(), 0, "the count is taken, not read");
    let admitted = run(&mut m, SoundPlatform::Android, None);
    assert_eq!(admitted.len(), MAX_PENDING_SOUNDS);
}

#[test]
fn a_record_describes_itself_in_one_line() {
    let mut m = manager();
    m.play(SystemSound::TabChange);
    let admitted = run(&mut m, SoundPlatform::Android, Some(100));
    m.record_outcome(admitted[0].sequence, SoundOutcome::Played);
    m.play(SystemSound::TabChange);
    m.record_without_playing(SoundPlatform::Android, SWITCHES_ON, Some(110), "headless");
    let lines = m.describe_recent(10);
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        "#1 TabChange [input] route=system:android:FX_KEY_CLICK suppressed_by=- outcome=played"
    );
    assert_eq!(
        lines[1],
        "#2 TabChange [input] route=system:android:FX_KEY_CLICK suppressed_by=min-interval \
         outcome=skipped:min-interval"
    );
    assert_eq!(m.describe_recent(1).len(), 1);
    assert_eq!(m.describe_recent(0).len(), 0);
}

#[test]
fn an_outcome_names_what_happened() {
    assert_eq!(SoundOutcome::Pending.label(), "pending");
    assert_eq!(SoundOutcome::Played.label(), "played");
    assert_eq!(
        SoundOutcome::Skipped(String::from("headless")).label(),
        "skipped:headless"
    );
    assert_eq!(
        SoundOutcome::Failed(String::from("no class")).label(),
        "failed:no class"
    );
}

#[test]
fn recording_an_outcome_of_an_unknown_sequence_changes_nothing() {
    let mut m = manager();
    m.play(SystemSound::Click);
    let admitted = run(&mut m, SoundPlatform::Android, Some(7));
    assert_eq!(admitted.len(), 1);
    m.record_outcome(999, SoundOutcome::Played);
    assert_eq!(
        m.records().next().expect("a record").outcome,
        SoundOutcome::Pending
    );
}

#[test]
fn a_helper_line_is_the_label_of_the_outcome_it_reports() {
    for outcome in [
        SoundOutcome::Played,
        SoundOutcome::Skipped(String::from("os:touch-sounds-off")),
        SoundOutcome::Failed(String::from("AudioManager has no constant FX_BACK")),
    ] {
        assert_eq!(SoundOutcome::from_helper_line(&outcome.label()), outcome);
    }
    assert_eq!(
        SoundOutcome::from_helper_line("  played\n"),
        SoundOutcome::Played,
        "the line is trimmed"
    );
}

#[test]
fn a_helper_line_that_is_not_an_answer_is_a_failure_that_quotes_it() {
    for line in ["", "ok", "Played", "pending", "playedx"] {
        match SoundOutcome::from_helper_line(line) {
            SoundOutcome::Failed(why) => {
                assert!(why.contains(&alloc::format!("{line:?}")), "{why}");
            }
            other => panic!("{line:?} must not be an answer, got {other:?}"),
        }
    }
}

/// A button that plays its click, and an app that asks for the same one in the callback: two requests of two askers, and
/// the recording names both.
#[test]
fn the_recording_says_who_asked() {
    let mut m = manager();
    m.play_asked_by(SoundAskedBy::Control, SystemSound::Click);
    m.play(SystemSound::Click);
    m.play(SystemSound::Click);
    let _ = run(&mut m, SoundPlatform::Linux, None);
    let records: Vec<_> = m.records().map(|record| (record.asked_by, record.suppressed_by)).collect();
    assert_eq!(
        records,
        [
            (SoundAskedBy::Control, Some("controls-silent")),
            (SoundAskedBy::App, Some("no-system-route")),
            (SoundAskedBy::App, Some(COALESCED)),
        ]
    );
    let first = m.records().next().expect("a record").describe();
    assert!(first.starts_with("#1 Click [input, control] route=none:controls-silent"), "{first}");
}

/// One config for all windows of an app: what one of them decides holds for the others, and a window of its own keeps its
/// own.
#[test]
fn the_windows_of_an_app_share_what_it_decided() {
    let app = SharedSoundConfig::default();
    let (mut main, mut popup, stranger) = (manager(), manager(), manager());
    main.use_config(&app);
    popup.use_config(&app);
    for widget_sounds in [WidgetSounds::On, WidgetSounds::Off, WidgetSounds::Native] {
        for muted in [true, false] {
            main.set_widget_sounds(widget_sounds);
            popup.set_muted(muted);
            let wanted = SoundConfig { enabled: !muted, widget_sounds };
            assert_eq!((main.config(), popup.config(), app.get()), (wanted, wanted, wanted));
        }
    }
    assert_eq!(app.get(), SoundConfig::default(), "both decisions were taken back");
    popup.set_muted(true);
    assert_eq!(stranger.config(), SoundConfig::default());
}

// Desktops

#[test]
fn macos_has_the_alert_sound_for_the_failures_and_the_beep_for_the_bell_and_nothing_else() {
    let mac = labels(SoundPlatform::MacOs);
    for (name, label) in &mac {
        let expected = match *name {
            "Warning" | "Error" | "DropReject" => "system:macos:AudioServicesPlayAlertSound",
            "Bell" => "system:macos:NSBeep",
            _ => "none:no-system-route",
        };
        assert_eq!(label, expected, "the route of {name} on macOS");
    }
}

#[test]
fn windows_asks_the_sound_scheme_for_the_kind_of_message() {
    let windows = labels(SoundPlatform::Windows);
    for (name, label) in &windows {
        let expected = match *name {
            "Info" => "system:windows:MB_ICONASTERISK",
            "Question" => "system:windows:MB_ICONQUESTION",
            "Warning" => "system:windows:MB_ICONEXCLAMATION",
            "Error" | "DropReject" => "system:windows:MB_ICONHAND",
            "Bell" => "system:windows:MB_OK",
            _ => "none:no-system-route",
        };
        assert_eq!(label, expected, "the route of {name} on Windows");
    }
}

#[test]
fn a_button_does_not_click_on_a_desktop_and_linux_has_no_route_yet() {
    for platform in [
        SoundPlatform::MacOs,
        SoundPlatform::Windows,
        SoundPlatform::Linux,
    ] {
        for sound in [
            SystemSound::Click,
            SystemSound::TabChange,
            SystemSound::ToggleOn,
        ] {
            assert_eq!(
                label_of(sound, platform),
                "none:no-system-route",
                "{sound:?} on {platform:?}"
            );
        }
    }
    for sound in &ALL_SYSTEM_SOUNDS {
        assert_eq!(
            label_of(*sound, SoundPlatform::Linux),
            "none:no-system-route"
        );
    }
}

#[test]
fn the_event_switch_of_the_os_silences_the_desktop_alert_and_the_app_mute_does_too() {
    let events_off = AudioMetrics {
        event_sounds_enabled: false,
        input_feedback_sounds_enabled: true,
    };
    for platform in [SoundPlatform::MacOs, SoundPlatform::Windows] {
        assert_eq!(
            route(
                SystemSound::Error,
                platform,
                SoundConfig::default(),
                events_off
            ),
            SoundRoute::Silent(Silence::OsEventSoundsOff)
        );
        let muted = SoundConfig {
            enabled: false,
            ..SoundConfig::default()
        };
        assert_eq!(
            route(SystemSound::Error, platform, muted, SWITCHES_ON),
            SoundRoute::Silent(Silence::AppMuted)
        );
    }
}

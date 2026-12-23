//! The words of the sample deck (`sample/harbor_lights.show`) in German: pairs of the English and the German text.

pub(crate) static GERMAN: &[(&str, &str)] = &[
    ("Harbor Lights Festival", "Hafenlichterfest"),
    ("EVENTS COMMITTEE", "FESTAUSSCHUSS"),
    ("The plan for the 2027 season", "Der Plan für 2027"),
    ("5 to 7 June, Harbor Quay", "5. bis 7. Juni, Hafenkai"),
    ("Welcome everyone. This is the plan for next year's festival.", "Herzlich willkommen. Das ist der Plan für das Fest im nächsten Jahr."),
    ("Opening", "Eröffnung"),
    ("Three days on the waterfront", "Drei Tage am Wasser"),
    ("Friday: lantern parade and street food", "Freitag: Laternenumzug und Essensstände"),
    ("Saturday: boat races and live music", "Samstag: Bootsrennen und Livemusik"),
    ("Sunday: family day and the closing fireworks", "Sonntag: Familientag und Feuerwerk zum Schluss"),
    ("Expected visitors, in thousands", "Erwartete Besucher, in Tausend"),
    ("Fri", "Fr"),
    ("Sat", "Sa"),
    ("Sun", "So"),
    ("Start with the lantern parade. It is the best loved part of the festival.", "Mit dem Laternenumzug anfangen. Er ist der beliebteste Teil des Festes."),
    ("The festival", "Das Fest"),
    ("The weekend schedule", "Der Ablauf am Wochenende"),
    ("Walk through the schedule day by day.", "Den Ablauf Tag für Tag durchgehen."),
    ("Thank you", "Vielen Dank"),
    ("Questions and ideas are welcome", "Fragen und Ideen sind willkommen"),
    ("Leave this up during the questions.", "Diese Folie bleibt während der Fragen stehen."),
    ("Questions", "Fragen"),
    // the schedule
    ("Day", "Tag"),
    ("Event", "Programm"),
    ("Time", "Beginn"),
    ("Friday", "Freitag"),
    ("Saturday", "Samstag"),
    ("Sunday", "Sonntag"),
    ("Lantern parade", "Laternenumzug"),
    ("Boat races", "Bootsrennen"),
    ("Harbor concert", "Hafenkonzert"),
    ("Family day", "Familientag"),
    ("Closing fireworks", "Feuerwerk"),
    ("7:30 pm", "19:30 Uhr"),
    ("11:00 am", "11:00 Uhr"),
    ("8:00 pm", "20:00 Uhr"),
    ("10:00 am", "10:00 Uhr"),
    ("9:30 pm", "21:30 Uhr"),
];

/// `value` with each of its texts in `language`.
pub(crate) fn say(language: &str, value: &mut serde_json::Value) {
    use serde_json::Value;
    match value {
        Value::String(text) => azul_appkit::sample::say(language, text, GERMAN),
        Value::Array(list) => list.iter_mut().for_each(|v| say(language, v)),
        Value::Object(map) => map.values_mut().for_each(|v| say(language, v)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

use crate::catalog::Film;
use std::sync::Arc;

pub fn films() -> Vec<Film> {
    let programs = [
        (
            "ARTE",
            "Natur & Umwelt",
            "Wo die Wildnis beginnt",
            "Zwischen Fjorden und tiefen Wäldern führt eine Reise in den stillen Norden Europas.",
            52,
        ),
        (
            "ZDF",
            "Wissen",
            "Die Zukunft der Ozeane",
            "Forschungsteams erkunden, wie sich die Meere verändern.",
            48,
        ),
        (
            "ARD",
            "Krimi",
            "Die Stille am See",
            "Ein vermisster Zeuge führt die Ermittlerin in ihr Heimatdorf zurück.",
            89,
        ),
        (
            "3sat",
            "Kultur",
            "Das Licht der Provence",
            "Eine Reise zu den Menschen und Landschaften hinter berühmten Gemälden.",
            44,
        ),
        (
            "ARTE",
            "Geschichte",
            "Zeit der Entdeckungen",
            "Was alte Karten über die Welt und ihre Seefahrer verraten.",
            53,
        ),
        (
            "SRF",
            "Reisen",
            "Mit dem Zug durch die Alpen",
            "Vom Tal bis ins Hochgebirge, entlang historischer Bahnstrecken.",
            58,
        ),
        (
            "NDR",
            "Natur & Umwelt",
            "Die Rückkehr der Kraniche",
            "Ein Jahr mit den Zugvögeln zwischen Moor und Küste.",
            45,
        ),
        (
            "ZDF",
            "Wissen",
            "Städte von morgen",
            "Architektur und Ideen für ein Leben mit weniger Ressourcen.",
            41,
        ),
        (
            "ARD",
            "Drama",
            "Ein Sommer in der Stadt",
            "Zwei Nachbarn freunden sich während einer Hitzewelle an.",
            96,
        ),
        (
            "3sat",
            "Musik",
            "Ein Abend für Jazz",
            "Ein Quintett spielt live und erzählt von der Entstehung seiner Stücke.",
            64,
        ),
        (
            "WDR",
            "Reisen",
            "Am Fluss entlang",
            "Zu Fuss auf alten Treidelpfaden und durch kleine Hafenorte.",
            29,
        ),
        (
            "ARTE",
            "Kultur",
            "Das Archiv der Klänge",
            "Wie Tontechnikerinnen historische Stimmen und Musik bewahren.",
            50,
        ),
    ];
    // Assign realistic German broadcast times so the TV-Guide timeline looks populated in demo mode.
    let slots: [(&str, &str); 12] = [
        ("30.11.2026", "20:15:00"),
        ("30.11.2026", "20:15:00"),
        ("30.11.2026", "20:15:00"),
        ("30.11.2026", "20:15:00"),
        ("30.11.2026", "21:15:00"),
        ("30.11.2026", "20:15:00"),
        ("30.11.2026", "21:00:00"),
        ("30.11.2026", "21:10:00"),
        ("30.11.2026", "21:45:00"),
        ("30.11.2026", "21:05:00"),
        ("30.11.2026", "19:30:00"),
        ("29.11.2026", "20:15:00"),
    ];
    programs
        .into_iter()
        .enumerate()
        .map(|(i, (channel, topic, title, description, length))| {
            let (date, time) = slots[i % slots.len()];
            let mut film = Film {
                channel: Arc::from(channel),
                topic: Arc::from(topic),
                title: title.into(),
                description: description.into(),
                seconds: length * 60,
                url: format!("demo:{i}"),
                date: date.into(),
                time: time.into(),
                timestamp: 1796000000 - i as i64 * 3600,
                hd: if i % 3 != 2 {
                    "demo".into()
                } else {
                    String::new()
                },
                subtitle: if i % 2 == 0 {
                    "demo".into()
                } else {
                    String::new()
                },
                ..Film::default()
            };
            film.prepare();
            film
        })
        .collect()
}

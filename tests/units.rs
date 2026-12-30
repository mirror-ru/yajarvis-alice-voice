use alice_voice::text::split_text;

#[test]
fn manifest_voice_options_match_plugin_catalog() {
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../plugin.json")).unwrap();
    let voice = manifest["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == "voice")
        .unwrap();
    let ids: Vec<_> = alice_voice::config::VOICES
        .iter()
        .map(|&(id, _)| id)
        .collect();
    assert_eq!(voice["options"][0], alice_voice::config::PROFILE_VOICE);
    assert_eq!(
        voice["options"].as_array().unwrap()[1..],
        serde_json::json!(ids).as_array().unwrap()[..]
    );
    assert_eq!(voice["default"], alice_voice::config::PROFILE_VOICE);
}

// --- split_text ---

#[test]
fn short_text_stays_whole() {
    assert_eq!(split_text("  Раз. Два. Три.  ", 700), ["Раз. Два. Три."]);
}

#[test]
fn sentences_are_grouped_up_to_limit() {
    assert_eq!(split_text("Раз. Два. Три.", 9), ["Раз. Два.", "Три."]);
}

#[test]
fn falls_back_to_space_then_hard_cut() {
    assert_eq!(split_text("один два три", 7), ["один", "два три"]);
    assert_eq!(split_text("абвгдежз", 3), ["абв", "где", "жз"]);
}

#[test]
fn parts_respect_limit_and_keep_all_text() {
    let text = "Первое предложение… Второе! Третье? Четвёртое без точки ".repeat(20);
    let parts = split_text(&text, 50);

    assert!(
        parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().count() <= 50)
    );
    let squash = |s: &str| s.split_whitespace().collect::<String>();
    assert_eq!(squash(&parts.concat()), squash(&text));
}

#[test]
fn edge_inputs() {
    assert!(split_text("", 10).is_empty());
    assert!(split_text("  \n ", 10).is_empty());
    assert_eq!(split_text("...", 10), ["..."]);
}

#[test]
fn keeps_numbers_addresses_and_abbreviations_together() {
    for text in [
        "Цена 3.14 рубля",
        "Сайт ya.ru открыт",
        "Адрес ул. Ленина",
        "Автор А. Пушкин",
    ] {
        let limit = text.split_once('.').unwrap().0.chars().count() + 2;
        let parts = split_text(text, limit);
        assert_eq!(parts[0], text.split_whitespace().next().unwrap());
    }
}

#[test]
fn keeps_amounts_dates_and_addresses_at_every_boundary() {
    let filler = "Вечером будет тепло и ясно ".repeat(30);
    for phrase in [
        "1 250 рублей",
        "2 345 678 руб.",
        "3,14 доллара",
        "15 марта 2026 года",
        "9 мая 2025 г.",
        "ул. Ленина, д. 5",
        "ул. Мира, д. 10, кв. 8",
    ] {
        for offset in 1..phrase.chars().count() {
            let prefix: String = filler.chars().take(699 - offset).collect();
            let text = format!("{} {phrase} Следующая фраза.", prefix.trim_end());
            let parts = split_text(&text, 700);
            assert!(
                parts.iter().any(|part| part.contains(phrase)),
                "{phrase} at {offset}"
            );
            assert!(parts.iter().all(|part| part.chars().count() <= 700));
            assert_eq!(parts.join(" "), text);
        }
    }
}

#[test]
fn long_groups_still_respect_limit_and_line_breaks() {
    let parts = split_text("1 250 000 рублей", 6);
    assert_eq!(parts.join(" "), "1 250 000 рублей");
    assert!(parts.iter().all(|part| part.chars().count() <= 6));
    assert_eq!(
        split_text("Цена 1\n250 рублей", 10),
        ["Цена 1", "250 рублей"]
    );
}

#[test]
fn keeps_closing_quote_and_uses_exact_word_boundary() {
    assert_eq!(split_text("«Да!» Потом ещё", 10), ["«Да!»", "Потом ещё"]);
    assert_eq!(split_text("один два три", 8), ["один два", "три"]);
}

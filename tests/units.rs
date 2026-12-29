use station_voice_rs::text::split_text;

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
    assert_eq!(split_text("один два три", 8), ["один", "два три"]);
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

fn sentence_end(prefix: &str, next: &str) -> bool {
    let tail = prefix.trim_end_matches(['»', '"', '”', ')', '\'']);
    if tail.ends_with(['!', '?', '…']) {
        return true;
    }
    let Some(before) = tail.strip_suffix('.') else {
        return false;
    };
    !abbreviation(before) && !next.trim_start().starts_with(char::is_lowercase)
}

fn abbreviation(before: &str) -> bool {
    if before.is_empty() {
        return false;
    }
    let word = before
        .rsplit(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("");
    let initial = word.chars().count() == 1 && word.starts_with(char::is_uppercase);
    let numbered = word == before.rsplit('\n').next().unwrap_or("").trim()
        && word.len() <= 2
        && word.chars().all(|c| c.is_ascii_digit());
    initial
        || numbered
        || matches!(
            word.to_lowercase().as_str(),
            "г" | "гг"
                | "ул"
                | "д"
                | "кв"
                | "корп"
                | "стр"
                | "им"
                | "т"
                | "е"
                | "см"
                | "пр"
                | "проф"
                | "обл"
                | "рис"
                | "др"
                | "mr"
                | "dr"
        )
}

pub fn split_text(text: &str, max: usize) -> Vec<String> {
    assert!(max > 0, "max must be positive");
    let mut out = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        // есть ли символы за пределами окна
        let Some((limit, _)) = rest.char_indices().nth(max) else {
            out.push(rest.to_string());
            break;
        };
        // Граница слова может быть сразу за последним допустимым символом.
        let mut sentence = None;
        let mut word = None;
        let mut space = None;
        for (i, c) in rest.char_indices().take_while(|(i, _)| *i <= limit) {
            if !c.is_whitespace() || rest[..i].ends_with(char::is_whitespace) {
                continue;
            }
            let prefix = &rest[..i];
            space = Some(i);
            if c == '\n' || sentence_end(prefix, &rest[i..]) {
                sentence = Some(i);
            }
            if !prefix.strip_suffix('.').is_some_and(abbreviation) {
                word = Some(i);
            }
        }
        let cut = sentence.or(word).or(space).unwrap_or(limit);
        out.push(rest[..cut].trim_end().to_string());
        rest = rest[cut..].trim_start();
    }
    out
}

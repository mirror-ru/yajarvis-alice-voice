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

fn keep_together(prefix: &str, next: &str) -> bool {
    let mut previous = prefix.split_whitespace().rev();
    let Some(left) = previous.next() else {
        return false;
    };
    let Some(right) = next.split_whitespace().next() else {
        return false;
    };
    let left = left.trim_start_matches(['«', '(', '"']);
    let right = right.trim_end_matches([',', '.', '!', '?', '»', ')', '"']);
    let number = |word: &str| {
        word.starts_with(|c: char| c.is_ascii_digit())
            && word
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, ',' | '.'))
    };
    let month = |word: &str| {
        matches!(
            word,
            "января"
                | "февраля"
                | "марта"
                | "апреля"
                | "мая"
                | "июня"
                | "июля"
                | "августа"
                | "сентября"
                | "октября"
                | "ноября"
                | "декабря"
        )
    };
    if number(left) && !left.ends_with(['.', ',']) {
        return number(right)
            || month(right)
            || matches!(
                right,
                "рубль"
                    | "рубля"
                    | "рублей"
                    | "руб"
                    | "₽"
                    | "копейка"
                    | "копейки"
                    | "копеек"
                    | "доллар"
                    | "доллара"
                    | "долларов"
                    | "евро"
                    | "год"
                    | "года"
                    | "году"
                    | "г"
                    | "тысяча"
                    | "тысячи"
                    | "тысяч"
                    | "миллион"
                    | "миллиона"
                    | "миллионов"
            );
    }
    if month(left) && number(right) && previous.next().is_some_and(number) {
        return true;
    }
    matches!(
        right,
        "д" | "дом" | "кв" | "квартира" | "корп" | "корпус" | "стр"
    ) && (left.ends_with(',') || number(left))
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
            if c == '\n' {
                sentence = Some(i);
                continue;
            }
            if keep_together(prefix, &rest[i..]) {
                continue;
            }
            if sentence_end(prefix, &rest[i..]) {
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

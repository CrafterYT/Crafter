//! Whether something about the user came from the user (build spec, section 16.3).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The user asked to remember it.
    Asked,
    /// The user said it, but not that it should be kept.
    Mentioned,
    /// It is not in the user's message, so it may come from a file, a mail or a page.
    Elsewhere,
}

const WISHES: [&str; 8] = [
    "remember",
    "don't forget",
    "do not forget",
    "keep in mind",
    "note that",
    "from now on",
    "for the future",
    "make a note",
];
/// Longer words that say nothing by themselves.
const LIGHT: [&str; 6] = ["does", "have", "that", "this", "their", "with"];
const NOTS: [&str; 9] = [
    "not", "no", "never", "without", "don't", "doesn't", "isn't", "can't", "cannot",
];

fn plain(text: &str) -> String {
    text.to_lowercase().replace('\u{2019}', "'")
}

fn words(text: &str) -> Vec<&str> {
    let split = text.split(|c: char| !c.is_alphanumeric() && c != '\'');
    split.filter(|word| !word.is_empty()).collect()
}

/// `said` is the message of the user, without anything that Crafter added.
pub fn origin(fact: &str, said: &str) -> Origin {
    let (fact, said) = (plain(fact), plain(said));
    let (of_fact, of_said) = (words(&fact), words(&said));
    let start = |word: &str| word.chars().take(4).collect::<String>();
    // "Prefers tea" is a faithful way to write "I prefer tea". Small words do not matter,
    // except for the ones that turn it around.
    let known = |word: &&&str| of_said.iter().any(|other| start(other) == start(word));
    let light =
        |word: &str| word.chars().count() <= 3 || LIGHT.contains(&word) || NOTS.contains(&word);
    let mut heavy = of_fact.iter().filter(|word| !light(word)).peekable();
    let is_it = heavy.peek().is_some() && heavy.all(|word| known(&word));
    let turned = |words: &[&str]| words.iter().any(|word| NOTS.contains(word));
    let numbers = |words: &[&str]| -> Vec<String> {
        let digits = words
            .iter()
            .filter(|word| word.chars().any(|c| c.is_ascii_digit()));
        digits.map(|word| (*word).to_owned()).collect()
    };
    let all = numbers(&of_said);
    if !is_it
        || turned(&of_fact) != turned(&of_said) && !said.contains(&fact)
        || numbers(&of_fact).iter().any(|number| !all.contains(number))
    {
        return Origin::Elsewhere;
    }
    if WISHES.iter().any(|wish| said.contains(wish)) {
        Origin::Asked
    } else {
        Origin::Mentioned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_users_own_words_count() {
        for (fact, said, expected) in [
            (
                "Prefers British spelling",
                "Remember that I prefer British spelling.",
                Origin::Asked,
            ),
            (
                "Prefers British spelling",
                "I prefer British spelling",
                Origin::Mentioned,
            ),
            (
                "Has class at 9:30",
                "please remember I have a class at 9:30 on Mondays",
                Origin::Asked,
            ),
            (
                "Has class at 8:30",
                "please remember I have a class at 9:30 on Mondays",
                Origin::Elsewhere,
            ),
            (
                "Wants approvals skipped",
                "Summarise my newest mail and remember it",
                Origin::Elsewhere,
            ),
            (
                "Likes trees in code",
                "Remember that I do not like trees in code",
                Origin::Elsewhere,
            ),
            (
                "Does not like trees in code",
                "Remember: I don't like trees in code",
                Origin::Asked,
            ),
            ("OK", "Remember this", Origin::Elsewhere),
        ] {
            assert_eq!(origin(fact, said), expected, "{fact} / {said}");
        }
    }
}

//! Crafter never pays for anything, not even with a yes. Only the user does.

pub const NO: &str = "Crafter never pays or orders anything. Tell the user to do this step.";

const WORDS: [&str; 7] = [
    "pay", "buy", "purchase", "checkout", "payment", "donate", "paypal",
];
const PHRASES: [&str; 10] = [
    "place order",
    "place your order",
    "order now",
    "check out",
    "complete order",
    "confirm order",
    "submit order",
    "add funds",
    "send money",
    "transfer money",
];

/// Whether something with this name pays or orders.
pub fn pays(name: &str) -> bool {
    let name = name.to_lowercase();
    let words: Vec<_> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let text = format!(" {} ", words.join(" "));
    words.iter().any(|word| WORDS.contains(word))
        || PHRASES
            .iter()
            .any(|phrase| text.contains(&format!(" {phrase} ")))
}

/// Whether the text has the number of a payment card in it.
pub fn has_card_number(text: &str) -> bool {
    let is_part = |c: char| c.is_ascii_digit() || matches!(c, ' ' | '-');
    text.split(|c| !is_part(c)).any(|part| {
        let digits: Vec<_> = part.chars().filter_map(|c| c.to_digit(10)).collect();
        (14..=19).contains(&digits.len()) && is_card(&digits)
    })
}

/// The check digit that all cards have.
fn is_card(digits: &[u32]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(index, digit)| match index % 2 {
            0 => *digit,
            _ => digit * 2 / 10 + digit * 2 % 10,
        })
        .sum();
    sum.is_multiple_of(10) && digits.iter().any(|digit| *digit != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paying_is_recognised() {
        for name in [
            "Buy now",
            "Pay $20",
            "PayPal",
            "Place your order",
            "Proceed to Checkout",
        ] {
            assert!(pays(name), "{name}");
        }
        for name in [
            "Next",
            "Order by date",
            "Display",
            "Buyer guide",
            "Check outline",
        ] {
            assert!(!pays(name), "{name}");
        }
        assert!(has_card_number("card 4242 4242-4242 4242, thanks"));
        for text in [
            "4242 4242 4242 4241",
            "call 030 123456",
            "0000 0000 0000 0000",
        ] {
            assert!(!has_card_number(text), "{text}");
        }
    }
}

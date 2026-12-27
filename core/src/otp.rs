//! Spots login codes so the UI can offer a one-tap copy.

const HINTS: &[&str] = &[
    "code", "kode", "otp", "pin", "passcode", "verif", "sandi", "2fa", "login", "sign in", "masuk",
];

pub fn find_code(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if !HINTS.iter().any(|h| lower.contains(h)) {
        return None;
    }
    // Split on anything that isn't part of a number, but keep separators that
    // give away prices, dates and times so those can be thrown out whole.
    text.split(|c: char| !(c.is_ascii_alphanumeric() || ".,:/-+".contains(c)))
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .map(|w| w.strip_prefix("G-").unwrap_or(w))
        .filter_map(|w| match w.split_once('-') {
            Some((a, b)) if a.len() == 3 && b.len() == 3 => Some(format!("{a}{b}")),
            Some(_) => None,
            None => Some(w.to_owned()),
        })
        .find(|w| (4..=8).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::find_code;

    #[test]
    fn finds_codes_and_ignores_lookalikes() {
        let hit = |t: &str| find_code(t);
        assert_eq!(hit("Kode OTP kamu 482913. Jangan kasih siapa pun").as_deref(), Some("482913"));
        assert_eq!(hit("G-104822 is your Google verification code").as_deref(), Some("104822"));
        assert_eq!(hit("Your code: 123-456").as_deref(), Some("123456"));
        assert_eq!(hit("see you at 1930"), None);
        assert_eq!(hit("promo code! only Rp25.000 until 12/12/2026"), None);
    }
}

use russh::client::Prompt;

/// Words that mark a prompt ending in "password" as asking for another secret.
const OTHER_SECRETS: [&str; 12] = [
    "again",
    "code",
    "confirm",
    "current",
    "new",
    "onetime",
    "otp",
    "repeat",
    "retype",
    "time",
    "token",
    "verification",
];

/// Only a prompt for the account password may receive it: `Password:`,
/// `user@host's password:`, `Password for user:`.
pub(super) fn is_password_prompt(text: &str) -> bool {
    let text = text
        .trim()
        .trim_end_matches(':')
        .trim_end()
        .to_ascii_lowercase();
    if text.starts_with("password for ") {
        return true;
    }
    text.strip_suffix("password").is_some_and(|qualifier| {
        !qualifier
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| OTHER_SECRETS.contains(&word))
    })
}

/// Why the typed password must not answer `prompts`, or `None` when it may.
pub(super) fn refusal(prompts: &[Prompt], already_answered: bool) -> Option<&'static str> {
    if prompts.iter().any(|prompt| prompt.echo) {
        Some("server requested echoed interactive input")
    } else if !prompts
        .iter()
        .all(|prompt| is_password_prompt(&prompt.prompt))
    {
        Some("server requested interactive input other than a password")
    } else if already_answered {
        Some("server asked for the password again")
    } else {
        None
    }
}

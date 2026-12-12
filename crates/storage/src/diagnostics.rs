pub fn redact_sensitive_text(value: &str) -> String {
    let mut redacted = value.to_owned();
    for key in ["USERPROFILE", "USERNAME"] {
        if let Ok(secret) = std::env::var(key) {
            if !secret.is_empty() {
                redacted = redacted.replace(
                    &secret,
                    if key == "USERNAME" {
                        "<user>"
                    } else {
                        "<user-dir>"
                    },
                );
            }
        }
    }
    redacted
        .lines()
        .map(|line| {
            line.split_whitespace()
                .map(|token| {
                    let bytes = token.as_bytes();
                    let drive = bytes.windows(3).any(|part| {
                        part[0].is_ascii_alphabetic()
                            && part[1] == b':'
                            && matches!(part[2], b'\\' | b'/')
                    });
                    if drive || token.contains("\\\\") {
                        "<path>"
                    } else {
                        token
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

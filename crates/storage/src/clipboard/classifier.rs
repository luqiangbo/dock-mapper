#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Classification {
    pub kind: &'static str,
    pub language: Option<&'static str>,
}

/// Pure local heuristic classifier distinguishing code snippets from plain text.
pub fn classify_text(text: &str) -> Classification {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Classification {
            kind: "text",
            language: None,
        };
    }

    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        if serde_json::from_str::<serde_json::Value>(trimmed).is_ok() {
            return Classification {
                kind: "code",
                language: Some("json"),
            };
        }
    }

    let lines: Vec<&str> = trimmed.lines().collect();
    let lower = trimmed.to_ascii_lowercase();

    if trimmed.starts_with("#!/") {
        return Classification {
            kind: "code",
            language: Some("shell"),
        };
    }

    if (lower.starts_with("select ")
        || lower.starts_with("insert into ")
        || lower.starts_with("update ")
        || lower.starts_with("create table "))
        && (lower.contains(" from ")
            || lower.contains(" values ")
            || lower.contains(" set ")
            || lower.contains('('))
    {
        return Classification {
            kind: "code",
            language: Some("sql"),
        };
    }

    if trimmed.contains("fn ")
        && (trimmed.contains("->") || trimmed.contains("pub ") || trimmed.contains("let mut "))
    {
        return Classification {
            kind: "code",
            language: Some("rust"),
        };
    }

    if (trimmed.contains("function ") || trimmed.contains("const ") || trimmed.contains("import "))
        && (trimmed.contains("=>") || trimmed.contains('{') || trimmed.contains(" from "))
    {
        let lang = if trimmed.contains(": string")
            || trimmed.contains(": number")
            || trimmed.contains("interface ")
            || trimmed.contains("type ")
        {
            "typescript"
        } else {
            "javascript"
        };
        return Classification {
            kind: "code",
            language: Some(lang),
        };
    }

    if trimmed.contains("def ") && trimmed.contains(':') && lines.len() >= 2 {
        return Classification {
            kind: "code",
            language: Some("python"),
        };
    }

    if (trimmed.starts_with('<') && trimmed.contains("</")) || trimmed.starts_with("<!DOCTYPE") {
        return Classification {
            kind: "code",
            language: Some("html"),
        };
    }

    // Multi-line structural code signals (braces, semicolons, indentation).
    if lines.len() >= 2 {
        let mut score = 0u32;
        for line in &lines {
            let l = line.trim();
            if l.ends_with(';') || l.ends_with('{') || l == "}" || l == "};" {
                score += 1;
            }
            if line.starts_with("  ") || line.starts_with('\t') {
                score += 1;
            }
        }
        if score >= 3 {
            return Classification {
                kind: "code",
                language: Some("code"),
            };
        }
    }

    Classification {
        kind: "text",
        language: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_json_rust_ts_sql_and_plain_text() {
        assert_eq!(
            classify_text(r#"{"name":"dock","count":2}"#),
            Classification {
                kind: "code",
                language: Some("json")
            }
        );
        assert_eq!(
            classify_text("pub fn add(a: i32, b: i32) -> i32 { a + b }"),
            Classification {
                kind: "code",
                language: Some("rust")
            }
        );
        assert_eq!(
            classify_text("import { useState } from 'react';\nconst count: number = 1;"),
            Classification {
                kind: "code",
                language: Some("typescript")
            }
        );
        assert_eq!(
            classify_text("SELECT id, content FROM clipboard_items WHERE favorite = 1"),
            Classification {
                kind: "code",
                language: Some("sql")
            }
        );
        assert_eq!(
            classify_text("今天下午三点开会，记得带上设计稿。"),
            Classification {
                kind: "text",
                language: None
            }
        );
    }
}

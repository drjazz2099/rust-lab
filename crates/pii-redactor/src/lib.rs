//! Zero-dependency deterministic PII redactor aimed at Swiss/EU enterprise logs and prompts.
//!
//! Validates checksums before redacting structured IDs:
//! - IBANs via ISO 7064 mod-97
//! - Swiss AHV/AVS numbers (`756.XXXX.XXXX.XX`) via EAN-13 check digit
//! - Email addresses and Swiss/international phone numbers

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: &'static str,
    pub original: String,
    pub replacement: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactionResult {
    pub text: String,
    pub findings: Vec<Finding>,
}

/// Validates an IBAN (ignoring spaces) using ISO 7064 mod-97.
pub fn is_valid_iban(raw: &str) -> bool {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if !(15..=34).contains(&cleaned.len()) {
        return false;
    }
    let bytes = cleaned.as_bytes();
    if !bytes[0].is_ascii_uppercase() || !bytes[1].is_ascii_uppercase() {
        return false;
    }
    if !bytes[2].is_ascii_digit() || !bytes[3].is_ascii_digit() {
        return false;
    }
    if !bytes[4..].iter().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }

    // Move first 4 chars to end and compute mod 97 incrementally without bigints.
    let mut rem: u32 = 0;
    for &b in bytes[4..].iter().chain(bytes[..4].iter()) {
        if b.is_ascii_digit() {
            rem = (rem * 10 + (b - b'0') as u32) % 97;
        } else {
            let val = (b - b'A' + 10) as u32;
            rem = (rem * 100 + val) % 97;
        }
    }
    rem == 1
}

/// Validates a Swiss 13-digit AHV/AVS number (`756.XXXX.XXXX.XX`) using the EAN-13 check digit.
pub fn is_valid_swiss_ahv(raw: &str) -> bool {
    let digits: Vec<u32> = raw
        .chars()
        .filter(|c| c.is_ascii_digit())
        .map(|c| (c as u8 - b'0') as u32)
        .collect();
    if digits.len() != 13 || digits[0..3] != [7, 5, 6] {
        return false;
    }
    let sum: u32 = digits[..12]
        .iter()
        .enumerate()
        .map(|(idx, d)| if idx % 2 == 0 { *d } else { d * 3 })
        .sum();
    let expected = (10 - (sum % 10)) % 10;
    digits[12] == expected
}

/// Redacts valid IBANs, Swiss AHV numbers, emails, and international/Swiss phone numbers.
pub fn redact(input: &str) -> RedactionResult {
    let mut findings = Vec::new();
    let mut text = input.to_string();

    text = redact_swiss_ahv(&text, &mut findings);
    text = redact_ibans(&text, &mut findings);
    text = redact_emails(&text, &mut findings);
    text = redact_phones(&text, &mut findings);

    RedactionResult { text, findings }
}

fn redact_swiss_ahv(input: &str, findings: &mut Vec<Finding>) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        // Formatted AHV: 756.XXXX.XXXX.XX (16 chars)
        if i + 16 <= bytes.len()
            && input.is_char_boundary(i)
            && input.is_char_boundary(i + 16)
            && bytes[i..].starts_with(b"756.")
        {
            let slice = &input[i..i + 16];
            let shape_ok = bytes[i + 3] == b'.'
                && bytes[i + 8] == b'.'
                && bytes[i + 13] == b'.'
                && [0, 1, 2, 4, 5, 6, 7, 9, 10, 11, 12, 14, 15]
                    .iter()
                    .all(|off| bytes[i + off].is_ascii_digit());
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_ok = i + 16 == bytes.len() || !bytes[i + 16].is_ascii_alphanumeric();
            if shape_ok && prev_ok && next_ok && is_valid_swiss_ahv(slice) {
                findings.push(Finding {
                    kind: "swiss_ahv",
                    original: slice.to_string(),
                    replacement: "[REDACTED_AHV]",
                });
                out.push_str("[REDACTED_AHV]");
                i += 16;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_ibans(input: &str, findings: &mut Vec<Finding>) -> String {
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut out = String::with_capacity(input.len());
    let mut idx = 0;

    while idx < chars.len() {
        let (byte_pos, ch) = chars[idx];
        let prev_ok = idx == 0 || !chars[idx - 1].1.is_ascii_alphanumeric();

        if prev_ok
            && ch.is_ascii_uppercase()
            && idx + 4 < chars.len()
            && chars[idx + 1].1.is_ascii_uppercase()
            && chars[idx + 2].1.is_ascii_digit()
            && chars[idx + 3].1.is_ascii_digit()
        {
            let is_iban_char = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit();
            let mut end = idx + 4;
            let mut compact_len = 4;
            let mut last_valid_end: Option<usize> = None;

            while end < chars.len() && compact_len <= 34 {
                let c = chars[end].1;
                if is_iban_char(c) {
                    compact_len += 1;
                    end += 1;
                    if compact_len >= 15 {
                        let next_ok = end == chars.len() || !chars[end].1.is_ascii_alphanumeric();
                        if next_ok {
                            let end_byte = if end < chars.len() {
                                chars[end].0
                            } else {
                                input.len()
                            };
                            if is_valid_iban(&input[byte_pos..end_byte]) {
                                last_valid_end = Some(end);
                            }
                        }
                    }
                } else if c == ' ' && end + 1 < chars.len() && is_iban_char(chars[end + 1].1) {
                    // Only consume a single space if the next group looks like an IBAN chunk (<= 4 uppercase/digit chars).
                    let mut look = end + 1;
                    let mut group = 0;
                    while look < chars.len() && is_iban_char(chars[look].1) && group < 5 {
                        look += 1;
                        group += 1;
                    }
                    let group_bounded =
                        look == chars.len() || !chars[look].1.is_ascii_alphanumeric();
                    if group > 0 && group <= 4 && group_bounded && compact_len + group <= 34 {
                        end += 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            if let Some(valid_end) = last_valid_end {
                let end_byte = if valid_end < chars.len() {
                    chars[valid_end].0
                } else {
                    input.len()
                };
                let candidate = &input[byte_pos..end_byte];
                findings.push(Finding {
                    kind: "iban",
                    original: candidate.to_string(),
                    replacement: "[REDACTED_IBAN]",
                });
                out.push_str("[REDACTED_IBAN]");
                idx = valid_end;
                continue;
            }
        }
        out.push(ch);
        idx += 1;
    }
    out
}

fn redact_emails(input: &str, findings: &mut Vec<Finding>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut word_start = 0;
    let is_email_char = |c: char| c.is_ascii_alphanumeric() || "._%+-@".contains(c);

    for (pos, ch) in input.char_indices() {
        if !is_email_char(ch) {
            flush_email_token(&input[word_start..pos], &mut out, findings);
            out.push(ch);
            word_start = pos + ch.len_utf8();
        }
    }
    flush_email_token(&input[word_start..], &mut out, findings);
    out
}

fn flush_email_token(token: &str, out: &mut String, findings: &mut Vec<Finding>) {
    let trimmed = token.trim_end_matches('.');
    let trailing = &token[trimmed.len()..];
    if looks_like_email(trimmed) {
        findings.push(Finding {
            kind: "email",
            original: trimmed.to_string(),
            replacement: "[REDACTED_EMAIL]",
        });
        out.push_str("[REDACTED_EMAIL]");
        out.push_str(trailing);
    } else {
        out.push_str(token);
    }
}

fn looks_like_email(tok: &str) -> bool {
    let mut parts = tok.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain
            .rsplit('.')
            .next()
            .map(|tld| tld.len() >= 2)
            .unwrap_or(false)
}

fn redact_phones(input: &str, findings: &mut Vec<Finding>) -> String {
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut out = String::with_capacity(input.len());
    let mut idx = 0;

    while idx < chars.len() {
        let (byte_pos, ch) = chars[idx];
        let prev_ok = idx == 0 || !chars[idx - 1].1.is_ascii_alphanumeric();
        if prev_ok && ch == '+' && idx + 1 < chars.len() && chars[idx + 1].1.is_ascii_digit() {
            let mut end = idx + 1;
            let mut digits = 0;
            while end < chars.len() {
                let c = chars[end].1;
                if c.is_ascii_digit() {
                    digits += 1;
                    end += 1;
                } else if (c == ' ' || c == '-')
                    && end + 1 < chars.len()
                    && chars[end + 1].1.is_ascii_digit()
                {
                    end += 1;
                } else {
                    break;
                }
            }
            if (9..=15).contains(&digits) {
                let end_byte = if end < chars.len() {
                    chars[end].0
                } else {
                    input.len()
                };
                let candidate = &input[byte_pos..end_byte];
                findings.push(Finding {
                    kind: "phone",
                    original: candidate.to_string(),
                    replacement: "[REDACTED_PHONE]",
                });
                out.push_str("[REDACTED_PHONE]");
                idx = end;
                continue;
            }
        }
        out.push(ch);
        idx += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_swiss_iban_checksum() {
        assert!(is_valid_iban("CH93 0076 2011 6238 5295 7"));
        assert!(is_valid_iban("CH9300762011623852957"));
        assert!(!is_valid_iban("CH93 0076 2011 6238 5295 8"));
        assert!(!is_valid_iban("XX00 1234"));
    }

    #[test]
    fn validates_swiss_ahv_ean13() {
        // 756.9217.0769.85 is the official synthetic AHV example from Swiss documentation.
        assert!(is_valid_swiss_ahv("756.9217.0769.85"));
        assert!(!is_valid_swiss_ahv("756.9217.0769.84"));
        assert!(!is_valid_swiss_ahv("757.9217.0769.85"));
    }

    #[test]
    fn redacts_mixed_log_line_without_false_positives() {
        let line = "Order 42019 for alex@example.com, AHV 756.9217.0769.85, IBAN CH93 0076 2011 6238 5295 7, tel +41 44 000 00 00.";
        let res = redact(line);
        assert!(
            res.text.contains("Order 42019"),
            "order id should remain: {}",
            res.text
        );
        assert!(res.text.contains("[REDACTED_EMAIL]"));
        assert!(res.text.contains("[REDACTED_AHV]"));
        assert!(res.text.contains("[REDACTED_IBAN]"));
        assert!(res.text.contains("[REDACTED_PHONE]"));
        assert_eq!(res.findings.len(), 4);
    }

    #[test]
    fn leaves_invalid_checksum_numbers_untouched() {
        let line = "Bad IBAN CH93 0076 2011 6238 5295 8 and bad AHV 756.9217.0769.84.";
        let res = redact(line);
        assert_eq!(res.text, line);
        assert!(res.findings.is_empty());
    }

    #[test]
    fn redacts_unpunctuated_iban_followed_by_short_words() {
        let line = "Please do not paste CH93 0076 2011 6238 5295 7 or AHV 756.9217.0769.85 in chat";
        let res = redact(line);
        assert!(
            res.text.contains("[REDACTED_IBAN] or AHV [REDACTED_AHV]"),
            "got: {}",
            res.text
        );
        assert_eq!(res.findings.len(), 2);
    }
}

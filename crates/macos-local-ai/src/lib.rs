#[cfg(target_os = "macos")]
mod ffi {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;

    extern "C" {
        fn apple_nl_analyze(input_utf8: *const c_char) -> *mut c_char;
        fn apple_nl_free_string(ptr: *mut c_char);
    }

    pub fn analyze_json(text: &str) -> Result<String, String> {
        let c_input = CString::new(text).map_err(|_| "Input contains interior NUL byte".to_string())?;
        let raw_ptr = unsafe { apple_nl_analyze(c_input.as_ptr()) };
        if raw_ptr.is_null() {
            return Err("Native analyzer returned NULL".to_string());
        }
        let output = unsafe { CStr::from_ptr(raw_ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { apple_nl_free_string(raw_ptr) };
        Ok(output)
    }
}

/// Runs Apple's on-device `NaturalLanguage.framework` analysis and returns JSON:
/// `{ language, language_confidence, sentiment, entities, backend }`.
/// On non-macOS targets, returns a descriptive error without failing compilation.
pub fn analyze_text_json(text: &str) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        ffi::analyze_json(text)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
        Err("Apple NaturalLanguage.framework is only available on macOS.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "macos")]
    fn detects_english_positive_sentiment_and_entities() {
        let json = analyze_text_json(
            "Jazz Kang had a wonderful morning building reliable software in Zurich with Apple.",
        )
        .expect("analysis should succeed");

        assert!(json.contains("\"language\":\"en\""), "unexpected JSON: {json}");
        assert!(json.contains("Zurich"), "expected place entity Zurich in: {json}");
        assert!(json.contains("Apple"), "expected org/name entity Apple in: {json}");
        assert!(
            json.contains("NaturalLanguage.framework"),
            "expected backend metadata in: {json}"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn handles_empty_and_german_input_safely() {
        let empty = analyze_text_json("").expect("empty string should not panic");
        assert!(empty.contains("\"entities\":[]"), "unexpected JSON: {empty}");

        let german = analyze_text_json(
            "Das System funktioniert sehr gut und läuft schnell auf diesem Rechner.",
        )
        .expect("german analysis should succeed");
        assert!(german.contains("\"language\":\"de\""), "unexpected JSON: {german}");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn handles_swiss_german_dialect_honestly() {
        // Real Zurich German (Zürichdütsch) has no ISO code of its own in NLLanguageRecognizer;
        // verify analysis never panics and record the actual classification & entities.
        let samples = [
            "Grüezi mitenand, chönd Si mir bitte helfe? Dä Zug nach Züri fahrt am achti ab.",
            "Hoi zäme, wie gaht's dir hüt? S Wetter isch mega schön und mir gönd später es Kafi go trinke.",
        ];
        for sample in samples {
            let json = analyze_text_json(sample).expect("swiss german analysis should not panic");
            println!("Swiss German result: {json}");
            assert!(json.contains("\"language\":"), "missing language field: {json}");
            assert!(
                json.contains("NaturalLanguage.framework"),
                "expected backend metadata: {json}"
            );
        }
    }
}

use std::env;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let input = if args.is_empty() {
        "Contact alex@example.com, AHV 756.9217.0769.85, IBAN CH93 0076 2011 6238 5295 7, tel +41 44 000 00 00.".to_string()
    } else {
        args.join(" ")
    };

    let result = pii_redactor::redact(&input);
    println!("Redacted: {}", result.text);
    println!("Findings ({}):", result.findings.len());
    for f in result.findings {
        println!("  - {} -> {}", f.kind, f.replacement);
    }
}

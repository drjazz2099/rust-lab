use std::env;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let sample = if args.is_empty() {
        "Jazz Kang had a great morning exploring on-device AI in Zurich with Apple.".to_string()
    } else {
        args.join(" ")
    };

    match macos_local_ai::analyze_text_json(&sample) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}

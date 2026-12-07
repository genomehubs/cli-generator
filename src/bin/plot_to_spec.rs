use std::io::{self, Read};
use std::time::Duration;

/// Seconds to wait for one PhyloPic SVG before drawing that image upright.
const SVG_TIMEOUT: Duration = Duration::from_secs(20);

fn main() {
    let mut input = String::new();
    if let Err(e) = io::stdin().read_to_string(&mut input) {
        eprintln!("failed to read stdin: {}", e);
        std::process::exit(2);
    }
    let client = match reqwest::blocking::Client::builder()
        .timeout(SVG_TIMEOUT)
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            eprintln!("failed to build HTTP client: {}", e);
            std::process::exit(2);
        }
    };

    let out = genomehubs_query::report::plot_spec_to_render_json_with_markup(&input, |url| {
        fetch_svg(&client, url)
    });
    println!("{}", out);
}

/// Download the SVG markup behind `url`, or `None` when it is not an SVG or cannot be read.
fn fetch_svg(client: &reqwest::blocking::Client, url: &str) -> Option<String> {
    if !url.ends_with(".svg") {
        return None;
    }
    let text = client
        .get(url)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.text());
    match text {
        Ok(text) => Some(text),
        Err(error) => {
            eprintln!("failed to fetch PhyloPic SVG {url}: {error}");
            None
        }
    }
}

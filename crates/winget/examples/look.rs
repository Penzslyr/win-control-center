//! Read-only: lists installed apps, or searches the source for the given text.
use std::time::Instant;

fn main() {
    let start = Instant::now();
    let text = std::env::args().nth(1);
    let apps = match &text {
        Some(text) => wcc_winget::search(text).unwrap(),
        None => wcc_winget::installed().unwrap(),
    };
    for app in &apps {
        println!(
            "{}\t{}\t{:?}\t{:?}\t{}",
            app.id, app.name, app.installed, app.available, app.can_update
        );
    }
    eprintln!("{} apps in {:?}", apps.len(), start.elapsed());
}

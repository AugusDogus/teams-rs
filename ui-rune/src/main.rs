fn main() {
    if let Err(error) = teams_rune::run() {
        eprintln!("teams-rune: {error}");
        std::process::exit(1);
    }
}

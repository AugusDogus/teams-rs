fn main() {
    // First, before anything else runs: this copy shares the GPUI app's
    // cache, drafts and session, and writes none of them unless it becomes
    // the live copy (`mode::decide`, holding the live lock).
    teams_core::store::set_read_only(true);
    // Its own log, teams-rune.log beside the GPUI app's teams.log.
    teams_core::logging::init_at("teams-rune.log", teams_rune::LOG_TARGETS);
    // TLS takes ring, as the GPUI app pins it (one already installed stays).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mode = match teams_rune::mode::decide() {
        Ok(mode) => mode,
        Err(error) => {
            log::error!("not starting: {error}");
            eprintln!("teams-rune: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = teams_rune::run(mode) {
        log::error!("teams-rune: {error}");
        eprintln!("teams-rune: {error}");
        std::process::exit(1);
    }
}

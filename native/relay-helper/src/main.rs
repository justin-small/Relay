use std::path::PathBuf;
use std::sync::Arc;

use relay_helper::{autostart, client, config, propresenter, tls};

fn usage() -> ! {
    eprintln!(
        "Relay Helper {}\n\n  relay-helper pair <relay address> <pairing code> [name] [--pin <fingerprint>]   connect this computer to Relay once\n  \
         relay-helper port <ProPresenter network port>              tell the helper where ProPresenter's API listens\n  \
         relay-helper reaper --projects <folder> [--template <file.RPP>] [--program <REAPER>]\n                                                                    where Relay may make REAPER projects\n  \
         relay-helper ableton [--sets <folder>] [--program <Live>] [--port <n>] | --off\n                                                                    let Relay open, quit and control Ableton Live here\n  \
         relay-helper music on | off                                let Relay control Spotify and Apple Music here (macOS)\n  \
         relay-helper run                                           stay connected (leave this running)\n  \
         relay-helper status                                        show the settings\n  \
         relay-helper install                                       start at login (macOS and Windows), and start now\n  \
         relay-helper uninstall                                     stop starting at login\n\n\
         The address looks like ws://192.168.1.20:8080 (or wss://192.168.1.20 for Relay's own HTTPS: add --pin with the\ncertificate fingerprint Relay's admin page shows, so only that certificate is trusted).\n\
         Settings: {}",
        client::VERSION,
        config::default_path().display()
    );
    std::process::exit(2)
}

#[tokio::main]
async fn main() {
    let path: PathBuf = std::env::var_os("RELAY_HELPER_CONFIG").map_or_else(config::default_path, PathBuf::from);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = match config::Config::load(&path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    };
    let result = match args.first().map(String::as_str) {
        Some("pair") if args.len() >= 3 => {
            let mut cfg = cfg;
            cfg.relay_url = args[1].clone();
            let mut rest = args[3..].iter();
            let mut pin: Result<Option<String>, String> = Ok(None);
            while let Some(a) = rest.next() {
                if a == "--pin" {
                    pin = rest.next().ok_or("--pin needs the certificate fingerprint.".to_string()).and_then(|v| tls::clean_pin(v)).map(Some);
                } else {
                    cfg.name = a.clone();
                }
            }
            match pin {
                Err(e) => Err(e),
                Ok(pin) => {
                    // A new pairing starts from what the operator typed now, never a pin left from the last Relay.
                    cfg.tls_pin = pin.unwrap_or_default();
                    match client::pair(cfg, &args[2]).await {
                        Ok(paired) => paired.save(&path).map(|()| {
                            if matches!(config::lock(&path), Ok(None)) {
                                println!("Paired. The helper that is running connects by itself.");
                            } else {
                                println!("Paired. Now run: relay-helper install (start at login) or relay-helper run");
                            }
                        }),
                        Err(e) => Err(e),
                    }
                }
            }
        }
        Some("install") => autostart::install(std::env::var_os("RELAY_HELPER_CONFIG").map(PathBuf::from).as_deref()).map(|m| println!("{m}")),
        Some("uninstall") => autostart::uninstall().map(|m| println!("{m}")),
        Some("port") if args.len() == 2 => match args[1].parse::<u16>() {
            Ok(p) if p > 0 => {
                let mut cfg = cfg;
                cfg.propresenter.api_port = p;
                cfg.save(&path).map(|()| println!("ProPresenter's API port is {p}."))
            }
            _ => Err("The port is a number from 1 to 65535.".to_string()),
        },
        Some("reaper") if args.len() >= 3 && args.len() % 2 == 1 => {
            let mut cfg = cfg;
            let mut ok = true;
            for pair in args[1..].as_chunks::<2>().0 {
                match pair[0].as_str() {
                    "--projects" => cfg.reaper.projects.clone_from(&pair[1]),
                    "--template" => cfg.reaper.template.clone_from(&pair[1]),
                    "--program" => cfg.reaper.program.clone_from(&pair[1]),
                    _ => ok = false,
                }
            }
            if ok {
                cfg.save(&path).map(|()| println!("Saved. A running helper picks it up in a few seconds."))
            } else {
                Err("Use --projects, --template or --program.".to_string())
            }
        }
        // Any use turns the capability on; `--off` turns it back off. With no option it just turns it on.
        Some("ableton") if args.len() == 1 || args.len() % 2 == 1 || args.get(1).map(String::as_str) == Some("--off") => {
            let mut cfg = cfg;
            cfg.ableton.enabled = true;
            let mut ok = true;
            if args.get(1).map(String::as_str) == Some("--off") {
                cfg.ableton.enabled = false;
            } else {
                for pair in args.get(1..).unwrap_or_default().as_chunks::<2>().0 {
                    match (pair[0].as_str(), pair[1].as_str()) {
                        ("--sets", v) => cfg.ableton.sets = v.to_string(),
                        ("--program", v) => cfg.ableton.program = v.to_string(),
                        ("--port", v) => match v.parse::<u16>() {
                            Ok(p) if p > 0 => cfg.ableton.port = p,
                            _ => ok = false,
                        },
                        _ => ok = false,
                    }
                }
            }
            if ok {
                cfg.save(&path).map(|()| println!("Saved. A running helper picks it up in a few seconds."))
            } else {
                Err("Use --sets <folder>, --program <Live>, --port <number>, or --off.".to_string())
            }
        }
        Some("music") if args.len() == 2 && matches!(args[1].as_str(), "on" | "off") => {
            if cfg!(target_os = "macos") {
                let mut cfg = cfg;
                cfg.music.enabled = args[1] == "on";
                cfg.save(&path).map(|()| println!("Saved. A running helper picks it up in a few seconds."))
            } else {
                Err("Music control works only on a Mac for now.".to_string())
            }
        }
        Some("run") => {
            let background = args.get(1).map(String::as_str) == Some("--background");
            if background {
                autostart::detach_console();
            }
            run(&path, background).await
        }
        Some("status") => {
            println!(
                "version: {}\nrunning: {}\nsettings: {}\nrelay: {}\ncertificate pin: {}\npaired: {}\nProPresenter API port: {}\nREAPER project folder: {}\nAbleton Live: {}\nSpotify and Apple Music: {}",
                client::VERSION,
                matches!(config::lock(&path), Ok(None)),
                path.display(),
                cfg.relay_url,
                if cfg.tls_pin.is_empty() { "none" } else { &cfg.tls_pin },
                !cfg.token.is_empty(),
                cfg.propresenter.api_port,
                if cfg.reaper.projects.is_empty() { "not set" } else { &cfg.reaper.projects },
                match (cfg.ableton.enabled, cfg.ableton.sets.is_empty()) {
                    (false, _) => "off",
                    (true, true) => "on, no Sets folder",
                    (true, false) => &cfg.ableton.sets,
                },
                if cfg.music.enabled { "on" } else { "off" }
            );
            Ok(())
        }
        _ => usage(),
    };
    finish(result);
}

/// How often a running helper looks for a changed settings file.
const SETTINGS_CHECK: std::time::Duration = std::time::Duration::from_secs(3);

async fn run(path: &std::path::Path, background: bool) -> Result<(), String> {
    let _only = loop {
        if let Some(lock) = config::lock(path)? {
            break lock;
        }
        if !background {
            return Err("The helper is already running (it starts when you sign in). relay-helper status shows its settings.".to_string());
        }
        // Waited for rather than given up: launchd would start a helper that left again at once.
        tokio::time::sleep(SETTINGS_CHECK).await;
    };
    client::serve(path, background, SETTINGS_CHECK, |cfg| client::registry_for(cfg, Arc::new(propresenter::SystemOpener))).await
}

fn finish(result: Result<(), String>) {
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

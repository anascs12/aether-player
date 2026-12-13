//! The `aether` executable: command-line parsing, logging and file
//! locations, then hands over to the interface.

// Release builds on Windows are GUI programs: no console window opens
// behind the player. (Their --help/--version output is then not shown in a
// console; debug builds keep the console.)
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use aether_core::settings::Settings;
use aether_core::{APP_NAME, MediaSource};
use aether_engine::{FfmpegLogLevel, set_ffmpeg_log_level};
use aether_ui::{LaunchOptions, Paths};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

const USAGE: &str = "\
Usage: aether [OPTIONS] [FILE | FOLDER | URL]...

Plays local media files, folders, playlists and network streams.

Options:
  --config-dir <DIR>   Keep settings and the library in DIR (portable mode)
  --log-level <LEVEL>  error, warn, info, debug or trace (overrides settings)
  --probe <INPUT>      Print what the engine finds in a file or URL, then exit
  -h, --help           Show this help
  -V, --version        Show version information";

#[derive(Debug, Default)]
struct Cli {
    config_dir: Option<PathBuf>,
    log_level: Option<String>,
    probe: Option<String>,
    inputs: Vec<String>,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Cli>> {
    let mut cli = Cli::default();
    let mut it = args.into_iter();
    let mut only_inputs = false;
    while let Some(a) = it.next() {
        if only_inputs {
            cli.inputs.push(a);
            continue;
        }
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("{APP_NAME} {}", env!("CARGO_PKG_VERSION"));
                println!("FFmpeg: {}", aether_engine::ffmpeg_versions());
                println!("FFmpeg license: {}", aether_engine::ffmpeg_license());
                return Ok(None);
            }
            "--config-dir" => {
                cli.config_dir = Some(it.next().context("--config-dir needs a folder")?.into())
            }
            "--log-level" => cli.log_level = Some(it.next().context("--log-level needs a value")?),
            "--probe" => cli.probe = Some(it.next().context("--probe needs a file or URL")?),
            "--" => only_inputs = true,
            s if s.starts_with("--") => bail!("unknown option {s}\n\n{USAGE}"),
            _ => cli.inputs.push(a),
        }
    }
    Ok(Some(cli))
}

fn paths(cli: &Cli) -> Result<Paths> {
    let (config, data) = match &cli.config_dir {
        Some(d) => (d.clone(), d.clone()),
        None => {
            let dirs = directories::ProjectDirs::from("io.github", "anascs12", "Aether")
                .context("cannot determine the user's home folder")?;
            (
                dirs.config_dir().to_path_buf(),
                dirs.data_dir().to_path_buf(),
            )
        }
    };
    let screenshots = directories::UserDirs::new()
        .map(|u| {
            u.picture_dir()
                .map_or_else(|| u.home_dir().join("Pictures"), |p| p.to_path_buf())
        })
        .unwrap_or_else(|| data.join("Screenshots"));
    Ok(Paths {
        settings: config.join("settings.toml"),
        library: data.join("library.sqlite3"),
        screenshots,
    })
}

fn init_logging(level: &str) {
    let lvl = match level {
        "trace" => tracing::Level::TRACE,
        "debug" => tracing::Level::DEBUG,
        "warn" => tracing::Level::WARN,
        "error" => tracing::Level::ERROR,
        _ => tracing::Level::INFO,
    };
    // Logs go to stderr only; nothing is written to disk or sent anywhere.
    let _ = tracing_subscriber::fmt()
        .with_max_level(lvl)
        .with_writer(std::io::stderr)
        .try_init();
}

/// `--probe`: opens the media without a window and prints what the engine found.
fn probe(input: &str) -> Result<()> {
    use aether_core::{Command, Event};
    use std::time::{Duration, Instant};
    let source = MediaSource::parse(input).map_err(|e| anyhow::anyhow!("{input}: {e}"))?;
    let cfg = aether_engine::EngineConfig {
        muted: true,
        ..Default::default()
    };
    let engine = aether_engine::Engine::new(cfg, std::sync::Arc::new(|| {}))?;
    engine.send(Command::Open {
        source,
        start_at: None,
        autoplay: false,
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        match engine.poll_event() {
            Some(Event::MediaOpened(info)) => {
                print!("{}", describe(&info));
                return Ok(());
            }
            Some(Event::Error(e)) => bail!("{e}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    bail!("timed out opening {input}")
}

fn describe(info: &aether_core::MediaInfo) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "format: {} ({})", info.container, info.container_long);
    let _ = writeln!(
        s,
        "duration: {}",
        info.duration
            .map_or_else(|| "unknown".into(), |d| d.precise())
    );
    let _ = writeln!(s, "seekable: {}", info.seekable);
    for t in &info.tracks {
        let _ = writeln!(
            s,
            "track {:?} {:?}: {} {} lang={} {}",
            t.id,
            t.kind,
            t.codec,
            t.details,
            t.language.as_deref().unwrap_or("-"),
            t.title.as_deref().unwrap_or("")
        );
    }
    for c in &info.chapters {
        let _ = writeln!(s, "chapter {}: {}", c.start.clock(), c.title);
    }
    for (k, v) in &info.metadata {
        let _ = writeln!(s, "tag {k}: {v}");
    }
    s
}

fn main() -> Result<()> {
    let Some(cli) = parse_args(std::env::args().skip(1))? else {
        return Ok(());
    };
    let paths = paths(&cli)?;
    let loaded = Settings::load(&paths.settings);
    let settings = loaded.settings;
    init_logging(
        cli.log_level
            .as_deref()
            .unwrap_or(&settings.advanced.log_level),
    );
    set_ffmpeg_log_level(if settings.advanced.ffmpeg_log {
        FfmpegLogLevel::Warning
    } else {
        FfmpegLogLevel::Error
    });
    if let Some(w) = &loaded.warning {
        tracing::warn!("{w}");
    }
    if let Some(p) = &cli.probe {
        return probe(p);
    }
    tracing::info!("{APP_NAME} {} starting", env!("CARGO_PKG_VERSION"));
    aether_ui::run(LaunchOptions {
        paths,
        settings,
        settings_warning: loaded.warning,
        open: cli.inputs,
    })
    .map_err(|e| anyhow::anyhow!(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parses_options_and_inputs() {
        let c = parse_args(args(&[
            "--config-dir",
            "/tmp/x",
            "a.mkv",
            "--",
            "--weird-name.mp4",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            c.config_dir.as_deref(),
            Some(std::path::Path::new("/tmp/x"))
        );
        assert_eq!(c.inputs, vec!["a.mkv", "--weird-name.mp4"]);
        assert!(parse_args(args(&["--nope"])).is_err());
        assert!(parse_args(args(&["--config-dir"])).is_err());
    }

    #[test]
    fn portable_paths() {
        let c = parse_args(args(&["--config-dir", "/tmp/portable"]))
            .unwrap()
            .unwrap();
        let p = paths(&c).unwrap();
        assert_eq!(p.settings, PathBuf::from("/tmp/portable/settings.toml"));
        assert_eq!(p.library, PathBuf::from("/tmp/portable/library.sqlite3"));
    }
}

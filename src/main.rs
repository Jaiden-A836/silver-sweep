//! Starts the window of Silver Sweep, or runs on a folder for people who prefer the terminal.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use silver_sweep::app::App;
use silver_sweep::gui::{open_browser, Server};
use silver_sweep::{render, run, smoke, Options, MODE, TASK};

const ACCENT: &str = "\x1b[38;2;88;190;248m";
const RESET: &str = "\x1b[0m";

enum Command {
    Run { path: PathBuf, options: Options },
    Window { port: u16, open: bool },
    Smoke,
    Help,
    Version,
}

fn help() -> String {
    format!(
        "Silver Sweep - {TASK}

USAGE:
    silver-sweep                      Open the window in your browser
    silver-sweep [OPTIONS] PATH       Work on one folder in the terminal

OPTIONS:
    --port <N>       Port for the window (default: any free port)
    --no-open        Do not open the browser; only print the address
    --apply          Carry out the changes (without it, nothing is modified)
    --prefix <TEXT>  Text put in front of renamed files
    --smoke          Run a self check in a temporary folder
    --help           Show this help
    --version        Show the version

PATH is the folder to look at. Without it the window opens; press Ctrl+C here to quit.
Mode: {MODE}."
    )
}

fn parse_args<I: Iterator<Item = String>>(mut args: I) -> Result<Command, String> {
    let mut path = None;
    let mut options = Options::default();
    let (mut port, mut open) = (0u16, true);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            "--smoke" => return Ok(Command::Smoke),
            "--apply" => options.apply = true,
            "--no-open" => open = false,
            "--port" => {
                let value = args.next().ok_or("--port needs a number")?;
                port = value
                    .parse()
                    .map_err(|_| format!("'{value}' is not a valid port"))?;
            }
            "--prefix" => options.prefix = args.next().ok_or("--prefix needs a value")?,
            flag if flag.starts_with('-') => return Err(format!("unknown option '{flag}'")),
            folder => path = Some(PathBuf::from(folder)),
        }
    }
    Ok(match path {
        Some(path) => Command::Run { path, options },
        None => Command::Window { port, open },
    })
}

fn serve(port: u16, open: bool) -> std::io::Result<()> {
    let server = Server::bind(port)?;
    let url = server.url();
    println!("Silver Sweep is running. Open this address if the browser does not start:\n{url}");
    if open && !open_browser(&url) {
        println!("The browser could not be started automatically.");
    }
    let mut app = App::new();
    server.serve(None, move |request| app.handle(request))
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)) {
        Ok(Command::Help) => {
            println!("{}", help());
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("silver-sweep {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(Command::Smoke) => {
            let dir =
                std::env::temp_dir().join(format!("silver-sweep-smoke-{}", std::process::id()));
            let outcome = smoke(&dir);
            fs::remove_dir_all(&dir).ok();
            match outcome {
                Ok(detail) => {
                    println!("{{\"project\":\"silver-sweep\",\"status\":\"ok\",\"detail\":\"{detail}\"}}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("error: self check failed: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Ok(Command::Window { port, open }) => match serve(port, open) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("error: cannot start the window: {err}");
                ExitCode::FAILURE
            }
        },
        Ok(Command::Run { path, options }) => match run(&path, &options) {
            Ok(report) => {
                eprintln!("{ACCENT}Silver Sweep{RESET}: {TASK}");
                print!("{}", render(&report));
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {}: {err}", path.display());
                ExitCode::FAILURE
            }
        },
        Err(message) => {
            eprintln!("error: {message}\n\n{}", help());
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn parses_path_and_flags() {
        match parse(&["--apply", "--prefix", "x", "photos"]) {
            Ok(Command::Run { path, options }) => {
                assert_eq!(path, PathBuf::from("photos"));
                assert!(options.apply);
                assert_eq!(options.prefix, "x");
            }
            _ => panic!("expected a run command"),
        }
    }

    #[test]
    fn no_folder_opens_the_window() {
        assert!(matches!(
            parse(&[]),
            Ok(Command::Window {
                open: true,
                port: 0
            })
        ));
        assert!(matches!(
            parse(&["--port", "9000", "--no-open"]),
            Ok(Command::Window {
                open: false,
                port: 9000
            })
        ));
    }

    #[test]
    fn folders_are_never_changed_without_apply() {
        match parse(&["photos"]) {
            Ok(Command::Run { options, .. }) => assert!(!options.apply),
            _ => panic!("expected a run command"),
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(&["--prefix"]).is_err());
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["--port", "x"]).is_err());
    }
}

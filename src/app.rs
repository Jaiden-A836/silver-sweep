//! What the window of Silver Sweep can ask for: the page and the folder job.

use std::fs;
use std::path::{Path, PathBuf};

use crate::gui::{json_escape, Request, Response};
use crate::{create_samples, format_action, render, run, Action, Options, Report, MODE, TASK};

const PAGE: &str = include_str!("../assets/index.html");

/// The window state. Every request is independent, so nothing is kept between them.
#[derive(Debug, Default)]
pub struct App;

impl App {
    /// Create the window state.
    pub fn new() -> Self {
        Self
    }

    /// Answer one request from the page.
    pub fn handle(&mut self, request: &Request) -> Response {
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/") => Response::html(PAGE),
            ("GET", "/api/info") => Response::json(format!(
                "{{\"task\":\"{}\",\"mode\":\"{}\"}}",
                json_escape(TASK),
                json_escape(MODE)
            )),
            ("POST", "/api/demo") => self.make_demo(),
            ("POST", "/api/run") => {
                let folder = request.param("path").unwrap_or_default();
                let options = Options {
                    apply: request.param("apply").as_deref() == Some("1"),
                    prefix: request.param("prefix").unwrap_or_default(),
                };
                work(folder.trim(), &options)
            }
            _ => Response::text(404, "not found"),
        }
    }

    fn make_demo(&self) -> Response {
        let dir = demo_dir();
        fs::remove_dir_all(&dir).ok();
        match create_samples(&dir) {
            Ok(()) => Response::json(format!(
                "{{\"path\":\"{}\"}}",
                json_escape(&dir.to_string_lossy())
            )),
            Err(err) => Response::error(500, &format!("cannot create the demo folder: {err}")),
        }
    }
}

fn demo_dir() -> PathBuf {
    std::env::temp_dir().join("silver-sweep-demo")
}

/// Replace a leading `~` with the home folder, because the shell is not involved here.
fn expand_home(folder: &str) -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match (folder.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(folder),
    }
}

fn work(folder: &str, options: &Options) -> Response {
    if folder.is_empty() {
        return Response::error(
            400,
            "Choose a folder first, or press \"Try a demo folder\".",
        );
    }
    let expanded = expand_home(folder);
    let path: &Path = &expanded;
    if !path.is_dir() {
        return Response::error(400, &format!("\"{folder}\" is not a folder that exists."));
    }
    match run(path, options) {
        Ok(report) => Response::json(report_json(path, options, &report)),
        Err(err) => Response::error(400, &format!("Could not work on \"{folder}\": {err}")),
    }
}

/// A step as one readable line, with paths shown relative to the chosen folder.
fn step_line(root: &Path, action: &Action) -> String {
    let short = |path: &Path| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    match action {
        Action::Move { from, to } | Action::Rename { from, to } => {
            let verb = if matches!(action, Action::Move { .. }) {
                "move"
            } else {
                "rename"
            };
            format!("{verb} {} to {}", short(from), short(to))
        }
        Action::Note(_) => format_action(action).trim_start_matches("note ").to_owned(),
    }
}

fn report_json(root: &Path, options: &Options, report: &Report) -> String {
    let steps: Vec<String> = report
        .actions
        .iter()
        .map(|action| format!("\"{}\"", json_escape(&step_line(root, action))))
        .collect();
    let counts: Vec<String> = report
        .counts
        .iter()
        .map(|(name, value)| format!("[\"{}\",{value}]", json_escape(name)))
        .collect();
    format!(
        "{{\"applied_changes\":{},\"scanned\":{},\"changed\":{},\"steps\":[{}],\"counts\":[{}],\"text\":\"{}\"}}",
        options.apply,
        report.scanned,
        report.applied,
        steps.join(","),
        counts.join(","),
        json_escape(&render(report))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(path: &str, body: &str) -> Request {
        Request {
            method: "POST".into(),
            path: path.into(),
            body: body.into(),
            ..Request::default()
        }
    }

    fn text(response: &Response) -> String {
        String::from_utf8_lossy(&response.body).into_owned()
    }

    #[test]
    fn serves_the_page_and_info() {
        let mut app = App::new();
        let page = app.handle(&Request {
            method: "GET".into(),
            path: "/".into(),
            ..Request::default()
        });
        assert!(text(&page).contains("<form"));
        let info = app.handle(&Request {
            method: "GET".into(),
            path: "/api/info".into(),
            ..Request::default()
        });
        assert!(text(&info).contains("\"task\""));
    }

    #[test]
    fn the_demo_folder_can_be_previewed_without_changes() {
        let mut app = App::new();
        let demo = app.handle(&post("/api/demo", ""));
        assert_eq!(demo.status, 200, "{}", text(&demo));
        let path = demo_dir();
        let before = fs::read_dir(&path).expect("demo").count();
        let body = format!("path={}", path.to_string_lossy().replace(' ', "+"));
        let preview = app.handle(&post("/api/run", &body));
        assert_eq!(preview.status, 200, "{}", text(&preview));
        assert!(
            text(&preview).contains("\"changed\":0"),
            "{}",
            text(&preview)
        );
        assert_eq!(fs::read_dir(&path).expect("demo").count(), before);
        fs::remove_dir_all(path).ok();
    }

    #[test]
    fn steps_are_shown_relative_to_the_folder() {
        let root = Path::new("/data/photos");
        let action = Action::Move {
            from: root.join("a.png"),
            to: root.join("images").join("a.png"),
        };
        assert!(step_line(root, &action).starts_with("move a.png to "));
        assert!(!step_line(root, &action).contains("/data/photos"));
    }

    #[test]
    fn a_leading_tilde_means_the_home_folder() {
        assert_eq!(expand_home("plain/path"), PathBuf::from("plain/path"));
        if let Some(home) = std::env::var_os("HOME") {
            assert_eq!(expand_home("~/x"), PathBuf::from(home).join("x"));
        }
    }

    #[test]
    fn mistakes_get_readable_errors() {
        let mut app = App::new();
        let empty = app.handle(&post("/api/run", "path="));
        assert_eq!(empty.status, 400);
        assert!(text(&empty).contains("Choose a folder"));
        let missing = app.handle(&post("/api/run", "path=/definitely/not/here"));
        assert_eq!(missing.status, 400);
        assert!(text(&missing).contains("not a folder"));
    }
}

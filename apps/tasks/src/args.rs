//! The command line (AzWriter's `args.rs` is the model).

use std::path::{Path, PathBuf};

use azul_appkit::args::{AppArgs, LanguagePref, ModePref, Theme};

use crate::views::View;

/// What the window shows first.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Screen {
    /// The three panes.
    #[default]
    Main,
    /// FILE > Settings.
    Settings,
    /// FILE > Keyboard shortcuts.
    Shortcuts,
    /// FILE > About.
    About,
}

impl Screen {
    pub const ALL: [(Screen, &'static str); 4] = [
        (Screen::Main, "main"),
        (Screen::Settings, "settings"),
        (Screen::Shortcuts, "shortcuts"),
        (Screen::About, "about"),
    ];
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args {
    /// Fill an empty data folder with the sample lists and tasks.
    pub sample: bool,
    /// The data folder (the root of the `tasks/` files).
    pub data: Option<PathBuf>,
    pub screen: Screen,
    /// `flat` or `flora`.
    pub theme: Option<Theme>,
    pub mode: Option<ModePref>,
    /// The list shown first.
    pub view: Option<View>,
    pub size: Option<(f32, f32)>,
    /// `--language`: the run's language over the settings file's.
    pub language: Option<LanguagePref>,
}

pub const HELP: &str = "\
AzTasks - to-dos and reminders, one file per task

USAGE:
    AzTasks [OPTIONS]

OPTIONS:
    --sample                 Fill an empty data folder with sample lists and tasks
    --data <DIR>             The data folder (default: AZTASKS_DATA, else AZLIN_DATA, else
                             <data dir>/Azlin)
    --screen <NAME>          main | settings | shortcuts | about
    --theme <NAME>           flat | flora
    --mode <NAME>            light | dark | system
    --view <NAME>            today | upcoming | scheduled | flagged | all | completed |
                             list:<id> | tag:<tag> | search:<words>
    --size <WxH>             Initial window size, e.g. --size 1280x800
    --language <NAME>        system | en | de (this run only)
    -h, --help               Print this help
";

pub type ParseError = String;

impl Args {
    /// What the kit reads of them: the look and the size of this run, and `root`, the data folder.
    #[must_use]
    pub fn for_kit(&self, root: &Path) -> AppArgs {
        AppArgs { theme: self.theme, mode: self.mode, language: self.language, size: self.size, data_dir: Some(root.to_path_buf()), ..AppArgs::default() }
    }

    pub fn parse<I, S>(argv: I) -> Result<Self, ParseError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut a = Self::default();
        let argv: Vec<String> = argv.into_iter().map(Into::into).collect();
        let mut i = 0;
        while i < argv.len() {
            let arg = argv[i].as_str();
            let (name, inline) = match arg.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
                _ => (arg, None),
            };
            let mut value = |what: &str| -> Result<String, ParseError> {
                if let Some(v) = inline.clone() {
                    return Ok(v);
                }
                i += 1;
                argv.get(i)
                    .cloned()
                    .ok_or_else(|| format!("{name} needs a {what}"))
            };
            match name {
                "-h" | "--help" => return Err(HELP.to_string()),
                "--sample" => a.sample = true,
                "--data" => a.data = Some(PathBuf::from(value("folder")?)),
                "--screen" => {
                    let v = value("name")?;
                    a.screen = Screen::ALL
                        .iter()
                        .find(|(_, n)| *n == v)
                        .map(|(s, _)| *s)
                        .ok_or_else(|| {
                            format!("--screen: expected main|settings|shortcuts|about, got {v:?}")
                        })?;
                }
                "--theme" => {
                    let v = value("name")?;
                    a.theme = Some(Theme::parse(&v).ok_or_else(|| format!("--theme: expected flat|flora, got {v:?}"))?);
                }
                "--mode" => {
                    let v = value("name")?;
                    a.mode = Some(ModePref::parse(&v).ok_or_else(|| format!("--mode: expected light|dark|system, got {v:?}"))?);
                }
                "--view" => {
                    let v = value("name")?;
                    a.view = Some(View::from_name(&v).ok_or_else(|| format!("--view: unknown view {v:?}"))?);
                }
                "--size" => {
                    let v = value("WxH")?;
                    let (w, h) = v
                        .split_once('x')
                        .ok_or_else(|| format!("--size: expected WxH, got {v:?}"))?;
                    match (w.parse::<f32>(), h.parse::<f32>()) {
                        (Ok(w), Ok(h)) if w > 0.0 && h > 0.0 => a.size = Some((w, h)),
                        _ => return Err(format!("--size: expected WxH in pixels, got {v:?}")),
                    }
                }
                "--language" => {
                    let v = value("language")?;
                    a.language = Some(LanguagePref::parse(&v).ok_or_else(|| {
                        format!("--language: expected system, en or de, got {v:?}")
                    })?);
                }
                other => return Err(format!("unknown option {other:?}\n\n{HELP}")),
            }
            i += 1;
        }
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::Smart;

    fn parse(args: &[&str]) -> Result<Args, ParseError> {
        Args::parse(args.iter().copied())
    }

    #[test]
    fn no_arguments_is_the_main_window_without_sample_data() {
        let a = parse(&[]).unwrap();
        assert_eq!(a, Args::default());
        assert_eq!(a.screen, Screen::Main);
        assert!(!a.sample);
    }

    #[test]
    fn every_switch_is_read_in_both_spellings() {
        let a = parse(&[
            "--sample",
            "--data",
            "/tmp/x",
            "--screen=settings",
            "--theme",
            "flora",
            "--mode=dark",
            "--view",
            "upcoming",
            "--size=1280x800",
        ])
        .unwrap();
        assert!(a.sample);
        assert_eq!(a.data, Some(PathBuf::from("/tmp/x")));
        assert_eq!(a.screen, Screen::Settings);
        assert_eq!(a.theme, Some(Theme::Flora));
        assert_eq!(a.mode, Some(ModePref::Dark));
        let kit = a.for_kit(Path::new("/tmp/x"));
        assert_eq!((kit.theme, kit.mode, kit.size), (Some(Theme::Flora), Some(ModePref::Dark), Some((1280.0, 800.0))));
        assert_eq!(kit.data_dir, Some(PathBuf::from("/tmp/x")));
        assert_eq!(a.view, Some(View::Smart(Smart::Upcoming)));
        assert_eq!(a.size, Some((1280.0, 800.0)));
    }

    #[test]
    fn a_bad_switch_is_refused_rather_than_ignored() {
        for bad in [
            &["--screen=backstage"][..],
            &["--theme", "aero"],
            &["--mode=dim"],
            &["--view=tomorrow"],
            &["--size=wide"],
            &["--data"],
            &["--nonsense"],
            &["notes.txt"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?} must be refused");
        }
        assert_eq!(parse(&["--help"]).unwrap_err(), HELP);
    }
}

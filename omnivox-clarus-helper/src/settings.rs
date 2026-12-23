//! Process defaults and the values resolved for a single utterance.
use super::LANGUAGES;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Clarity {
    #[default]
    Natural,
    Crisp,
    Full,
    Auto,
}

impl Clarity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Natural => "natural",
            Self::Crisp => "crisp",
            Self::Full => "full",
            Self::Auto => "auto",
        }
    }

    pub fn level(self, rate: f32) -> i32 {
        match self {
            Self::Natural => 0,
            Self::Crisp => 1,
            Self::Full => 2,
            Self::Auto if rate >= 0.95 => 2,
            Self::Auto if rate >= 0.7 => 1,
            Self::Auto => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Settings {
    pub clarity: Clarity,
    pub wideband: bool,
    pub head_size: Option<i32>,
    pub roughness: Option<i32>,
    pub breathiness: Option<i32>,
}

impl Settings {
    pub fn sample_rate(self) -> u32 {
        if self.wideband {
            22_050
        } else {
            11_025
        }
    }
}

#[derive(Default)]
pub(super) struct Options {
    pub defaults: Settings,
    pub preload: Option<&'static str>,
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, &'static str> {
        let mut options = Self::default();
        let mut clarity = None;
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            match flag.as_str() {
                "--clarity" if clarity.is_none() => {
                    clarity = Some(match args.next().as_deref() {
                        Some("0") => Clarity::Natural,
                        Some("1") => Clarity::Crisp,
                        Some("2") => Clarity::Full,
                        Some("auto") => Clarity::Auto,
                        _ => return Err("expected --clarity 0, 1, 2 or auto"),
                    });
                }
                "--wideband" if !options.defaults.wideband => options.defaults.wideband = true,
                "--preload" if options.preload.is_none() => {
                    let tag = args.next().ok_or("expected a Clarus language tag")?;
                    options.preload = Some(
                        LANGUAGES
                            .into_iter()
                            .find(|lang| lang.eq_ignore_ascii_case(&tag))
                            .ok_or("unknown Clarus preload language")?,
                    );
                }
                _ => return Err("unknown or repeated Clarus option"),
            }
        }
        options.defaults.clarity = clarity.unwrap_or_default();
        Ok(options)
    }
}

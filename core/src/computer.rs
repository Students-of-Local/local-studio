use serde::Deserialize;

use crate::session::Text;
use crate::transcript::Args;

pub(crate) const OBSERVE: &str = "computer_observe";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Windows,
    Observe,
    Act,
}

const TOOLS: [(&str, Tool); 3] =
    [("computer_windows", Tool::Windows), (OBSERVE, Tool::Observe), ("computer_act", Tool::Act)];

impl Tool {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        TOOLS.into_iter().find(|(tool, _)| *tool == name).map(|(_, tool)| tool)
    }

    pub(crate) fn drives(self) -> bool {
        matches!(self, Self::Observe | Self::Act)
    }

    pub(crate) fn target(self, args: &Args<'_>) -> Option<String> {
        match self {
            Self::Windows => args.named.named(),
            Self::Observe | Self::Act => args.window.get()?.named(),
        }
    }
}

#[derive(Default, Deserialize)]
pub(crate) struct Window<'a> {
    #[serde(borrow, default)]
    app: Text<'a>,
    #[serde(borrow, default)]
    title: Text<'a>,
    #[serde(borrow, default)]
    id: Text<'a>,
}

impl Window<'_> {
    fn named(&self) -> Option<String> {
        match (self.app.trimmed(), self.title.trimmed()) {
            (Some(app), Some(title)) => Some(format!("{app}: {title}")),
            (Some(only), None) | (None, Some(only)) => Some(only.to_owned()),
            (None, None) => self.id.trimmed().map(str::to_owned),
        }
    }
}

pub(crate) fn label(target: Option<&str>) -> String {
    format!("Using {}", target.unwrap_or("your computer"))
}

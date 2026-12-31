mod actions;
mod apps;
mod takeover;
mod uia;

pub(crate) use actions::{ControlSnapshot, enumerate_foreground, invoke, set_value};
pub(crate) use apps::open_from_task;
pub(crate) use takeover::TakeoverGuard;
pub(crate) use uia::{capture_foreground, inspect_foreground};

mod youtube;
pub(crate) use youtube::open_youtube_search;

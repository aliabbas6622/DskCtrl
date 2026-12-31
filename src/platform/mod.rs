mod actions;
mod apps;
mod input;
mod takeover;
mod uia;
mod youtube;

pub(crate) use actions::{ControlSnapshot, enumerate_foreground, invoke, set_value};
pub(crate) use apps::open_from_task;
pub(crate) use input::{
    draw_strokes, foreground_rect_summary, pointer_click, pointer_drag, press_combo, type_text,
};
pub(crate) use takeover::TakeoverGuard;
pub(crate) use uia::{capture_foreground, inspect_foreground};
pub(crate) use youtube::open_youtube_search;

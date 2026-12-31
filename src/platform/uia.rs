use crate::logging::record;
use anyhow::{Context, Result};
use std::time::Instant;
use uiautomation::UIAutomation;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

pub(crate) fn inspect_foreground(depth: usize) -> Result<()> {
    let started = Instant::now();
    let state = capture_foreground(depth)?;
    println!("{state}");
    record(
        "inspect-ui",
        started,
        "ok",
        &format!("lines={}", state.lines().count()),
    )
}

pub(crate) fn capture_foreground(depth: usize) -> Result<String> {
    let automation = UIAutomation::new().context("initialize Windows UI Automation")?;
    let foreground = unsafe { GetForegroundWindow() };
    anyhow::ensure!(
        !foreground.0.is_null(),
        "there is no foreground window to inspect"
    );
    let root = automation
        .element_from_handle(foreground.into())
        .context("read foreground window")?;
    let walker = automation
        .create_tree_walker()
        .context("create UIA tree walker")?;
    let mut output = Vec::new();
    fn visit(
        walker: &uiautomation::UITreeWalker,
        node: &uiautomation::UIElement,
        level: usize,
        max_depth: usize,
        out: &mut Vec<String>,
    ) {
        if out.len() >= 500 {
            return;
        }
        let name = node
            .get_name()
            .unwrap_or_default()
            .chars()
            .take(500)
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect::<String>();
        let kind = node
            .get_control_type()
            .map(|value| format!("{value:?}"))
            .unwrap_or_else(|_| "Unknown".into());
        out.push(format!(
            "{}{} [{}]",
            "  ".repeat(level),
            if name.is_empty() { "(unnamed)" } else { &name },
            kind
        ));
        if level >= max_depth {
            return;
        }
        let Ok(mut child) = walker.get_first_child(node) else {
            return;
        };
        loop {
            visit(walker, &child, level + 1, max_depth, out);
            if out.len() >= 500 {
                break;
            }
            match walker.get_next_sibling(&child) {
                Ok(next) => child = next,
                Err(_) => break,
            }
        }
    }
    visit(&walker, &root, 0, depth.min(8), &mut output);
    Ok(output.join("\n"))
}

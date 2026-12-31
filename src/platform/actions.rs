//! Bounded, foreground-window-only UI Automation controls.
//!
//! IDs are stable only for the lifetime of one `ControlSnapshot`. Before a
//! mutation, the selector is re-resolved against the same foreground HWND and
//! each path segment is checked again. Callers must show the target and value
//! and collect an exact `APPLY` confirmation before invoking either mutator.

use anyhow::{Context, Result, bail, ensure};
use std::fmt::Write as _;
use uiautomation::patterns::{UIInvokePattern, UIValuePattern};
use uiautomation::{UIAutomation, UIElement};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

const MAX_CONTROLS: usize = 300;
const MAX_DEPTH: usize = 8;
const MAX_VALUE_CHARS: usize = 2_000;

#[derive(Clone, Debug)]
struct PathSegment {
    sibling_index: usize,
    name: String,
    control_type: String,
    automation_id: String,
}

#[derive(Clone, Debug)]
struct Selector {
    hwnd: isize,
    process_id: u32,
    path: Vec<PathSegment>,
    name: String,
    control_type: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ControlInfo {
    pub(crate) id: usize,
    pub(crate) name: String,
    pub(crate) control_type: String,
    pub(crate) can_invoke: bool,
    pub(crate) can_set_value: bool,
    selector: Selector,
}

#[derive(Clone, Debug)]
pub(crate) struct ControlSnapshot {
    pub(crate) window_name: String,
    hwnd: isize,
    pub(crate) controls: Vec<ControlInfo>,
}

impl ControlSnapshot {
    /// Return a bounded, value-free description suitable for local review.
    pub(crate) fn summary(&self) -> String {
        let mut out = format!(
            "Foreground window: {} ({} named controls; IDs valid for this snapshot only)",
            clean(&self.window_name),
            self.controls.len()
        );
        for control in &self.controls {
            let _ = writeln!(
                out,
                "\n{}: {} [{}]{}{}",
                control.id,
                clean(&control.name),
                clean(&control.control_type),
                if control.can_invoke { " invoke" } else { "" },
                if control.can_set_value {
                    " set-value"
                } else {
                    ""
                },
            );
        }
        out
    }

    fn selector(&self, id: usize) -> Result<&Selector> {
        let control = self
            .controls
            .iter()
            .find(|control| control.id == id)
            .context("control ID is not in this UIA snapshot")?;
        ensure!(
            control.selector.hwnd == self.hwnd,
            "control snapshot window handle is inconsistent"
        );
        Ok(&control.selector)
    }
}

/// Enumerate named controls in the current foreground window. Values are never
/// read, and password-marked controls are omitted entirely.
pub(crate) fn enumerate_foreground() -> Result<ControlSnapshot> {
    let automation = UIAutomation::new().context("initialize Windows UI Automation")?;
    let hwnd = foreground_hwnd()?;
    let root = automation
        .element_from_handle(hwnd.into())
        .context("read current foreground window")?;
    let window_name = root.get_name().unwrap_or_default();
    let process_id = root
        .get_process_id()
        .context("read foreground process ID")?;
    let walker = automation
        .create_tree_walker()
        .context("create UIA tree walker")?;
    let mut controls = Vec::new();
    let mut path = Vec::new();
    visit_children(
        &walker,
        &root,
        hwnd,
        process_id,
        0,
        &mut path,
        &mut controls,
    );
    ensure!(
        foreground_hwnd()? == hwnd,
        "foreground window changed while controls were being read; retry"
    );
    Ok(ControlSnapshot {
        window_name,
        hwnd,
        controls,
    })
}

fn visit_children(
    walker: &uiautomation::UITreeWalker,
    parent: &UIElement,
    hwnd: isize,
    process_id: u32,
    depth: usize,
    path: &mut Vec<PathSegment>,
    controls: &mut Vec<ControlInfo>,
) {
    if depth >= MAX_DEPTH || controls.len() >= MAX_CONTROLS {
        return;
    }
    let Ok(mut child) = walker.get_first_child(parent) else {
        return;
    };
    let mut sibling_index = 0usize;
    loop {
        let name = child.get_name().unwrap_or_default().trim().to_owned();
        let control_type = child
            .get_control_type()
            .map(|value| format!("{value:?}"))
            .unwrap_or_else(|_| "Unknown".into());
        let automation_id = child.get_automation_id().unwrap_or_default();
        let segment = PathSegment {
            sibling_index,
            name: name.clone(),
            control_type: control_type.clone(),
            automation_id: automation_id.clone(),
        };
        path.push(segment);

        let is_password = child.is_password().unwrap_or(true);
        if !is_password && !name.is_empty() && controls.len() < MAX_CONTROLS {
            let can_invoke = child.get_pattern::<UIInvokePattern>().is_ok();
            let can_set_value = child.get_pattern::<UIValuePattern>().is_ok();
            let id = controls.len() + 1;
            controls.push(ControlInfo {
                id,
                name: name.clone(),
                control_type: control_type.clone(),
                can_invoke,
                can_set_value,
                selector: Selector {
                    hwnd,
                    process_id,
                    path: path.clone(),
                    name,
                    control_type,
                },
            });
        }

        visit_children(walker, &child, hwnd, process_id, depth + 1, path, controls);
        path.pop();
        if controls.len() >= MAX_CONTROLS {
            break;
        }
        match walker.get_next_sibling(&child) {
            Ok(next) => {
                child = next;
                sibling_index += 1;
            }
            Err(_) => break,
        }
    }
}

/// Invoke one control from a previously captured snapshot. Requires exact
/// local approval text and an unchanged foreground window.
pub(crate) fn invoke(snapshot: &ControlSnapshot, id: usize, approval: &str) -> Result<()> {
    require_apply(approval)?;
    let selector = snapshot.selector(id)?;
    ensure!(selector.name.len() <= 500, "control name is too long");
    let element = resolve(selector)?;
    let pattern = element
        .get_pattern::<UIInvokePattern>()
        .context("selected control no longer supports Invoke")?;
    ensure!(
        foreground_hwnd()? == selector.hwnd,
        "foreground window changed immediately before UIA Invoke"
    );
    pattern.invoke().context("invoke selected UIA control")
}

/// Set one control's ValuePattern value. Password controls are always rejected.
pub(crate) fn set_value(
    snapshot: &ControlSnapshot,
    id: usize,
    value: &str,
    approval: &str,
) -> Result<()> {
    require_apply(approval)?;
    ensure!(
        value.chars().count() <= MAX_VALUE_CHARS,
        "UIA value exceeds {MAX_VALUE_CHARS} characters"
    );
    let selector = snapshot.selector(id)?;
    ensure!(selector.name.len() <= 500, "control name is too long");
    let element = resolve(selector)?;
    ensure!(
        !element.is_password().unwrap_or(true),
        "refusing to set a password-marked control"
    );
    let pattern = element
        .get_pattern::<UIValuePattern>()
        .context("selected control no longer supports Value")?;
    ensure!(
        foreground_hwnd()? == selector.hwnd,
        "foreground window changed immediately before UIA Value"
    );
    pattern
        .set_value(value)
        .context("set selected UIA control value")?;

    // Re-resolve after the write so verification applies to the same control,
    // and never read a field that is now marked as a password control.
    let verified_element = resolve(selector)?;
    ensure!(
        !verified_element.is_password().unwrap_or(true),
        "refusing to read back a password-marked control"
    );
    let verified_pattern = verified_element
        .get_pattern::<UIValuePattern>()
        .context("selected UIA control no longer supports Value readback")?;
    let matches = verified_pattern
        .get_value()
        .context("read back selected UIA control for local verification")?
        == value;
    ensure!(
        matches,
        "UIA control did not retain the requested value after setting it"
    );
    Ok(())
}

fn require_apply(approval: &str) -> Result<()> {
    ensure!(
        approval == "APPLY",
        "UIA action requires typing APPLY locally"
    );
    Ok(())
}

fn resolve(selector: &Selector) -> Result<UIElement> {
    ensure!(
        foreground_hwnd()? == selector.hwnd,
        "foreground window changed since the UIA snapshot; take a new snapshot"
    );
    let automation = UIAutomation::new().context("initialize Windows UI Automation")?;
    let root = automation
        .element_from_handle(selector.hwnd.into())
        .context("reopen the snapshotted foreground window")?;
    ensure!(
        root.get_process_id().ok() == Some(selector.process_id),
        "the snapshotted window now belongs to a different process"
    );
    let walker = automation
        .create_tree_walker()
        .context("create UIA tree walker")?;
    let mut parent = root;
    let mut selected = None;
    for segment in &selector.path {
        let mut candidate = None;
        let mut matching_siblings = 0usize;
        let mut ordinal = 0usize;
        let Ok(mut child) = walker.get_first_child(&parent) else {
            bail!("UIA selector path no longer exists")
        };
        loop {
            let name = child.get_name().unwrap_or_default().trim().to_owned();
            let control_type = child
                .get_control_type()
                .map(|value| format!("{value:?}"))
                .unwrap_or_else(|_| "Unknown".into());
            let automation_id = child.get_automation_id().unwrap_or_default();
            if name == segment.name
                && control_type == segment.control_type
                && automation_id == segment.automation_id
            {
                matching_siblings += 1;
                if ordinal == segment.sibling_index {
                    candidate = Some(child.clone());
                }
            }
            ordinal += 1;
            match walker.get_next_sibling(&child) {
                Ok(next) => child = next,
                Err(_) => break,
            }
        }
        ensure!(
            matching_siblings == 1 && candidate.is_some(),
            "UIA selector segment is stale or ambiguous; take a new snapshot"
        );
        parent = candidate.expect("selector candidate was checked");
        selected = Some(parent.clone());
    }
    let element = selected.context("UIA selector has no target element")?;
    ensure!(
        element.get_name().unwrap_or_default().trim() == selector.name
            && element
                .get_control_type()
                .map(|value| format!("{value:?}"))
                .unwrap_or_else(|_| "Unknown".into())
                == selector.control_type,
        "UIA target changed since the snapshot"
    );
    ensure!(
        foreground_hwnd()? == selector.hwnd,
        "foreground window changed before UIA action"
    );
    Ok(element)
}

fn foreground_hwnd() -> Result<isize> {
    let hwnd = unsafe { GetForegroundWindow() };
    ensure!(!hwnd.0.is_null(), "there is no foreground window");
    Ok(hwnd.0 as isize)
}

fn clean(value: &str) -> String {
    value
        .chars()
        .take(500)
        .map(|ch| if ch.is_control() { '�' } else { ch })
        .collect()
}

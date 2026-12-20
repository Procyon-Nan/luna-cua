//! Only physical interaction kinds and positions reach the active guide step.
use lunacua_native::win::action;
use lunacua_native::win::overlay::protocol::{Mark, Shape};
use lunacua_native::win::registry::RecordedScreenshot;
use lunacua_native::{Error, Result};
use serde::Deserialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Condvar, Mutex,
};
use std::time::{Duration, Instant};

static GUIDE: AtomicBool = AtomicBool::new(false);
static STEP: Mutex<Option<Step>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();

pub fn active() -> bool {
    GUIDE.load(Ordering::Acquire)
}
pub fn set_active(active: bool) {
    GUIDE.store(active, Ordering::Release);
}

#[derive(Deserialize)]
pub struct Annotation {
    #[serde(flatten)]
    shape: Geometry,
    #[serde(default)]
    label: String,
    step: Option<u16>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Geometry {
    Rect { x: i32, y: i32, width: i32, height: i32 },
    Circle { x: i32, y: i32, radius: i32 },
    Arrow { from: Point, to: Point },
    Label { x: i32, y: i32 },
}

#[derive(Deserialize)]
struct Point {
    x: i32,
    y: i32,
}

impl Annotation {
    pub fn resolve(self, shot: &RecordedScreenshot) -> Result<Mark> {
        let point = |x, y| shot.screen_point(x, y);
        let (shape, start, end) = match self.shape {
            Geometry::Rect { x, y, width, height } if width > 0 && height > 0 => {
                (Shape::Rect, point(x, y)?, point(x.saturating_add(width - 1), y.saturating_add(height - 1))?)
            }
            Geometry::Circle { x, y, radius } if radius > 0 => {
                if radius as u32 > shot.width.max(shot.height) {
                    return Err(Error::InvalidParams { detail: "circle exceeds screenshot".into() });
                }
                let (cx, cy) = point(x, y)?;
                let r = (i64::from(radius) * i64::from(shot.source.width) / i64::from(shot.width)) as i32;
                (Shape::Circle, (cx - r, cy - r), (cx + r, cy + r))
            }
            Geometry::Arrow { from, to } => (Shape::Arrow, point(from.x, from.y)?, point(to.x, to.y)?),
            Geometry::Label { x, y } if !self.label.is_empty() => (Shape::Label, point(x, y)?, point(x, y)?),
            _ => {
                return Err(Error::InvalidParams {
                    detail: "expected positive annotation dimensions or a label".into(),
                })
            }
        };
        if self.label.chars().count() > 120 {
            return Err(Error::InvalidParams { detail: "annotation label exceeds 120 characters".into() });
        }
        let label = match self.step {
            Some(n) => format!("{n}  {}", self.label),
            None => self.label,
        };
        Ok(Mark { shape, start, end, label })
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WaitFor {
    Click,
    Scroll,
    Input,
    Drag,
    Confirm,
}

pub enum Feedback {
    Down(i32, i32),
    Up(i32, i32),
    Scroll,
    Key,
    Confirm,
}

struct Step {
    kind: WaitFor,
    target: Mark,
    down: Option<(i32, i32)>,
    idle_at: Option<Instant>,
    done: bool,
}

impl Step {
    fn hit(&self, x: i32, y: i32) -> bool {
        let Mark { shape, start: (x1, y1), end: (x2, y2), .. } = self.target;
        match shape {
            Shape::Rect => (x1..=x2).contains(&x) && (y1..=y2).contains(&y),
            Shape::Circle => {
                let dx = i64::from(x - (x1 + x2) / 2);
                let dy = i64::from(y - (y1 + y2) / 2);
                dx * dx + dy * dy <= i64::from((x2 - x1) / 2).pow(2)
            }
            Shape::Arrow | Shape::Label => {
                let (a, b) = if self.kind == WaitFor::Drag { (x1, y1) } else { (x2, y2) };
                x.abs_diff(a).max(y.abs_diff(b)) <= 16
            }
        }
    }

    fn record(&mut self, event: Feedback) {
        match (self.kind, event) {
            (WaitFor::Click | WaitFor::Drag, Feedback::Down(x, y)) => {
                self.down = self.hit(x, y).then_some((x, y));
            }
            (WaitFor::Click, Feedback::Up(x, y)) => self.done = self.down.take().is_some() && self.hit(x, y),
            (WaitFor::Drag, Feedback::Up(x, y)) => {
                self.done = self.down.take().is_some_and(|(a, b)| x.abs_diff(a).max(y.abs_diff(b)) >= 6);
            }
            (WaitFor::Scroll, Feedback::Scroll) | (WaitFor::Confirm, Feedback::Confirm) => self.done = true,
            (WaitFor::Input, Feedback::Key) => self.idle_at = Some(Instant::now() + Duration::from_millis(700)),
            _ => {}
        }
    }
}

/// Hook callbacks never perform OS work while holding this lock.
pub fn feedback(event: Feedback) -> bool {
    action::invalidate_observations();
    let mut slot = STEP.lock().unwrap();
    let Some(step) = slot.as_mut() else { return false };
    let consume = matches!(event, Feedback::Confirm) && step.kind == WaitFor::Confirm;
    if !step.done {
        step.record(event);
        CHANGED.notify_one();
    }
    consume
}

/// The stdin reader fences input first, then wakes a step even if the user is idle.
pub fn cancel_wait() {
    if STEP.lock().unwrap().take().is_some() {
        CHANGED.notify_one();
    }
}

pub fn wait(kind: WaitFor, target: Mark, timeout: Duration) -> Result<bool> {
    let deadline = Instant::now() + timeout;
    let mut slot = STEP.lock().unwrap();
    action::ensure_input_frame()?;
    *slot = Some(Step { kind, target, down: None, idle_at: None, done: false });
    let observed = loop {
        let Some(step) = slot.as_ref() else {
            return Err(Error::ObservationInvalidated { reason: "guide wait cancelled" });
        };
        let now = Instant::now();
        let wake = step.idle_at.map_or(deadline, |idle| idle.min(deadline));
        if step.done || now >= wake {
            break step.done || step.idle_at.is_some_and(|idle| idle <= deadline);
        }
        slot = CHANGED.wait_timeout(slot, wake - now).unwrap().0;
    };
    *slot = None;
    Ok(observed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lunacua_native::win::window::Rect;

    #[test]
    fn target_uses_scaled_pixels_and_requires_a_complete_gesture() {
        let shot = RecordedScreenshot {
            id: "screen".into(),
            width: 100,
            height: 50,
            source: Rect { x: -200, y: 40, width: 200, height: 100 },
        };
        let mark = Annotation {
            shape: Geometry::Rect { x: 10, y: 5, width: 20, height: 15 },
            label: String::new(),
            step: None,
        }
        .resolve(&shot)
        .unwrap();
        let mut step = Step { kind: WaitFor::Click, target: mark, down: None, idle_at: None, done: false };
        step.record(Feedback::Down(10, 5));
        step.record(Feedback::Up(-170, 60));
        assert!(!step.done);
        step.record(Feedback::Down(-170, 60));
        step.record(Feedback::Up(-170, 60));
        assert!(step.done);
        step.kind = WaitFor::Drag;
        step.done = false;
        step.record(Feedback::Down(-170, 60));
        step.record(Feedback::Up(-100, 80));
        assert!(step.done);
    }
}

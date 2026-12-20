#![cfg(windows)]

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

struct Helper {
    child: Child,
    frames: Receiver<Value>,
}

impl Helper {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lunacua-helper"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, frames) = channel();
        std::thread::spawn(move || {
            let mut len = [0; 4];
            while stdout.read_exact(&mut len).is_ok() {
                let mut body = vec![0; u32::from_le_bytes(len) as usize];
                stdout.read_exact(&mut body).unwrap();
                if tx.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    break;
                }
            }
        });
        Self { child, frames }
    }

    fn rpc(&mut self, method: &str) -> Value {
        self.request(method, json!({}))
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let body = serde_json::to_vec(&json!({
            "jsonrpc": "2.0", "id": 1, "method": method, "params": params
        }))
        .unwrap();
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(&(body.len() as u32).to_le_bytes()).unwrap();
        stdin.write_all(&body).unwrap();
        stdin.flush().unwrap();
        self.frames
            .recv_timeout(Duration::from_secs(5))
            .expect("helper did not respond")
    }

    fn ok(&mut self, method: &str) -> Value {
        let frame = self.rpc(method);
        frame
            .get("result")
            .unwrap_or_else(|| panic!("{method}: {frame}"))
            .clone()
    }

    fn busy(&mut self, method: &str) {
        let frame = self.rpc(method);
        assert_eq!(frame["error"]["code"], -32013, "{frame}");
        assert_eq!(frame["error"]["data"]["kind"], "desktop_busy", "{frame}");
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn ending_a_turn_invalidates_earlier_frames_but_allows_the_next_turn() {
    use lunacua_native::{win::action, Error};
    // An invalid HWND never accepts input. Distinguish a fenced frame from a fresh
    // frame that reached the ordinary foreground check, including a delayed old frame.
    let previous = action::stop_observed_input();
    action::begin_input_frame(previous);
    let next = std::thread::spawn(action::stop_observed_input).join().unwrap();
    assert!(matches!(action::ensure_foreground(Default::default()), Err(Error::ObservationInvalidated { .. })));
    action::begin_input_frame(next);
    assert!(matches!(action::ensure_foreground(Default::default()), Err(Error::ForegroundChanged)));
    action::begin_input_frame(previous);
    assert!(matches!(action::ensure_foreground(Default::default()), Err(Error::ObservationInvalidated { .. })));
}

#[test]
fn independent_helpers_transfer_desktop_ownership() {
    let mut a = Helper::spawn();
    let mut b = Helper::spawn();
    let caps = a.ok("capabilities");
    assert_eq!(caps["desktopLease"], true);
    assert_eq!(caps["isolatedTurns"], true);
    assert_eq!(caps["inputInterruption"], true);
    assert_eq!(caps["observedActions"], true);
    a.ok("session.start");
    b.busy("session.start");
    for method in ["view_type", "view_press", "view_scroll", "view_drag"] {
        for helper in [&mut a, &mut b] {
            let frame = helper.rpc(method);
            assert_eq!(frame["error"]["data"]["dispatched"], "not_sent", "{method}: {frame}");
        }
    }
    // All three methods need parameters even in an active turn: this test cannot send input.
    for method in ["launch_app", "desktop_press_key", "activate_window"] {
        let frame = b.rpc(method);
        assert_eq!(
            frame["error"]["message"],
            "invalid params: desktop control requires an active turn"
        );
    }
    let policy = a.ok("policy.get")["policy"].clone();
    let temporary = !policy["enabled"].as_bool().unwrap();
    let changed = a.request("policy.set", json!({"policy": {"enabled": temporary}}));
    assert_eq!(changed["result"]["policy"]["enabled"], temporary);
    a.ok("turn.end");
    b.ok("session.start");
    a.busy("turn.start");
    b.ok("desktop_cancel");
    assert_eq!(b.ok("guide_start")["mode"], "guide");
    for method in ["desktop_press_key", "desktop_paste", "click", "activate_window", "launch_app", "turn.start"] {
        let denied = b.rpc(method);
        assert_eq!(denied["error"]["data"]["kind"], "policy_denied", "{method}: {denied}");
    }
    a.busy("turn.start");
    assert_eq!(b.ok("turn.end")["wasActive"], true);
    let resumed = a.request("turn.start", json!({"turnId": "next", "reloadPolicy": true}));
    assert_eq!(resumed["result"]["epoch"], caps["epoch"]);
    assert_eq!(a.ok("policy.get")["policy"], policy);
    b.busy("turn.start");
    a.ok("session.end");
    b.ok("turn.start");
    // Abrupt owner death must release the OS lease even without another protocol message.
    b.child.kill().unwrap();
    b.child.wait().unwrap();
    a.ok("session.start");
    a.ok("shutdown");
    assert!(a.child.wait().unwrap().success());
    let mut c = Helper::spawn();
    c.ok("session.start");
    c.ok("desktop_close");
    assert_eq!(c.ok("turn.end")["wasActive"], true);
}

//! 端到端文本输入验证：走 action 层的 `type_text`（剪贴板路径），用
//! `TextPattern` 文档文本校验。覆盖 ASCII / CJK / emoji / 混合 / 长文本。
use std::time::Duration;
use lunacua_native::win::action::{self, NoopObserver, Target};
use lunacua_native::win::tree::Session as TreeSession;
use lunacua_native::win::uia::Uia;
use lunacua_native::win::window::{list_windows, resolve, WindowId};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_CONTROL, VK_DELETE};

const CASES: &[&str] = &[
    "hello world",
    "中文测试",
    "a😀b",
    "abc 中文 😀 end",
    "the quick brown fox jumps over the lazy dog 0123456789",
    "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.",
    "start 😀 middle 🎉 end 👍",
    "a,b.c;d:e/f?g!h-i_j+k=l",
];

fn main() {
    let _ = lunacua_native::win::dpi::init_dpi_awareness();
    let np = list_windows().unwrap_or_default().into_iter()
        .find(|w| w.process_name.eq_ignore_ascii_case("notepad.exe")).expect("notepad");
    let hwnd = HWND(np.id.hwnd as *mut _);
    let mut uia = Uia::new().expect("uia");
    let tree = TreeSession::new().expect("tree");
    let info = resolve(WindowId { hwnd: np.id.hwnd, pid: np.id.pid }).expect("resolve");
    let target = Target { window: info.id, hwnd, bounds: info.bounds, observation: lunacua_native::win::registry::ObservationId(0) };
    let mut obs = NoopObserver;

    let mut fail = 0;
    for text in CASES {
        clear(&tree, hwnd);
        let receipt = action::type_text(&target, text, &mut obs).expect("type_text");
        let got = wait(&tree, hwnd, text);
        let exact = got.as_deref() == Some(*text);
        if !exact { fail += 1 }
        println!("{:<10} len={:3} exact={exact:5} route={:?}\n           got={:?}", 
            if text.is_ascii() {"ascii"} else {"unicode"},
            text.encode_utf16().count(), receipt.route, got.as_deref().unwrap_or(""));
    }
    let _ = &mut uia;
    println!("\n{fail} of {} failed", CASES.len());
    if fail > 0 { std::process::exit(1) }
}
fn clear(t: &TreeSession, h: HWND) {
    use lunacua_native::win::input;
    input::activate(h).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    input::chord(&[VK_CONTROL], VK_A).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    input::press_vk(VK_DELETE).unwrap();
    let _ = wait(t, h, "");
    std::thread::sleep(Duration::from_millis(150));
}
fn wait(t: &TreeSession, h: HWND, expect: &str) -> Option<String> {
    let mut last=None; let mut stable: Option<(String,u32)>=None;
    for _ in 0..60 {
        if let Ok(s)=t.snapshot_with_text(h,8,64) {
            let s=s.document_text.unwrap_or_default();
            if s==expect { return Some(s) }
            match &mut stable {
                Some((p,c)) if *p==s => { *c+=1; if *c>=3 { return Some(s) } }
                slot => *slot=Some((s.clone(),1)),
            }
            last=Some(s);
        }
        std::thread::sleep(Duration::from_millis(101));
    }
    last
}

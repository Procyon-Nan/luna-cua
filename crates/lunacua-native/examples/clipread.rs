//! 读当前剪贴板文本并打印码位。用于独立验证输入是否真的落到了目标控件。

fn main() {
    match lunacua_native::win::input::read_clipboard_text() {
        Ok(text) => {
            println!("len = {}", text.chars().count());
            println!("text = {text:?}");
            println!(
                "codepoints = {:04x?}",
                text.chars().map(|c| c as u32).collect::<Vec<_>>()
            );
        }
        Err(e) => println!("error: {e}"),
    }
}
//! 覆盖层：透明 DirectComposition 窗口，自绘代理光标与状态条。
//!
//! 与 Sky 一样，覆盖层是**独立进程**（[sky-overlay](../../../doc/01-reference/sky-overlay.md)
//! 说明 Sky 的覆盖层是单独的 Swift 二进制）。理由：
//!
//! - D3D/D2D/DComp 都需要一个常驻消息循环；塞进 helper 会阻塞请求处理。
//! - 覆盖层崩溃不应该影响输入能力。
//!
//! `client` 是 helper 侧的控制端；`renderer` / `protocol` 被覆盖层进程自己使用。

pub mod client;
pub mod protocol;
pub mod renderer;
//! 覆盖层：透明 DirectComposition 窗口，自绘代理光标与状态条。
//!
//! 独立的覆盖层进程持有消息循环与渲染资源；helper 只负责发送状态更新。
//!
//! `client` 是 helper 侧的控制端；`renderer` / `protocol` 被覆盖层进程自己使用。

pub mod client;
pub mod protocol;
pub mod renderer;
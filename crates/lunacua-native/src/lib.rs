//! Windows 原生能力层。
//!
//! 设计约束：
//!
//! - 所有 COM 生命周期集中在本 crate 内，上层看到的是普通 Rust 结构体
//! - 坐标一律物理像素；换算在 `dpi` 里完成一次
//! - 拒绝路径与成功路径同等重要：无法确认状态时返回错误，不返回猜测值

#![cfg(windows)]

pub mod error;
pub mod win;

pub use error::{Error, Result};
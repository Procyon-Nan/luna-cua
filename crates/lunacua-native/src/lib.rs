//! Windows 原生能力层。
//!
//! 设计约束：
//!
//! - 所有 COM 生命周期集中在本 crate 内，上层看到的是普通 Rust 结构体
//! - 坐标一律物理像素；换算在 `dpi` 里完成一次
//! - 查询和输入失败时返回带操作上下文的错误

#![cfg(windows)]

pub mod error;
pub mod win;

pub use error::{Error, Result};
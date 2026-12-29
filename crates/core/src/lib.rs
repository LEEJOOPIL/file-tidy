//! 화면이 없는 핵심 로직.
//!
//! 사용자 파일은 암호화되어 있으므로 내용을 읽거나 고치거나 옮기거나 지우지 않는다.
//! 이 규칙은 저장소 루트의 `clippy.toml`이 강제한다.

#![deny(unsafe_code)]

pub mod annotate;
pub mod backup;
pub mod browse;
pub mod db;
mod error;
pub mod organize;
pub mod platform;
pub mod reconnect;
pub mod roots;
pub mod scan;
pub mod search;
pub mod text;
pub mod walk;

pub use error::{Error, Result};
/// `db::open`이 돌려주는 연결. 화면이 rusqlite에 직접 의존하지 않게 내보낸다.
pub use rusqlite::Connection;

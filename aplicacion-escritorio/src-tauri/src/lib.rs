mod adguard;
pub mod aria;
mod browser;
pub mod cache;
mod commands;
pub mod config;
pub mod engine;
pub mod http;
pub mod logs;
pub mod media;
mod native;
mod webview_stream;

pub fn run() {
    commands::run();
}

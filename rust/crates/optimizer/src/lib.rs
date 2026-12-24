//! Optimizer and ultra low latency.
pub mod apps;
pub mod catalog;
pub mod defender;
pub mod dns;
pub mod engine;
pub mod import;
pub mod latency;
mod latency_page;
pub mod maint;
pub mod oldtcp;
mod optimizer_page;
pub mod search;
#[cfg(test)]
mod vm;
mod widget;
pub mod win;
pub mod wintools;
mod work;

use dh_core::Page;

pub fn pages() -> Vec<(&'static str, Box<dyn Page>)> {
    vec![("optimizer", Box::<optimizer_page::OptimizerPage>::default()), ("ultra-latency", Box::<latency_page::LatencyPage>::default())]
}

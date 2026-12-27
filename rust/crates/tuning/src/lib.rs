//! Fine tuning: cores per game, interrupts, a power plan of its own and the profiles of the NVIDIA driver. For who wants
//! the last bit; nothing here changes before a clear yes, and everything goes back. See rust/PORTING.md.
mod cores;
mod cores_view;
mod cpu;
mod games;
mod irq;
mod irq_view;
mod nvidia;
mod nvidia_view;
mod page;
mod power;
mod power_view;
mod priority;
mod reg;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod vm;

/// Menu id and page. Ids come from `dh_core::nav`.
pub fn pages() -> Vec<(&'static str, Box<dyn dh_core::Page>)> {
    vec![("tuning", Box::<page::Page>::default())]
}

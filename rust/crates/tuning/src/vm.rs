//! Real round trips on the whole machine, only in the test VM. `DH_STEP=stay` leaves the interrupts changed, for a restart in
//! between; `DH_STEP=back` takes them out.
use crate::power::{self, Plans};
use crate::{cpu, irq, priority, reg::Root};
use dh_core::proc;
use std::time::Duration;

fn ps(s: &str) -> String {
    proc::ps(s, Duration::from_secs(60)).unwrap().trim().into()
}

#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_priority_there_and_back() {
    dh_core::sys::only_in_vm();
    let _one = crate::testkit::alone();
    let (root, game) = (Root::machine(), r"C:\dh\testgame.exe");
    let class = || {
        let mut c = proc::hidden(game).spawn().unwrap();
        std::thread::sleep(Duration::from_secs(1));
        let s = ps(&format!("(Get-Process -Id {}).PriorityClass", c.id()));
        c.kill().unwrap();
        c.wait().unwrap();
        s
    };
    let was = class();
    priority::set(&root, game, true).unwrap();
    let on = class();
    priority::set(&root, game, false).unwrap();
    println!("{was} -> {on} -> {}", class());
    assert_eq!((on.as_str(), class()), ("High", was));
    assert_eq!(priority::read(&root, game).unwrap(), priority::Now::Off);
}

#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_plan_there_and_back() {
    dh_core::sys::only_in_vm();
    let _one = crate::testkit::alone();
    let (p, cpu) = (power::Windows, cpu::read().unwrap());
    let was = p.active().unwrap();
    power::make(&p, &cpu).unwrap();
    let said = ps("powercfg /getactivescheme");
    let s = power::read(&p, &cpu).unwrap();
    println!("{said}\n{s:?}");
    assert!(said.contains("DarkHub") && s.used && s.made && !s.rows.is_empty());
    power::make(&p, &cpu).unwrap(); // again, over itself
    power::back(&p).unwrap();
    let list = ps("powercfg /list");
    println!("{list}");
    assert!(p.active().unwrap() == was && !list.contains("DarkHub"));
}

#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_interrupts_there_and_back() {
    dh_core::sys::only_in_vm();
    let _one = crate::testkit::alone();
    let (root, cpu, step) = (Root::machine(), cpu::read().unwrap(), std::env::var("DH_STEP").unwrap_or_default());
    let l = irq::read(&root).unwrap();
    if step != "back" {
        let todo = irq::advice(&l, &cpu, true);
        println!("{todo:#?}");
        irq::apply(&root, &todo).unwrap();
        let now = irq::read(&root).unwrap();
        assert!(irq::advice(&now, &cpu, true).is_empty() && irq::mine().any != todo.is_empty());
        if step == "stay" {
            return dh_core::settings::flush();
        }
    }
    irq::back(&root).unwrap();
    let now = irq::read(&root).unwrap();
    println!("{now:#?}");
    assert!(!irq::mine().any);
    if step != "back" {
        assert_eq!(now.iter().map(|d| &d.set).collect::<Vec<_>>(), l.iter().map(|d| &d.set).collect::<Vec<_>>());
    }
}

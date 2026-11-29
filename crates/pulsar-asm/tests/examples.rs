//! Assembles every program in `examples/` and checks what it prints.

use pulsar_core::{CoreState, Machine, RunOutcome};

fn run_example(name: &str) -> (String, Machine) {
    let path = format!("{}/../../examples/{name}", env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(&path).unwrap();
    let image = pulsar_asm::assemble(&source).unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut m = Machine::with_ram(16 * 1024 * 1024);
    m.load(image.base, &image.bytes).unwrap();
    assert_eq!(
        m.run(10_000_000),
        RunOutcome::Stopped,
        "{name} didn't finish"
    );
    for core in &m.cores {
        assert!(
            !matches!(core.state, CoreState::Faulted(_)),
            "{name}: core {} {}",
            core.id,
            core.state
        );
    }
    let out = String::from_utf8(m.bus.take_console()).unwrap();
    (out, m)
}

#[test]
fn hello() {
    let (out, _) = run_example("hello.s");
    assert_eq!(out, "Hello from the Pulsar D!\n");
}

#[test]
fn fibonacci() {
    let (out, _) = run_example("fibonacci.s");
    let nums: Vec<u64> = out.lines().map(|l| l.parse().unwrap()).collect();
    assert_eq!(nums.len(), 20);
    assert_eq!(&nums[..8], &[0, 1, 1, 2, 3, 5, 8, 13]);
    assert_eq!(nums[19], 4181);
}

#[test]
fn cpuid() {
    let (out, _) = run_example("cpuid.s");
    assert_eq!(out, "Vendor: PULSAR D\nModel:  0x0505\nCores:  2\n");
}

#[test]
fn dual_core() {
    let (out, m) = run_example("dual_core.s");
    assert_eq!(out, "Both cores together: 1 + 2 + ... + 1000 = 500500\n");
    assert_eq!(
        m.cores[1].state,
        CoreState::Halted,
        "core 1 should have run and halted"
    );
    assert!(
        m.cores[1].retired > 1000,
        "core 1 should have done real work"
    );
}

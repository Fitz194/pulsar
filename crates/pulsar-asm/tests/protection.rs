//! User mode, memory protection and traps: small kernels in assembly that
//! run a program in user mode and catch what it does wrong.

use pulsar_asm::assemble;
use pulsar_core::isa::cause;
use pulsar_core::{CoreState, Machine, RunOutcome};

/// A kernel that sets up `tvec` and one protection region (0x2000-0x3000,
/// read/write/execute), then runs `user` (at 0x2000) in user mode. The
/// handler records cause, tval and epc in r10-r12 and halts, unless the
/// handler code is replaced.
fn kernel(user: &str, handler: &str) -> String {
    format!(
        r#"
start:
    la   r1, handler
    csrw tvec, r1
    li   r1, 0x2000
    csrw mpu0_base, r1
    li   r1, 0x3000
    csrw mpu0_limit, r1
    li   r1, 7
    csrw mpu0_perm, r1
    la   r1, user
    csrw epc, r1
    li   r1, 8                 ; PU: return to user mode
    csrw status, r1
    li   sp, 0x3000
    iret
handler:
{handler}
.org 0x2000
user:
{user}
"#
    )
}

const RECORD: &str = "
    csrr r10, cause
    csrr r11, tval
    csrr r12, epc
    halt";

fn run(src: &str, ticks: u64) -> Machine {
    let image = assemble(src).unwrap_or_else(|e| panic!("{e}"));
    let mut m = Machine::with_ram(1 << 20);
    m.load(image.base, &image.bytes).unwrap();
    m.run(ticks);
    m
}

fn trapped(user: &str) -> (u64, u64, u64, Machine) {
    let m = run(&kernel(user, RECORD), 100_000);
    let c = &m.cores[0];
    assert_eq!(c.state, CoreState::Halted, "{}", c.state);
    (c.reg(10), c.reg(11), c.reg(12), m)
}

#[test]
fn user_code_runs_inside_its_region() {
    // A loop in user mode that stores inside its region, then traps with sys.
    let (cause, _, epc, m) = trapped(
        "
    li   r2, 0x2800
    li   r3, 41
    addi r3, r3, 1
    sd   r3, [r2]
    sys",
    );
    assert_eq!(cause, cause::SYSCALL);
    assert_eq!(epc, 0x2000 + 5 * 4, "epc is the instruction after sys");
    assert_eq!(m.bus.ram()[0x2800], 42);
    let c = &m.cores[0];
    assert!(!c.user_mode(), "the handler runs in kernel mode");
    assert_eq!(c.status & 8, 8, "PU says it came from user mode");
}

#[test]
fn stores_outside_the_region_are_caught() {
    let (cause, tval, epc, m) = trapped(
        "
    li   r2, 0x1000            ; the kernel's own code
    sd   r0, [r2]",
    );
    assert_eq!(cause, cause::PROTECTION);
    assert_eq!(tval, 0x1000);
    assert_eq!(epc, 0x2004);
    // The kernel's first instruction is untouched.
    assert_ne!(&m.bus.ram()[0x1000..0x1004], &[0, 0, 0, 0]);
}

#[test]
fn loads_devices_and_jumps_outside_are_caught() {
    let (cause, tval, _, _) = trapped("    li r2, 0x100\n    ld r3, [r2]");
    assert_eq!((cause, tval), (cause::PROTECTION, 0x100));
    // The disk is a device user code wasn't given.
    let (cause, tval, _, _) = trapped("    li r2, 0xF0005018\n    li r3, 2\n    sd r3, [r2]");
    assert_eq!((cause, tval), (cause::PROTECTION, 0xF000_5018));
    // Jumping into the kernel faults on the fetch.
    let (cause, tval, epc, _) = trapped("    li r2, 0x1000\n    jr r2");
    assert_eq!((cause, tval, epc), (cause::PROTECTION, 0x1000, 0x1000));
}

#[test]
fn kernel_instructions_are_privileged() {
    let (cause, tval, _, _) = trapped("    halt");
    assert_eq!((cause, tval), (cause::PRIVILEGED, 0), "halt's word is 0");
    let (cause, _, _, _) = trapped("    csrw tvec, r0");
    assert_eq!(cause, cause::PRIVILEGED);
    let (cause, _, _, _) = trapped("    csrr r1, status");
    assert_eq!(cause, cause::PRIVILEGED);
    // imask and ipend are the program's own business.
    let (cause, _, _, _) = trapped("    li r1, 1\n    csrw imask, r1\n    csrr r2, ipend\n    sys");
    assert_eq!(cause, cause::SYSCALL);
}

#[test]
fn sys_returns_to_the_program() {
    // The handler counts calls in r9 and returns, until the second one.
    let handler = "
    csrr r10, cause
    addi r9, r9, 1
    li   r8, 2
    beq  r9, r8, done
    iret
done:
    halt";
    let m = run(&kernel("    sys\n    li r4, 7\n    sys", handler), 100_000);
    let c = &m.cores[0];
    assert_eq!(c.state, CoreState::Halted);
    assert_eq!((c.reg(4), c.reg(9), c.reg(10)), (7, 2, cause::SYSCALL));
    assert_eq!(c.traps, 2);
}

#[test]
fn a_fault_in_the_handler_stops_the_core() {
    let m = run(&kernel("    sys", "    li r1, 3\n    ld r2, [r1]"), 100_000);
    assert!(
        matches!(m.cores[0].state, CoreState::Faulted(_)),
        "{}",
        m.cores[0].state
    );
}

#[test]
fn without_a_handler_faults_stop_the_core_as_before() {
    let m = run("    li r1, 3\n    ld r2, [r1]", 1000);
    assert!(matches!(m.cores[0].state, CoreState::Faulted(_)));
}

#[test]
fn kernel_timer_interrupts_user_code_without_it_noticing() {
    // The program counts frames with wfi. The kernel's timer fires ~10 times
    // a frame and traps to the handler, which counts and returns. The program
    // must still count exactly one per frame.
    let user = "
    li   r1, 1                 ; VBLANK
    csrw imask, r1
loop:
    wfi
    csrw ipend, r1
    addi r5, r5, 1
    j    loop";
    let handler = "
    addi r9, r9, 1
    li   r8, 2                 ; acknowledge the timer
    csrw ipend, r8
    iret";
    let src = kernel(user, handler).replace(
        "    iret\nhandler:",
        "    li   r2, 2\n    csrw kimask, r2\n    li   r2, 0xF0000010\n    li   r3, 166666\n    sd   r3, [r2]\n    iret\nhandler:",
    );
    let image = assemble(&src).unwrap();
    let mut m = Machine::with_ram(1 << 20);
    m.load(image.base, &image.bytes).unwrap();
    for _ in 0..10 {
        m.run_frame();
    }
    let c = &m.cores[0];
    assert!(c.user_mode());
    assert!((9..=10).contains(&c.reg(5)), "frames counted: {}", c.reg(5));
    assert!(c.reg(9) > 80, "timer traps: {}", c.reg(9));
}

#[test]
fn core1_start_restarts_a_running_core() {
    let src = "
.equ CORE1_START, 0xF0000008
start:
    li   r1, CORE1_START
    la   r2, spin
    sd   r2, [r1]              ; core 1 spins forever...
    li   r3, 1000
wait:
    addi r3, r3, -1
    bnez r3, wait
    la   r2, other
    sd   r2, [r1]              ; ...until it's restarted somewhere else
    halt
spin:
    addi r5, r5, 1
    j    spin
other:
    li   r6, 1
    halt";
    let image = assemble(src).unwrap();
    let mut m = Machine::with_ram(1 << 20);
    m.load(image.base, &image.bytes).unwrap();
    assert_eq!(m.run(1_000_000), RunOutcome::Stopped);
    let c1 = &m.cores[1];
    assert_eq!(c1.state, CoreState::Halted);
    assert!(c1.reg(5) > 100);
    assert_eq!(c1.reg(6), 1);
}

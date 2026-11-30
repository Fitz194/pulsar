//! pulsar-debugger: run, inspect and single-step Pulsar D programs.
//!
//! ```text
//! pulsar-debugger run   program.s     assemble and run to completion
//! pulsar-debugger debug program.s     interactive step-through debugger
//! pulsar-debugger dis   program.s     show the assembled machine code
//! ```

use std::collections::BTreeSet;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::time::Instant;

use pulsar_asm::{assemble, Image};
use pulsar_core::disasm::{disassemble, reg_name};
use pulsar_core::{CoreState, Machine};

const USAGE: &str = "\
Pulsar D debugger

usage:
  pulsar-debugger run   <program.s | program.ple | dir> [--max-ticks N]
  pulsar-debugger debug <program.s | program.ple | dir>
  pulsar-debugger dis   <program.s | program.ple | dir>
";

const HELP: &str = "\
commands:
  s [n]            step n ticks (default 1); each tick runs one instruction per core
  c                continue until the chip stops or hits a breakpoint
  b <label|addr>   toggle a breakpoint
  r                show both cores' registers
  d [where] [n]    disassemble n instructions (default: 8 from core 0's pc)
  m <where> [n]    hex dump n bytes of memory (default 64)
  i                statistics
  h                this help
  q                quit
  (press enter to repeat the last command)
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(cmd), Some(path)) = (args.first(), args.get(1)) else {
        eprint!("{USAGE}");
        return ExitCode::FAILURE;
    };
    // Pleione programs are compiled first; the debugger then shows the
    // generated assembly as the "source".
    let source = if path.ends_with(".ple") || std::path::Path::new(path).is_dir() {
        match pleione::compile_path(std::path::Path::new(path)) {
            Ok(asm) => asm,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("can't read {path}: {e}");
                return ExitCode::FAILURE;
            }
        }
    };
    let image = match assemble(&source) {
        Ok(img) => img,
        Err(e) => {
            eprintln!("{path}:{}: error: {}", e.line, e.message);
            if let Some(text) = source.lines().nth(e.line.saturating_sub(1)) {
                eprintln!("    {}", text.trim());
            }
            return ExitCode::FAILURE;
        }
    };

    match cmd.as_str() {
        "run" => {
            let max_ticks = args
                .iter()
                .position(|a| a == "--max-ticks")
                .and_then(|i| args.get(i + 1))
                .and_then(|n| n.parse().ok())
                .unwrap_or(u64::MAX);
            run(&image, max_ticks)
        }
        "debug" => debug(&image, &source),
        "dis" => {
            listing(&image, &source);
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn new_machine(image: &Image) -> Machine {
    let mut m = Machine::pulsar_d();
    m.load(image.base, &image.bytes)
        .expect("program doesn't fit in RAM");
    m
}

fn flush_console(m: &mut Machine) {
    let out = m.bus.take_console();
    if !out.is_empty() {
        let mut stdout = io::stdout().lock();
        let _ = stdout.write_all(&out);
        let _ = stdout.flush();
    }
}

fn run(image: &Image, max_ticks: u64) -> ExitCode {
    let mut m = new_machine(image);
    let start = Instant::now();
    let mut remaining = max_ticks;
    while m.is_running() && remaining > 0 {
        let chunk = remaining.min(100_000);
        m.run(chunk);
        remaining -= chunk;
        flush_console(&mut m);
    }
    let elapsed = start.elapsed().as_secs_f64();
    summary(&m, elapsed);
    let faulted = m
        .cores
        .iter()
        .any(|c| matches!(c.state, CoreState::Faulted(_)));
    if faulted {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn summary(m: &Machine, elapsed: f64) {
    let chip_time = m.seconds();
    let mhz = m.ticks as f64 / elapsed.max(1e-9) / 1e6;
    let real_time = mhz * 1e6 / m.clock_hz as f64 * 100.0;
    eprintln!();
    eprintln!("── Pulsar D stopped after {} ticks ──", m.ticks);
    for c in &m.cores {
        eprintln!(
            "   core {}: {:<10} {:>12} instructions",
            c.id,
            c.state.to_string(),
            c.retired
        );
    }
    eprintln!(
        "   {:.3} ms of chip time; emulated at {:.0} MHz ({:.0}% of real time); {:.1} °C",
        chip_time * 1e3,
        mhz,
        real_time,
        m.thermal.temp_c
    );
    if m.thermal.throttle_events > 0 {
        let n = m.thermal.throttle_events;
        eprintln!(
            "   the chip overheated and throttled {n} time{}",
            if n == 1 { "" } else { "s" }
        );
    }
}

/// Source text for a line, without its comment.
fn source_text(source: &str, line: usize) -> &str {
    let text = source.lines().nth(line.saturating_sub(1)).unwrap_or("");
    let text = text.split(';').next().unwrap_or("").trim();
    // Drop a leading label so only the instruction remains.
    match text.find(':') {
        Some(i) if !text[..i].contains(char::is_whitespace) && !text.contains('"') => {
            text[i + 1..].trim()
        }
        _ => text,
    }
}

fn instr_line(m: &Machine, image: &Image, source: &str, addr: u64) -> String {
    let word = m
        .bus
        .ram()
        .get(addr as usize..addr as usize + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let Some(word) = word else {
        return format!("{addr:#010x}  <outside RAM>");
    };
    let mut s = format!("{addr:#010x}  {:<28}", disassemble(word, addr));
    if let Some(&line) = image.source_lines.get(&addr) {
        s.push_str(&format!("; {:>3}: {}", line, source_text(source, line)));
    }
    s
}

fn listing(image: &Image, source: &str) {
    let m = new_machine(image);
    for &addr in image.source_lines.keys() {
        if let Some(label) = image.label_at(addr) {
            println!("{label}:");
        }
        println!("  {}", instr_line(&m, image, source, addr));
    }
    println!("\n{} bytes at {:#x}", image.bytes.len(), image.base);
}

fn show_cores(m: &Machine, image: &Image, source: &str) {
    for c in &m.cores {
        match c.state {
            CoreState::Running => {
                let label = image
                    .label_at(c.pc)
                    .map(|l| format!(" <{l}>"))
                    .unwrap_or_default();
                println!(
                    "core {} running{label}\n   {}",
                    c.id,
                    instr_line(m, image, source, c.pc)
                );
            }
            state => println!("core {} {state}", c.id),
        }
    }
}

fn show_regs(m: &Machine) {
    println!("      {:<22}core 1", "core 0");
    let (a, b) = (m.cores[0].regs(), m.cores[1].regs());
    for r in 0..16u8 {
        println!(
            "{:>4}  {:#018x}    {:#018x}",
            reg_name(r),
            a[r as usize],
            b[r as usize]
        );
    }
    println!("  pc  {:#018x}    {:#018x}", m.cores[0].pc, m.cores[1].pc);
    let (c0, c1) = (&m.cores[0], &m.cores[1]);
    for (name, a, b) in [
        ("status", c0.status, c1.status),
        ("imask", c0.imask, c1.imask),
        ("ipend", m.bus.pending[0], m.bus.pending[1]),
        ("epc", c0.epc, c1.epc),
        ("ivec", c0.ivec, c1.ivec),
        ("tvec", c0.tvec, c1.tvec),
        ("cause", c0.cause, c1.cause),
        ("tval", c0.tval, c1.tval),
        ("kimask", c0.kimask, c1.kimask),
    ] {
        println!("{name:>6}  {a:#018x}    {b:#018x}");
    }
    let mode = |c: &pulsar_core::Cpu| if c.user_mode() { "user" } else { "kernel" };
    println!("{:>6}  {:<22}{}", "mode", mode(c0), mode(c1));
}

fn parse_addr(image: &Image, s: &str) -> Option<u64> {
    if let Some(&a) = image.symbols.get(s) {
        return Some(a);
    }
    let s = s.to_ascii_lowercase();
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

fn hexdump(m: &Machine, addr: u64, len: usize) {
    let ram = m.bus.ram();
    for row in (0..len).step_by(16) {
        let at = addr as usize + row;
        if at >= ram.len() {
            println!("{at:#010x}  <outside RAM>");
            break;
        }
        let bytes = &ram[at..(at + 16).min(ram.len()).min(addr as usize + len)];
        let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let text: String = bytes
            .iter()
            .map(|&b| {
                if b.is_ascii_graphic() || b == b' ' {
                    b as char
                } else {
                    '.'
                }
            })
            .collect();
        println!("{at:#010x}  {:<48} {text}", hex.join(" "));
    }
}

fn at_breakpoint(m: &Machine, breaks: &BTreeSet<u64>) -> bool {
    m.cores
        .iter()
        .any(|c| c.state == CoreState::Running && breaks.contains(&c.pc))
}

fn debug(image: &Image, source: &str) -> ExitCode {
    let mut m = new_machine(image);
    let mut breaks: BTreeSet<u64> = BTreeSet::new();
    let mut last = String::from("s");

    println!("Pulsar D debugger. Type h for help.");
    show_cores(&m, image, source);

    let stdin = io::stdin();
    loop {
        print!("(pulsar) ");
        let _ = io::stdout().flush();
        let mut input = String::new();
        if stdin.lock().read_line(&mut input).unwrap_or(0) == 0 {
            println!();
            break;
        }
        let input = match input.trim() {
            "" => last.clone(),
            s => s.to_string(),
        };
        last = input.clone();
        let words: Vec<&str> = input.split_whitespace().collect();

        match words[0] {
            "s" | "step" => {
                let n: u64 = words.get(1).and_then(|n| n.parse().ok()).unwrap_or(1);
                for _ in 0..n {
                    if !m.is_running() {
                        break;
                    }
                    m.step();
                }
                flush_console(&mut m);
                show_cores(&m, image, source);
            }
            "c" | "continue" => {
                let start = Instant::now();
                // Always make progress, even if we're sitting on a breakpoint.
                if m.is_running() {
                    m.step();
                }
                let mut n = 0u64;
                while m.is_running() && !at_breakpoint(&m, &breaks) {
                    m.step();
                    n += 1;
                    if n.is_multiple_of(100_000) {
                        flush_console(&mut m);
                    }
                }
                flush_console(&mut m);
                if m.is_running() {
                    println!("breakpoint");
                } else {
                    summary(&m, start.elapsed().as_secs_f64());
                }
                show_cores(&m, image, source);
            }
            "b" | "break" => match words.get(1).and_then(|w| parse_addr(image, w)) {
                Some(a) if breaks.remove(&a) => println!("breakpoint removed at {a:#x}"),
                Some(a) => {
                    breaks.insert(a);
                    println!("breakpoint set at {a:#x}");
                }
                None => println!("usage: b <label|address>"),
            },
            "r" | "regs" => show_regs(&m),
            "d" | "dis" => {
                let from = words
                    .get(1)
                    .and_then(|w| parse_addr(image, w))
                    .unwrap_or(m.cores[0].pc);
                let n: u64 = words.get(2).and_then(|n| n.parse().ok()).unwrap_or(8);
                for k in 0..n {
                    let addr = from + 4 * k;
                    if let Some(label) = image.label_at(addr) {
                        println!("{label}:");
                    }
                    let mark = if breaks.contains(&addr) { "*" } else { " " };
                    println!("{mark} {}", instr_line(&m, image, source, addr));
                }
            }
            "m" | "mem" => match words.get(1).and_then(|w| parse_addr(image, w)) {
                Some(a) => {
                    let n = words.get(2).and_then(|n| n.parse().ok()).unwrap_or(64);
                    hexdump(&m, a, n);
                }
                None => println!("usage: m <label|address> [bytes]"),
            },
            "i" | "info" => {
                println!("ticks:            {}", m.ticks);
                println!(
                    "chip time:        {:.6} s at {} MHz",
                    m.seconds(),
                    m.clock_hz / 1_000_000
                );
                println!(
                    "temperature:      {:.1} °C, {:.0} W{}; throttled {} times ({} ticks lost)",
                    m.thermal.temp_c,
                    m.thermal.power_w,
                    if m.thermal.throttling {
                        ", THROTTLING NOW"
                    } else {
                        ""
                    },
                    m.thermal.throttle_events,
                    m.throttled_ticks
                );
                println!(
                    "bus:              {} transactions, {} waited for the other core or blitter",
                    m.bus.transactions, m.bus.contended
                );
                println!(
                    "video:            frame {}, {} blits",
                    m.bus.video.frame, m.bus.video.blits
                );
                for c in &m.cores {
                    let k = &c.caches;
                    println!(
                        "core {}: {}, {} instructions, {} busy ticks ({} stalled), {} interrupts",
                        c.id, c.state, c.retired, c.cycles, c.stall_cycles, c.interrupts
                    );
                    println!(
                        "        cache hit rates: L1I {:.1}%  L1D {:.1}%  L2 {:.1}%",
                        k.l1i.stats.hit_rate() * 100.0,
                        k.l1d.stats.hit_rate() * 100.0,
                        k.l2.stats.hit_rate() * 100.0
                    );
                }
            }
            "h" | "help" | "?" => print!("{HELP}"),
            "q" | "quit" => break,
            other => println!("unknown command `{other}` (h for help)"),
        }
    }
    ExitCode::SUCCESS
}

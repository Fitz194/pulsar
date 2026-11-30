//! Compiles Pleione programs and runs them on a Pulsar D, checking what they print.

use pulsar_core::{CoreState, Machine, RunOutcome};

/// A small runtime the test programs share.
const PRELUDE: &str = r#"
const CONSOLE = 0xF0000000;
fn putc(c: int) { var out: *byte = CONSOLE as *byte; *out = c as byte; }
fn print(s: *byte) { while (*s != 0) { putc(*s); s = s + 1; } }
fn print_int(n: int) {
    if (n < 0) { putc('-'); n = -n; }
    var buf: [24]byte;
    var i: int = 0;
    if (n == 0) { putc('0'); return; }
    while (n > 0) { buf[i] = (n % 10 + '0') as byte; n = n / 10; i += 1; }
    while (i > 0) { i -= 1; putc(buf[i]); }
}
"#;

fn run(src: &str) -> String {
    let sources = vec![
        ("prelude.ple".to_string(), PRELUDE.to_string()),
        ("test.ple".to_string(), src.to_string()),
    ];
    let asm = pleione::compile(&sources).unwrap_or_else(|e| panic!("{e}"));
    let image = pulsar_asm::assemble(&asm).unwrap_or_else(|e| {
        let line = asm.lines().nth(e.line - 1).unwrap_or("");
        panic!("{e}\n{line}\n\n{asm}")
    });
    let mut m = Machine::with_ram(32 * 1024 * 1024);
    m.load(image.base, &image.bytes).unwrap();
    assert_eq!(m.run(500_000_000), RunOutcome::Stopped, "didn't finish");
    for c in &m.cores {
        assert!(
            !matches!(c.state, CoreState::Faulted(_)),
            "core {}: {}",
            c.id,
            c.state
        );
    }
    String::from_utf8(m.bus.take_console()).unwrap()
}

fn compile_error(src: &str) -> String {
    pleione::compile(&[("t.ple".into(), src.into())])
        .unwrap_err()
        .to_string()
}

#[test]
fn hello() {
    assert_eq!(
        run(r#"fn main() { print("Hello from Pleione!\n"); }"#),
        "Hello from Pleione!\n"
    );
}

#[test]
fn arithmetic_and_precedence() {
    let out = run(r#"
        const K = 3 * (4 + 1);
        fn main() {
            print_int(1 + 2 * 3); putc(' ');
            print_int((1 + 2) * 3); putc(' ');
            print_int(K - 20); putc(' ');
            print_int(17 % 5 + 100 / 7); putc(' ');
            print_int(1 << 10 | 3); putc(' ');
            print_int(-7 >> 1); putc(' ');
            print_int(~0); putc(' ');
            print_int(5 > 3 && 2 > 9 || !0); putc(' ');
            print_int(sizeof(int) + sizeof(byte));
        }
    "#);
    assert_eq!(out, "7 9 -5 16 1027 -4 -1 1 9");
}

#[test]
fn recursion_and_loops() {
    let out = run(r#"
        fn fib(n: int) -> int { if (n < 2) { return n; } return fib(n - 1) + fib(n - 2); }
        fn main() {
            for (var i: int = 0; i < 10; i += 1) { print_int(fib(i)); putc(' '); }
            var n: int = 0;
            while (true) { n += 1; if (n == 3) { continue; } if (n > 5) { break; } print_int(n); }
        }
    "#);
    assert_eq!(out, "0 1 1 2 3 5 8 13 21 34 1245");
}

#[test]
fn pointers_arrays_and_structs() {
    let out = run(r#"
        struct Point { x: int; y: int; tag: byte; next: *Point; }
        var pts: [4]Point;
        var table: [5]int = { 10, 20, 30 };
        var name: [8]byte = "maia";
        var names: [2]*byte = { "pulsar", "pleione" };
        fn sum(p: *int, n: int) -> int {
            var t: int = 0;
            for (var i: int = 0; i < n; i += 1) { t += p[i]; }
            return t;
        }
        fn main() {
            pts[1].x = 5; pts[1].y = 7; pts[1].tag = 'A' as byte;
            var p: *Point = &pts[1];
            p.next = &pts[2];
            p.next.x = 40;
            print_int(pts[2].x + p.x * p.y); putc(' ');
            putc(pts[1].tag); putc(' ');
            print_int(sum(&table[0], 5)); putc(' ');
            var q: *int = &table[0];
            q = q + 2;
            print_int(*q); putc(' ');
            print_int(&table[4] - &table[1]); putc(' ');
            print(&name[0]); putc(' ');
            print(names[1]); putc(' ');
            print_int(sizeof(Point));
            var local: [3]int;
            local[0] = 1; local[2] = 9;
            print_int(local[0] + local[2]);
        }
    "#);
    assert_eq!(out, "75 A 60 30 3 maia pleione 3210");
}

#[test]
fn function_pointers() {
    let out = run(r#"
        fn double(x: int) -> int { return x * 2; }
        fn square(x: int) -> int { return x * x; }
        struct App { name: *byte; run: fn(int) -> int; }
        var apps: [2]App;
        var ops: [2]fn(int) -> int = { double, square };
        fn main() {
            apps[0].name = "double"; apps[0].run = double;
            apps[1].name = "square"; apps[1].run = &square;
            for (var i: int = 0; i < 2; i += 1) {
                print(apps[i].name); putc('='); print_int(apps[i].run(7)); putc(' ');
            }
            var f: fn(int) -> int = ops[1];
            print_int(f(5));
        }
    "#);
    assert_eq!(out, "double=14 square=49 25");
}

#[test]
fn bytes_casts_and_compound_assignment() {
    let out = run(r#"
        fn main() {
            var b: byte = 250 as byte;
            b = (b + 10) as byte;
            print_int(b); putc(' ');
            var x: int = 6;
            x *= 7; x -= 2; x <<= 1; x >>= 2; x |= 1; x ^= 3; x &= 0xFF; x %= 7;
            print_int(x); putc(' ');
            var buf: [4]byte;
            var p: *byte = &buf[0];
            p[0] = 'O' as byte; p[1] = 'K' as byte; p[2] = 0 as byte;
            print(p);
        }
    "#);
    assert_eq!(out, "4 1 OK");
}

#[test]
fn intrinsics_asm_and_core1() {
    let out = run(r#"
        extern var magic: int;
        var done: int;
        var result: int;
        fn core1_main() { result = core_id() * 100 + 23; done = 1; }
        fn main() {
            print_int(cpuid(1)); putc(' ');
            asm("li r6, 5");
            asm("mov r7, r6");
            print_int(magic); putc(' ');
            while (done == 0) { }
            print_int(result);
        }
        asm {
        .align 8
        magic: .dword 42
        }
    "#);
    assert_eq!(out, "1285 42 123");
}

#[test]
fn helpful_errors() {
    assert!(compile_error("fn main() { x = 1; }").contains("unknown name `x`"));
    assert!(compile_error("fn main() { foo(); }").contains("unknown function `foo`"));
    assert!(compile_error("fn f(a: int) {} fn main() { f(); }").contains("takes 1 argument"));
    assert!(compile_error("fn main() { break; }").contains("outside a loop"));
    assert!(
        compile_error("struct P { x: int; } var p: P; fn main() { p.z = 1; }")
            .contains("no field `z`")
    );
    assert!(compile_error("fn helper() {}").contains("no `fn main()`"));
    let e = compile_error("fn main() {\n  var x: int = 1\n}");
    assert!(e.starts_with("t.ple:3:"), "{e}");
}

#[test]
fn embedded_programs_and_stack_placement() {
    // An assembly program, embedded and assembled to run at 0x200000. The
    // Pleione program copies it there and calls it.
    let dir = std::env::temp_dir().join(format!("pleione-embed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("guest.s"),
        "    la r2, msg\n    ld r1, [r2]\n    ret\n.align 8\nmsg: .dword 1234\n",
    )
    .unwrap();
    let src = r#"
        const STACK_TOP = 0x00300000;
        embed guest = "guest.s" at 0x200000;
        fn main() {
            var size: int = *(&guest[0] as *int);
            print_int(size); putc(' ');
            memcopy(0x200000 as *byte, &guest[8], size);
            var f: fn() -> int = 0x200000 as fn() -> int;
            print_int(f()); putc(' ');
            var local: int;
            print_int((&local as int) < 0x00300000 && (&local as int) > 0x002F0000);
        }
        fn memcopy(d: *byte, s: *byte, n: int) {
            for (var i: int = 0; i < n; i += 1) { d[i] = s[i]; }
        }
    "#;
    let file = dir.join("test.ple").display().to_string();
    let sources = vec![
        ("prelude.ple".to_string(), PRELUDE.to_string()),
        (file, src.to_string()),
    ];
    let asm = pleione::compile(&sources).unwrap_or_else(|e| panic!("{e}"));
    let image = pulsar_asm::assemble(&asm).unwrap();
    let mut m = Machine::with_ram(8 * 1024 * 1024);
    m.load(image.base, &image.bytes).unwrap();
    assert_eq!(m.run(10_000_000), RunOutcome::Stopped);
    assert_eq!(
        String::from_utf8(m.bus.take_console()).unwrap(),
        "24 1234 1"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn embed_errors_name_the_file() {
    let e = compile_error("embed g = \"no_such_file.s\" at 0x1000;\nfn main() {}");
    assert!(
        e.contains("can't read") && e.contains("no_such_file.s"),
        "{e}"
    );
}

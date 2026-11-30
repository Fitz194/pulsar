# Pleione

**A small compiled language for the Pulsar D.** MaiaOS is written in it.

In Greek myth Pleione is the mother of the seven Pleiades, Maia among them, so she's
the language that gives birth to MaiaOS.

Pleione looks like a tidy C. Its compiler (`crates/pleione`, the `plc` tool) is
written in Rust and turns Pleione into Pulsar assembly, which the existing assembler
then turns into machine code:

```
  hello.ple ──plc──▶ Pulsar assembly ──pulsar-asm──▶ machine code ──▶ Maia
```

```c
const CONSOLE = 0xF0000000;

fn putc(c: int) {
    var out: *byte = CONSOLE as *byte;
    *out = c;
}

fn print(s: *byte) {
    while (*s != 0) {
        putc(*s);
        s += 1;
    }
}

fn main() {
    print("Hello from Pleione!\n");
}
```

## Running Pleione programs

`maia` and the debugger compile `.ple` files (or a whole directory of them) for you:

```sh
cargo run --release -p maia -- maiaos                  # MaiaOS
cargo run --release -p pulsar-debugger -- run hello.ple
cargo run --release -p pulsar-debugger -- debug hello.ple   # steps through the generated assembly
cargo run --release -p pleione -- hello.ple            # print the assembly
cargo run --release -p pleione -- maiaos -o maiaos.s   # or save it
```

A directory is one program: its `.ple` files are compiled in name order and share one
set of names, which is why MaiaOS's files are numbered.

## The language

### Types

| Type | Meaning |
|---|---|
| `int` | 64-bit signed integer |
| `byte` | 8-bit unsigned integer |
| `*T` | pointer to a `T` |
| `[N]T` | array of `N` `T`s (`N` is a constant) |
| `Name` | a struct |
| `fn(int, *byte) -> int` | pointer to a function (no `->` means it returns nothing) |

Arrays and structs are used by address: an array's name is a pointer to its first
element, and they can't be passed by value (pass a pointer instead).

### Declarations

```c
const WIDTH = 640;                      // a constant, worked out at compile time
const AREA = WIDTH * 360;

struct Point { x: int; y: int; }

var origin: Point;                      // globals start as zero
var count: int = 3;
var name: [16]byte = "MAIA";            // byte arrays can hold a string
var primes: [8]int = { 2, 3, 5, 7 };    // the rest are zero
var words: [2]*byte = { "PULSAR", "D" };
var ops: [2]fn(int) -> int = { double, square };

fn add(a: int, b: int) -> int {
    return a + b;
}

extern var logo: [256]byte;             // a label defined in assembly
```

### Statements

```c
var x: int = 5;                         // locals start as zero if not given a value
x += 2;                                 // also -= *= /= %= &= |= ^= <<= >>=
if (x > 3) { ... } else if (x < 0) { ... } else { ... }
while (x > 0) { x -= 1; }
for (var i: int = 0; i < 10; i += 1) { if (i == 3) { continue; } if (i == 8) { break; } }
return x;
```

### Expressions

The usual C operators with C precedence: `+ - * / %`, `& | ^ << >>` (`>>` keeps the
sign), comparisons, `&& || !` (which give 0 or 1), unary `- ~`, plus:

| | |
|---|---|
| `&x`, `*p` | address of, and the value at |
| `a[i]` | indexing an array or pointer |
| `p.x` | a struct field, through a pointer too (no `->` needed, though it works) |
| `x as *byte` | change type (`as byte` keeps the low 8 bits) |
| `sizeof(Point)` | size in bytes |
| `"text"`, `'c'` | a string (a `*byte`) and a character code |
| `true`, `false`, `null` | 1, 0 and 0 |
| `f(x)` | calls work on function pointers too: `apps[i].draw(x, y)` |

Pointer arithmetic counts in elements: `p + 1` moves an `*int` along 8 bytes.

### Talking to the hardware

| Built-in | Becomes |
|---|---|
| `wfi()` | sleep until an interrupt in `imask` is pending |
| `halt()` | stop this core |
| `rdcyc()` | the cycle counter |
| `cpuid(leaf)` | `cpuid` |
| `core_id()` | 0 or 1 |
| `csr_read(n)`, `csr_write(n, value)` | control registers (`n` is a constant) |

Hardware registers are reached through pointers:

```c
var video: *int = 0xF0001000 as *int;
video[8] = x;                           // BLT_X is at 0x40 = 8 registers in
```

For anything else there's assembly: `asm("wfi");` inside a function, or a raw block
at the top level that runs to a line holding just `}`:

```c
extern var cursor: [256]byte;

asm {
cursor:
    .pixels "1..............."
    ...
}
```

Compiled code only uses registers r1–r5 and r13–r15, so `asm` may use r6–r12 freely.

### Two cores and the stacks

If the program has `fn core1_main()`, core 1 starts there at boot (with its own
stack), while core 0 runs `main`. MaiaOS's Game of Life runs this way.

Core 0's stack starts at `0x00F0_0000` and core 1's at `0x00E0_0000`. A program
can move them by defining `const STACK_TOP = ...;` and `const CORE1_STACK_TOP = ...;`
(MaiaOS keeps its stacks low, so programs can have the memory above).

### Embedding programs

```c
embed pong = "../examples/pong.s" at 0x400000;
```

assembles another program, here Pong, to run at the given address and puts it
in the program as the byte array `pong`: its size (8 bytes) followed by its machine
code. The file name is relative to the `.ple` file. MaiaOS uses this to carry Pong
and Aethori, which it installs on the disk as programs.

## How the compiler works

* **`lexer.rs`** splits the text into tokens.
* **`parser.rs`** builds a syntax tree by recursive descent, one function per
  precedence level.
* **`codegen.rs`** walks the tree and writes assembly. Every expression leaves its
  value in `r1`; binary operators keep the left value in `r2` (or on the stack when
  the right side is complicated). `r13` is the frame pointer: arguments sit above it,
  locals below. Constant expressions are worked out at compile time.

Labels are prefixed so they never clash with assembly: functions are `fn_NAME` and
globals `g_NAME`. Start-up code sets up the stacks, wakes core 1 if there's a
`core1_main`, calls `main` and halts when it returns.

Errors name the file and line: `maiaos/10_notes.ple:42: unknown name 'nt_lenn'`.

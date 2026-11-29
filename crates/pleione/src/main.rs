//! plc: the Pleione compiler.
//!
//! ```text
//! plc program.ple            print the generated Pulsar assembly
//! plc maiaos/ -o maiaos.s    compile a directory of .ple files to a file
//! ```

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(input) = args
        .iter()
        .find(|a| !a.starts_with('-') && Some(*a) != output_arg(&args))
    else {
        eprintln!("usage: plc <file.ple | directory> [-o out.s]");
        return ExitCode::FAILURE;
    };
    match pleione::compile_path(Path::new(input)) {
        Ok(asm) => {
            if let Some(out) = output_arg(&args) {
                if let Err(e) = std::fs::write(out, asm) {
                    eprintln!("can't write {out}: {e}");
                    return ExitCode::FAILURE;
                }
            } else {
                print!("{asm}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn output_arg(args: &[String]) -> Option<&String> {
    args.iter()
        .position(|a| a == "-o")
        .and_then(|i| args.get(i + 1))
}
